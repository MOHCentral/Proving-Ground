// SPDX-License-Identifier: GPL-3.0-only

import { useCallback, useEffect, useRef, useState } from "react";
import {
  cancelPrepareBuild,
  exportLinuxServer,
  getAppBootstrap,
  getPrDetail,
  getSessionStatus,
  isTauriRuntime,
  launchExtraClient,
  listPrs,
  listenLogEvents,
  listenProgressEvents,
  openExternalUrl,
  preparePrBuild,
  saveSettings,
  sendServerCommand,
  startTestSession,
  stopTestSession,
  submitPrReport,
} from "./api/client";
import { ConsoleDrawer } from "./components/ConsoleDrawer";
import { GitHubAuthModal } from "./components/GitHubAuthModal";
import { LaunchDeck, type LaunchConfigState } from "./components/LaunchDeck";
import { PrDetailPanel, type DetailTab } from "./components/PrDetailPanel";
import { PrListSidebar } from "./components/PrListSidebar";
import { SettingsModal } from "./components/SettingsModal";
import { TopBar } from "./components/TopBar";
import { formatRelativeDate, formatShortSha } from "./lib/markdown";
import {
  LAUNCH_MODE_OPTIONS,
  TARGET_GAME_OPTIONS,
  type AppSettings,
  type AssetsInspection,
  type AuthenticatedUser,
  type CachedBuildInfo,
  type HostPlatform,
  type LogEvent,
  type PrDetail,
  type PrSummary,
  type ProgressPayload,
  type SessionSnapshot,
  type SubmittedReport,
  type TestVerdict,
} from "./types";

const DEFAULT_SETTINGS: AppSettings = {
  remote: { destination: "", ssh_port: null, game_host: "", assets_dir: "" },
  repo_owner: "MOHCentral",
  repo_name: "openmohaa",
  mohaa_assets_dir: "",
  cache_dir: "",
  local_repo_override: "",
  github_client_id: "",
  theme: "dark",
  default_target_game: "base",
  default_map: "dm/mohdm1",
  default_gametype: 1,
  default_no_sound: false,
  default_start_minimized: false,
  default_server_only_build: false,
  extra_server_cvars: "",
  extra_client_cvars: "",
};

const EMPTY_SESSION: SessionSnapshot = {
  active: false,
  pr_number: null,
  port: null,
  map: null,
  mode: null,
  server_running: false,
  server_ready: false,
  server_pid: null,
  client_count: 0,
  client_pids: [],
  no_sound: false,
  start_minimized: false,
};

const DEFAULT_HOST: HostPlatform = {
  os: "unknown",
  arch: "unknown",
  preferred_artifacts: [],
};

export function App() {
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [host, setHost] = useState<HostPlatform>(DEFAULT_HOST);
  const [user, setUser] = useState<AuthenticatedUser | null>(null);
  const [assets, setAssets] = useState<AssetsInspection | null>(null);
  const [ghCliAvailable, setGhCliAvailable] = useState(false);
  const [oauthConfigured, setOauthConfigured] = useState(false);
  const [session, setSession] = useState<SessionSnapshot>(EMPTY_SESSION);
  const [bootError, setBootError] = useState<string | null>(null);

  const [prs, setPrs] = useState<PrSummary[]>([]);
  const [prsLoading, setPrsLoading] = useState(false);
  const [prsError, setPrsError] = useState<string | null>(null);
  const [prState, setPrState] = useState<"open" | "closed" | "all">("open");
  const [search, setSearch] = useState("");
  const [hideDrafts, setHideDrafts] = useState(false);
  const [selectedPrNumber, setSelectedPrNumber] = useState<number | null>(null);

  const [prDetail, setPrDetail] = useState<PrDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [cachedBuild, setCachedBuild] = useState<CachedBuildInfo | null>(null);
  const [activeTab, setActiveTab] = useState<DetailTab>("description");

  const [preparing, setPreparing] = useState(false);
  const [progress, setProgress] = useState<ProgressPayload | null>(null);
  const [prepareError, setPrepareError] = useState<string | null>(null);
  const [linuxArchive, setLinuxArchive] = useState<{ sha: string; path: string } | null>(null);
  const [stopping, setStopping] = useState(false);
  const sessionGuard = useRef({ stopping: false });
  const [launching, setLaunching] = useState(false);
  const [launchError, setLaunchError] = useState<string | null>(null);

  const [logs, setLogs] = useState<LogEvent[]>([]);
  const [remoteLaunch, setRemoteLaunch] = useState(0);
  const [hasRemoteLogs, setHasRemoteLogs] = useState(false);
  const [mobileDrawerOpen, setMobileDrawerOpen] = useState(false);
  const [authModalOpen, setAuthModalOpen] = useState(false);
  const [settingsModalOpen, setSettingsModalOpen] = useState(false);

  const [launchConfig, setLaunchConfig] = useState<LaunchConfigState>({
    remote: DEFAULT_SETTINGS.remote,
    targetGame: "base",
    mode: "server_and_client",
    buildTarget: "server_and_client",
    map: "dm/mohdm1",
    gametype: 1,
    port: "12203",
    playerName: "Tester",
    noSound: false,
    startMinimized: false,
  });

  // Sync theme attribute on root element.
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", settings.theme);
  }, [settings.theme]);

  // Close mobile drawer on Escape.
  useEffect(() => {
    if (!mobileDrawerOpen) {
      return;
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setMobileDrawerOpen(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [mobileDrawerOpen]);

  const loadPrQueue = useCallback(async (stateFilter: "open" | "closed" | "all") => {
    setPrsLoading(true);
    setPrsError(null);
    try {
      const items = await listPrs(stateFilter, 1);
      setPrs(items);
    } catch (err) {
      setPrsError(err instanceof Error ? err.message : String(err));
    } finally {
      setPrsLoading(false);
    }
  }, []);

  const loadPrDetail = useCallback(async (prNumber: number) => {
    setDetailLoading(true);
    setDetailError(null);
    setPrepareError(null);
    setLaunchError(null);
    try {
      const [detail, cached] = await getPrDetail(prNumber);
      setPrDetail(detail);
      setCachedBuild(cached);
      if (cached && cached.binaries.client_bin === null) {
        setLaunchConfig((prev) => prev.mode === "remote_server_and_client" ? prev : { ...prev, mode: "server_only" });
      }
    } catch (err) {
      setDetailError(err instanceof Error ? err.message : String(err));
    } finally {
      setDetailLoading(false);
    }
  }, []);

  // Bootstrap desktop app state and subscribe to streamed backend events.
  useEffect(() => {
    let mounted = true;
    let unlistenLogs: (() => void) | undefined;
    let unlistenProgress: (() => void) | undefined;

    if (!isTauriRuntime()) {
      setBootError(
        "Running in browser mode without Tauri IPC. Launch Proving Ground via the desktop app to browse live PRs, prepare builds, and run OpenMoHAA.",
      );
      return () => {};
    }

    void (async () => {
      try {
        const boot = await getAppBootstrap();
        if (!mounted) {
          return;
        }
        setSettings(boot.settings);
        setHost(boot.host);
        setUser(boot.auth_user);
        setAssets(boot.assets);
        setSession(boot.session);
        setGhCliAvailable(boot.gh_cli_available);
        setOauthConfigured(boot.oauth_client_id_configured);
        setLaunchConfig((prev) => ({
          ...prev,
          remote: boot.settings.remote,
          targetGame: boot.settings.default_target_game,
          buildTarget: boot.settings.default_server_only_build ? "server_only" : "server_and_client",
          map: boot.settings.default_map || prev.map,
          gametype: boot.settings.default_gametype,
          playerName: boot.auth_user?.login || prev.playerName,
          noSound: boot.settings.default_no_sound,
          startMinimized: boot.settings.default_start_minimized,
        }));
        await loadPrQueue("open");
      } catch (err) {
        if (mounted) {
          setBootError(err instanceof Error ? err.message : String(err));
        }
      }
    })();

    void listenLogEvents((ev) => {
      setLogs((prev) => {
        const next = prev.length >= 1500 ? prev.slice(prev.length - 1200) : prev;
        return [...next, ev];
      });
    }).then((fn) => {
      unlistenLogs = fn;
    });

    void listenProgressEvents((ev) => {
      setProgress(ev);
    }).then((fn) => {
      unlistenProgress = fn;
    });

    const pollTimer = window.setInterval(() => {
      if (isTauriRuntime()) {
        const epoch = sessionGuard.current;
        if (epoch.stopping) return;
        void getSessionStatus()
          .then((snap) => {
            if (mounted && epoch === sessionGuard.current) {
              setSession(snap);
            }
          })
          .catch(() => {});
      }
    }, 1500);

    return () => {
      mounted = false;
      window.clearInterval(pollTimer);
      unlistenLogs?.();
      unlistenProgress?.();
    };
  }, [loadPrQueue]);

  const handleToggleTheme = async () => {
    const nextTheme = settings.theme === "dark" ? "light" : "dark";
    const nextSettings: AppSettings = { ...settings, theme: nextTheme };
    setSettings(nextSettings);
    if (isTauriRuntime()) {
      try {
        await saveSettings(nextSettings);
      } catch {
        // Keep the UI theme toggled even if saving fails transiently.
      }
    }
  };

  const handleSelectPr = (pr: PrSummary) => {
    setSelectedPrNumber(pr.number);
    setActiveTab("description");
    setMobileDrawerOpen(false);
    void loadPrDetail(pr.number);
  };

  const handleChangePrState = (state: "open" | "closed" | "all") => {
    setPrState(state);
    void loadPrQueue(state);
  };

  const handlePrepare = async (source: "ci_artifact" | "local_cmake") => {
    if (!prDetail) {
      return;
    }
    setPreparing(true);
    setPrepareError(null);
    setProgress({
      pr_number: prDetail.summary.number,
      stage: source,
      message: source === "ci_artifact" ? "Starting CI download..." : "Starting local build...",
      percent: 5,
    });
    try {
      const info = await preparePrBuild({
        pr_number: prDetail.summary.number,
        head_sha: prDetail.summary.head_sha,
        source,
        artifact_url:
          source === "ci_artifact" ? prDetail.ci.matching_artifact?.archive_download_url ?? null : null,
        build_target: source === "local_cmake" ? launchConfig.buildTarget : undefined,
      });
      setCachedBuild(info);
      if (info.binaries.client_bin === null) {
        setLaunchConfig((prev) => prev.mode === "remote_server_and_client" ? prev : { ...prev, mode: "server_only" });
      }
    } catch (err) {
      setPrepareError(err instanceof Error ? err.message : String(err));
    } finally {
      setPreparing(false);
    }
  };

  const handleLinuxExport = async () => {
    if (!prDetail || preparing) return;
    const { number, head_sha } = prDetail.summary;
    setPreparing(true);
    setPrepareError(null);
    setLinuxArchive(null);
    setProgress({
      pr_number: number,
      stage: "linux_export",
      message: `PR #${number} · Starting Linux server export with Docker…`,
      percent: 5,
    });
    try {
      const path = await exportLinuxServer(number, head_sha);
      if (path) setLinuxArchive({ sha: head_sha, path });
    } catch (err) {
      setPrepareError(err instanceof Error ? err.message : String(err));
    } finally {
      setPreparing(false);
    }
  };

  const handleLaunch = async (password?: string | null) => {
    if (!prDetail) {
      return;
    }
    const epoch = { stopping: false };
    sessionGuard.current = epoch;
    setLaunching(true);
    setLaunchError(null);
    try {
      const parsedPort = launchConfig.port.trim() ? Number(launchConfig.port.trim()) : null;
      if (launchConfig.mode === "remote_server_and_client") {
        const profile = launchConfig.remote;
        const next = {
          ...settings,
          remote: {
            ...profile,
            destination: profile.destination.trim(),
            game_host: profile.game_host.trim(),
            assets_dir: profile.assets_dir.trim(),
          },
        };
        await saveSettings(next);
        setSettings(next);
        setHasRemoteLogs(true);
        setRemoteLaunch((n) => n + 1);
      }
      const snap = await startTestSession({
        pr_number: prDetail.summary.number,
        head_sha: prDetail.summary.head_sha,
        target_game: launchConfig.targetGame,
        mode: launchConfig.mode,
        map: launchConfig.map.trim() || "dm/mohdm1",
        gametype: launchConfig.gametype,
        port: parsedPort && Number.isFinite(parsedPort) ? parsedPort : null,
        player_name: launchConfig.playerName.trim() || "Tester",
        no_sound: launchConfig.noSound,
        start_minimized: launchConfig.startMinimized,
        extra_server_cvars: settings.extra_server_cvars,
        extra_client_cvars: settings.extra_client_cvars,
      }, password === undefined ? undefined : {
        destination: launchConfig.remote.destination.trim(),
        ssh_port: launchConfig.remote.ssh_port,
        password,
      });
      if (epoch === sessionGuard.current) setSession(snap);
    } catch (err) {
      if (epoch === sessionGuard.current) setLaunchError(err instanceof Error ? err.message : String(err));
    } finally {
      setLaunching(false);
    }
  };

  const handleLaunchExtraClient = async () => {
    const epoch = sessionGuard.current;
    setLaunchError(null);
    try {
      const snap = await launchExtraClient();
      if (epoch === sessionGuard.current) setSession(snap);
    } catch (err) {
      if (epoch === sessionGuard.current) setLaunchError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleStopSession = async () => {
    // Discard pending polls and launch results while the old session shuts down.
    if (sessionGuard.current.stopping) return;
    sessionGuard.current = { stopping: true };
    setStopping(true);
    setLaunchError(null);
    try {
      setSession(await stopTestSession());
    } catch (err) {
      setLaunchError(err instanceof Error ? err.message : String(err));
    } finally {
      sessionGuard.current = { stopping: false };
      setStopping(false);
    }
  };

  const handleSaveSettings = async (next: AppSettings) => {
    const repoChanged =
      next.repo_owner !== settings.repo_owner || next.repo_name !== settings.repo_name;
    const inspection = await saveSettings(next);
    setSettings(next);
    setAssets(inspection);
    setOauthConfigured(next.github_client_id.trim().length > 0);
    setLaunchConfig((prev) => ({
      ...prev,
      targetGame: next.default_target_game,
      buildTarget: next.default_server_only_build ? "server_only" : "server_and_client",
      map: next.default_map || prev.map,
      gametype: next.default_gametype,
      noSound: next.default_no_sound,
      startMinimized: next.default_start_minimized,
    }));
    if (repoChanged) {
      setSelectedPrNumber(null);
      setPrDetail(null);
      setCachedBuild(null);
      void loadPrQueue(prState);
    }
  };

  const handleSubmitReport = async (input: {
    verdict: TestVerdict;
    notes: string;
    includeLogExcerpt: boolean;
  }): Promise<SubmittedReport> => {
    if (!prDetail) {
      throw new Error("Select a pull request first.");
    }
    const gameLabel =
      TARGET_GAME_OPTIONS.find((g) => g.value === launchConfig.targetGame)?.label ??
      launchConfig.targetGame;
    const modeLabel =
      LAUNCH_MODE_OPTIONS.find((m) => m.value === launchConfig.mode)?.label ?? launchConfig.mode;
    const logExcerpt = input.includeLogExcerpt && !hasRemoteLogs
      ? logs
          .slice(-40)
          .map((l) => `[${l.source}] ${l.line}`)
          .join("\n")
      : null;

    const result = await submitPrReport({
      pr_number: prDetail.summary.number,
      pr_author: prDetail.summary.author_login,
      head_sha: prDetail.summary.head_sha,
      verdict: input.verdict,
      game: gameLabel,
      map: launchConfig.map.trim() || "dm/mohdm1",
      mode: modeLabel,
      build_source: cachedBuild?.source ?? "unknown",
      notes: input.notes,
      log_excerpt: logExcerpt,
    });

    // Reload PR detail so the new report appears immediately in the Test reports tab.
    void loadPrDetail(prDetail.summary.number);
    return result;
  };

  return (
    <div className="app-shell">
      <TopBar
        repoLabel={`${settings.repo_owner}/${settings.repo_name}`}
        theme={settings.theme}
        assets={assets}
        user={user}
        mobileDrawerOpen={mobileDrawerOpen}
        onToggleMobileDrawer={() => setMobileDrawerOpen((prev) => !prev)}
        onToggleTheme={() => void handleToggleTheme()}
        onOpenAuth={() => setAuthModalOpen(true)}
        onOpenSettings={() => setSettingsModalOpen(true)}
      />

      <div className="workspace">
        <PrListSidebar
          prs={prs}
          loading={prsLoading}
          error={prsError}
          prState={prState}
          search={search}
          hideDrafts={hideDrafts}
          selectedPrNumber={selectedPrNumber}
          mobileOpen={mobileDrawerOpen}
          onChangeState={handleChangePrState}
          onChangeSearch={setSearch}
          onToggleHideDrafts={() => setHideDrafts((prev) => !prev)}
          onRefresh={() => void loadPrQueue(prState)}
          onSelectPr={handleSelectPr}
          onCloseMobile={() => setMobileDrawerOpen(false)}
        />

        <div className="main-column">
          <main className="main-scroll">
            {bootError && (
              <div className="notice notice-warn" role="alert">
                <span>{bootError}</span>
              </div>
            )}

            {!selectedPrNumber ? (
              <div className="state-box">
                <h1 className="pr-heading">MOHCentral Proving Ground</h1>
                <div className="pr-heading-rule" />
                <p>
                  Select a pull request from the queue to review its changes, download a CI build
                  or compile locally, launch a sandboxed dedicated server and client, and post a
                  structured test report directly to GitHub.
                </p>
                <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 4 }}>
                  {!user && (
                    <button
                      type="button"
                      className="btn btn-primary"
                      onClick={() => setAuthModalOpen(true)}
                    >
                      Link GitHub account
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setSettingsModalOpen(true)}
                  >
                    Configure assets and repo
                  </button>
                </div>
              </div>
            ) : detailLoading && !prDetail ? (
              <div className="state-box" role="status">
                <h2>Loading pull request #{selectedPrNumber}</h2>
                <p>Fetching PR metadata, changed files, CI build artifacts, and existing reports.</p>
              </div>
            ) : detailError && !prDetail ? (
              <div className="state-box" role="alert">
                <h2>Could not load pull request #{selectedPrNumber}</h2>
                <p>{detailError}</p>
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={() => void loadPrDetail(selectedPrNumber)}
                >
                  Retry
                </button>
              </div>
            ) : prDetail ? (
              <>
                <header className="pr-header">
                  <div className="pr-title-row">
                    <div>
                      <h1 className="pr-heading">
                        <span className="pr-number tabular">#{prDetail.summary.number}</span>{" "}
                        {prDetail.summary.title}
                      </h1>
                      <div className="pr-heading-rule" />
                    </div>
                    <button
                      type="button"
                      className="btn btn-sm"
                      onClick={() => void openExternalUrl(prDetail.summary.html_url)}
                    >
                      Open on GitHub
                    </button>
                  </div>

                  <div className="pr-meta-strip">
                    <span>
                      Author: <strong>@{prDetail.summary.author_login}</strong>
                    </span>
                    <span className="mono">
                      {prDetail.summary.head_ref} -&gt; {prDetail.summary.base_ref}
                    </span>
                    <span className="mono">{formatShortSha(prDetail.summary.head_sha)}</span>
                    <span>Updated {formatRelativeDate(prDetail.summary.updated_at)}</span>
                    {prDetail.summary.draft && <span className="chip chip-warn">Draft</span>}
                    {prDetail.summary.labels.map((label) => (
                      <span key={label.name} className="chip">
                        {label.name}
                      </span>
                    ))}
                  </div>
                </header>

                <LaunchDeck
                  prNumber={prDetail.summary.number}
                  headSha={prDetail.summary.head_sha}
                  ci={prDetail.ci}
                  cachedBuild={cachedBuild}
                  preparing={preparing}
                  progress={progress}
                  prepareError={prepareError}
                  assetsValid={assets?.valid ?? false}
                  signedIn={user !== null}
                  session={session}
                  launchConfig={launchConfig}
                  launchError={launchError}
                  launching={launching}
                  stopping={stopping}
                  onChangeConfig={(patch) => setLaunchConfig((prev) => ({ ...prev, ...patch }))}
                  onDownloadCi={() => void handlePrepare("ci_artifact")}
                  onBuildLocal={() => void handlePrepare("local_cmake")}
                  onRemoteHelp={() => void openExternalUrl("https://github.com/MOHCentral/Proving-Ground#remote-testing-over-ssh")}
                  onExportLinux={() => void handleLinuxExport()}
                  linuxArchive={linuxArchive?.sha === prDetail.summary.head_sha ? linuxArchive.path : null}
                  onCancelPrepare={() => void cancelPrepareBuild()}
                  onLaunch={(password) => void handleLaunch(password)}
                  onLaunchExtraClient={() => void handleLaunchExtraClient()}
                  onStopSession={() => void handleStopSession()}
                  onOpenAuth={() => setAuthModalOpen(true)}
                  onOpenSettings={() => setSettingsModalOpen(true)}
                />

                <PrDetailPanel
                  detail={prDetail}
                  host={host}
                  user={user}
                  cachedBuild={cachedBuild}
                  launchConfig={launchConfig}
                  activeTab={activeTab}
                  onChangeTab={setActiveTab}
                  hasRemoteLogs={hasRemoteLogs}
                  onSubmitReport={handleSubmitReport}
                  onOpenAuth={() => setAuthModalOpen(true)}
                />
              </>
            ) : null}
          </main>

          <ConsoleDrawer
            remoteLaunch={remoteLaunch}
            remoteStarting={!!session.remote_startup || (launching && launchConfig.mode === "remote_server_and_client" && !session.server_ready)}
            logs={logs}
            serverRunning={session.server_running && (!session.game_host || session.server_ready)}
            onClearLogs={() => {
              setLogs([]);
              if (!session.active && !launching) setHasRemoteLogs(false);
            }}
            onSendCommand={sendServerCommand}
          />
        </div>
      </div>

      <GitHubAuthModal
        open={authModalOpen}
        user={user}
        ghCliAvailable={ghCliAvailable}
        oauthClientIdConfigured={oauthConfigured}
        defaultClientId={settings.github_client_id}
        onClose={() => setAuthModalOpen(false)}
        onAuthenticated={(authed) => {
          setUser(authed);
          setLaunchConfig((prev) => ({
            ...prev,
            playerName: prev.playerName === "Tester" ? authed.login : prev.playerName,
          }));
          void loadPrQueue(prState);
        }}
        onLoggedOut={() => setUser(null)}
      />

      <SettingsModal
        open={settingsModalOpen}
        settings={settings}
        assets={assets}
        onClose={() => setSettingsModalOpen(false)}
        onSave={handleSaveSettings}
        onCacheCleared={() => setCachedBuild(null)}
      />
    </div>
  );
}
export default App;
