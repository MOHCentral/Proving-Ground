// SPDX-License-Identifier: GPL-3.0-only

//! Local Git + `CMake` branch builder for PRs without CI artifacts or for developer testing.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::artifacts::{LocatedBinaries, locate_binaries};
use crate::env_path;
use crate::error::{PgError, PgResult};

#[derive(Clone, Debug)]
pub struct LocalBuildRequest {
    pub owner: String,
    pub repo: String,
    pub pr_number: u64,
    pub head_sha: String,
    pub cache_dir: PathBuf,
    pub local_repo_override: Option<PathBuf>,
    pub github_token: Option<String>,
}

fn check_tool_exists(tool: &str, hint: &str) -> PgResult<PathBuf> {
    let path_env = env_path::augmented_path_env();
    let Some(resolved) = env_path::resolve_tool_in_path(tool, &path_env) else {
        return Err(PgError::Build(format!("{tool} not found on PATH. {hint}")));
    };
    let mut cmd = std::process::Command::new(&resolved);
    cmd.env("PATH", &path_env)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let ok = cmd.status().is_ok_and(|s| s.success());
    if ok {
        Ok(resolved)
    } else {
        Err(PgError::Build(format!(
            "{tool} at {} failed to run. {hint}",
            resolved.display()
        )))
    }
}

fn find_ninja() -> Option<PathBuf> {
    let path_env = env_path::augmented_path_env();
    let ninja = env_path::resolve_tool_in_path("ninja", &path_env)?;
    let mut cmd = std::process::Command::new(&ninja);
    cmd.env("PATH", &path_env)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let ok = cmd.status().is_ok_and(|s| s.success());
    ok.then_some(ninja)
}

#[cfg(windows)]
fn has_windows_compiler_in_path(path_env: &std::ffi::OsStr) -> bool {
    ["cl", "clang", "gcc"]
        .iter()
        .any(|cc| env_path::resolve_tool_in_path(cc, path_env).is_some())
}

#[cfg(target_os = "macos")]
fn brew_pkg_prefix(pkg: &str) -> Option<PathBuf> {
    let path_env = env_path::augmented_path_env();
    let brew = env_path::resolve_tool_in_path("brew", &path_env)?;
    let out = std::process::Command::new(&brew)
        .env("PATH", &path_env)
        .args(["--prefix", pkg])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let prefix = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let path = PathBuf::from(prefix);
    path.is_dir().then_some(path)
}

/// Computes `CMAKE_PREFIX_PATH` entries for Homebrew keg-only dependencies on macOS.
#[cfg(target_os = "macos")]
fn macos_prefix_paths() -> Vec<String> {
    let mut paths = Vec::new();
    for pkg in ["openal-soft", "sdl2", "curl"] {
        if let Some(prefix) = brew_pkg_prefix(pkg) {
            paths.push(prefix.to_string_lossy().into_owned());
        }
    }
    paths
}

/// Builds a PR branch locally using Git + `CMake` and returns located server/client binaries.
///
/// # Errors
/// Returns `PgError::Build`, `PgError::Cancelled`, `PgError::Artifact`, or `PgError::Io`.
#[allow(clippy::too_many_lines)]
pub async fn prepare_local_branch_build<L, P>(
    req: &LocalBuildRequest,
    cancel: Arc<AtomicBool>,
    on_log: L,
    on_progress: P,
) -> PgResult<LocatedBinaries>
where
    L: Fn(&str) + Send + Sync + 'static,
    P: Fn(&str, Option<f64>) + Send + Sync,
{
    let git_bin = check_tool_exists(
        "git",
        "Install Git for Windows (or add git.exe to PATH) and retry.",
    )?;
    let cmake_bin = check_tool_exists(
        "cmake",
        "Install CMake 3.25+ and make sure it is available in PATH.",
    )?;
    let path_env = env_path::augmented_path_env();

    let short_sha = if req.head_sha.len() > 8 {
        &req.head_sha[..8]
    } else {
        &req.head_sha
    };

    let build_dir = req
        .cache_dir
        .join("builds")
        .join(format!("pr-{}-{short_sha}", req.pr_number));

    // Reuse previously built binaries for this exact PR commit if present.
    if let Ok(existing) = locate_binaries(&build_dir) {
        on_log(&format!(
            "Reusing cached local build for PR #{} ({short_sha}).",
            req.pr_number
        ));
        on_progress("Using cached local build", Some(100.0));
        return Ok(existing);
    }

    let remote_url = format!("https://github.com/{}/{}.git", req.owner, req.repo);
    let repo_dir = match &req.local_repo_override {
        Some(path) if path.is_dir() => path.clone(),
        _ => req.cache_dir.join("git-repo"),
    };
    let checkout_dir = req
        .cache_dir
        .join("checkouts")
        .join(format!("pr-{}", req.pr_number));

    tokio::fs::create_dir_all(&req.cache_dir).await?;

    if req.local_repo_override.is_none()
        && !repo_dir.join(".git").exists()
        && !repo_dir.join("HEAD").exists()
    {
        on_progress("Cloning OpenMoHAA repository cache...", Some(10.0));
        on_log(&format!("Cloning bare mirror from {remote_url}..."));
        run_streaming(
            Command::new(&git_bin).env("PATH", &path_env).args([
                "clone",
                "--filter=blob:none",
                "--bare",
                &remote_url,
                &repo_dir.to_string_lossy(),
            ]),
            cancel.clone(),
            &on_log,
        )
        .await?;
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }

    on_progress(
        &format!("Fetching PR #{} ({short_sha})...", req.pr_number),
        Some(25.0),
    );
    let fetch_ref = format!("pull/{}/head", req.pr_number);
    run_streaming(
        Command::new(&git_bin)
            .env("PATH", &path_env)
            .current_dir(&repo_dir)
            .args(["fetch", "--force", &remote_url, &fetch_ref]),
        cancel.clone(),
        &on_log,
    )
    .await?;

    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }

    on_progress("Checking out PR commit...", Some(35.0));
    if checkout_dir.exists() {
        let mut remove_cmd = Command::new(&git_bin);
        remove_cmd
            .env("PATH", &path_env)
            .current_dir(&repo_dir)
            .args([
                "worktree",
                "remove",
                "--force",
                &checkout_dir.to_string_lossy(),
            ]);
        #[cfg(windows)]
        remove_cmd.creation_flags(0x0800_0000);
        let _ = remove_cmd.output().await;
        if checkout_dir.exists() {
            let _ = tokio::fs::remove_dir_all(&checkout_dir).await;
        }
    }
    if let Some(parent) = checkout_dir.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    run_streaming(
        Command::new(&git_bin)
            .env("PATH", &path_env)
            .current_dir(&repo_dir)
            .args([
                "worktree",
                "add",
                "--detach",
                "--force",
                &checkout_dir.to_string_lossy(),
                "FETCH_HEAD",
            ]),
        cancel.clone(),
        &on_log,
    )
    .await?;

    // Verify checkout exists (failsafe for bare repos with unexpected HEAD state).
    if !checkout_dir.join("CMakeLists.txt").is_file() {
        return Err(PgError::Build(format!(
            "Checked out PR #{} does not contain CMakeLists.txt at {}",
            req.pr_number,
            checkout_dir.display()
        )));
    }

    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }

    on_progress("Configuring CMake build...", Some(50.0));
    tokio::fs::create_dir_all(&build_dir).await?;

    let mut configure = Command::new(&cmake_bin);
    configure
        .env("PATH", &path_env)
        .arg("-S")
        .arg(&checkout_dir)
        .arg("-B")
        .arg(&build_dir)
        .args([
            "-DCMAKE_BUILD_TYPE=RelWithDebInfo",
            "-DBUILD_SERVER=ON",
            "-DBUILD_CLIENT=ON",
            "-DBUILD_RENDERER_GL1=ON",
            "-DBUILD_RENDERER_GL2=OFF",
            "-DUSE_RENDERER_DLOPEN=OFF",
            "-DBUILD_TESTING=OFF",
        ]);

    #[cfg(windows)]
    {
        // Only force Ninja on Windows when a compiler is already available in PATH;
        // otherwise let CMake auto-select the installed Visual Studio generator.
        if let Some(ninja_bin) = find_ninja()
            && has_windows_compiler_in_path(&path_env)
        {
            configure
                .args(["-G", "Ninja"])
                .arg(format!("-DCMAKE_MAKE_PROGRAM={}", ninja_bin.display()));
        }
        if env_path::resolve_tool_in_path("flex", &path_env).is_none()
            && let Some(win_flex) = env_path::resolve_tool_in_path("win_flex", &path_env)
        {
            configure.arg(format!("-DFLEX_EXECUTABLE={}", win_flex.display()));
        }
        if env_path::resolve_tool_in_path("bison", &path_env).is_none()
            && let Some(win_bison) = env_path::resolve_tool_in_path("win_bison", &path_env)
        {
            configure.arg(format!("-DBISON_EXECUTABLE={}", win_bison.display()));
        }
    }

    #[cfg(not(windows))]
    if let Some(ninja_bin) = find_ninja() {
        configure
            .args(["-G", "Ninja"])
            .arg(format!("-DCMAKE_MAKE_PROGRAM={}", ninja_bin.display()));
    }

    #[cfg(target_os = "macos")]
    {
        let native_arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            _ => "x86_64",
        };
        configure
            .arg("-DBUILD_MACOS_APP=OFF")
            .arg(format!("-DCMAKE_OSX_ARCHITECTURES={native_arch}"));
        let prefixes = macos_prefix_paths();
        if !prefixes.is_empty() {
            configure.arg(format!("-DCMAKE_PREFIX_PATH={}", prefixes.join(";")));
        }
        // Prefer Homebrew openal-soft over Apple's deprecated OpenAL.framework (which lacks alext.h).
        if let Some(openal_prefix) = brew_pkg_prefix("openal-soft") {
            let include_dir = openal_prefix.join("include/AL");
            let lib_file = openal_prefix.join("lib/libopenal.dylib");
            if include_dir.is_dir() {
                configure.arg(format!("-DOPENAL_INCLUDE_DIR={}", include_dir.display()));
            }
            if lib_file.is_file() {
                configure.arg(format!("-DOPENAL_LIBRARY={}", lib_file.display()));
            }
        }
    }

    run_streaming(&mut configure, cancel.clone(), &on_log).await?;

    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }

    on_progress("Compiling server and client...", Some(65.0));
    let mut build = Command::new(&cmake_bin);
    build
        .env("PATH", &path_env)
        .arg("--build")
        .arg(&build_dir)
        .args(["--config", "RelWithDebInfo", "--parallel"]);

    run_streaming(&mut build, cancel.clone(), &on_log).await?;

    on_progress("Locating built binaries...", Some(95.0));
    let bins = locate_binaries(&build_dir)?;
    on_progress("Local build ready", Some(100.0));
    Ok(bins)
}

async fn run_streaming<L>(cmd: &mut Command, cancel: Arc<AtomicBool>, on_log: &L) -> PgResult<()>
where
    L: Fn(&str) + Send + Sync,
{
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd
        .spawn()
        .map_err(|err| PgError::Build(format!("Failed to start command: {err}")))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();

    let out_task = stdout.map(|out| {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = tx.send(line);
            }
        })
    });

    let err_task = stderr.map(|err| {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = tx.send(line);
            }
        })
    });

    drop(tx);

    let mut cancelled = false;
    loop {
        tokio::select! {
            maybe_line = rx.recv() => {
                if let Some(line) = maybe_line {
                    on_log(&line);
                } else {
                    break;
                }
            }
            () = tokio::time::sleep(std::time::Duration::from_millis(120)) => {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    let _ = child.kill().await;
                    break;
                }
            }
        }
    }

    if let Some(t) = out_task {
        let _ = t.await;
    }
    if let Some(t) = err_task {
        let _ = t.await;
    }

    if cancelled {
        return Err(PgError::Cancelled);
    }

    let status = child.wait().await?;
    if !status.success() {
        return Err(PgError::Build(format!("Command exited with {status}")));
    }
    Ok(())
}

/// Checks if a build directory path exists and contains valid `OpenMoHAA` binaries.
#[must_use]
pub fn check_cached_build(
    cache_dir: &Path,
    pr_number: u64,
    head_sha: &str,
) -> Option<(String, LocatedBinaries)> {
    let short_sha = if head_sha.len() > 8 {
        &head_sha[..8]
    } else {
        head_sha
    };

    let artifact_dir = cache_dir
        .join("artifacts")
        .join(format!("pr-{pr_number}-{short_sha}"));
    if let Ok(bins) = locate_binaries(&artifact_dir) {
        return Some(("ci_artifact".to_string(), bins));
    }

    let build_dir = cache_dir
        .join("builds")
        .join(format!("pr-{pr_number}-{short_sha}"));
    if let Ok(bins) = locate_binaries(&build_dir) {
        return Some(("local_cmake".to_string(), bins));
    }

    None
}
