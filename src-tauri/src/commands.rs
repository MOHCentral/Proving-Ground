// SPDX-License-Identifier: GPL-3.0-only

//! Tauri IPC commands bridging the React frontend and `pg-core`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::server_log::{self, ServerLog};
use pg_core::artifacts::{
    HostPlatform, LocatedBinaries, current_host_platform, extract_artifact_zip, locate_binaries,
};
use pg_core::auth::{
    AuthManager, AuthenticatedUser, DeviceCodeResponse, DevicePollResult, import_gh_cli_token,
    is_gh_cli_available, poll_device_flow, resolve_oauth_client_id, start_device_flow,
};
use pg_core::config::{
    AppSettings, AssetsInspection, TargetGame, detect_mohaa_assets, inspect_assets_dir,
    load_settings, save_settings as persist_settings,
};
use pg_core::github::{GitHubClient, PrDetail, PrSummary, SubmittedReport};
use pg_core::local_build::{
    BuildTarget, LocalBuildRequest, check_cached_build, prepare_local_branch_build,
};
use pg_core::review_format::{TestReportMetadata, TestVerdict, format_report_markdown};
use pg_core::runner::{LaunchMode, LaunchRequest, LogEvent, SessionManager, SessionSnapshot};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::RwLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedBuildInfo {
    pub pr_number: u64,
    pub head_sha: String,
    pub source: String,
    pub binaries: LocatedBinaries,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProgressPayload {
    pub pr_number: u64,
    pub stage: String,
    pub message: String,
    pub percent: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BootstrapPayload {
    pub settings: AppSettings,
    pub host: HostPlatform,
    pub auth_user: Option<AuthenticatedUser>,
    pub auth_token_present: bool,
    pub assets: AssetsInspection,
    pub session: SessionSnapshot,
    pub gh_cli_available: bool,
    pub oauth_client_id_configured: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PrepareBuildInput {
    pub pr_number: u64,
    pub head_sha: String,
    pub source: String,
    pub artifact_url: Option<String>,
    #[serde(default)]
    pub build_target: BuildTarget,
}

#[derive(Clone, Debug, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct StartSessionInput {
    pub pr_number: u64,
    pub head_sha: String,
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

#[derive(Clone, Debug, Deserialize)]
pub struct SubmitReportInput {
    pub pr_number: u64,
    pub pr_author: String,
    pub head_sha: String,
    pub verdict: TestVerdict,
    pub game: String,
    pub map: String,
    pub mode: String,
    pub build_source: String,
    pub notes: String,
    pub log_excerpt: Option<String>,
}

pub struct AppState {
    pub settings: RwLock<AppSettings>,
    pub auth: AuthManager,
    pub session: SessionManager,
    pub ssh_password: pg_core::password_ssh::PasswordCache,
    pub cached_builds: RwLock<HashMap<String, CachedBuildInfo>>,
    pub build_cancel: RwLock<Option<Arc<AtomicBool>>>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new() -> Self {
        let settings = load_settings().unwrap_or_default();
        let http = reqwest::Client::builder()
            .user_agent("MOHCentral-Proving-Ground/0.1")
            .build()
            .unwrap_or_default();
        Self {
            settings: RwLock::new(settings),
            auth: AuthManager::new(),
            session: SessionManager::new(),
            ssh_password: pg_core::password_ssh::PasswordCache::default(),
            cached_builds: RwLock::new(HashMap::new()),
            build_cancel: RwLock::new(None),
            http,
        }
    }

    fn build_key(pr_number: u64, head_sha: &str) -> String {
        let short = if head_sha.len() > 8 {
            &head_sha[..8]
        } else {
            head_sha
        };
        format!("{pr_number}:{short}")
    }

    fn github_client(&self) -> Result<GitHubClient, String> {
        let token = self.auth.load_token();
        GitHubClient::new(token).map_err(|e| e.to_string())
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn emit_log(app: &AppHandle, event: LogEvent) {
    let _ = app.emit("pg://log", event);
}

fn emit_progress(app: &AppHandle, payload: ProgressPayload) {
    let _ = app.emit("pg://progress", payload);
}

#[tauri::command]
pub async fn get_app_bootstrap(state: State<'_, AppState>) -> Result<BootstrapPayload, String> {
    let settings = state.settings.read().await.clone();
    let host = current_host_platform();
    let token = state.auth.load_token();
    let auth_token_present = token.is_some();

    let auth_user = if let Some(tok) = token {
        match GitHubClient::new(Some(tok)) {
            Ok(client) => client.get_viewer().await.ok(),
            Err(_) => None,
        }
    } else {
        None
    };

    let assets = inspect_assets_dir(&settings.mohaa_assets_dir);
    let session = state.session.status().await;
    let gh_cli_available = is_gh_cli_available();
    let oauth_client_id_configured =
        !resolve_oauth_client_id(&settings.github_client_id).is_empty();

    Ok(BootstrapPayload {
        settings,
        host,
        auth_user,
        auth_token_present,
        assets,
        session,
        gh_cli_available,
        oauth_client_id_configured,
    })
}

#[tauri::command]
pub async fn save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AssetsInspection, String> {
    persist_settings(&settings).map_err(|e| e.to_string())?;
    let assets = inspect_assets_dir(&settings.mohaa_assets_dir);
    *state.settings.write().await = settings;
    Ok(assets)
}

#[tauri::command]
pub fn detect_assets_path() -> Option<String> {
    detect_mohaa_assets().map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn inspect_assets_path(path: String) -> AssetsInspection {
    inspect_assets_dir(&path)
}

#[tauri::command]
pub async fn auth_start_device_flow(
    state: State<'_, AppState>,
    client_id_override: Option<String>,
) -> Result<DeviceCodeResponse, String> {
    let settings_cid = state.settings.read().await.github_client_id.clone();
    let cid = client_id_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| resolve_oauth_client_id(&settings_cid));

    start_device_flow(&state.http, &cid, None)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn auth_poll_device_flow(
    state: State<'_, AppState>,
    device_code: String,
    client_id_override: Option<String>,
) -> Result<(DevicePollResult, Option<AuthenticatedUser>), String> {
    let settings_cid = state.settings.read().await.github_client_id.clone();
    let cid = client_id_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| resolve_oauth_client_id(&settings_cid));

    let result = poll_device_flow(&state.http, &cid, &device_code, None)
        .await
        .map_err(|e| e.to_string())?;

    if let DevicePollResult::Authorized { ref access_token } = result {
        state
            .auth
            .save_token(access_token)
            .map_err(|e| e.to_string())?;
        let client = GitHubClient::new(Some(access_token.clone())).map_err(|e| e.to_string())?;
        let user = client.get_viewer().await.map_err(|e| e.to_string())?;
        return Ok((result, Some(user)));
    }

    Ok((result, None))
}

#[tauri::command]
pub async fn auth_login_with_pat(
    state: State<'_, AppState>,
    token: String,
) -> Result<AuthenticatedUser, String> {
    let trimmed = token.trim().to_string();
    if trimmed.is_empty() {
        return Err("Paste a GitHub personal access token before continuing.".into());
    }
    let client = GitHubClient::new(Some(trimmed.clone())).map_err(|e| e.to_string())?;
    let user = client.get_viewer().await.map_err(|e| e.to_string())?;
    state.auth.save_token(&trimmed).map_err(|e| e.to_string())?;
    Ok(user)
}

#[tauri::command]
pub async fn auth_import_gh_cli(state: State<'_, AppState>) -> Result<AuthenticatedUser, String> {
    let token = import_gh_cli_token().map_err(|e| e.to_string())?;
    let client = GitHubClient::new(Some(token.clone())).map_err(|e| e.to_string())?;
    let user = client.get_viewer().await.map_err(|e| e.to_string())?;
    state.auth.save_token(&token).map_err(|e| e.to_string())?;
    Ok(user)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
pub fn auth_logout(state: State<'_, AppState>) {
    state.auth.delete_token();
}

#[tauri::command]
pub async fn list_prs(
    state: State<'_, AppState>,
    pr_state: Option<String>,
    page: Option<u32>,
) -> Result<Vec<PrSummary>, String> {
    let settings = state.settings.read().await.clone();
    let client = state.github_client()?;
    client
        .list_pull_requests(
            &settings.repo_owner,
            &settings.repo_name,
            pr_state.as_deref().unwrap_or("open"),
            page.unwrap_or(1),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_pr_detail(
    state: State<'_, AppState>,
    pr_number: u64,
) -> Result<(PrDetail, Option<CachedBuildInfo>), String> {
    let settings = state.settings.read().await.clone();
    let client = state.github_client()?;
    let host = current_host_platform();
    let detail = client
        .get_pull_request_detail(&settings.repo_owner, &settings.repo_name, pr_number, &host)
        .await
        .map_err(|e| e.to_string())?;

    let key = AppState::build_key(pr_number, &detail.summary.head_sha);
    let mut cached = state.cached_builds.read().await.get(&key).cloned();
    if cached.is_none()
        && let Ok(cache_dir) = settings.resolved_cache_dir()
        && let Some((source, binaries)) =
            check_cached_build(&cache_dir, pr_number, &detail.summary.head_sha)
    {
        let info = CachedBuildInfo {
            pr_number,
            head_sha: detail.summary.head_sha.clone(),
            source,
            binaries,
        };
        state.cached_builds.write().await.insert(key, info.clone());
        cached = Some(info);
    }

    Ok((detail, cached))
}

async fn begin_build(state: &AppState) -> Result<Arc<AtomicBool>, String> {
    let mut active = state.build_cancel.write().await;
    if active.is_some() {
        return Err("A build or export is already running.".into());
    }
    let flag = Arc::new(AtomicBool::new(false));
    *active = Some(flag.clone());
    Ok(flag)
}

fn linux_build_percent(line: &str) -> Option<f64> {
    match line {
        "Installing Linux build tools..." => return Some(10.0),
        "Compiling Linux x86-64 server..." => return Some(25.0),
        "Packaging server binaries..." => return Some(95.0),
        _ => {}
    }
    let (progress, _) = line.strip_prefix('[')?.split_once(']')?;
    let (done, total) = progress.split_once('/')?;
    let done = done.parse::<u32>().ok()?;
    let total = total.parse::<u32>().ok()?;
    (total > 0 && done <= total).then(|| 25.0 + 65.0 * f64::from(done) / f64::from(total))
}

#[tauri::command]
pub async fn export_linux_server(
    app: AppHandle,
    state: State<'_, AppState>,
    pr_number: u64,
    head_sha: String,
) -> Result<Option<PathBuf>, String> {
    let Some(folder) = app
        .dialog()
        .file()
        .set_title("Choose a folder for the Linux x86-64 server archive")
        .blocking_pick_folder()
    else {
        return Ok(None);
    };
    let folder = folder.into_path().map_err(|e| e.to_string())?;
    let settings = state.settings.read().await.clone();
    let repo = format!("{}/{}", settings.repo_owner, settings.repo_name);
    let cancel = begin_build(&state).await?;
    // A single PR can generate tens of thousands of compiler warning lines.
    let mut compiling = false;
    let result = pg_core::linux_export::export_linux_server(
        &repo,
        pr_number,
        &head_sha,
        &folder,
        &cancel,
        |line| {
            let percent = linux_build_percent(line);
            if line == "Compiling Linux x86-64 server..." {
                compiling = true;
            }
            if compiling
                && percent.is_none()
                && !line.contains("error")
                && !line.starts_with("FAILED")
                && !line.contains("undefined reference")
            {
                return;
            }
            emit_log(
                &app,
                LogEvent {
                    source: "build".into(),
                    stream: "stderr".into(),
                    line: line.to_string(),
                },
            );
            if percent.is_some() {
                emit_progress(
                    &app,
                    ProgressPayload {
                        pr_number,
                        stage: "linux_export".into(),
                        message: format!("PR #{pr_number} · {line}"),
                        percent,
                    },
                );
            }
        },
    )
    .await;
    *state.build_cancel.write().await = None;
    result.map(Some).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn prepare_pr_build(
    app: AppHandle,
    state: State<'_, AppState>,
    input: PrepareBuildInput,
) -> Result<CachedBuildInfo, String> {
    let settings = state.settings.read().await.clone();
    let cache_dir = settings.resolved_cache_dir().map_err(|e| e.to_string())?;
    let short_sha = if input.head_sha.len() > 8 {
        &input.head_sha[..8]
    } else {
        &input.head_sha
    };

    if input.source == "ci_artifact" && input.artifact_url.is_none() {
        return Err("No CI artifact URL provided for this PR.".into());
    }
    let cancel_flag = begin_build(&state).await?;
    let result = if input.source == "ci_artifact" {
        let url = input.artifact_url.as_deref().unwrap_or_default();
        prepare_ci_artifact(&app, &state, input.pr_number, short_sha, url, &cache_dir).await
    } else {
        prepare_local_build(
            &app,
            &state,
            &settings,
            input.pr_number,
            &input.head_sha,
            &cache_dir,
            input.build_target,
            cancel_flag,
        )
        .await
    };

    *state.build_cancel.write().await = None;

    let info = result?;
    let key = AppState::build_key(input.pr_number, &input.head_sha);
    state.cached_builds.write().await.insert(key, info.clone());
    Ok(info)
}

#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
async fn prepare_ci_artifact(
    app: &AppHandle,
    state: &State<'_, AppState>,
    pr_number: u64,
    short_sha: &str,
    artifact_url: &str,
    cache_dir: &std::path::Path,
) -> Result<CachedBuildInfo, String> {
    let dest_dir = cache_dir
        .join("artifacts")
        .join(format!("pr-{pr_number}-{short_sha}"));
    let zip_path = cache_dir
        .join("downloads")
        .join(format!("pr-{pr_number}-{short_sha}.zip"));

    if let Ok(binaries) = locate_binaries(&dest_dir) {
        emit_log(
            app,
            LogEvent {
                source: "build".into(),
                stream: "system".into(),
                line: format!("Reusing cached CI artifact for PR #{pr_number} ({short_sha})."),
            },
        );
        emit_progress(
            app,
            ProgressPayload {
                pr_number,
                stage: "ci_artifact".into(),
                message: "Cached CI artifact ready".into(),
                percent: Some(100.0),
            },
        );
        return Ok(CachedBuildInfo {
            pr_number,
            head_sha: short_sha.to_string(),
            source: "ci_artifact".into(),
            binaries,
        });
    }

    let client = state.github_client()?;
    emit_progress(
        app,
        ProgressPayload {
            pr_number,
            stage: "ci_artifact".into(),
            message: "Downloading CI artifact...".into(),
            percent: Some(0.0),
        },
    );
    emit_log(
        app,
        LogEvent {
            source: "build".into(),
            stream: "system".into(),
            line: format!("Downloading artifact for PR #{pr_number} ({short_sha})..."),
        },
    );

    let app_for_dl = app.clone();
    client
        .download_artifact_zip(artifact_url, &zip_path, move |downloaded, total| {
            let pct = total.map(|t| {
                if t == 0 {
                    0.0
                } else {
                    (downloaded as f64 / t as f64) * 85.0
                }
            });
            let mb = downloaded as f64 / (1024.0 * 1024.0);
            let msg = if let Some(t) = total {
                format!(
                    "Downloading artifact ({mb:.1} / {:.1} MB)...",
                    t as f64 / (1024.0 * 1024.0)
                )
            } else {
                format!("Downloading artifact ({mb:.1} MB)...")
            };
            emit_progress(
                &app_for_dl,
                ProgressPayload {
                    pr_number,
                    stage: "ci_artifact".into(),
                    message: msg,
                    percent: pct,
                },
            );
        })
        .await
        .map_err(|e| e.to_string())?;

    emit_progress(
        app,
        ProgressPayload {
            pr_number,
            stage: "ci_artifact".into(),
            message: "Extracting archive...".into(),
            percent: Some(90.0),
        },
    );
    extract_artifact_zip(&zip_path, &dest_dir).map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_file(&zip_path).await;

    let binaries = locate_binaries(&dest_dir).map_err(|e| e.to_string())?;
    emit_log(
        app,
        LogEvent {
            source: "build".into(),
            stream: "system".into(),
            line: format!("CI artifact ready at {}", dest_dir.display()),
        },
    );
    emit_progress(
        app,
        ProgressPayload {
            pr_number,
            stage: "ci_artifact".into(),
            message: "CI artifact ready".into(),
            percent: Some(100.0),
        },
    );

    Ok(CachedBuildInfo {
        pr_number,
        head_sha: short_sha.to_string(),
        source: "ci_artifact".into(),
        binaries,
    })
}

#[allow(clippy::too_many_arguments)]
async fn prepare_local_build(
    app: &AppHandle,
    state: &State<'_, AppState>,
    settings: &AppSettings,
    pr_number: u64,
    head_sha: &str,
    cache_dir: &std::path::Path,
    build_target: BuildTarget,
    cancel_flag: Arc<AtomicBool>,
) -> Result<CachedBuildInfo, String> {
    let local_repo_override = if settings.local_repo_override.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(settings.local_repo_override.trim()))
    };

    let req = LocalBuildRequest {
        owner: settings.repo_owner.clone(),
        repo: settings.repo_name.clone(),
        pr_number,
        head_sha: head_sha.to_string(),
        cache_dir: cache_dir.to_path_buf(),
        local_repo_override,
        github_token: state.auth.load_token(),
        build_target,
    };

    let app_log = app.clone();
    let app_prog = app.clone();
    let binaries = prepare_local_branch_build(
        &req,
        cancel_flag,
        move |line| {
            emit_log(
                &app_log,
                LogEvent {
                    source: "build".into(),
                    stream: "stdout".into(),
                    line: line.to_string(),
                },
            );
        },
        move |msg, pct| {
            emit_progress(
                &app_prog,
                ProgressPayload {
                    pr_number,
                    stage: "local_cmake".into(),
                    message: msg.to_string(),
                    percent: pct,
                },
            );
        },
    )
    .await
    .map_err(|e| e.to_string())?;

    let source = match build_target {
        BuildTarget::ServerAndClient => "local_cmake",
        BuildTarget::ServerOnly => "local_cmake_server",
    };

    Ok(CachedBuildInfo {
        pr_number,
        head_sha: head_sha.to_string(),
        source: source.to_string(),
        binaries,
    })
}

#[tauri::command]
pub async fn cancel_prepare_build(state: State<'_, AppState>) -> Result<(), String> {
    if let Some(flag) = state.build_cancel.read().await.as_ref() {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
pub async fn clear_pr_cache(state: State<'_, AppState>) -> Result<(), String> {
    let settings = state.settings.read().await.clone();
    let cache_dir = settings.resolved_cache_dir().map_err(|e| e.to_string())?;
    for sub in ["artifacts", "downloads", "builds", "sandboxes"] {
        let dir = cache_dir.join(sub);
        if dir.exists() {
            tokio::fs::remove_dir_all(&dir)
                .await
                .map_err(|e| e.to_string())?;
        }
    }
    state.cached_builds.write().await.clear();
    Ok(())
}

// Kept separate from StartSessionInput and AppSettings so it cannot be saved or debug-printed.
#[derive(Deserialize)]
pub struct SshLogin {
    destination: String,
    ssh_port: Option<u16>,
    password: Option<String>,
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects State by value.
pub fn has_ssh_password(state: State<'_, AppState>, destination: &str, port: Option<u16>) -> bool {
    state.ssh_password.contains(destination, port)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects State by value.
pub fn forget_ssh_password(state: State<'_, AppState>) {
    state.ssh_password.forget();
}

fn log_folder(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_log_dir()
        .map(|dir| dir.join("servers"))
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects AppHandle by value.
pub fn open_server_log(app: AppHandle) -> Result<(), String> {
    let path = server_log::latest(&log_folder(&app)?)
        .ok_or("Start a server to create a log on this computer.")?;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|e| format!("Could not open {} ({e})", path.display()))
}

fn session_logger(app: AppHandle, pr: u64) -> impl Fn(LogEvent) + Send + Sync + 'static {
    let file = std::sync::OnceLock::new();
    move |event: LogEvent| {
        if event.source == "server" {
            let log = file.get_or_init(|| {
                match log_folder(&app)
                    .and_then(|dir| ServerLog::create(&dir, pr).map_err(|e| e.to_string()))
                {
                    Ok(log) => {
                        emit_log(
                            &app,
                            LogEvent {
                                source: "server".into(),
                                stream: "system".into(),
                                line: format!(
                                    "Live server log on this computer: {}",
                                    log.path.display()
                                ),
                            },
                        );
                        Some(log)
                    }
                    Err(error) => {
                        emit_log(
                            &app,
                            LogEvent {
                                source: "server".into(),
                                stream: "stderr".into(),
                                line: format!("Cannot create server log: {error}"),
                            },
                        );
                        None
                    }
                }
            });
            if let Some(log) = log
                && let Err(error) = log.append(&event)
            {
                emit_log(
                    &app,
                    LogEvent {
                        source: "server".into(),
                        stream: "stderr".into(),
                        line: format!("Server log stopped updating: {error}"),
                    },
                );
            }
        }
        emit_log(&app, event);
    }
}

#[tauri::command]
pub async fn start_test_session(
    app: AppHandle,
    state: State<'_, AppState>,
    input: StartSessionInput,
    ssh_login: Option<SshLogin>,
) -> Result<SessionSnapshot, String> {
    let settings = state.settings.read().await.clone();
    let assets_dir = PathBuf::from(settings.mohaa_assets_dir.trim());
    let cache_dir = settings.resolved_cache_dir().map_err(|e| e.to_string())?;
    let key = AppState::build_key(input.pr_number, &input.head_sha);

    let cached = {
        let existing = state.cached_builds.read().await.get(&key).cloned();
        if existing.is_some() {
            existing
        } else {
            check_cached_build(&cache_dir, input.pr_number, &input.head_sha).map(
                |(source, binaries)| CachedBuildInfo {
                    pr_number: input.pr_number,
                    head_sha: input.head_sha.clone(),
                    source,
                    binaries,
                },
            )
        }
    }
    .ok_or_else(|| {
        "Build is not prepared yet. Download the CI artifact or run Local Build first.".to_string()
    })?;

    let short_sha = if input.head_sha.len() > 8 {
        &input.head_sha[..8]
    } else {
        &input.head_sha
    };
    let sandbox_dir = cache_dir
        .join("sandboxes")
        .join(format!("pr-{}-{short_sha}", input.pr_number));

    let req = LaunchRequest {
        remote: (input.mode == LaunchMode::RemoteServerAndClient).then(|| {
            pg_core::remote::RemoteServer {
                settings: settings.remote,
                repository: format!("{}/{}", settings.repo_owner, settings.repo_name),
                sha: input.head_sha.clone(),
            }
        }),
        pr_number: input.pr_number,
        binaries: cached.binaries,
        assets_dir,
        sandbox_dir,
        target_game: input.target_game,
        mode: input.mode,
        map: input.map,
        gametype: input.gametype,
        port: input.port,
        player_name: input.player_name,
        no_sound: input.no_sound,
        start_minimized: input.start_minimized,
        extra_server_cvars: input.extra_server_cvars,
        extra_client_cvars: input.extra_client_cvars,
    };

    let on_log = session_logger(app.clone(), req.pr_number);
    if let Some(login) = ssh_login {
        if !req.remote.as_ref().is_some_and(|r| {
            r.settings.destination == login.destination
                && r.settings.ssh_port == login.ssh_port
                && r.settings.password_login
        }) {
            return Err("The SSH destination changed. Enter the password again.".into());
        }
        let credentials = pg_core::password_ssh::PasswordLogin {
            cache: state.ssh_password.clone(),
            password: login
                .password
                .or_else(|| state.ssh_password.get(&login.destination, login.ssh_port))
                .ok_or("Enter the SSH password again.")?,
            confirm: Box::new(move |prompt| {
                app.dialog()
                    .message(prompt)
                    .title("Verify SSH server")
                    .kind(tauri_plugin_dialog::MessageDialogKind::Warning)
                    .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom(
                        "Trust server".into(),
                        "Cancel".into(),
                    ))
                    .blocking_show()
            }),
        };
        state
            .session
            .start_with_password(req, on_log, credentials)
            .await
    } else {
        state.session.start_session(req, on_log).await
    }
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn launch_extra_client(
    app: AppHandle,
    state: State<'_, AppState>,
    name_suffix: Option<String>,
) -> Result<SessionSnapshot, String> {
    let app_log = app.clone();
    state
        .session
        .launch_extra_client(name_suffix.as_deref().unwrap_or(""), move |event| {
            emit_log(&app_log, event);
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn stop_test_session(state: State<'_, AppState>) -> Result<SessionSnapshot, String> {
    state.session.stop_session().await;
    Ok(state.session.status().await)
}

#[tauri::command]
pub async fn send_server_command(
    state: State<'_, AppState>,
    command: String,
) -> Result<(), String> {
    state
        .session
        .send_server_command(&command)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_session_status(state: State<'_, AppState>) -> Result<SessionSnapshot, String> {
    Ok(state.session.status().await)
}

#[tauri::command]
pub async fn submit_pr_report(
    state: State<'_, AppState>,
    input: SubmitReportInput,
) -> Result<SubmittedReport, String> {
    let settings = state.settings.read().await.clone();
    let client = state.github_client()?;
    let viewer = client.get_viewer().await.map_err(|e| e.to_string())?;
    let host = current_host_platform();

    let meta = TestReportMetadata {
        status: input.verdict,
        sha: input.head_sha.clone(),
        os: host.os,
        arch: host.arch,
        game: input.game,
        map: input.map,
        build_source: input.build_source,
        mode: input.mode,
    };

    let body = format_report_markdown(&meta, &input.notes, input.log_excerpt.as_deref());

    client
        .submit_test_report(
            &settings.repo_owner,
            &settings.repo_name,
            input.pr_number,
            &input.pr_author,
            &viewer.login,
            &input.head_sha,
            input.verdict,
            &body,
        )
        .await
        .map_err(|e| e.to_string())
}
