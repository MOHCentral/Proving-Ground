// SPDX-License-Identifier: GPL-3.0-only

//! Local Git + `CMake` branch builder for PRs without CI artifacts or for developer testing.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::artifacts::{LocatedBinaries, locate_binaries, locate_server_binaries};
use crate::env_path;
use crate::error::{PgError, PgResult};

/// Selects which `OpenMoHAA` targets to compile during a local `CMake` build.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildTarget {
    #[default]
    ServerAndClient,
    ServerOnly,
}

#[derive(Clone, Debug)]
pub struct LocalBuildRequest {
    pub owner: String,
    pub repo: String,
    pub pr_number: u64,
    pub head_sha: String,
    pub cache_dir: PathBuf,
    pub local_repo_override: Option<PathBuf>,
    pub github_token: Option<String>,
    pub build_target: BuildTarget,
}

fn short_sha(sha: &str) -> &str {
    if sha.len() > 8 { &sha[..8] } else { sha }
}

/// Returns the cache directory used for a local PR build of the given target.
#[must_use]
pub fn local_build_dir(
    cache_dir: &Path,
    pr_number: u64,
    head_sha: &str,
    target: BuildTarget,
) -> PathBuf {
    let sha = short_sha(head_sha);
    let suffix = match target {
        BuildTarget::ServerAndClient => "",
        BuildTarget::ServerOnly => "-server",
    };
    cache_dir
        .join("builds")
        .join(format!("pr-{pr_number}-{sha}{suffix}"))
}

/// Returns the base `CMake` configure flags for the requested build target.
#[must_use]
pub fn cmake_configure_flags(target: BuildTarget) -> Vec<&'static str> {
    match target {
        BuildTarget::ServerAndClient => vec![
            "-DCMAKE_BUILD_TYPE=RelWithDebInfo",
            "-DBUILD_SERVER=ON",
            "-DBUILD_CLIENT=ON",
            "-DBUILD_RENDERER_GL1=ON",
            "-DBUILD_RENDERER_GL2=OFF",
            "-DUSE_RENDERER_DLOPEN=OFF",
            "-DBUILD_TESTING=OFF",
        ],
        BuildTarget::ServerOnly => vec![
            "-DCMAKE_BUILD_TYPE=RelWithDebInfo",
            "-DBUILD_SERVER=ON",
            "-DBUILD_CLIENT=OFF",
            "-DBUILD_RENDERER_GL1=OFF",
            "-DBUILD_RENDERER_GL2=OFF",
            "-DUSE_RENDERER_DLOPEN=OFF",
            "-DBUILD_TESTING=OFF",
        ],
    }
}

/// Returns explicit `CMake` build targets for `target` (empty means build default targets).
#[must_use]
pub fn cmake_build_targets(target: BuildTarget) -> &'static [&'static str] {
    match target {
        BuildTarget::ServerAndClient => &[],
        BuildTarget::ServerOnly => &["omohaaded", "game"],
    }
}

/// Converts a filesystem path into forward-slash format safe for `CMake` `-D` arguments.
#[must_use]
pub fn cmake_path_arg(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Locates `win_bison.exe` and `win_flex.exe` inside `dir` or one of its immediate subdirectories.
#[must_use]
pub fn locate_win_flex_bison_in_dir(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if !dir.is_dir() {
        return None;
    }
    let pair_in = |candidate: &Path| {
        let bison = candidate.join("win_bison.exe");
        let flex = candidate.join("win_flex.exe");
        (bison.is_file() && flex.is_file()).then_some((bison, flex))
    };
    if let Some(found) = pair_in(dir) {
        return Some(found);
    }
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    subdirs.sort();
    subdirs.into_iter().find_map(|sub| pair_in(&sub))
}

#[cfg(windows)]
const WINFLEXBISON_URL: &str =
    "https://github.com/lexxmark/winflexbison/releases/download/v2.5.25/win_flex_bison-2.5.25.zip";
#[cfg(windows)]
const WINFLEXBISON_DIR_NAME: &str = "winflexbison-2.5.25";

#[cfg(windows)]
fn is_bison_v3_plus(path: &Path, path_env: &std::ffi::OsStr) -> bool {
    use std::os::windows::process::CommandExt;

    let Ok(out) = std::process::Command::new(path)
        .env("PATH", path_env)
        .arg("--version")
        .creation_flags(0x0800_0000)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout.contains(" 3.") || stdout.contains(" 4.")
}

#[cfg(windows)]
fn tool_runs_ok(path: &Path, path_env: &std::ffi::OsStr) -> bool {
    use std::os::windows::process::CommandExt;

    std::process::Command::new(path)
        .env("PATH", path_env)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(windows)]
async fn download_win_flex_bison<L>(
    zip_path: &Path,
    tools_dir: &Path,
    cancel: &Arc<AtomicBool>,
    on_log: &L,
) -> PgResult<(PathBuf, PathBuf)>
where
    L: Fn(&str) + Send + Sync,
{
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;

    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }
    if let Some(parent) = zip_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let client = reqwest::Client::builder()
        .user_agent("MOHCentral-Proving-Ground/0.1")
        .build()
        .map_err(|err| PgError::Build(format!("Failed to initialize HTTP client: {err}")))?;
    let resp = client
        .get(WINFLEXBISON_URL)
        .send()
        .await
        .map_err(|err| PgError::Build(format!("Failed to download WinFlexBison: {err}")))?;
    if !resp.status().is_success() {
        return Err(PgError::Build(format!(
            "Failed to download WinFlexBison: HTTP {}",
            resp.status()
        )));
    }

    let mut file = tokio::fs::File::create(zip_path).await?;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = tokio::fs::remove_file(zip_path).await;
            return Err(PgError::Cancelled);
        }
        let chunk = chunk_res.map_err(|err| {
            PgError::Build(format!("Failed while downloading WinFlexBison: {err}"))
        })?;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);

    crate::artifacts::extract_artifact_zip(zip_path, tools_dir)?;
    let _ = tokio::fs::remove_file(zip_path).await;

    let found = locate_win_flex_bison_in_dir(tools_dir).ok_or_else(|| {
        PgError::Build(format!(
            "Downloaded WinFlexBison archive did not contain win_bison.exe and win_flex.exe under {}",
            tools_dir.display()
        ))
    })?;
    on_log("WinFlexBison ready.");
    Ok(found)
}

#[cfg(windows)]
async fn ensure_windows_flex_bison<L, P>(
    cache_dir: &Path,
    path_env: &std::ffi::OsStr,
    cancel: &Arc<AtomicBool>,
    on_log: &L,
    on_progress: &P,
) -> PgResult<(PathBuf, PathBuf)>
where
    L: Fn(&str) + Send + Sync,
    P: Fn(&str, Option<f64>) + Send + Sync,
{
    let maybe_bison = env_path::resolve_tool_in_path("bison", path_env)
        .filter(|p| is_bison_v3_plus(p, path_env))
        .or_else(|| {
            env_path::resolve_tool_in_path("win_bison", path_env)
                .filter(|p| is_bison_v3_plus(p, path_env))
        });
    let maybe_flex = env_path::resolve_tool_in_path("flex", path_env)
        .filter(|p| tool_runs_ok(p, path_env))
        .or_else(|| {
            env_path::resolve_tool_in_path("win_flex", path_env)
                .filter(|p| tool_runs_ok(p, path_env))
        });
    if let (Some(bison), Some(flex)) = (maybe_bison, maybe_flex) {
        return Ok((bison, flex));
    }

    let tools_dir = cache_dir.join("tools").join(WINFLEXBISON_DIR_NAME);
    if let Some(cached) = locate_win_flex_bison_in_dir(&tools_dir) {
        on_log("Using cached WinFlexBison 2.5.25.");
        return Ok(cached);
    }

    on_log("Bison/Flex not found on PATH. Downloading WinFlexBison 2.5.25 (~1 MB)...");
    on_progress("Downloading WinFlexBison 2.5.25...", Some(45.0));
    let zip_path = cache_dir
        .join("downloads")
        .join("win_flex_bison-2.5.25.zip");
    download_win_flex_bison(&zip_path, &tools_dir, cancel, on_log).await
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
    let sha_short = short_sha(&req.head_sha);
    let build_dir = local_build_dir(
        &req.cache_dir,
        req.pr_number,
        &req.head_sha,
        req.build_target,
    );
    let locate_for_target = |dir: &Path| match req.build_target {
        BuildTarget::ServerAndClient => locate_binaries(dir),
        BuildTarget::ServerOnly => locate_server_binaries(dir),
    };

    // Reuse previously built binaries for this exact PR commit and target if present.
    if let Ok(existing) = locate_for_target(&build_dir) {
        on_log(&format!(
            "Local build ready for PR #{} ({sha_short}) from cache. Choose a launch mode and press Start in Test Session.",
            req.pr_number
        ));
        on_progress("Local build ready from cache", Some(100.0));
        return Ok(existing);
    }

    let git_bin = check_tool_exists(
        "git",
        "Install Git for Windows (or add git.exe to PATH) and retry.",
    )?;
    let cmake_bin = check_tool_exists(
        "cmake",
        "Install CMake 3.25+ and make sure it is available in PATH.",
    )?;
    #[cfg(windows)]
    let mut path_env = env_path::augmented_path_env();
    #[cfg(not(windows))]
    let path_env = env_path::augmented_path_env();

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
        &format!("Fetching PR #{} ({sha_short})...", req.pr_number),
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

    // A PR can advance between selecting it and fetching it. Never cache the new
    // head under the old SHA or pair it with a different remote server revision.
    let mut revision = Command::new(&git_bin);
    revision
        .env("PATH", &path_env)
        .current_dir(&repo_dir)
        .args(["rev-parse", "FETCH_HEAD"]);
    #[cfg(windows)]
    revision.creation_flags(0x0800_0000);
    let output = revision.output().await?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != req.head_sha {
        return Err(PgError::Build(
            "The PR changed. Refresh the PR and rebuild.".into(),
        ));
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
                &req.head_sha,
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

    #[cfg(windows)]
    let (win_bison, win_flex) = {
        let (bison, flex) =
            ensure_windows_flex_bison(&req.cache_dir, &path_env, &cancel, &on_log, &on_progress)
                .await?;
        let mut extra_dirs = Vec::new();
        if let Some(parent) = bison.parent() {
            extra_dirs.push(parent.to_path_buf());
        }
        if let Some(parent) = flex.parent() {
            extra_dirs.push(parent.to_path_buf());
        }
        path_env = env_path::build_augmented_path(Some(&path_env), &extra_dirs);
        (bison, flex)
    };

    on_progress("Configuring CMake build...", Some(50.0));
    tokio::fs::create_dir_all(&build_dir).await?;

    let mut configure = Command::new(&cmake_bin);
    configure
        .env("PATH", &path_env)
        .arg("-S")
        .arg(&checkout_dir)
        .arg("-B")
        .arg(&build_dir)
        .args(cmake_configure_flags(req.build_target));

    #[cfg(windows)]
    {
        // Only force Ninja on Windows when a compiler is already available in PATH;
        // otherwise let CMake auto-select the installed Visual Studio generator.
        if let Some(ninja_bin) = find_ninja()
            && has_windows_compiler_in_path(&path_env)
        {
            configure.args(["-G", "Ninja"]).arg(format!(
                "-DCMAKE_MAKE_PROGRAM={}",
                cmake_path_arg(&ninja_bin)
            ));
        }
        configure
            .arg(format!("-DBISON_EXECUTABLE={}", cmake_path_arg(&win_bison)))
            .arg(format!("-DFLEX_EXECUTABLE={}", cmake_path_arg(&win_flex)));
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
        if req.build_target == BuildTarget::ServerAndClient {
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
    }

    run_streaming(&mut configure, cancel.clone(), &on_log).await?;

    if cancel.load(Ordering::Relaxed) {
        return Err(PgError::Cancelled);
    }

    let compile_msg = match req.build_target {
        BuildTarget::ServerAndClient => "Compiling server and client...",
        BuildTarget::ServerOnly => "Compiling server binaries...",
    };
    on_progress(compile_msg, Some(65.0));
    let mut build = Command::new(&cmake_bin);
    build
        .env("PATH", &path_env)
        .arg("--build")
        .arg(&build_dir)
        .args(["--config", "RelWithDebInfo", "--parallel"]);

    let targets = cmake_build_targets(req.build_target);
    if !targets.is_empty() {
        build.arg("--target").args(targets);
    }

    run_streaming(&mut build, cancel.clone(), &on_log).await?;

    on_progress("Locating built binaries...", Some(95.0));
    let bins = locate_for_target(&build_dir)?;
    on_log("Local build finished. Choose a launch mode and press Start in Test Session.");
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
    let sha_short = short_sha(head_sha);

    let artifact_dir = cache_dir
        .join("artifacts")
        .join(format!("pr-{pr_number}-{sha_short}"));
    if let Ok(bins) = locate_binaries(&artifact_dir) {
        return Some(("ci_artifact".to_string(), bins));
    }

    let build_dir = local_build_dir(cache_dir, pr_number, head_sha, BuildTarget::ServerAndClient);
    if let Ok(bins) = locate_binaries(&build_dir) {
        return Some(("local_cmake".to_string(), bins));
    }

    let server_dir = local_build_dir(cache_dir, pr_number, head_sha, BuildTarget::ServerOnly);
    if let Ok(bins) = locate_server_binaries(&server_dir) {
        return Some(("local_cmake_server".to_string(), bins));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn builds_expected_cmake_flags_per_target() {
        let full = cmake_configure_flags(BuildTarget::ServerAndClient);
        assert!(full.contains(&"-DBUILD_SERVER=ON"));
        assert!(full.contains(&"-DBUILD_CLIENT=ON"));
        assert!(full.contains(&"-DBUILD_RENDERER_GL1=ON"));

        let server_only = cmake_configure_flags(BuildTarget::ServerOnly);
        assert!(server_only.contains(&"-DBUILD_SERVER=ON"));
        assert!(server_only.contains(&"-DBUILD_CLIENT=OFF"));
        assert!(server_only.contains(&"-DBUILD_RENDERER_GL1=OFF"));
        assert_eq!(
            cmake_build_targets(BuildTarget::ServerAndClient),
            &[] as &[&str]
        );
        assert_eq!(
            cmake_build_targets(BuildTarget::ServerOnly),
            ["omohaaded", "game"]
        );
    }

    #[test]
    fn separates_full_and_server_only_build_dirs() {
        let cache = Path::new("/cache");
        let full = local_build_dir(cache, 289, "0d3f0ab7f3cfba40", BuildTarget::ServerAndClient);
        let server = local_build_dir(cache, 289, "0d3f0ab7f3cfba40", BuildTarget::ServerOnly);
        assert_eq!(full, cache.join("builds").join("pr-289-0d3f0ab7"));
        assert_eq!(server, cache.join("builds").join("pr-289-0d3f0ab7-server"));
    }

    #[test]
    fn normalizes_windows_backslashes_for_cmake_args() {
        let raw = Path::new(r"C:\Users\Tester\AppData\Local\win_bison.exe");
        assert_eq!(
            cmake_path_arg(raw),
            "C:/Users/Tester/AppData/Local/win_bison.exe"
        );
    }

    #[test]
    fn locates_win_flex_bison_flat_and_nested() {
        let flat = tempdir().expect("flat tempdir");
        std::fs::write(flat.path().join("win_bison.exe"), b"b").expect("write bison");
        std::fs::write(flat.path().join("win_flex.exe"), b"f").expect("write flex");
        assert_eq!(
            locate_win_flex_bison_in_dir(flat.path()),
            Some((
                flat.path().join("win_bison.exe"),
                flat.path().join("win_flex.exe"),
            ))
        );

        let nested = tempdir().expect("nested tempdir");
        let inner = nested.path().join("win_flex_bison-2.5.25");
        std::fs::create_dir_all(&inner).expect("mkdir inner");
        std::fs::write(inner.join("win_bison.exe"), b"b").expect("write bison");
        std::fs::write(inner.join("win_flex.exe"), b"f").expect("write flex");
        assert_eq!(
            locate_win_flex_bison_in_dir(nested.path()),
            Some((inner.join("win_bison.exe"), inner.join("win_flex.exe")))
        );

        let incomplete = tempdir().expect("incomplete tempdir");
        std::fs::write(incomplete.path().join("win_bison.exe"), b"b").expect("write bison only");
        assert_eq!(locate_win_flex_bison_in_dir(incomplete.path()), None);
    }

    #[tokio::test]
    async fn cached_client_is_ready_without_running_a_build() {
        let cache = tempdir().unwrap();
        let req = LocalBuildRequest {
            owner: "MOHCentral".into(),
            repo: "openmohaa".into(),
            pr_number: 289,
            head_sha: "744df425".into(),
            cache_dir: cache.path().into(),
            local_repo_override: None,
            github_token: None,
            build_target: BuildTarget::ServerAndClient,
        };
        let dir = local_build_dir(cache.path(), req.pr_number, &req.head_sha, req.build_target);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["omohaaded", "openmohaa"] {
            std::fs::write(
                dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
                b"fixture",
            )
            .unwrap();
        }
        let bins = prepare_local_branch_build(
            &req,
            Arc::new(AtomicBool::new(true)),
            |line| assert!(line.contains("Local build ready") && line.contains("Test Session")),
            |_, percent| assert_eq!(percent, Some(100.0)),
        )
        .await
        .unwrap();
        assert!(bins.client_bin.is_some());
        assert!(!cache.path().join("git-repo").exists());
    }

    #[test]
    fn check_cached_build_prioritizes_ci_then_full_then_server_only() {
        let cache = tempdir().expect("cache tempdir");
        let sha = "0d3f0ab7f3cfba40";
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

        let server_dir = local_build_dir(cache.path(), 289, sha, BuildTarget::ServerOnly);
        std::fs::create_dir_all(&server_dir).expect("mkdir server");
        std::fs::write(server_dir.join(server_name), b"s").expect("write s");
        let (src, bins) = check_cached_build(cache.path(), 289, sha).expect("server cache");
        assert_eq!(src, "local_cmake_server");
        assert!(bins.client_bin.is_none());

        let full_dir = local_build_dir(cache.path(), 289, sha, BuildTarget::ServerAndClient);
        std::fs::create_dir_all(&full_dir).expect("mkdir full");
        std::fs::write(full_dir.join(server_name), b"s").expect("write s");
        std::fs::write(full_dir.join(client_name), b"c").expect("write c");
        let (src, bins) = check_cached_build(cache.path(), 289, sha).expect("full cache");
        assert_eq!(src, "local_cmake");
        assert!(bins.client_bin.is_some());

        let ci_dir = cache.path().join("artifacts").join("pr-289-0d3f0ab7");
        std::fs::create_dir_all(&ci_dir).expect("mkdir ci");
        std::fs::write(ci_dir.join(server_name), b"s").expect("write s");
        std::fs::write(ci_dir.join(client_name), b"c").expect("write c");
        let (src, _) = check_cached_build(cache.path(), 289, sha).expect("ci cache");
        assert_eq!(src, "ci_artifact");
    }
}
