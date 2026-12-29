// SPDX-License-Identifier: GPL-3.0-only

//! Platform artifact matching, safe zip extraction, and `OpenMoHAA` binary discovery.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::error::{PgError, PgResult};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HostPlatform {
    pub os: String,
    pub arch: String,
    pub preferred_artifacts: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LocatedBinaries {
    pub server_bin: PathBuf,
    pub client_bin: Option<PathBuf>,
    pub lib_dir: PathBuf,
    pub root_dir: PathBuf,
}

/// Returns the current host OS and CPU architecture with matching `OpenMoHAA` CI artifact names.
#[must_use]
pub fn current_host_platform() -> HostPlatform {
    let os = std::env::consts::OS.to_string();
    let arch = std::env::consts::ARCH.to_string();
    let preferred_artifacts = preferred_artifact_names(&os, &arch);
    HostPlatform {
        os,
        arch,
        preferred_artifacts,
    }
}

/// Maps an OS/architecture pair to exact artifact names produced by `shared-build-*.yml`.
#[must_use]
pub fn preferred_artifact_names(os: &str, arch: &str) -> Vec<String> {
    match (os, arch) {
        ("windows", "x86_64") => vec!["out-windows-x64".into(), "out-windows-x86".into()],
        ("windows", "x86") => vec!["out-windows-x86".into()],
        ("windows", "aarch64") => vec!["out-windows-arm64".into(), "out-windows-x64".into()],
        ("macos", "aarch64" | "x86_64") => vec!["out-macos-multiarch-arm64-x86_64".into()],
        ("linux", "x86_64") => vec!["out-linux-amd64".into()],
        ("linux", "aarch64") => vec!["out-linux-arm64".into()],
        ("linux", "x86") => vec!["out-linux-i686".into()],
        ("linux", "arm") => vec!["out-linux-armhf".into()],
        ("linux", "powerpc") => vec!["out-linux-powerpc".into()],
        ("linux", "powerpc64") => vec!["out-linux-ppc64el".into(), "out-linux-ppc64".into()],
        _ => Vec::new(),
    }
}

/// Extracts a downloaded artifact zip with zip-slip protection and Unix executable permissions.
///
/// # Errors
/// Returns `PgError::Zip`, `PgError::Io`, or `PgError::Artifact` if extraction fails or detects an unsafe path.
pub fn extract_artifact_zip(zip_path: &Path, dest_dir: &Path) -> PgResult<()> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    fs::create_dir_all(dest_dir)?;

    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx)?;
        let Some(safe_rel) = entry.enclosed_name() else {
            return Err(PgError::Artifact(format!(
                "Refusing unsafe path inside archive: {}",
                entry.name()
            )));
        };
        let out_path = dest_dir.join(safe_rel);

        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut out_file = File::create(&out_path)?;
        io::copy(&mut entry, &mut out_file)?;

        #[cfg(unix)]
        apply_unix_permissions(&out_path, entry.unix_mode());
    }

    #[cfg(target_os = "macos")]
    strip_macos_quarantine(dest_dir);

    Ok(())
}

#[cfg(unix)]
fn apply_unix_permissions(path: &Path, zip_mode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let is_binary_or_lib = matches!(file_name.as_str(), "openmohaa" | "omohaaded")
        || file_name.starts_with("openmohaa.")
        || file_name.starts_with("omohaaded.")
        || file_name.contains(".so")
        || std::path::Path::new(&file_name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dylib"));

    let mode = if is_binary_or_lib {
        0o755
    } else if let Some(m) = zip_mode {
        let masked = m & 0o777;
        if masked == 0 { 0o644 } else { masked }
    } else {
        0o644
    };

    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(mode);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(target_os = "macos")]
fn strip_macos_quarantine(dest_dir: &Path) {
    let _ = std::process::Command::new("xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(dest_dir)
        .output();
}

/// Finds `omohaaded` and `openmohaa` inside a flat CI artifact dir or a `CMake` build output tree.
///
/// # Errors
/// Returns `PgError::Artifact` if either the server or client executable cannot be found.
pub fn locate_binaries(root_dir: &Path) -> PgResult<LocatedBinaries> {
    locate_binaries_inner(root_dir, true)
}

/// Finds `omohaaded` (and `openmohaa` when present) inside a build output tree.
///
/// # Errors
/// Returns `PgError::Artifact` if the dedicated server executable cannot be found.
pub fn locate_server_binaries(root_dir: &Path) -> PgResult<LocatedBinaries> {
    locate_binaries_inner(root_dir, false)
}

fn locate_binaries_inner(root_dir: &Path, require_client: bool) -> PgResult<LocatedBinaries> {
    if !root_dir.is_dir() {
        return Err(PgError::Artifact(format!(
            "Build directory does not exist: {}",
            root_dir.display()
        )));
    }

    let server_names: &[&str] = if cfg!(windows) {
        &["omohaaded.exe"]
    } else {
        &["omohaaded"]
    };
    let client_names: &[&str] = if cfg!(windows) {
        &["openmohaa.exe"]
    } else {
        &["openmohaa"]
    };

    let server_bin = find_executable(root_dir, server_names).ok_or_else(|| {
        PgError::Artifact(format!(
            "Could not find dedicated server binary ({}) under {}",
            server_names.join("/"),
            root_dir.display()
        ))
    })?;

    let client_bin = find_executable(root_dir, client_names);
    if require_client && client_bin.is_none() {
        return Err(PgError::Artifact(format!(
            "Could not find client binary ({}) under {}",
            client_names.join("/"),
            root_dir.display()
        )));
    }

    let lib_dir = server_bin
        .parent()
        .map_or_else(|| root_dir.to_path_buf(), Path::to_path_buf);

    Ok(LocatedBinaries {
        server_bin,
        client_bin,
        lib_dir,
        root_dir: root_dir.to_path_buf(),
    })
}

fn find_executable(root: &Path, names: &[&str]) -> Option<PathBuf> {
    // Check common locations first so we prefer release/flat layouts over CMake temp dirs.
    let priority_dirs = [
        root.to_path_buf(),
        root.join("RelWithDebInfo"),
        root.join("Release"),
        root.join("Debug"),
        root.join("openmohaa.app/Contents/MacOS"),
        root.join("Release/openmohaa.app/Contents/MacOS"),
        root.join("RelWithDebInfo/openmohaa.app/Contents/MacOS"),
        root.join("bin"),
    ];

    for dir in &priority_dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    walk_for_file(root, names, 4)
}

fn walk_for_file(dir: &Path, names: &[&str], max_depth: usize) -> Option<PathBuf> {
    if max_depth == 0 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(file_name) = path.file_name().and_then(|n| n.to_str())
                && names.contains(&file_name)
            {
                return Some(path);
            }
        } else if path.is_dir() {
            subdirs.push(path);
        }
    }
    for sub in subdirs {
        if let Some(found) = walk_for_file(&sub, names, max_depth - 1) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;

    #[test]
    fn maps_host_platform_artifact_names() {
        assert_eq!(
            preferred_artifact_names("windows", "x86_64"),
            vec!["out-windows-x64", "out-windows-x86"]
        );
        assert_eq!(
            preferred_artifact_names("macos", "aarch64"),
            vec!["out-macos-multiarch-arm64-x86_64"]
        );
        assert_eq!(
            preferred_artifact_names("linux", "x86_64"),
            vec!["out-linux-amd64"]
        );
    }

    #[test]
    fn extracts_zip_and_locates_flat_binaries() {
        let dir = tempdir().expect("tempdir");
        let zip_path = dir.path().join("artifact.zip");
        let extract_dir = dir.path().join("out");

        let file = File::create(&zip_path).expect("create zip");
        let mut writer = zip::ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        let server_name = if cfg!(windows) {
            "omohaaded.exe"
        } else {
            "omohaaded"
        };
        let client_name = if cfg!(windows) {
            "openmohaa.exe"
        } else {
            "openmohaa"
        };

        writer.start_file(server_name, opts).expect("start server");
        writer.write_all(b"server-bin").expect("write server");
        writer.start_file(client_name, opts).expect("start client");
        writer.write_all(b"client-bin").expect("write client");
        writer.finish().expect("finish zip");

        extract_artifact_zip(&zip_path, &extract_dir).expect("extract");
        let bins = locate_binaries(&extract_dir).expect("locate");
        assert_eq!(bins.server_bin, extract_dir.join(server_name));
        let client_bin = bins.client_bin.expect("client bin");
        assert_eq!(client_bin, extract_dir.join(client_name));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&client_bin)
                .expect("meta")
                .permissions()
                .mode()
                & 0o111;
            assert_ne!(mode, 0, "binary should be executable");
        }
    }

    #[test]
    fn rejects_zip_slip_paths() {
        let dir = tempdir().expect("tempdir");
        let zip_path = dir.path().join("evil.zip");
        let extract_dir = dir.path().join("out");

        let file = File::create(&zip_path).expect("create zip");
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("../escape.txt", SimpleFileOptions::default())
            .expect("start entry");
        writer.write_all(b"nope").expect("write");
        writer.finish().expect("finish");

        let err = extract_artifact_zip(&zip_path, &extract_dir).expect_err("must reject zip slip");
        assert!(err.to_string().contains("unsafe path"));
    }

    #[test]
    fn locates_macos_app_bundle_layout() {
        let dir = tempdir().expect("tempdir");
        let macos_dir = dir.path().join("Release/openmohaa.app/Contents/MacOS");
        fs::create_dir_all(&macos_dir).expect("mkdir");
        let server_name = if cfg!(windows) {
            "omohaaded.exe"
        } else {
            "omohaaded"
        };
        let client_name = if cfg!(windows) {
            "openmohaa.exe"
        } else {
            "openmohaa"
        };
        fs::write(dir.path().join("Release").join(server_name), b"s").expect("write s");
        fs::write(macos_dir.join(client_name), b"c").expect("write c");

        let bins = locate_binaries(dir.path()).expect("locate");
        assert!(bins.server_bin.ends_with(server_name));
        assert!(bins.client_bin.expect("client bin").ends_with(client_name));
    }

    #[test]
    fn locates_server_only_binaries_without_client() {
        let dir = tempdir().expect("tempdir");
        let release_dir = dir.path().join("RelWithDebInfo");
        fs::create_dir_all(&release_dir).expect("mkdir");
        let server_name = if cfg!(windows) {
            "omohaaded.exe"
        } else {
            "omohaaded"
        };
        fs::write(release_dir.join(server_name), b"s").expect("write server");

        let server_bins = locate_server_binaries(dir.path()).expect("locate server only");
        assert!(server_bins.server_bin.ends_with(server_name));
        assert!(server_bins.client_bin.is_none());

        assert!(
            locate_binaries(dir.path()).is_err(),
            "full locate_binaries must fail without client"
        );
    }
}
