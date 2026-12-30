// SPDX-License-Identifier: GPL-3.0-only

//! Each launch owns its file so late output cannot leak into a later session.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use pg_core::runner::LogEvent;

pub struct ServerLog {
    file: Mutex<Option<File>>,
    pub path: PathBuf,
}

impl ServerLog {
    pub fn create(dir: &Path, pr: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        let path = dir.join(format!("server-{stamp:020}-pr-{pr}.log"));
        let mut options = File::options();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path)?;
        Ok(Self {
            file: Mutex::new(Some(file)),
            path,
        })
    }

    pub fn append(&self, event: &LogEvent) -> io::Result<()> {
        if event.source != "server" || event.stream == "input" {
            return Ok(());
        }
        let mut guard = self
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(file) = guard.as_mut() else {
            return Ok(());
        };
        let lower = event.line.to_ascii_lowercase();
        let line = if lower.contains("password") {
            "[password-related output omitted]"
        } else {
            &event.line
        };
        // Unbuffered so readers can follow the file even during a long session.
        if let Err(error) = writeln!(file, "{line}") {
            *guard = None;
            return Err(error);
        }
        Ok(())
    }
}

pub fn latest(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("server-")
                && name.ends_with(".log")
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
        .map(|entry| entry.path())
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_file_is_readable_during_play_and_after_stop() {
        let dir = tempfile::tempdir().unwrap();
        let log = ServerLog::create(dir.path(), 289).unwrap();
        let write = |source: &str, stream: &str, line: &str| {
            log.append(&LogEvent {
                source: source.into(),
                stream: stream.into(),
                line: line.into(),
            })
            .unwrap();
        };
        write("server", "stdout", "map: dm/mohdm1");
        assert_eq!(fs::read_to_string(&log.path).unwrap(), "map: dm/mohdm1\n");
        write("client", "stdout", "client-only");
        write("server", "input", "private command");
        write("server", "stdout", "rconPassword secret");
        write("server", "stderr", "shutdown");
        drop(log);
        let text = fs::read_to_string(latest(dir.path()).unwrap()).unwrap();
        assert_eq!(
            text,
            "map: dm/mohdm1\n[password-related output omitted]\nshutdown\n"
        );
    }
}
