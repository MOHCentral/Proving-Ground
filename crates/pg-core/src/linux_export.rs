// SPDX-License-Identifier: GPL-3.0-only

//! Export a server from a public PR without exposing the host checkout or credentials.

use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tempfile::NamedTempFile;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::{PgError, PgResult, env_path};

const BUILD_SCRIPT: &str = include_str!("linux_server.sh");

fn archive_name(pr: u64, sha: &str) -> PgResult<String> {
    if pr == 0 || sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PgError::Build("Invalid PR number or commit SHA.".into()));
    }
    Ok(format!(
        "openmohaa-pr{pr}-{}-linux-x86_64.tar.gz",
        &sha[..8]
    ))
}

fn docker(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env("PATH", env_path::augmented_path_env());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    cmd
}

fn publish(mut archive: NamedTempFile, destination: &Path) -> PgResult<()> {
    archive.rewind()?;
    let mut header = [0; 3];
    if archive.read_exact(&mut header).is_err() || header != [0x1f, 0x8b, 8] {
        return Err(PgError::Build(
            "Docker returned an invalid server archive.".into(),
        ));
    }
    archive
        .persist_noclobber(destination)
        .map_err(|e| e.error)?;
    Ok(())
}

/// Build only the dedicated server and its game module in a disposable Linux container.
///
/// # Errors
/// Returns an error on invalid input, Docker failure, cancellation, or file errors.
pub async fn export_linux_server(
    repo: &str,
    pr: u64,
    sha: &str,
    folder: &Path,
    cancel: &AtomicBool,
    mut log: impl FnMut(&str),
) -> PgResult<PathBuf> {
    let destination = folder.join(archive_name(pr, sha)?);
    let valid_part = |s: &str| {
        !matches!(s, "" | "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    if !repo
        .split_once('/')
        .is_some_and(|(o, r)| valid_part(o) && valid_part(r))
    {
        return Err(PgError::Build("Invalid GitHub repository.".into()));
    }
    if destination.exists() {
        return Err(PgError::Build(format!(
            "{} already exists. Choose another folder.",
            destination.display()
        )));
    }
    let cli = env_path::resolve_tool("docker").ok_or_else(|| {
        PgError::Build(
            "Docker was not found. Install Docker Desktop or Docker Engine with Linux containers."
                .into(),
        )
    })?;
    let archive = NamedTempFile::new_in(folder)?;
    let tmp = tempfile::tempdir()?;
    let cid = tmp.path().join("container.id");
    let mut child = docker(&cli)
        .args([
            "run",
            "--rm",
            "--label",
            "agent.ephemeral=true",
            "--platform",
            "linux/amd64",
            "--cidfile",
        ])
        .arg(&cid)
        .args([
            "debian:bookworm-slim",
            "sh",
            "-c",
            &BUILD_SCRIPT.replace("\r\n", "\n"),
            "export",
            repo,
            &pr.to_string(),
            sha,
        ])
        .stdin(Stdio::null())
        .stdout(archive.reopen()?)
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| PgError::Build("Missing Docker log stream".into()))?;
    let mut lines = BufReader::new(stderr).lines();
    let mut last = String::new();
    let mut tick = tokio::time::interval(Duration::from_millis(150));
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                log(&line);
                last = line;
            }
            _ = tick.tick() => {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill().await;
                    // Killing the CLI alone leaves its container running on the daemon.
                    if let Ok(id) = std::fs::read_to_string(&cid) {
                        let result = docker(&cli).args(["rm", "-f", id.trim()]).output().await?;
                        if !result.status.success() && !String::from_utf8_lossy(&result.stderr).contains("No such container") {
                            return Err(PgError::Build(format!("Could not stop export container {}", id.trim())));
                        }
                    }
                    return Err(PgError::Cancelled);
                }
            }
        }
    }
    if !child.wait().await?.success() {
        return Err(PgError::Build(format!(
            "Linux export failed. Check Docker and the build log. {last}"
        )));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }
    publish(archive, &destination)?;
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn names_archive_after_selected_commit() {
        assert_eq!(
            archive_name(289, "744df4256ec0f92dd056627a332e683432002976").unwrap(),
            "openmohaa-pr289-744df425-linux-x86_64.tar.gz"
        );
        assert!(archive_name(289, "744df425").is_err());
        assert!(archive_name(289, &"z".repeat(40)).is_err());
    }

    #[test]
    fn never_publishes_invalid_output_or_overwrites_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.tar.gz");
        assert!(publish(NamedTempFile::new_in(dir.path()).unwrap(), &path).is_err());
        assert!(!path.exists());
        std::fs::write(&path, "original").unwrap();
        let mut archive = NamedTempFile::new_in(dir.path()).unwrap();
        archive.write_all(&[0x1f, 0x8b, 8]).unwrap();
        assert!(publish(archive, &path).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "original");
    }

    #[tokio::test]
    #[ignore = "requires Docker"]
    async fn cancelling_live_export_discards_partial_output() {
        let folder = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        let result = export_linux_server(
            "MOHCentral/openmohaa",
            289,
            "744df4256ec0f92dd056627a332e683432002976",
            folder.path(),
            &cancel,
            |line| {
                if line.contains("Installing Linux build tools") {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        )
        .await;
        assert!(matches!(result, Err(PgError::Cancelled)));
        assert_eq!(folder.path().read_dir().unwrap().count(), 0);
    }

    #[tokio::test]
    #[ignore = "requires Docker and a live public PR"]
    async fn live_export() {
        let folder = std::env::var("PG_EXPORT_DIR").unwrap();
        let sha = std::env::var("PG_EXPORT_SHA").unwrap();
        let pr = std::env::var("PG_EXPORT_PR").unwrap().parse().unwrap();
        let path = export_linux_server(
            "MOHCentral/openmohaa",
            pr,
            &sha,
            Path::new(&folder),
            &AtomicBool::new(false),
            |line| eprintln!("{line}"),
        )
        .await
        .unwrap();
        assert!(path.is_file());
    }
}
