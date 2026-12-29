// SPDX-License-Identifier: GPL-3.0-only

//! Cross-platform tool discovery and `PATH` augmentation for GUI-launched apps.
//!
//! Apps launched from Finder, Spotlight, or desktop menus often inherit a minimal
//! `PATH` (for example `/usr/bin:/bin:/usr/sbin:/sbin` on macOS) without Homebrew,
//! `CMake`, `Ninja`, or `gh` CLI directories.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Returns common platform-specific directories that may hold developer CLI tools.
#[must_use]
pub fn extra_tool_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    #[cfg(target_os = "macos")]
    {
        dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/opt/homebrew/sbin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/local/sbin"),
            PathBuf::from("/Applications/CMake.app/Contents/bin"),
            PathBuf::from("/Library/Apple/usr/bin"),
        ]);
        if let Ok(home) = std::env::var("HOME") {
            let home_path = PathBuf::from(home);
            dirs.push(home_path.join(".local/bin"));
            dirs.push(home_path.join(".cargo/bin"));
        }
    }

    #[cfg(target_os = "linux")]
    {
        dirs.extend([
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
            PathBuf::from("/snap/bin"),
        ]);
        if let Ok(home) = std::env::var("HOME") {
            let home_path = PathBuf::from(home);
            dirs.push(home_path.join(".local/bin"));
            dirs.push(home_path.join(".cargo/bin"));
        }
    }

    #[cfg(windows)]
    {
        dirs.extend([
            PathBuf::from(r"C:\Program Files\CMake\bin"),
            PathBuf::from(r"C:\Program Files\Git\cmd"),
            PathBuf::from(r"C:\Program Files\Git\bin"),
            PathBuf::from(r"C:\Program Files\GitHub CLI"),
            PathBuf::from(r"C:\Program Files\Ninja"),
            PathBuf::from(r"C:\ProgramData\chocolatey\bin"),
        ]);
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local_app_data).join(r"Programs\Git\cmd"));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            dirs.push(PathBuf::from(profile).join(r"scoop\shims"));
        }
    }

    dirs
}

/// Builds a deduplicated `PATH` value combining `base_path` with existing `extra_dirs`.
#[must_use]
pub fn build_augmented_path(base_path: Option<&OsStr>, extra_dirs: &[PathBuf]) -> OsString {
    let mut combined: Vec<PathBuf> = Vec::new();

    if let Some(raw) = base_path {
        for dir in std::env::split_paths(raw) {
            if !dir.as_os_str().is_empty() && !combined.contains(&dir) {
                combined.push(dir);
            }
        }
    }

    for dir in extra_dirs {
        if dir.is_dir() && !combined.contains(dir) {
            combined.push(dir.clone());
        }
    }

    std::env::join_paths(combined).unwrap_or_else(|_| base_path.unwrap_or_default().to_os_string())
}

/// Returns the current process `PATH` augmented with standard platform tool directories.
#[must_use]
pub fn augmented_path_env() -> OsString {
    let current = std::env::var_os("PATH");
    build_augmented_path(current.as_deref(), &extra_tool_dirs())
}

/// Searches the given `PATH` value for an executable matching `name`.
#[must_use]
pub fn resolve_tool_in_path(name: &str, path_env: &OsStr) -> Option<PathBuf> {
    let direct = Path::new(name);
    if direct.components().count() > 1 && is_executable(direct) {
        return Some(direct.to_path_buf());
    }

    let candidates: Vec<String> = if cfg!(windows) {
        if direct.extension().is_some() {
            vec![name.to_string()]
        } else {
            vec![
                format!("{name}.exe"),
                format!("{name}.cmd"),
                name.to_string(),
            ]
        }
    } else {
        vec![name.to_string()]
    };

    for dir in std::env::split_paths(path_env) {
        for candidate in &candidates {
            let full = dir.join(candidate);
            if is_executable(&full) {
                return Some(full);
            }
        }
    }
    None
}

/// Resolves a CLI tool executable across the augmented `PATH`.
#[must_use]
pub fn resolve_tool(name: &str) -> Option<PathBuf> {
    resolve_tool_in_path(name, &augmented_path_env())
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn build_augmented_path_deduplicates_and_keeps_order() {
        let dir_a = tempdir().expect("dir_a");
        let dir_b = tempdir().expect("dir_b");
        let missing = dir_a.path().join("does-not-exist");

        let base = std::env::join_paths([dir_a.path()]).expect("join base");
        let extras = vec![
            dir_a.path().to_path_buf(),
            dir_b.path().to_path_buf(),
            missing,
        ];

        let augmented = build_augmented_path(Some(&base), &extras);
        let parsed: Vec<PathBuf> = std::env::split_paths(&augmented).collect();
        assert_eq!(
            parsed,
            vec![dir_a.path().to_path_buf(), dir_b.path().to_path_buf()]
        );
    }

    #[test]
    fn resolves_executable_from_extra_dir_when_base_path_is_minimal() {
        let minimal = tempdir().expect("minimal");
        let extra = tempdir().expect("extra");
        let bin_name = if cfg!(windows) {
            "fake-cmake.exe"
        } else {
            "fake-cmake"
        };
        let tool_path = extra.path().join(bin_name);
        std::fs::write(&tool_path, b"#!/bin/sh\necho ok\n").expect("write tool");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&tool_path).expect("meta").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&tool_path, perms).expect("chmod");
        }

        let base = std::env::join_paths([minimal.path()]).expect("base");
        let augmented = build_augmented_path(Some(&base), &[extra.path().to_path_buf()]);
        let found = resolve_tool_in_path("fake-cmake", &augmented);
        assert_eq!(found, Some(tool_path));
    }
}
