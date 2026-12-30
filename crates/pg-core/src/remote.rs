// SPDX-License-Identifier: GPL-3.0-only

//! Remote Linux sessions using OpenSSH or an in-process password login.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::time::Instant;

use crate::runner::LaunchRequest;
use crate::{PgError, PgResult, env_path};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerStorage {
    #[default]
    Persistent,
    Sandbox,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSettings {
    pub storage: ServerStorage,
    pub destination: String,
    pub password_login: bool,
    pub ssh_port: Option<u16>,
    pub assets_dir: String,
    pub game_host: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteServer {
    pub settings: RemoteSettings,
    pub repository: String,
    pub sha: String,
}

fn valid_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

impl RemoteServer {
    #[must_use]
    pub fn game_host(&self) -> &str {
        let s = &self.settings;
        if s.game_host.is_empty() {
            s.destination.rsplit('@').next().unwrap_or_default()
        } else {
            &s.game_host
        }
    }

    pub(crate) fn validate(&self) -> PgResult<()> {
        let s = &self.settings;
        if s.destination.matches('@').count() > 1
            || !s.destination.split('@').all(valid_name)
            || !valid_name(self.game_host())
            || s.ssh_port == Some(0)
        {
            return Err(PgError::Config("Enter an SSH alias or user@host, a valid port, and a DNS name or IPv4 game address.".into()));
        }
        if s.destination.starts_with("root@") {
            return Err(PgError::Config(
                "Use a non-root Ubuntu test account.".into(),
            ));
        }
        if s.password_login && !s.destination.contains('@') {
            return Err(PgError::Config("Enter an SSH username and host.".into()));
        }
        if !s.assets_dir.starts_with('/') || s.assets_dir.chars().any(char::is_control) {
            return Err(PgError::Config(
                "Enter an absolute Linux game data path, such as /srv/mohaa.".into(),
            ));
        }
        if !self
            .repository
            .split_once('/')
            .is_some_and(|(o, r)| valid_name(o) && valid_name(r))
            || self.sha.len() != 40
            || !self.sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(PgError::Config("Invalid repository or PR commit.".into()));
        }
        Ok(())
    }

    pub(crate) fn command(&self) -> PgResult<Command> {
        self.validate()?;
        if self.settings.password_login {
            return Err(PgError::Config(
                "Enter the SSH password for this launch.".into(),
            ));
        }
        let ssh = env_path::resolve_tool("ssh").ok_or_else(|| {
            PgError::Launch("Install the OpenSSH client and set up key-based login first.".into())
        })?;
        let mut cmd = Command::new(ssh);
        cmd.env("PATH", env_path::augmented_path_env()).args([
            "-T",
            "-a",
            "-x",
            "-oBatchMode=yes",
            "-oStrictHostKeyChecking=yes",
            "-oClearAllForwardings=yes",
            "-oConnectTimeout=15",
            "-oServerAliveInterval=15",
            "-oServerAliveCountMax=3",
            "-oControlPath=none",
        ]);
        if let Some(port) = self.settings.ssh_port {
            cmd.arg("-p").arg(port.to_string());
        }
        // Only the embedded helper goes through a shell. Session data travels as JSON on stdin.
        cmd.arg("--")
            .arg(&self.settings.destination)
            .arg(Self::helper_command());
        Ok(cmd)
    }

    pub(crate) fn helper_command() -> String {
        let script = include_str!("remote_server.py")
            .replace("\r\n", "\n")
            .replace('\'', "'\\''");
        format!("exec python3 -u -c '{script}'")
    }

    pub(crate) fn request(&self, req: &LaunchRequest, port: u16) -> String {
        let map = if req.map.trim().is_empty() {
            req.target_game.default_map()
        } else {
            req.map.trim()
        };
        let data = serde_json::json!({
            "repo": self.repository, "pr": req.pr_number, "sha": self.sha,
            "storage": self.settings.storage,
            "assets": self.settings.assets_dir, "game": req.target_game.as_cvar_value(),
            "map": map, "gametype": req.gametype, "port": port,
        });
        format!("{data}\n")
    }
}

pub(crate) const STARTUP_IDLE_LIMIT: Duration = Duration::from_mins(20);

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StartupStatus {
    pub stage: String,
    pub elapsed_secs: u64,
    pub remaining_secs: u64,
    pub last_update_secs: u64,
    pub idle_secs: u64,
    pub completed: u32,
    pub total: u32,
}

pub(crate) struct Startup {
    started: Instant,
    last_progress: Instant,
    last_update: Instant,
    stage: &'static str,
    completed: u32,
    total: u32,
}

impl Startup {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            started: now,
            last_progress: now,
            last_update: now,
            stage: "Connecting over SSH",
            completed: 0,
            total: 0,
        }
    }

    pub(crate) fn observe(&mut self, line: &str, now: Instant) {
        if line.starts_with("Fetching PR #") {
            self.stage = "Fetching PR on Linux";
        } else if line.starts_with("Configuring dedicated server") {
            self.stage = "Configuring Linux server";
        } else if line.starts_with("Building omohaaded") {
            self.stage = "Building Linux server";
        } else if line.starts_with("Starting remote server")
            || line.starts_with("Using cached Linux server")
        {
            self.stage = "Starting Linux server";
            self.total = 0;
        } else if let Some(detail) = line.strip_prefix("Linux build · ")
            && self.stage == "Building Linux server"
        {
            // A heartbeat proves the helper is reachable. Only completed work extends the deadline.
            if let Some((counts, _)) = detail.split_once(" steps complete")
                && let Some((done, total)) = counts.split_once('/')
                && let (Ok(done), Ok(total)) = (done.parse::<u32>(), total.parse::<u32>())
                && done > self.completed
                && done <= total
            {
                self.completed = done;
                self.total = total;
                self.last_progress = now;
            }
        } else {
            return;
        }
        self.last_update = now;
    }

    pub(crate) fn deadline(&self) -> Instant {
        self.last_progress + STARTUP_IDLE_LIMIT
    }

    pub(crate) fn status(&self, now: Instant) -> StartupStatus {
        StartupStatus {
            stage: self.stage.to_owned(),
            elapsed_secs: now.saturating_duration_since(self.started).as_secs(),
            remaining_secs: self.deadline().saturating_duration_since(now).as_secs(),
            last_update_secs: now.saturating_duration_since(self.last_update).as_secs(),
            idle_secs: now.saturating_duration_since(self.last_progress).as_secs(),
            completed: self.completed,
            total: self.total,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_advancing_build_counts_extend_startup() {
        let start = Instant::now();
        let mut launch = Startup::new(start);
        launch.observe("Building omohaaded and game.so on Linux", start);
        let step = start + Duration::from_mins(19);
        launch.observe("Linux build · 34/500 steps complete · 90s elapsed", step);
        let later = step + Duration::from_mins(2);
        for line in [
            "Linux build · 34/500 steps complete · no new step in 120s",
            "Linux build · 33/500 steps complete",
            "Linux build · 501/500 steps complete",
            "Linux build · waiting for first step",
        ] {
            launch.observe(line, later);
        }
        let status = launch.status(later);
        assert_eq!((status.completed, status.total), (34, 500));
        assert_eq!(status.elapsed_secs, 21 * 60);
        assert_eq!(status.remaining_secs, 18 * 60);
        assert_eq!(status.last_update_secs, 0);
        assert_eq!(launch.status(step + STARTUP_IDLE_LIMIT).remaining_secs, 0);
        launch.observe("Linux build · 35/500 steps complete", later);
        assert_eq!(launch.deadline(), later + STARTUP_IDLE_LIMIT);
        launch.observe("Starting remote server on UDP 12203...", later);
        assert_eq!(launch.status(later).total, 0);
    }

    #[test]
    fn old_profiles_use_keys_and_password_profiles_require_a_user() {
        let settings: RemoteSettings =
            serde_json::from_str(r#"{"destination":"box","assets_dir":"/srv/mohaa"}"#).unwrap();
        assert_eq!(settings.storage, ServerStorage::Persistent);
        assert!(!settings.password_login);
        let mut server = RemoteServer {
            settings,
            repository: "MOHCentral/openmohaa".into(),
            sha: "1".repeat(40),
        };
        server.settings.password_login = true;
        assert!(server.validate().is_err());
        server.settings.destination = "qa@box".into();
        assert!(server.validate().is_ok());
        assert!(server.command().is_err());
    }

    #[test]
    fn validates_hosts_and_supports_aliases() {
        let mut server = RemoteServer {
            settings: RemoteSettings {
                destination: "qa@ubuntu".into(),
                assets_dir: "/srv/Game Data".into(),
                ..RemoteSettings::default()
            },
            repository: "MOHCentral/openmohaa".into(),
            sha: "1".repeat(40),
        };
        assert!(server.validate().is_ok());
        assert_eq!(server.game_host(), "ubuntu");
        server.settings.game_host = "192.0.2.5".into();
        assert_eq!(server.game_host(), "192.0.2.5");
        for bad in [
            "root@ubuntu",
            "-V",
            "a@b@c",
            "a b",
            "user@",
            "",
            "ubuntu:22",
        ] {
            server.settings.destination = bad.into();
            assert!(server.validate().is_err());
        }
    }
}
