// SPDX-License-Identifier: GPL-3.0-only

//! Managed local `OpenMoHAA` dedicated server + client process runner.

use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::password_ssh::PasswordLogin;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, Notify};

use crate::artifacts::LocatedBinaries;
use crate::config::TargetGame;
use crate::error::{PgError, PgResult};
use crate::remote::{STARTUP_IDLE_LIMIT, Startup, StartupStatus};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    #[default]
    ServerAndClient,
    RemoteServerAndClient,
    ServerOnly,
    ClientOnly,
}

impl LaunchMode {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::RemoteServerAndClient => "Linux server over SSH + local client",
            Self::ServerAndClient => "Server + Client",
            Self::ServerOnly => "Server only",
            Self::ClientOnly => "Client only",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct LaunchRequest {
    pub remote: Option<crate::remote::RemoteServer>,
    pub pr_number: u64,
    pub binaries: LocatedBinaries,
    pub assets_dir: PathBuf,
    pub sandbox_dir: PathBuf,
    pub target_game: TargetGame,
    pub mode: LaunchMode,
    pub map: String,
    pub gametype: u8,
    pub port: Option<u16>,
    pub player_name: String,
    pub no_sound: bool,
    pub start_minimized: bool,
    pub extra_server_cvars: String,
    pub extra_client_cvars: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct SessionSnapshot {
    pub remote_startup: Option<StartupStatus>,
    pub game_host: Option<String>,
    pub active: bool,
    pub pr_number: Option<u64>,
    pub port: Option<u16>,
    pub map: Option<String>,
    pub mode: Option<LaunchMode>,
    pub server_running: bool,
    pub server_ready: bool,
    pub server_pid: Option<u32>,
    pub client_count: usize,
    pub client_pids: Vec<u32>,
    pub no_sound: bool,
    pub start_minimized: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LogEvent {
    pub source: String,
    pub stream: String,
    pub line: String,
}

/// Splits an extra cvar string into CLI tokens, preserving quoted substrings.
#[must_use]
pub fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';

    for ch in input.chars() {
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

static RCON_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Returns the last value set for `cvar_name` in a launch argument string.
#[must_use]
pub fn extract_cvar_override(extra_args: &str, cvar_name: &str) -> Option<String> {
    let tokens = split_args(extra_args);
    let mut found = None;
    let mut idx = 0;
    while idx + 2 < tokens.len() {
        let cmd = tokens[idx].to_ascii_lowercase();
        let is_set = matches!(
            cmd.as_str(),
            "set" | "+set" | "seta" | "+seta" | "sets" | "+sets" | "setu" | "+setu"
        );
        if is_set && tokens[idx + 1].eq_ignore_ascii_case(cvar_name) {
            found = Some(tokens[idx + 2].clone());
            idx += 3;
        } else {
            idx += 1;
        }
    }
    found
}

/// Detects runtime console commands that update `rconPassword` and returns the new non-empty value.
#[must_use]
pub fn parse_rcon_password_change(command: &str) -> Option<String> {
    let tokens = split_args(command);
    let first = tokens.first()?.to_ascii_lowercase();
    let new_value = if matches!(first.as_str(), "set" | "seta" | "sets" | "setu") {
        let name = tokens.get(1)?;
        if !name.eq_ignore_ascii_case("rconpassword") {
            return None;
        }
        tokens.get(2)?
    } else if first == "rconpassword" {
        tokens.get(1)?
    } else {
        return None;
    };
    let trimmed = new_value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn generate_rcon_password() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = RCON_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    format!("pg_{pid:x}_{seq:x}_{:x}", nanos & 0xffff_ffff_ffff)
}

/// Encodes an `OpenMoHAA` out-of-band `UDP` `RCON` command packet.
#[must_use]
pub fn encode_rcon_packet(password: &str, command: &str) -> Vec<u8> {
    let trimmed = command.trim();
    let mut packet = Vec::with_capacity(5 + 5 + password.len() + 1 + trimmed.len() + 1);
    packet.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x02]);
    packet.extend_from_slice(b"rcon ");
    packet.extend_from_slice(password.as_bytes());
    packet.push(b' ');
    packet.extend_from_slice(trimmed.as_bytes());
    packet.push(0);
    packet
}

/// Decodes an `OpenMoHAA` out-of-band `RCON` response packet into printable text.
#[must_use]
pub fn decode_rcon_response(packet: &[u8]) -> Option<String> {
    let body = packet.strip_prefix(&[0xff, 0xff, 0xff, 0xff])?;
    let body = match body.first() {
        Some(0x01 | 0x02) => &body[1..],
        _ => body,
    };
    let end = body
        .iter()
        .rposition(|&byte| byte != 0)
        .map_or(0, |idx| idx + 1);
    let text = String::from_utf8_lossy(&body[..end]);
    let stripped = if let Some(rest) = text.strip_prefix("print\r\n") {
        rest
    } else if let Some(rest) = text.strip_prefix("print\n") {
        rest
    } else if let Some(rest) = text.strip_prefix("print") {
        rest
    } else {
        text.as_ref()
    };
    Some(stripped.to_string())
}

fn redact_server_args_for_log(args: &[String]) -> String {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push("***".to_string());
            redact_next = false;
            continue;
        }
        if arg.eq_ignore_ascii_case("rconPassword") {
            redact_next = true;
        }
        out.push(arg.clone());
    }
    out.join(" ")
}

/// Sends a single `OpenMoHAA` `RCON` command over loopback `UDP` and returns output lines.
///
/// # Errors
/// Returns `PgError::Io` if socket binding, connecting, or sending fails.
pub async fn send_rcon_command(port: u16, password: &str, command: &str) -> PgResult<Vec<String>> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    socket
        .connect(SocketAddr::from(([127, 0, 0, 1], port)))
        .await?;
    socket.send(&encode_rcon_packet(password, trimmed)).await?;

    let mut combined = String::new();
    let mut buf = vec![0u8; 16384];
    for idx in 0..64 {
        let wait = if idx == 0 {
            Duration::from_millis(800)
        } else {
            Duration::from_millis(60)
        };
        let Ok(Ok(len)) = tokio::time::timeout(wait, socket.recv(&mut buf)).await else {
            break;
        };
        if let Some(chunk) = decode_rcon_response(&buf[..len]) {
            combined.push_str(&chunk);
        }
    }

    let mut lines: Vec<String> = combined
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    Ok(lines)
}

#[cfg(windows)]
async fn send_rcon_fire_and_forget(port: u16, password: &str, command: &str) {
    let Ok(socket) = tokio::net::UdpSocket::bind("127.0.0.1:0").await else {
        return;
    };
    if socket
        .connect(SocketAddr::from(([127, 0, 0, 1], port)))
        .await
        .is_err()
    {
        return;
    }
    let _ = socket.send(&encode_rcon_packet(password, command)).await;
}

/// Builds command-line arguments for `omohaaded`.
#[must_use]
pub fn build_server_args(req: &LaunchRequest, port: u16) -> Vec<String> {
    build_server_args_with_rcon(req, port, None)
}

fn build_server_args_with_rcon(
    req: &LaunchRequest,
    port: u16,
    rcon_password: Option<&str>,
) -> Vec<String> {
    let map = if req.map.trim().is_empty() {
        req.target_game.default_map()
    } else {
        req.map.trim()
    };

    let mut args = vec![
        "+set".into(),
        "dedicated".into(),
        "1".into(),
        "+set".into(),
        "com_target_game".into(),
        req.target_game.as_cvar_value().into(),
        "+set".into(),
        "fs_basepath".into(),
        req.assets_dir.to_string_lossy().into_owned(),
        "+set".into(),
        "fs_homepath".into(),
        req.sandbox_dir.to_string_lossy().into_owned(),
        "+set".into(),
        "net_port".into(),
        port.to_string(),
        "+set".into(),
        "sv_pure".into(),
        "0".into(),
        "+set".into(),
        "sv_hostname".into(),
        format!("Proving Ground PR #{}", req.pr_number),
        "+set".into(),
        "g_gametype".into(),
        req.gametype.to_string(),
    ];

    if let Some(pass) = rcon_password
        && extract_cvar_override(&req.extra_server_cvars, "rconPassword")
            .is_none_or(|v| v.is_empty())
    {
        args.extend(["+set".into(), "rconPassword".into(), pass.into()]);
    }

    args.extend(["+map".into(), map.into()]);
    args.extend(split_args(&req.extra_server_cvars));
    args
}

/// Builds command-line arguments for `openmohaa`.
#[must_use]
pub fn build_client_args(
    req: &LaunchRequest,
    connect_port: Option<u16>,
    player_name: &str,
) -> Vec<String> {
    let mut args = vec![
        "+set".into(),
        "com_target_game".into(),
        req.target_game.as_cvar_value().into(),
        "+set".into(),
        "fs_basepath".into(),
        req.assets_dir.to_string_lossy().into_owned(),
        "+set".into(),
        "fs_homepath".into(),
        req.sandbox_dir.to_string_lossy().into_owned(),
    ];

    if req.no_sound {
        // Keep s_initsound enabled so OpenMoHAA's cgame PlaySound does not crash when
        // registering footstep audio; silence comes from volume 0 + s_muted 1 + SDL_AUDIODRIVER=dummy.
        args.extend([
            "+set".into(),
            "s_volume".into(),
            "0".into(),
            "+set".into(),
            "s_muted".into(),
            "1".into(),
        ]);
    }

    if req.start_minimized {
        args.extend([
            "+set".into(),
            "r_fullscreen".into(),
            "0".into(),
            "+set".into(),
            "in_nograb".into(),
            "1".into(),
            "+set".into(),
            "r_mode".into(),
            "3".into(),
        ]);
    }

    if !player_name.trim().is_empty() {
        args.extend(["+set".into(), "name".into(), player_name.trim().into()]);
    }

    args.extend(split_args(&req.extra_client_cvars));

    if let Some(port) = connect_port {
        let host = req
            .remote
            .as_ref()
            .map_or("127.0.0.1", crate::remote::RemoteServer::game_host);
        args.extend(["+connect".into(), format!("{host}:{port}")]);
    }

    args
}

/// Default dedicated server UDP port used when no explicit port is provided.
pub const DEFAULT_SERVER_PORT: u16 = 12203;

/// Allocates a free local UDP port bound on `127.0.0.1`.
///
/// # Errors
/// Returns `PgError::Io` if no ephemeral port can be bound.
pub fn find_free_udp_port() -> PgResult<u16> {
    let sock = UdpSocket::bind("127.0.0.1:0")?;
    Ok(sock.local_addr()?.port())
}

/// Selects the requested server UDP port, or defaults to `12203` (falling back to an ephemeral port if busy).
///
/// # Errors
/// Returns `PgError::Io` if neither `12203` nor an ephemeral port can be bound.
pub fn select_server_port(requested: Option<u16>) -> PgResult<u16> {
    if let Some(port) = requested.filter(|&p| p > 0) {
        return Ok(port);
    }
    if let Ok(sock) = UdpSocket::bind(("0.0.0.0", DEFAULT_SERVER_PORT)) {
        drop(sock);
        return Ok(DEFAULT_SERVER_PORT);
    }
    find_free_udp_port()
}

fn configure_shared_library_env(
    cmd: &mut Command,
    binaries: &LocatedBinaries,
    extra_dir: Option<&std::path::Path>,
) {
    let cwd = extra_dir.unwrap_or(&binaries.lib_dir);
    cmd.current_dir(cwd);

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let mut dirs = vec![binaries.lib_dir.to_string_lossy().into_owned()];
        if let Some(extra) = extra_dir {
            let extra_str = extra.to_string_lossy().into_owned();
            if !dirs.contains(&extra_str) {
                dirs.insert(0, extra_str);
            }
        }
        #[cfg(target_os = "macos")]
        for brew_lib in [
            "/opt/homebrew/opt/openal-soft/lib",
            "/usr/local/opt/openal-soft/lib",
        ] {
            if std::path::Path::new(brew_lib).is_dir() && !dirs.iter().any(|d| d == brew_lib) {
                dirs.push(brew_lib.to_string());
            }
        }
        let var_name = if cfg!(target_os = "macos") {
            "DYLD_LIBRARY_PATH"
        } else {
            "LD_LIBRARY_PATH"
        };
        let existing = std::env::var(var_name).unwrap_or_default();
        let value = if existing.is_empty() {
            dirs.join(":")
        } else {
            format!("{}:{existing}", dirs.join(":"))
        };
        cmd.env(var_name, value);
    }
}

/// Attempts best-effort OS window minimization/hiding for a freshly launched client PID.
pub fn spawn_minimize_helper(pid: u32) {
    #[cfg(target_os = "macos")]
    {
        tokio::spawn(async move {
            let script = format!(
                "tell application \"System Events\" to set visible of (every process whose unix id is {pid}) to false"
            );
            for delay_ms in [350_u64, 900, 1800] {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                let _ = Command::new("osascript")
                    .args(["-e", &script])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        });
    }

    #[cfg(target_os = "linux")]
    {
        tokio::spawn(async move {
            for delay_ms in [450_u64, 1200] {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                let _ = Command::new("xdotool")
                    .args(["search", "--pid", &pid.to_string(), "windowminimize", "%@"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        });
    }

    #[cfg(windows)]
    {
        tokio::spawn(async move {
            // Use PowerShell ShowWindowAsync(SW_SHOWMINNOACTIVE = 7) without unsafe Rust.
            let ps = format!(
                "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; \
                 if ($p -and $p.MainWindowHandle -ne 0) {{ \
                 Add-Type -Name W -Namespace PG -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);'; \
                 [PG.W]::ShowWindowAsync($p.MainWindowHandle, 7) | Out-Null }}"
            );
            for delay_ms in [450_u64, 1200] {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                let _ = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
        });
    }
}

enum Server {
    Process(Box<Child>),
    Ssh(tokio::task::JoinHandle<()>),
}

impl Server {
    fn try_wait(&mut self) -> std::io::Result<Option<String>> {
        match self {
            Self::Process(child) => Ok(child.try_wait()?.map(|s| s.to_string())),
            Self::Ssh(task) => Ok(task.is_finished().then(|| "SSH disconnected".into())),
        }
    }

    fn terminate(&mut self) {
        match self {
            Self::Process(child) => {
                let _ = child.start_kill();
            }
            Self::Ssh(task) => task.abort(),
        }
    }

    async fn stop(&mut self, timeout: Duration) {
        match self {
            Self::Process(child) => {
                if tokio::time::timeout(timeout, child.wait()).await.is_err() {
                    let _ = child.kill().await;
                }
            }
            Self::Ssh(task) => {
                if tokio::time::timeout(timeout, &mut *task).await.is_err() {
                    task.abort();
                    let _ = task.await;
                }
            }
        }
    }
}

type ServerInput = Box<dyn tokio::io::AsyncWrite + Send + Unpin>;
type ServerOutput = Box<dyn tokio::io::AsyncRead + Send + Unpin>;

struct ServerPipes {
    server: Server,
    stdin: Option<ServerInput>,
    stdout: ServerOutput,
    stderr: ServerOutput,
}

impl ServerPipes {
    fn password(remote: crate::remote::RemoteServer, login: PasswordLogin) -> Self {
        let (local, console) = tokio::io::duplex(65536);
        let (stdout, stdin) = tokio::io::split(local);
        let (stderr, mut errors) = tokio::io::duplex(65536);
        let task = tokio::spawn(async move {
            if let Err(e) = crate::password_ssh::serve(remote, login, console, &mut errors).await {
                let message = match e {
                    PgError::Launch(message) => message,
                    other => other.to_string(),
                };
                let _ = errors.write_all(format!("{message}\n").as_bytes()).await;
            }
        });
        Self {
            server: Server::Ssh(task),
            stdin: Some(Box::new(stdin)),
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
        }
    }

    fn process(mut cmd: Command, remote: bool) -> PgResult<Self> {
        cmd.stdin(if cfg!(windows) && !remote {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000);
        let mut child = cmd
            .spawn()
            .map_err(|err| PgError::Launch(format!("Failed to launch dedicated server: {err}")))?;
        Ok(Self {
            stdin: child.stdin.take().map(|pipe| Box::new(pipe) as ServerInput),
            stdout: Box::new(child.stdout.take().expect("piped server stdout")),
            stderr: Box::new(child.stderr.take().expect("piped server stderr")),
            server: Server::Process(Box::new(child)),
        })
    }
}

struct ActiveSession {
    startup: Option<Startup>,
    request: LaunchRequest,
    port: u16,
    rcon_password: String,
    on_log: Arc<dyn Fn(LogEvent) + Send + Sync>,
    server: Option<Server>,
    server_stdin: Option<ServerInput>,
    server_ready: bool,
    clients: Vec<Child>,
}

#[derive(Clone, Default)]
pub struct SessionManager {
    inner: Arc<Mutex<Option<ActiveSession>>>,
    ready_notify: Arc<Notify>,
    starting: Arc<Mutex<()>>,
    stopping: Arc<Mutex<()>>,
}

impl SessionManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a snapshot of the current playtest session state, pruning exited children.
    pub async fn status(&self) -> SessionSnapshot {
        let mut guard = self.inner.lock().await;
        let Some(sess) = guard.as_mut() else {
            return SessionSnapshot::default();
        };

        let mut server_running = false;
        let mut server_pid = None;
        if let Some(child) = sess.server.as_mut() {
            if let Ok(None) = child.try_wait() {
                server_running = true;
                if let Server::Process(child) = child {
                    server_pid = child.id();
                }
            } else if sess.request.remote.is_some() && self.starting.try_lock().is_err() {
                // Leave the exit status for the startup waiter even when a UI poll wins the race.
                return SessionSnapshot::default();
            } else {
                sess.server = None;
                sess.server_stdin = None;
                sess.server_ready = false;
            }
        }

        let mut alive_clients = Vec::new();
        let mut client_pids = Vec::new();
        for mut client in sess.clients.drain(..) {
            if let Ok(None) = client.try_wait() {
                if let Some(pid) = client.id() {
                    client_pids.push(pid);
                }
                alive_clients.push(client);
            }
        }
        sess.clients = alive_clients;

        let active = server_running || !sess.clients.is_empty();
        if !active {
            *guard = None;
            return SessionSnapshot::default();
        }

        SessionSnapshot {
            active,
            remote_startup: sess
                .startup
                .as_ref()
                .map(|s| s.status(tokio::time::Instant::now())),
            game_host: sess
                .request
                .remote
                .as_ref()
                .map(|r| r.game_host().to_string()),
            pr_number: Some(sess.request.pr_number),
            port: Some(sess.port),
            map: Some(sess.request.map.clone()),
            mode: Some(sess.request.mode),
            server_running,
            server_ready: sess.server_ready,
            server_pid,
            client_count: client_pids.len(),
            client_pids,
            no_sound: sess.request.no_sound,
            start_minimized: sess.request.start_minimized,
        }
    }

    /// Starts a sandboxed local server and/or client session for the selected PR build.
    ///
    /// # Errors
    /// Returns `PgError::Launch`, `PgError::Assets`, or `PgError::Io` if spawning fails.
    pub async fn start_session<F>(&self, req: LaunchRequest, on_log: F) -> PgResult<SessionSnapshot>
    where
        F: Fn(LogEvent) + Send + Sync + 'static,
    {
        let remote_cmd = req
            .remote
            .as_ref()
            .map(crate::remote::RemoteServer::command)
            .transpose()?;
        self.start_with_command(req, on_log, remote_cmd, None).await
    }

    /// Starts a remote session using a one-time SSH password.
    ///
    /// # Errors
    /// Returns an error if the profile, login, or server startup fails.
    pub async fn start_with_password<F>(
        &self,
        req: LaunchRequest,
        on_log: F,
        login: PasswordLogin,
    ) -> PgResult<SessionSnapshot>
    where
        F: Fn(LogEvent) + Send + Sync + 'static,
    {
        let remote = req
            .remote
            .as_ref()
            .filter(|r| r.settings.password_login)
            .ok_or_else(|| PgError::Config("Select SSH password login first.".into()))?;
        remote.validate()?;
        if login.password.is_empty() {
            return Err(PgError::Config("Enter the SSH password.".into()));
        }
        self.start_with_command(req, on_log, None, Some(login))
            .await
    }

    #[allow(clippy::too_many_lines)]
    async fn start_with_command<F>(
        &self,
        req: LaunchRequest,
        on_log: F,
        remote_cmd: Option<Command>,
        login: Option<PasswordLogin>,
    ) -> PgResult<SessionSnapshot>
    where
        F: Fn(LogEvent) + Send + Sync + 'static,
    {
        let _starting = self
            .starting
            .try_lock()
            .map_err(|_| PgError::Launch("A session is starting.".into()))?;
        let remote = req.mode == LaunchMode::RemoteServerAndClient;
        if remote != req.remote.is_some() {
            return Err(PgError::Launch(
                "Invalid remote launch configuration.".into(),
            ));
        }
        if matches!(
            req.mode,
            LaunchMode::ServerAndClient
                | LaunchMode::RemoteServerAndClient
                | LaunchMode::ClientOnly
        ) && req.binaries.client_bin.is_none()
        {
            return Err(PgError::Launch(
                "This cached build is server-only and does not include the client binary. Switch Launch mode to Server only, or build Server + Client."
                    .into(),
            ));
        }

        if !req.assets_dir.join("main").is_dir() {
            return Err(PgError::Assets(format!(
                "Invalid MOHAA assets folder (missing main/): {}",
                req.assets_dir.display()
            )));
        }

        // Always clean up any previous session first.
        self.stop_session().await;
        tokio::fs::create_dir_all(&req.sandbox_dir).await?;

        let port = if remote {
            req.port.filter(|p| *p != 0).unwrap_or(DEFAULT_SERVER_PORT)
        } else {
            select_server_port(req.port)?
        };

        let on_log: Arc<dyn Fn(LogEvent) + Send + Sync> = Arc::new(on_log);
        let rcon_password = extract_cvar_override(&req.extra_server_cvars, "rconPassword")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(generate_rcon_password);
        let mut session = ActiveSession {
            startup: remote.then(|| Startup::new(tokio::time::Instant::now())),
            request: req.clone(),
            port,
            rcon_password: rcon_password.clone(),
            on_log: on_log.clone(),
            server: None,
            server_stdin: None,
            server_ready: false,
            clients: Vec::new(),
        };

        let mut readers = Vec::new();
        let mut write_error = None;
        if req.mode == LaunchMode::ClientOnly {
            *self.inner.lock().await = Some(session);
        } else {
            let ServerPipes {
                server,
                mut stdin,
                stdout,
                stderr,
            } = if let Some(target) = &req.remote {
                on_log(LogEvent {
                    source: "server".into(),
                    stream: "system".into(),
                    line: format!("Connecting over SSH for PR #{}...", req.pr_number),
                });
                if let Some(login) = login {
                    ServerPipes::password(target.clone(), login)
                } else {
                    ServerPipes::process(remote_cmd.expect("validated SSH command"), true)?
                }
            } else {
                let server_args = build_server_args_with_rcon(&req, port, Some(&rcon_password));
                on_log(LogEvent {
                    source: "server".into(),
                    stream: "system".into(),
                    line: format!(
                        "Launching {} {}",
                        req.binaries.server_bin.display(),
                        redact_server_args_for_log(&server_args)
                    ),
                });
                let mut local = Command::new(&req.binaries.server_bin);
                configure_shared_library_env(&mut local, &req.binaries, None);
                local.args(&server_args);
                ServerPipes::process(local, false)?
            };

            if let (Some(remote), Some(pipe)) = (&req.remote, &mut stdin) {
                // A failed SSH handshake can close stdin before the request is written.
                // Still drain stderr so we can report the cause instead of a broken pipe.
                write_error = pipe
                    .write_all(remote.request(&req, port).as_bytes())
                    .await
                    .err();
            }
            session.server = Some(server);
            session.server_stdin = stdin;
            *self.inner.lock().await = Some(session);
            for (stream, name) in [(stdout, "stdout"), (stderr, "stderr")] {
                readers.push(spawn_server_log_reader(
                    stream,
                    name,
                    self.inner.clone(),
                    self.ready_notify.clone(),
                    on_log.clone(),
                ));
            }
        }

        if remote {
            let startup = if let Some(err) = write_error {
                Err(format!("Could not send the remote launch request ({err})"))
            } else {
                self.wait_for_server_ready(STARTUP_IDLE_LIMIT).await
            };
            if let Err(reason) = startup {
                self.stop_session().await;
                // The SSH process may have exited before the last pipe events were delivered.
                let mut details = Vec::new();
                for reader in readers.into_iter().rev() {
                    if let Ok(Ok(line)) = tokio::time::timeout(Duration::from_secs(1), reader).await
                        && !line.is_empty()
                    {
                        details.push(line);
                    }
                }
                return Err(PgError::Launch(remote_startup_error(&reason, &details)));
            }
        }
        if matches!(req.mode, LaunchMode::ServerAndClient) {
            // Wait up to 12s for server ready line so the client connects immediately.
            let _ = self.wait_for_server_ready(Duration::from_secs(12)).await;
        }

        if matches!(
            req.mode,
            LaunchMode::ServerAndClient
                | LaunchMode::RemoteServerAndClient
                | LaunchMode::ClientOnly
        ) {
            let connect_port = (req.mode != LaunchMode::ClientOnly).then_some(port);
            let mut guard = self.inner.lock().await;
            let sess = guard
                .as_mut()
                .ok_or_else(|| PgError::Launch("Session stopped.".into()))?;
            match spawn_client(&req, connect_port, &req.player_name, &on_log) {
                Ok(child) => sess.clients.push(child),
                Err(err) => {
                    drop(guard);
                    self.stop_session().await;
                    return Err(err);
                }
            }
        }

        Ok(self.status().await)
    }

    async fn wait_for_server_ready(&self, timeout: Duration) -> Result<(), String> {
        let local_deadline = tokio::time::Instant::now() + timeout;
        loop {
            let deadline = {
                let mut guard = self.inner.lock().await;
                let sess = guard.as_mut().ok_or("Session stopped")?;
                let server = sess.server.as_mut().ok_or("Server stopped")?;
                if let Some(status) = server.try_wait().map_err(|e| e.to_string())? {
                    return Err(format!("Remote session ended before startup ({status})"));
                }
                if sess.server_ready {
                    return Ok(());
                }
                sess.startup
                    .as_ref()
                    .map_or(local_deadline, Startup::deadline)
            };

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "Remote startup timed out after {} minutes without a completed build step. Check the Server log and available memory on the Linux host",
                    timeout.as_secs() / 60
                ));
            }
            tokio::select! {
                () = self.ready_notify.notified() => {}
                () = tokio::time::sleep(remaining.min(Duration::from_millis(200))) => {}
            }
        }
    }

    /// Spawns an additional client connected to the currently active local server.
    ///
    /// # Errors
    /// Returns `PgError::Launch` if no session is active or spawning fails.
    pub async fn launch_extra_client<F>(
        &self,
        name_suffix: &str,
        on_log: F,
    ) -> PgResult<SessionSnapshot>
    where
        F: Fn(LogEvent) + Send + Sync + 'static,
    {
        let (req, port, idx) = {
            let guard = self.inner.lock().await;
            let sess = guard
                .as_ref()
                .ok_or_else(|| PgError::Launch("No active session running.".into()))?;
            (sess.request.clone(), sess.port, sess.clients.len() + 1)
        };

        let mut client_req = req.clone();
        client_req.sandbox_dir = req.sandbox_dir.join(format!("client-{idx}"));
        tokio::fs::create_dir_all(&client_req.sandbox_dir).await?;
        let name = if name_suffix.trim().is_empty() {
            format!("{}_{idx}", req.player_name.trim())
        } else {
            format!("{}_{}", req.player_name.trim(), name_suffix.trim())
        };

        let log_cb: Arc<dyn Fn(LogEvent) + Send + Sync> = Arc::new(on_log);
        let child = spawn_client(&client_req, Some(port), &name, &log_cb)?;
        let mut guard = self.inner.lock().await;
        if let Some(sess) = guard.as_mut() {
            sess.clients.push(child);
        }
        drop(guard);
        Ok(self.status().await)
    }

    /// Sends a console command to the running dedicated server.
    ///
    /// Uses loopback `UDP` `RCON` on Windows (where `con_win32.c` ignores piped stdin)
    /// and piped stdin on Unix.
    ///
    /// # Errors
    /// Returns `PgError::Launch` or `PgError::Io` if no server is running or sending fails.
    pub async fn send_server_command(&self, command: &str) -> PgResult<()> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Ok(());
        }

        #[cfg(windows)]
        if self
            .inner
            .lock()
            .await
            .as_ref()
            .is_some_and(|s| s.request.remote.is_none())
        {
            let (port, rcon_password, on_log) = {
                let guard = self.inner.lock().await;
                let sess = guard
                    .as_ref()
                    .ok_or_else(|| PgError::Launch("No active session running.".into()))?;
                if sess.server.is_none() {
                    return Err(PgError::Launch("Dedicated server is not running.".into()));
                }
                (sess.port, sess.rcon_password.clone(), sess.on_log.clone())
            };

            on_log(LogEvent {
                source: "server".into(),
                stream: "input".into(),
                line: format!("> {trimmed}"),
            });

            let lines = send_rcon_command(port, &rcon_password, trimmed).await?;
            for line in lines {
                on_log(LogEvent {
                    source: "server".into(),
                    stream: "rcon".into(),
                    line,
                });
            }

            if let Some(new_pass) = parse_rcon_password_change(trimmed)
                && let Some(sess) = self.inner.lock().await.as_mut()
            {
                sess.rcon_password = new_pass;
            }
            return Ok(());
        }

        {
            let on_log = {
                let mut guard = self.inner.lock().await;
                let sess = guard
                    .as_mut()
                    .ok_or_else(|| PgError::Launch("No active session running.".into()))?;
                let stdin = sess
                    .server_stdin
                    .as_mut()
                    .ok_or_else(|| PgError::Launch("Dedicated server is not running.".into()))?;
                let line = format!("{trimmed}\n");
                stdin.write_all(line.as_bytes()).await?;
                stdin.flush().await?;
                if let Some(new_pass) = parse_rcon_password_change(trimmed) {
                    sess.rcon_password = new_pass;
                }
                sess.on_log.clone()
            };

            on_log(LogEvent {
                source: "server".into(),
                stream: "input".into(),
                line: format!("> {trimmed}"),
            });
            Ok(())
        }
    }

    /// Stops all spawned client and server processes cleanly.
    pub async fn stop_session(&self) {
        // A second stop (including the one before launch) must wait for port release.
        let _stopping = self.stopping.lock().await;
        let maybe_session = {
            let mut guard = self.inner.lock().await;
            guard.take()
        };
        let Some(mut sess) = maybe_session else {
            return;
        };

        for mut client in sess.clients.drain(..) {
            let _ = client.kill().await;
            let _ = client.wait().await;
        }

        #[cfg(windows)]
        if sess.server.is_some() && sess.request.remote.is_none() {
            send_rcon_fire_and_forget(sess.port, &sess.rcon_password, "quit").await;
        }

        if let Some(mut stdin) = sess.server_stdin.take() {
            // Dropping a split duplex writer alone leaves SSH stdin open while logs drain.
            let _ = tokio::time::timeout(Duration::from_secs(1), async {
                let _ = stdin.write_all(b"quit\n").await;
                let _ = stdin.shutdown().await;
            })
            .await;
        }

        if let Some(mut server) = sess.server.take() {
            let timeout = if sess.request.remote.is_some() {
                Duration::from_secs(6)
            } else {
                Duration::from_millis(1200)
            };
            server.stop(timeout).await;
        }
    }

    /// Blocking emergency cleanup invoked on application shutdown.
    pub fn stop_session_blocking(&self) {
        if let Ok(mut guard) = self.inner.try_lock()
            && let Some(mut sess) = guard.take()
        {
            for mut client in sess.clients.drain(..) {
                let _ = client.start_kill();
            }
            if let Some(mut server) = sess.server.take() {
                server.terminate();
            }
        }
    }
}

fn remote_startup_error(reason: &str, details: &[String]) -> String {
    if reason == "Session stopped" {
        return "Remote session stopped.".into();
    }
    let detail = details.join(" · ");
    let hint = if detail.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        " Stop and confirm the key change with the administrator before reconnecting."
    } else if detail.contains("Host key verification failed") {
        " Run the First SSH connection command below. Verify the fingerprint with the administrator before accepting it, then retry."
    } else if detail.contains("Permission denied (") {
        " Check that the selected SSH account can log in with a key without prompting."
    } else if detail.is_empty() {
        " See the Server tab for the last startup step."
    } else {
        ""
    };
    if detail.is_empty() {
        format!("{reason}.{hint}")
    } else {
        format!("{reason}. {detail}{hint}")
    }
}

fn record_startup_line(summary: &mut String, line: &str) {
    // OpenSSH follows its specific warning with a generic final line.
    let line = line.trim();
    if line.is_empty()
        || line.starts_with("----")
        || summary.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
    {
        return;
    }
    let text: String = line.chars().filter(|c| !c.is_control()).take(300).collect();
    if (text == "Host key verification failed." || text.contains("exited with code"))
        && !summary.is_empty()
    {
        *summary = format!("{summary} {text}").chars().take(610).collect();
    } else {
        *summary = text;
    }
}

fn spawn_server_log_reader<R>(
    stream: R,
    stream_name: &'static str,
    inner_ref: Arc<Mutex<Option<ActiveSession>>>,
    notify_ref: Arc<Notify>,
    on_log: Arc<dyn Fn(LogEvent) + Send + Sync>,
) -> tokio::task::JoinHandle<String>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).split(b'\n');
        let mut summary = String::new();
        let mut ready = false;
        while let Ok(Some(bytes)) = lines.next_segment().await {
            let line = String::from_utf8_lossy(&bytes)
                .trim_end_matches('\r')
                .to_owned();
            if !ready {
                record_startup_line(&mut summary, &line);
            }
            let initialized = line.contains("Server Initialization Complete");
            if initialized || (!ready && stream_name == "stdout") {
                let mut guard = inner_ref.lock().await;
                if let Some(s) = guard.as_mut()
                    && s.server.is_some()
                    && Arc::ptr_eq(&s.on_log, &on_log)
                {
                    if initialized {
                        ready = true;
                        s.server_ready = true;
                        s.startup = None;
                        notify_ref.notify_waiters();
                    } else if let Some(startup) = &mut s.startup {
                        startup.observe(&line, tokio::time::Instant::now());
                    }
                }
            }
            on_log(LogEvent {
                source: "server".into(),
                stream: stream_name.into(),
                line,
            });
        }
        summary
    })
}

fn spawn_client(
    req: &LaunchRequest,
    connect_port: Option<u16>,
    player_name: &str,
    on_log: &Arc<dyn Fn(LogEvent) + Send + Sync>,
) -> PgResult<Child> {
    let client_bin = req.binaries.client_bin.as_ref().ok_or_else(|| {
        PgError::Launch("Client binary is not present in this server-only build.".into())
    })?;
    let client_args = build_client_args(req, connect_port, player_name);
    on_log(LogEvent {
        source: "client".into(),
        stream: "system".into(),
        line: format!(
            "Launching {} {}",
            client_bin.display(),
            client_args.join(" ")
        ),
    });

    let mut cmd = Command::new(client_bin);
    configure_shared_library_env(&mut cmd, &req.binaries, client_bin.parent());
    cmd.args(&client_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if req.no_sound {
        cmd.env("SDL_AUDIODRIVER", "dummy");
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| PgError::Launch(format!("Failed to launch client: {err}")))?;

    if req.start_minimized
        && let Some(pid) = child.id()
    {
        spawn_minimize_helper(pid);
    }

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    if let Some(out) = stdout {
        let on_log = on_log.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                on_log(LogEvent {
                    source: "client".into(),
                    stream: "stdout".into(),
                    line,
                });
            }
        });
    }

    if let Some(err) = stderr {
        let on_log = on_log.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                on_log(LogEvent {
                    source: "client".into(),
                    stream: "stderr".into(),
                    line,
                });
            }
        });
    }

    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_req() -> LaunchRequest {
        LaunchRequest {
            remote: None,
            pr_number: 278,
            binaries: LocatedBinaries {
                server_bin: PathBuf::from("/tmp/omohaaded"),
                client_bin: Some(PathBuf::from("/tmp/openmohaa")),
                lib_dir: PathBuf::from("/tmp"),
                root_dir: PathBuf::from("/tmp"),
            },
            assets_dir: PathBuf::from("/games/mohaa"),
            sandbox_dir: PathBuf::from("/tmp/sandbox-pr-278"),
            target_game: TargetGame::Base,
            mode: LaunchMode::ServerAndClient,
            map: "dm/mohdm1".into(),
            gametype: 1,
            port: None,
            player_name: "Tester".into(),
            no_sound: true,
            start_minimized: true,
            extra_server_cvars: r#"+set sv_hostname "Custom Host""#.into(),
            extra_client_cvars: "+set cg_chat 1".into(),
        }
    }

    #[test]
    fn builds_server_args_with_isolation_and_extra_cvars() {
        let args = build_server_args(&sample_req(), 12345);
        assert!(args.windows(3).any(|w| w == ["+set", "dedicated", "1"]));
        assert!(args.windows(3).any(|w| w == ["+set", "net_port", "12345"]));
        assert!(
            args.windows(3)
                .any(|w| w == ["+set", "fs_basepath", "/games/mohaa"])
        );
        assert!(
            args.windows(3)
                .any(|w| w == ["+set", "fs_homepath", "/tmp/sandbox-pr-278"])
        );
        assert!(args.windows(2).any(|w| w == ["+map", "dm/mohdm1"]));
        assert!(args.contains(&"Custom Host".to_string()));
    }

    #[test]
    fn builds_client_args_with_no_sound_and_minimized_flags() {
        let args = build_client_args(&sample_req(), Some(12345), "Tester");
        assert!(!args.contains(&"s_initsound".to_string()));
        assert!(args.windows(3).any(|w| w == ["+set", "s_volume", "0"]));
        assert!(args.windows(3).any(|w| w == ["+set", "s_muted", "1"]));
        assert!(args.windows(3).any(|w| w == ["+set", "r_fullscreen", "0"]));
        assert!(args.windows(3).any(|w| w == ["+set", "in_nograb", "1"]));
        assert!(args.windows(3).any(|w| w == ["+set", "r_mode", "3"]));
        assert!(
            args.windows(2)
                .any(|w| w == ["+connect", "127.0.0.1:12345"])
        );
    }

    #[test]
    fn remote_client_uses_game_endpoint_and_separates_local_and_remote_settings() {
        let mut req = sample_req();
        let remote = crate::remote::RemoteServer {
            settings: crate::remote::RemoteSettings {
                storage: crate::remote::ServerStorage::Sandbox,
                password_login: false,
                destination: "tester@build-host".into(),
                ssh_port: Some(2222),
                assets_dir: "/srv/Game Data".into(),
                game_host: "game.example.org".into(),
            },
            repository: "MOHCentral/openmohaa".into(),
            sha: "1".repeat(40),
        };
        req.remote = Some(remote.clone());
        req.mode = LaunchMode::RemoteServerAndClient;
        let args = build_client_args(&req, Some(12203), "Tester");
        assert!(
            args.windows(2)
                .any(|w| w == ["+connect", "game.example.org:12203"])
        );
        let request = remote.request(&req, 12203);
        let data: serde_json::Value = serde_json::from_str(&request).unwrap();
        assert_eq!(data["storage"], "sandbox");
        assert_eq!(data["assets"], "/srv/Game Data");
        assert_eq!(data["sha"], remote.sha);
        assert_eq!(data["port"], 12203);
        assert!(!request.contains("/games/mohaa"));
        assert!(!request.contains("Custom Host"));
    }

    #[test]
    fn builds_client_args_without_audio_mute_when_disabled() {
        let mut req = sample_req();
        req.no_sound = false;
        req.start_minimized = false;
        let args = build_client_args(&req, None, "Tester");
        assert!(!args.contains(&"s_muted".to_string()));
        assert!(!args.contains(&"in_nograb".to_string()));
        assert!(!args.contains(&"+connect".to_string()));
    }

    #[test]
    fn splits_quoted_cvar_arguments() {
        let tokens = split_args(r#"+set sv_hostname "My Test Server" +set fraglimit 20"#);
        assert_eq!(
            tokens,
            vec![
                "+set",
                "sv_hostname",
                "My Test Server",
                "+set",
                "fraglimit",
                "20"
            ]
        );
    }

    #[tokio::test]
    async fn stop_closes_ssh_input_and_waits_for_same_port_restart() {
        use tokio::io::AsyncReadExt;
        let manager = SessionManager::new();
        let mut port = 0;
        for _ in 0..2 {
            let socket = UdpSocket::bind(("127.0.0.1", port)).unwrap();
            port = socket.local_addr().unwrap().port();
            let (local, mut peer) = tokio::io::duplex(128);
            let (_reader, writer) = tokio::io::split(local);
            let (closed, eof) = tokio::sync::oneshot::channel();
            let (release, wait) = tokio::sync::oneshot::channel();
            let task = tokio::spawn(async move {
                let mut data = Vec::new();
                peer.read_to_end(&mut data).await.unwrap();
                closed.send(data).unwrap();
                wait.await.unwrap();
                drop(socket);
            });
            let mut request = sample_req();
            request.remote = Some(crate::remote::RemoteServer {
                settings: crate::remote::RemoteSettings::default(),
                repository: "MOHCentral/openmohaa".into(),
                sha: "1".repeat(40),
            });
            *manager.inner.lock().await = Some(ActiveSession {
                request,
                port,
                startup: None,
                rcon_password: String::new(),
                on_log: Arc::new(|_| {}),
                server: Some(Server::Ssh(task)),
                server_stdin: Some(Box::new(writer)),
                server_ready: true,
                clients: vec![],
            });
            let other = manager.clone();
            let stop = tokio::spawn(async move { other.stop_session().await });
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(2), eof)
                    .await
                    .unwrap()
                    .unwrap(),
                b"quit\n"
            );
            let next = manager.stop_session();
            tokio::pin!(next);
            assert!(
                tokio::time::timeout(Duration::from_millis(10), &mut next)
                    .await
                    .is_err()
            );
            release.send(()).unwrap();
            next.await;
            stop.await.unwrap();
            assert!(!manager.status().await.active);
        }
    }

    #[tokio::test]
    async fn rejects_client_launch_on_server_only_build() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("main")).expect("mkdir main");
        let manager = SessionManager::new();

        for mode in [LaunchMode::ServerAndClient, LaunchMode::ClientOnly] {
            let mut req = sample_req();
            req.assets_dir = dir.path().to_path_buf();
            req.sandbox_dir = dir.path().join("sandbox");
            req.mode = mode;
            req.binaries.client_bin = None;

            let err = manager
                .start_session(req, |_| {})
                .await
                .expect_err("must reject client launch on server-only build");
            assert!(
                matches!(err, PgError::Launch(ref msg) if msg.contains("server-only")),
                "unexpected error: {err:?}"
            );
        }
    }

    #[test]
    fn changed_host_key_never_shows_first_connection_advice() {
        let mut summary = String::new();
        for line in [
            "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @",
            "Host key for ubuntu has changed and you have requested strict checking.",
            "Host key verification failed.",
        ] {
            record_startup_line(&mut summary, line);
        }
        let message = remote_startup_error("SSH stopped", &[summary]);
        assert!(message.contains("confirm the key change"));
        assert!(!message.contains("First SSH connection"));
    }

    #[tokio::test]
    async fn remote_failure_preserves_ssh_diagnostic() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("main")).unwrap();
        let mut req = sample_req();
        req.assets_dir = dir.path().to_owned();
        req.sandbox_dir = dir.path().join("sandbox");
        req.mode = LaunchMode::RemoteServerAndClient;
        req.remote = Some(crate::remote::RemoteServer {
            settings: crate::remote::RemoteSettings::default(),
            repository: "MOHCentral/openmohaa".into(),
            sha: "1".repeat(40),
        });
        let mut ssh = Command::new(if cfg!(windows) { "cmd.exe" } else { "sh" });
        if cfg!(windows) {
            ssh.args([
                "/d",
                "/c",
                "set /p data= & echo No ED25519 host key is known for ubuntu and you have requested strict checking. 1>&2 & echo Host key verification failed. 1>&2 & exit /b 255",
            ]);
        } else {
            ssh.args([
                "-c",
                "read -r data; echo 'No ED25519 host key is known for ubuntu and you have requested strict checking.' >&2; echo 'Host key verification failed.' >&2; exit 255",
            ]);
        }
        let manager = SessionManager::new();
        let err = manager
            .start_with_command(req, |_| {}, Some(ssh), None)
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("No ED25519 host key is known")
                && err.to_string().contains("Host key verification failed."),
            "{err}"
        );
        assert!(!manager.status().await.active);
    }

    #[test]
    fn encodes_and_decodes_openmohaa_rcon_packets() {
        let encoded = encode_rcon_packet("secret123", "  status  ");
        assert_eq!(
            encoded,
            b"\xff\xff\xff\xff\x02rcon secret123 status\0".to_vec()
        );

        let reply = b"\xff\xff\xff\xff\x01print\nmap: dm/mohdm1\n\0";
        assert_eq!(
            decode_rcon_response(reply),
            Some("map: dm/mohdm1\n".to_string())
        );

        let crlf_reply = b"\xff\xff\xff\xff\x01print\r\nline1\r\n";
        assert_eq!(
            decode_rcon_response(crlf_reply),
            Some("line1\r\n".to_string())
        );

        assert_eq!(decode_rcon_response(b"invalid packet"), None);
    }

    #[test]
    fn extracts_rcon_password_override_and_redacts_logs() {
        assert_eq!(
            extract_cvar_override(
                "+set timelimit 20 +set rconPassword first +seta rconpassword \"second pass\"",
                "rconPassword"
            ),
            Some("second pass".to_string())
        );
        assert_eq!(
            extract_cvar_override("+set timelimit 20", "rconPassword"),
            None
        );

        let req = sample_req();
        let args = build_server_args_with_rcon(&req, 12203, Some("top_secret"));
        assert!(
            args.windows(3)
                .any(|w| w == ["+set", "rconPassword", "top_secret"])
        );
        let redacted = redact_server_args_for_log(&args);
        assert!(!redacted.contains("top_secret"));
        assert!(redacted.contains("rconPassword ***"));
    }

    #[test]
    fn parses_runtime_rcon_password_changes() {
        assert_eq!(
            parse_rcon_password_change("set rconPassword newpass"),
            Some("newpass".to_string())
        );
        assert_eq!(
            parse_rcon_password_change("seta rconpassword \"quoted_pass\""),
            Some("quoted_pass".to_string())
        );
        assert_eq!(
            parse_rcon_password_change("rconPassword direct"),
            Some("direct".to_string())
        );
        assert_eq!(parse_rcon_password_change("set rconPassword \"\""), None);
        assert_eq!(parse_rcon_password_change("status"), None);
    }

    #[tokio::test]
    async fn send_rcon_command_round_trips_over_local_udp() {
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let port = server.local_addr().expect("addr").port();

        let task = tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            let (len, peer) = server.recv_from(&mut buf).await.expect("recv");
            assert_eq!(&buf[..len], b"\xff\xff\xff\xff\x02rcon pg_test status\0");
            server
                .send_to(b"\xff\xff\xff\xff\x01print\nmap: dm/mohdm1\n", peer)
                .await
                .expect("send part 1");
            server
                .send_to(b"\xff\xff\xff\xff\x01print\nnum score ping\n", peer)
                .await
                .expect("send part 2");
        });

        let lines = send_rcon_command(port, "pg_test", "status")
            .await
            .expect("send rcon");
        task.await.expect("mock task");
        assert_eq!(lines, vec!["map: dm/mohdm1", "num score ping"]);
    }

    #[test]
    fn selects_default_port_12203_or_falls_back_when_busy() {
        assert_eq!(select_server_port(Some(12205)).expect("explicit"), 12205);

        if let Ok(holder) = UdpSocket::bind(("0.0.0.0", DEFAULT_SERVER_PORT)) {
            let fallback = select_server_port(None).expect("fallback while busy");
            assert_ne!(fallback, 0);
            assert_ne!(fallback, DEFAULT_SERVER_PORT);
            drop(holder);

            // Concurrent process launches can briefly retain the descriptor across fork/exec.
            let deadline = std::time::Instant::now() + Duration::from_secs(1);
            while UdpSocket::bind(("0.0.0.0", DEFAULT_SERVER_PORT)).is_err()
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                select_server_port(None).expect("default when free"),
                DEFAULT_SERVER_PORT
            );
        } else {
            let fallback = select_server_port(None).expect("fallback when externally busy");
            assert_ne!(fallback, 0);
            assert_ne!(fallback, DEFAULT_SERVER_PORT);
        }
    }
}
