// SPDX-License-Identifier: GPL-3.0-only

//! Live end-to-end verification tests (ignored by default so CI stays offline).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pg_core::artifacts::{current_host_platform, locate_binaries};
use pg_core::auth::import_gh_cli_token;
use pg_core::config::TargetGame;
use pg_core::github::GitHubClient;
use pg_core::local_build::{BuildTarget, LocalBuildRequest, prepare_local_branch_build};
use pg_core::runner::{LaunchMode, LaunchRequest, SessionManager};
use std::sync::atomic::AtomicBool;
use tempfile::tempdir;

#[tokio::test]
#[ignore = "requires live GitHub auth via gh CLI and network access"]
async fn live_github_pr_list_and_detail() {
    let token = import_gh_cli_token().expect("gh auth token required for live test");
    let client = GitHubClient::new(Some(token)).expect("github client");
    let host = current_host_platform();

    let viewer = client.get_viewer().await.expect("viewer");
    println!("Live viewer: @{}", viewer.login);

    let prs = client
        .list_pull_requests("MOHCentral", "openmohaa", "open", 1)
        .await
        .expect("list open PRs");
    assert!(!prs.is_empty(), "expected at least one open PR");
    println!(
        "Loaded {} open PRs; first is #{} ({})",
        prs.len(),
        prs[0].number,
        prs[0].head_ref
    );

    let detail = client
        .get_pull_request_detail("MOHCentral", "openmohaa", prs[0].number, &host)
        .await
        .expect("PR detail");
    println!(
        "PR #{} detail: {} changed files, CI state={}, {} reports",
        detail.summary.number,
        detail.changed_files.len(),
        detail.ci.state,
        detail.reports.len()
    );

    // Check artifact matching on a known commit that has a completed Builds run.
    let artifact_check = client
        .get_pull_request_detail("MOHCentral", "openmohaa", 278, &host)
        .await
        .expect("PR #278 detail");
    println!(
        "PR #278 CI state: {} ({})",
        artifact_check.ci.state, artifact_check.ci.message
    );
}

#[tokio::test]
#[ignore = "launches real OpenMoHAA binaries minimized with no sound"]
async fn live_openmohaa_server_and_client_minimized_no_sound() {
    let release_dir = PathBuf::from("/Users/laurensdepaepe/priv/openmohaa/build/Release");
    let assets_dir = PathBuf::from("/Users/laurensdepaepe/Library/Application Support/openmohaa");
    assert!(release_dir.is_dir(), "Release build dir missing");
    assert!(assets_dir.join("main").is_dir(), "MOHAA assets dir missing");

    let binaries = locate_binaries(&release_dir).expect("locate local OpenMoHAA binaries");
    println!("Server bin: {}", binaries.server_bin.display());
    println!(
        "Client bin: {}",
        binaries
            .client_bin
            .as_ref()
            .expect("full build should include client bin")
            .display()
    );
    println!("Lib dir: {}", binaries.lib_dir.display());

    let sandbox = tempdir().expect("sandbox tempdir");
    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();

    let manager = SessionManager::new();
    let req = LaunchRequest {
        remote: None,
        pr_number: 999,
        binaries,
        assets_dir,
        sandbox_dir: sandbox.path().to_path_buf(),
        target_game: TargetGame::Base,
        mode: LaunchMode::ServerAndClient,
        map: "dm/mohdm1".into(),
        gametype: 1,
        port: None,
        player_name: "PG_LiveTest".into(),
        no_sound: true,
        start_minimized: true,
        extra_server_cvars: String::new(),
        extra_client_cvars: String::new(),
    };

    let snap = manager
        .start_session(req, move |ev| {
            let line = format!("[{}:{}] {}", ev.source, ev.stream, ev.line);
            if line.len() <= 240 {
                let _ = std::io::Write::write_all(&mut std::io::stdout(), line.as_bytes());
                let _ = std::io::Write::write_all(&mut std::io::stdout(), b"\n");
            }
            if let Ok(mut guard) = logs_cb.lock() {
                guard.push(line);
            }
        })
        .await
        .expect("start minimized/muted session");

    println!("Initial snapshot: {snap:?}");
    assert!(snap.active, "session should be active");
    assert!(snap.server_running, "server should be running");
    assert!(snap.no_sound, "no_sound must be true");
    assert!(snap.start_minimized, "start_minimized must be true");

    // Allow client a few seconds to initialize video (minimized), disable sound, and connect locally.
    tokio::time::sleep(Duration::from_secs(7)).await;

    let _ = manager.send_server_command("status").await;
    tokio::time::sleep(Duration::from_secs(2)).await;

    let mid_snap = manager.status().await;
    println!("Mid-run snapshot: {mid_snap:?}");
    assert!(
        mid_snap.server_ready,
        "server_ready should flip true from stderr ready line"
    );
    assert_eq!(
        mid_snap.client_count, 1,
        "client should stay alive connected to server"
    );

    manager.stop_session().await;
    let end_snap = manager.status().await;
    assert!(!end_snap.active, "session should be stopped cleanly");

    let captured = logs.lock().expect("logs lock").join("\n");
    assert!(
        captured.contains("Server Initialization Complete"),
        "expected server initialization complete in logs"
    );
    assert!(
        captured.contains("PG_LiveTest has entered the battle"),
        "expected client to connect and enter the match"
    );
    assert!(
        !captured.contains("when soundsystem hasn't started"),
        "client should not crash from disabled sound system"
    );
}

#[tokio::test]
#[ignore = "compiles OpenMoHAA PR #289 locally; run under stripped PATH to simulate Finder launch"]
async fn live_local_build_pr_289_with_stripped_path() {
    let cache = tempdir().expect("cache tempdir");
    let local_repo = PathBuf::from("/Users/laurensdepaepe/openmohaa");
    let override_opt = if local_repo.is_dir() {
        Some(local_repo.clone())
    } else {
        None
    };

    let req = LocalBuildRequest {
        owner: "MOHCentral".into(),
        repo: "openmohaa".into(),
        pr_number: 289,
        head_sha: "0d3f0ab7f3cfba40cd6a48a07a74ae619ac022b9".into(),
        cache_dir: cache.path().to_path_buf(),
        local_repo_override: override_opt,
        github_token: None,
        build_target: BuildTarget::ServerAndClient,
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let bins = prepare_local_branch_build(
        &req,
        cancel,
        |line| {
            if line.contains("error:")
                || line.contains("fatal error:")
                || line.starts_with("-- ")
                || line.starts_with("ninja:")
                || line.starts_with('[')
            {
                let _ = std::io::Write::write_all(&mut std::io::stdout(), line.as_bytes());
                let _ = std::io::Write::write_all(&mut std::io::stdout(), b"\n");
            }
        },
        |msg, pct| {
            println!("[PROGRESS {pct:?}] {msg}");
        },
    )
    .await
    .expect("local build of PR #289 should succeed under stripped PATH");

    println!("Built server: {}", bins.server_bin.display());
    let client_bin = bins.client_bin.expect("full build should produce client");
    println!("Built client: {}", client_bin.display());
    assert!(bins.server_bin.is_file());
    assert!(client_bin.is_file());

    // Prune the temporary worktree registration from the local override repo.
    if local_repo.is_dir() {
        let _ = std::process::Command::new("/opt/homebrew/bin/git")
            .current_dir(&local_repo)
            .args([
                "worktree",
                "remove",
                "--force",
                &cache.path().join("checkouts/pr-289").to_string_lossy(),
            ])
            .status();
        let _ = std::process::Command::new("/opt/homebrew/bin/git")
            .current_dir(&local_repo)
            .args(["worktree", "prune"])
            .status();
    }
}

#[tokio::test]
#[ignore = "compiles OpenMoHAA PR #289 server-only and verifies headless omohaaded startup"]
#[allow(clippy::too_many_lines)]
async fn live_local_server_only_build_pr_289() {
    let cache = tempdir().expect("cache tempdir");
    let local_repo = PathBuf::from("/Users/laurensdepaepe/openmohaa");
    let override_opt = if local_repo.is_dir() {
        Some(local_repo.clone())
    } else {
        None
    };

    let req = LocalBuildRequest {
        owner: "MOHCentral".into(),
        repo: "openmohaa".into(),
        pr_number: 289,
        head_sha: "0d3f0ab7f3cfba40cd6a48a07a74ae619ac022b9".into(),
        cache_dir: cache.path().to_path_buf(),
        local_repo_override: override_opt,
        github_token: None,
        build_target: BuildTarget::ServerOnly,
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let bins = prepare_local_branch_build(
        &req,
        cancel,
        |line| {
            if line.contains("error:")
                || line.contains("fatal error:")
                || line.contains("CMake Error")
                || line.starts_with("-- ")
                || line.starts_with("ninja:")
            {
                let _ = std::io::Write::write_all(&mut std::io::stdout(), line.as_bytes());
                let _ = std::io::Write::write_all(&mut std::io::stdout(), b"\n");
            }
        },
        |msg, pct| {
            println!("[PROGRESS {pct:?}] {msg}");
        },
    )
    .await
    .expect("server-only build of PR #289 should succeed");

    println!("Built server-only binary: {}", bins.server_bin.display());
    assert!(bins.server_bin.is_file());
    assert!(
        bins.client_bin.is_none(),
        "server-only build must not produce a client binary"
    );

    let assets_dir = PathBuf::from("/Users/laurensdepaepe/Library/Application Support/openmohaa");
    if assets_dir.join("main").is_dir() {
        let sandbox = tempdir().expect("sandbox tempdir");
        let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs_cb = logs.clone();

        let manager = SessionManager::new();
        let launch = LaunchRequest {
            remote: None,
            pr_number: 289,
            binaries: bins,
            assets_dir,
            sandbox_dir: sandbox.path().to_path_buf(),
            target_game: TargetGame::Base,
            mode: LaunchMode::ServerOnly,
            map: "dm/mohdm1".into(),
            gametype: 1,
            port: None,
            player_name: "PG_ServerOnlyTest".into(),
            no_sound: true,
            start_minimized: true,
            extra_server_cvars: String::new(),
            extra_client_cvars: String::new(),
        };

        manager
            .start_session(launch, move |ev| {
                let line = format!("[{}:{}] {}", ev.source, ev.stream, ev.line);
                if let Ok(mut guard) = logs_cb.lock() {
                    guard.push(line);
                }
            })
            .await
            .expect("start server-only session");

        let mut ready = false;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let snap = manager.status().await;
            if snap.server_ready {
                ready = true;
                break;
            }
        }
        manager.stop_session().await;

        let captured = logs.lock().expect("logs lock").join("\n");
        assert!(
            ready || captured.contains("Server Initialization Complete"),
            "expected server-only omohaaded to finish initializing; logs:\n{captured}"
        );
    }

    if local_repo.is_dir() {
        let _ = std::process::Command::new("/opt/homebrew/bin/git")
            .current_dir(&local_repo)
            .args([
                "worktree",
                "remove",
                "--force",
                &cache.path().join("checkouts/pr-289").to_string_lossy(),
            ])
            .status();
        let _ = std::process::Command::new("/opt/homebrew/bin/git")
            .current_dir(&local_repo)
            .args(["worktree", "prune"])
            .status();
    }
}

#[tokio::test]
#[ignore = "launches real OpenMoHAA omohaaded headless and tests UDP RCON status/cvar replies"]
async fn live_openmohaa_rcon_console_command() {
    let release_dir = PathBuf::from("/Users/laurensdepaepe/priv/openmohaa/build/Release");
    let assets_dir = PathBuf::from("/Users/laurensdepaepe/Library/Application Support/openmohaa");
    assert!(release_dir.is_dir(), "Release build dir missing");
    assert!(assets_dir.join("main").is_dir(), "MOHAA assets dir missing");

    let binaries = locate_binaries(&release_dir).expect("locate local OpenMoHAA binaries");
    let sandbox = tempdir().expect("sandbox tempdir");
    let manager = SessionManager::new();
    let req = LaunchRequest {
        remote: None,
        pr_number: 289,
        binaries,
        assets_dir,
        sandbox_dir: sandbox.path().to_path_buf(),
        target_game: TargetGame::Base,
        mode: LaunchMode::ServerOnly,
        map: "dm/mohdm1".into(),
        gametype: 1,
        port: None,
        player_name: "PG_RconTest".into(),
        no_sound: true,
        start_minimized: true,
        extra_server_cvars: "+set rconPassword pg_live_test_pass".into(),
        extra_client_cvars: String::new(),
    };

    let initial = manager
        .start_session(req, |_| {})
        .await
        .expect("start server-only session for RCON test");
    let port = initial.port.expect("assigned UDP port");

    let mut ready = false;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if manager.status().await.server_ready {
            ready = true;
            break;
        }
    }
    assert!(
        ready,
        "omohaaded should reach Server Initialization Complete"
    );

    let status_lines = pg_core::runner::send_rcon_command(port, "pg_live_test_pass", "status")
        .await
        .expect("send RCON status");
    let status_joined = status_lines.join("\n");
    println!("RCON status:\n{status_joined}");
    assert!(
        status_joined.contains("map: dm/mohdm1"),
        "expected map: dm/mohdm1 in RCON status reply, got:\n{status_joined}"
    );

    let host_lines = pg_core::runner::send_rcon_command(port, "pg_live_test_pass", "sv_hostname")
        .await
        .expect("send RCON sv_hostname");
    let host_joined = host_lines.join("\n");
    println!("RCON sv_hostname:\n{host_joined}");
    assert!(
        host_joined.contains("Proving Ground"),
        "expected Proving Ground in RCON sv_hostname reply, got:\n{host_joined}"
    );

    manager.stop_session().await;
    assert!(
        !manager.status().await.active,
        "session should stop cleanly"
    );
}

#[tokio::test]
#[ignore = "requires an explicitly configured Linux SSH test host and matching local game client"]
async fn live_remote_client() {
    use pg_core::remote::{RemoteServer, RemoteSettings};
    let read = |key| std::env::var(key).expect(key);
    let password_file = std::env::var_os("PG_SSH_TEST_PASSWORD_FILE");
    let client = PathBuf::from(read("PG_SSH_TEST_CLIENT"));
    let dir = client.parent().unwrap().to_path_buf();
    let sandbox = tempdir().unwrap();
    let manager = SessionManager::new();
    let req = LaunchRequest {
        remote: Some(RemoteServer {
            settings: RemoteSettings {
                storage: pg_core::remote::ServerStorage::Sandbox,
                password_login: password_file.is_some(),
                destination: read("PG_SSH_TEST_TARGET"),
                game_host: read("PG_SSH_TEST_HOST"),
                assets_dir: read("PG_SSH_TEST_ASSETS"),
                ssh_port: std::env::var("PG_SSH_TEST_SSH_PORT")
                    .ok()
                    .map(|s| s.parse().unwrap()),
            },
            repository: "MOHCentral/openmohaa".into(),
            sha: read("PG_SSH_TEST_SHA"),
        }),
        pr_number: read("PG_SSH_TEST_PR").parse().unwrap(),
        binaries: pg_core::artifacts::LocatedBinaries {
            server_bin: dir.join("no-local-server"),
            client_bin: Some(client),
            lib_dir: dir.clone(),
            root_dir: dir,
        },
        assets_dir: read("PG_SSH_TEST_LOCAL_ASSETS").into(),
        sandbox_dir: sandbox.path().to_path_buf(),
        target_game: TargetGame::Base,
        mode: LaunchMode::RemoteServerAndClient,
        map: "dm/mohdm1".into(),
        gametype: 1,
        port: Some(read("PG_SSH_TEST_PORT").parse().unwrap()),
        player_name: "PG_RemoteTest".into(),
        no_sound: true,
        start_minimized: true,
        extra_server_cvars: String::new(),
        extra_client_cvars: String::new(),
    };
    let logs = Arc::new(Mutex::new(Vec::new()));
    let output = logs.clone();
    let on_log = move |ev: pg_core::runner::LogEvent| {
        eprintln!("[{}] {}", ev.source, ev.line);
        if ev.source == "server" {
            output.lock().unwrap().push(ev.line);
        }
    };
    let snap = if let Some(path) = password_file {
        let fingerprint = read("PG_SSH_TEST_FINGERPRINT");
        let login = pg_core::password_ssh::PasswordLogin {
            cache: pg_core::password_ssh::PasswordCache::default(),
            password: std::fs::read_to_string(path)
                .unwrap()
                .trim_end_matches(['\r', '\n'])
                .into(),
            confirm: Box::new(move |prompt| prompt.lines().any(|line| line == fingerprint)),
        };
        manager.start_with_password(req, on_log, login).await
    } else {
        manager.start_session(req, on_log).await
    }
    .unwrap();
    let entered = || {
        logs.lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("PG_RemoteTest has entered the battle"))
    };
    for _ in 0..120 {
        if entered() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let status = manager.send_server_command("status").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    manager.stop_session().await;
    assert!(!manager.status().await.active);
    assert!(snap.server_ready && snap.client_count == 1);
    status.unwrap();
    assert!(
        logs.lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("map: dm/mohdm1"))
    );
    assert!(entered());
    assert!(
        logs.lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("Server Shutdown (Server quit)"))
    );
}
