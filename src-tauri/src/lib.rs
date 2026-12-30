// SPDX-License-Identifier: GPL-3.0-only

//! Tauri v2 application setup and command registration.

mod commands;
mod server_log;

use commands::AppState;
use tauri::Manager;

fn should_start_minimized() -> bool {
    if std::env::args().any(|arg| arg == "--minimized") {
        return true;
    }
    matches!(
        std::env::var("PROVING_GROUND_START_MINIMIZED").as_deref(),
        Ok("1" | "true" | "TRUE" | "yes")
    )
}

/// Launches the Tauri v2 desktop application.
///
/// # Panics
/// Panics if Tauri fails to initialize the application context or window.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();

    let app_state = AppState::new();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(app_state)
        .setup(|app| {
            if should_start_minimized()
                && let Some(window) = app.get_webview_window("main")
            {
                let _ = window.minimize();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_bootstrap,
            commands::save_settings,
            commands::detect_assets_path,
            commands::inspect_assets_path,
            commands::auth_start_device_flow,
            commands::auth_poll_device_flow,
            commands::auth_login_with_pat,
            commands::auth_import_gh_cli,
            commands::auth_logout,
            commands::list_prs,
            commands::get_pr_detail,
            commands::prepare_pr_build,
            commands::export_linux_server,
            commands::cancel_prepare_build,
            commands::clear_pr_cache,
            commands::has_ssh_password,
            commands::forget_ssh_password,
            commands::start_test_session,
            commands::launch_extra_client,
            commands::open_server_log,
            commands::stop_test_session,
            commands::send_server_command,
            commands::get_session_status,
            commands::submit_pr_report,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Proving Ground")
        .run(|app_handle, event| {
            if matches!(
                event,
                tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }
            ) {
                let state = app_handle.state::<AppState>();
                state.ssh_password.forget();
                state.session.stop_session_blocking();
            }
        });
}
