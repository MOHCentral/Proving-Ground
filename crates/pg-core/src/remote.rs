// SPDX-License-Identifier: GPL-3.0-only

//! Remote Linux sessions over the tester's system OpenSSH client.

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::runner::LaunchRequest;
use crate::{PgError, PgResult, env_path};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSettings {
    pub destination: String,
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

    fn validate(&self) -> PgResult<()> {
        let s = &self.settings;
        if s.destination.matches('@').count() > 1
            || !s.destination.split('@').all(valid_name)
            || !valid_name(self.game_host())
            || s.ssh_port == Some(0)
        {
            return Err(PgError::Config("Enter an SSH alias or user@host, a valid port, and a DNS name or IPv4 game address.".into()));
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
        let script = include_str!("remote_server.py")
            .replace("\r\n", "\n")
            .replace('\'', "'\\''");
        cmd.arg("--")
            .arg(&self.settings.destination)
            .arg(format!("exec python3 -u -c '{script}'"));
        Ok(cmd)
    }

    pub(crate) fn request(&self, req: &LaunchRequest, port: u16) -> String {
        let map = if req.map.trim().is_empty() {
            req.target_game.default_map()
        } else {
            req.map.trim()
        };
        let data = serde_json::json!({
            "repo": self.repository, "pr": req.pr_number, "sha": self.sha,
            "assets": self.settings.assets_dir, "game": req.target_game.as_cvar_value(),
            "map": map, "gametype": req.gametype, "port": port,
        });
        format!("{data}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for bad in ["-V", "a@b@c", "a b", "user@", "", "ubuntu:22"] {
            server.settings.destination = bad.into();
            assert!(server.validate().is_err());
        }
    }
}
