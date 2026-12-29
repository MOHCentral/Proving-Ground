// SPDX-License-Identifier: GPL-3.0-only

//! Managed local `OpenMoHAA` dedicated server + client process runner.

use std::net::UdpSocket;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, Notify};

use crate::artifacts::LocatedBinaries;
use crate::config::TargetGame;
use crate::error::{PgError, PgResult};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    #[default]
    ServerAndClient,
    ServerOnly,
    ClientOnly,
}

impl LaunchMode {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::ServerAndClient => "Server + Client",
            Self::ServerOnly => "Server only",
            Self::ClientOnly => "Client only",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct LaunchRequest {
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

/// Builds command-line arguments for `omohaaded`.
#[must_use]
pub fn build_server_args(req: &LaunchRequest, port: u16) -> Vec<String> {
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
        "+map".into(),
        map.into(),
    ];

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
        args.extend(["+connect".into(), format!("127.0.0.1:{port}")]);
    }

    args
}

/// Allocates a free local UDP port bound on `127.0.0.1`.
///
/// # Errors
/// Returns `PgError::Io` if no ephemeral port can be bound.
pub fn find_free_udp_port() -> PgResult<u16> {
    let sock = UdpSocket::bind("127.0.0.1:0")?;
    Ok(sock.local_addr()?.port())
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

struct ActiveSession {
    request: LaunchRequest,
    port: u16,
    server: Option<Child>,
    server_stdin: Option<ChildStdin>,
    server_ready: bool,
    clients: Vec<Child>,
}

#[derive(Clone, Default)]
pub struct SessionManager {
    inner: Arc<Mutex<Option<ActiveSession>>>,
    ready_notify: Arc<Notify>,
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
                server_pid = child.id();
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
    #[allow(clippy::too_many_lines)]
    pub async fn start_session<F>(&self, req: LaunchRequest, on_log: F) -> PgResult<SessionSnapshot>
    where
        F: Fn(LogEvent) + Send + Sync + 'static,
    {
        if matches!(
            req.mode,
            LaunchMode::ServerAndClient | LaunchMode::ClientOnly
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

        let port = match req.port {
            Some(p) if p > 0 => p,
            _ => find_free_udp_port()?,
        };

        let on_log: Arc<dyn Fn(LogEvent) + Send + Sync> = Arc::new(on_log);
        let mut session = ActiveSession {
            request: req.clone(),
            port,
            server: None,
            server_stdin: None,
            server_ready: false,
            clients: Vec::new(),
        };

        if matches!(
            req.mode,
            LaunchMode::ServerAndClient | LaunchMode::ServerOnly
        ) {
            let server_args = build_server_args(&req, port);
            on_log(LogEvent {
                source: "server".into(),
                stream: "system".into(),
                line: format!(
                    "Launching {} {}",
                    req.binaries.server_bin.display(),
                    server_args.join(" ")
                ),
            });

            let mut cmd = Command::new(&req.binaries.server_bin);
            configure_shared_library_env(&mut cmd, &req.binaries, None);
            cmd.args(&server_args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

            let mut child = cmd.spawn().map_err(|err| {
                PgError::Launch(format!("Failed to launch dedicated server: {err}"))
            })?;

            let stdin = child.stdin.take();
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let inner_ref = self.inner.clone();
            let notify_ref = self.ready_notify.clone();

            if let Some(out) = stdout {
                spawn_server_log_reader(
                    out,
                    "stdout",
                    inner_ref.clone(),
                    notify_ref.clone(),
                    on_log.clone(),
                );
            }

            if let Some(err) = stderr {
                spawn_server_log_reader(err, "stderr", inner_ref, notify_ref, on_log.clone());
            }

            session.server = Some(child);
            session.server_stdin = stdin;
        }

        {
            let mut guard = self.inner.lock().await;
            *guard = Some(session);
        }

        if matches!(req.mode, LaunchMode::ServerAndClient) {
            // Wait up to 12s for server ready line so the client connects immediately.
            let _ = self.wait_for_server_ready(Duration::from_secs(12)).await;
        }

        if matches!(
            req.mode,
            LaunchMode::ServerAndClient | LaunchMode::ClientOnly
        ) {
            let connect_port = if matches!(req.mode, LaunchMode::ServerAndClient) {
                Some(port)
            } else {
                None
            };
            let client_child = spawn_client(&req, connect_port, &req.player_name, &on_log)?;
            let mut guard = self.inner.lock().await;
            if let Some(sess) = guard.as_mut() {
                sess.clients.push(client_child);
            }
        }

        Ok(self.status().await)
    }

    async fn wait_for_server_ready(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let mut guard = self.inner.lock().await;
                let Some(sess) = guard.as_mut() else {
                    return false;
                };
                if sess.server_ready {
                    return true;
                }
                if let Some(server) = sess.server.as_mut() {
                    if let Ok(Some(_)) = server.try_wait() {
                        return false;
                    }
                } else {
                    return false;
                }
            }

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return false;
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

    /// Writes a console command to the running dedicated server's stdin.
    ///
    /// # Errors
    /// Returns `PgError::Launch` or `PgError::Io` if no server stdin is available.
    pub async fn send_server_command(&self, command: &str) -> PgResult<()> {
        let mut guard = self.inner.lock().await;
        let sess = guard
            .as_mut()
            .ok_or_else(|| PgError::Launch("No active session running.".into()))?;
        let stdin = sess
            .server_stdin
            .as_mut()
            .ok_or_else(|| PgError::Launch("Dedicated server is not running.".into()))?;
        let line = format!("{}\n", command.trim());
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }

    /// Stops all spawned client and server processes cleanly.
    pub async fn stop_session(&self) {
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

        if let Some(mut stdin) = sess.server_stdin.take() {
            let _ = stdin.write_all(b"quit\n").await;
            let _ = stdin.flush().await;
        }

        if let Some(mut server) = sess.server.take() {
            let exited = tokio::time::timeout(Duration::from_millis(1200), server.wait()).await;
            if exited.is_err() {
                let _ = server.kill().await;
                let _ = server.wait().await;
            }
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
                let _ = server.start_kill();
            }
        }
    }
}

fn spawn_server_log_reader<R>(
    stream: R,
    stream_name: &'static str,
    inner_ref: Arc<Mutex<Option<ActiveSession>>>,
    notify_ref: Arc<Notify>,
    on_log: Arc<dyn Fn(LogEvent) + Send + Sync>,
) where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.contains("Server Initialization Complete") {
                let mut guard = inner_ref.lock().await;
                if let Some(s) = guard.as_mut() {
                    s.server_ready = true;
                }
                notify_ref.notify_waiters();
            }
            on_log(LogEvent {
                source: "server".into(),
                stream: stream_name.into(),
                line,
            });
        }
    });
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
}
