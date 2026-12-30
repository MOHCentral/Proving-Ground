// SPDX-License-Identifier: GPL-3.0-only

//! Cross-platform tool discovery and `PATH` augmentation for GUI-launched apps.
//!
//! Apps launched from Finder, Spotlight, or desktop menus often inherit a minimal
//! `PATH` (for example `/usr/bin:/bin:/usr/sbin:/sbin` on macOS) without Homebrew,
//! `CMake`, `Ninja`, or `gh` CLI directories.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Parses the string value from `reg.exe query <key> /v <value_name>` output.
#[must_use]
pub fn parse_reg_query_value(output: &str, value_name: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix(value_name) else {
            // Also handle case-insensitive value names (and `(Default)`).
            let lower_line = trimmed.to_ascii_lowercase();
            let lower_name = value_name.to_ascii_lowercase();
            if lower_line.starts_with(&lower_name) {
                let after = trimmed[lower_name.len()..].trim_start();
                if let Some(val) = extract_reg_data(after) {
                    return Some(val);
                }
            }
            continue;
        };
        if let Some(val) = extract_reg_data(rest.trim_start()) {
            return Some(val);
        }
    }
    None
}

fn extract_reg_data(after_name: &str) -> Option<String> {
    for reg_type in ["REG_SZ", "REG_EXPAND_SZ"] {
        if let Some(rest) = after_name.strip_prefix(reg_type)
            && rest.starts_with(char::is_whitespace)
        {
            let value = rest.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
fn query_windows_registry_value(key: &str, value_name: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;

    let mut args = vec!["query", key];
    if value_name == "(Default)" {
        args.push("/ve");
    } else {
        args.extend(["/v", value_name]);
    }
    let out = std::process::Command::new("reg")
        .args(&args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_reg_query_value(&stdout, value_name)
}

#[cfg(windows)]
fn windows_registry_git_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for key in [
        r"HKLM\SOFTWARE\GitForWindows",
        r"HKCU\SOFTWARE\GitForWindows",
        r"HKLM\SOFTWARE\WOW6432Node\GitForWindows",
    ] {
        if let Some(install_path) = query_windows_registry_value(key, "InstallPath") {
            let root = PathBuf::from(install_path);
            dirs.push(root.join("cmd"));
            dirs.push(root.join("bin"));
            dirs.push(root.join(r"mingw64\bin"));
        }
    }
    dirs
}

#[cfg(windows)]
fn windows_registry_cmake_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for key in [
        r"HKLM\SOFTWARE\Kitware\CMake",
        r"HKCU\SOFTWARE\Kitware\CMake",
        r"HKLM\SOFTWARE\WOW6432Node\Kitware\CMake",
    ] {
        let maybe_dir = query_windows_registry_value(key, "InstallDir")
            .or_else(|| query_windows_registry_value(key, "(Default)"));
        if let Some(install_dir) = maybe_dir {
            dirs.push(PathBuf::from(install_dir).join("bin"));
        }
    }
    dirs
}

#[cfg(windows)]
fn windows_vswhere_dirs() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;

    let vswhere =
        Path::new(r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe");
    if !vswhere.is_file() {
        return Vec::new();
    }
    let Ok(out) = std::process::Command::new(vswhere)
        .args(["-latest", "-products", "*", "-property", "installationPath"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let install_path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if install_path.is_empty() {
        return Vec::new();
    }
    let root = PathBuf::from(install_path);
    vec![
        root.join(r"Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin"),
        root.join(r"Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja"),
    ]
}

#[cfg(windows)]
fn windows_github_desktop_git_dir(local_app_data: &Path) -> Option<PathBuf> {
    let gh_desktop = local_app_data.join("GitHubDesktop");
    let entries = std::fs::read_dir(gh_desktop).ok()?;
    let mut app_dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name.starts_with("app-"))
        })
        .collect();
    app_dirs.sort();
    app_dirs
        .into_iter()
        .rev()
        .map(|dir| dir.join(r"resources\app\git\cmd"))
        .find(|git_cmd| git_cmd.is_dir())
}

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
            PathBuf::from("/Applications/Docker.app/Contents/Resources/bin"),
            PathBuf::from("/Applications/CMake.app/Contents/bin"),
            PathBuf::from("/Library/Apple/usr/bin"),
        ]);
        if let Ok(home) = std::env::var("HOME") {
            let home_path = PathBuf::from(home);
            dirs.push(home_path.join(".docker/bin"));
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
        if let Some(root) = std::env::var_os("SystemRoot") {
            dirs.push(PathBuf::from(root).join(r"System32\OpenSSH"));
        }
        dirs.extend(windows_registry_git_dirs());
        dirs.extend(windows_registry_cmake_dirs());
        dirs.extend(windows_vswhere_dirs());
        dirs.extend([
            PathBuf::from(r"C:\Program Files\Docker\Docker\resources\bin"),
            PathBuf::from(r"C:\Program Files\Git\cmd"),
            PathBuf::from(r"C:\Program Files\Git\bin"),
            PathBuf::from(r"C:\Program Files\Git\mingw64\bin"),
            PathBuf::from(r"C:\Program Files (x86)\Git\cmd"),
            PathBuf::from(r"C:\Program Files (x86)\Git\bin"),
            PathBuf::from(r"C:\Program Files\CMake\bin"),
            PathBuf::from(r"C:\Program Files (x86)\CMake\bin"),
            PathBuf::from(r"C:\Program Files\GitHub CLI"),
            PathBuf::from(r"C:\Program Files\Ninja"),
            PathBuf::from(r"C:\ProgramData\chocolatey\bin"),
            PathBuf::from(r"C:\msys64\usr\bin"),
            PathBuf::from(r"C:\msys64\mingw64\bin"),
            PathBuf::from(r"C:\Program Files\winflexbison"),
            PathBuf::from(r"C:\tools\winflexbison"),
        ]);
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let local = PathBuf::from(&local_app_data);
            dirs.push(local.join(r"Programs\Git\cmd"));
            dirs.push(local.join(r"Programs\Git\bin"));
            if let Some(desktop_git) = windows_github_desktop_git_dir(&local) {
                dirs.push(desktop_git);
            }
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

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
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

    #[test]
    fn parses_windows_registry_sz_and_expand_sz_values() {
        let reg_sz = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\GitForWindows\r\n    InstallPath    REG_SZ    H:\\Tools\\Git For Windows\r\n";
        assert_eq!(
            parse_reg_query_value(reg_sz, "InstallPath"),
            Some(r"H:\Tools\Git For Windows".to_string())
        );

        let reg_expand = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Kitware\\CMake\n    InstallDir    REG_EXPAND_SZ    C:\\Program Files\\CMake\n";
        assert_eq!(
            parse_reg_query_value(reg_expand, "InstallDir"),
            Some(r"C:\Program Files\CMake".to_string())
        );

        let missing = "ERROR: The system was unable to find the specified registry key or value.";
        assert_eq!(parse_reg_query_value(missing, "InstallPath"), None);
    }
}
