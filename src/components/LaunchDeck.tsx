// SPDX-License-Identifier: GPL-3.0-only

import { useEffect, useState } from "react";
import { forgetSshPassword, hasSshPassword } from "../api/client";
import { formatBytesMb, formatShortSha } from "../lib/markdown";
import {
  GAMETYPE_OPTIONS,
  LAUNCH_MODE_OPTIONS,
  TARGET_GAME_OPTIONS,
  type BuildTarget,
  type CachedBuildInfo,
  type CiStatus,
  type LaunchMode,
  type ProgressPayload,
  type RemoteSettings,
  type SessionSnapshot,
  type TargetGame,
} from "../types";

export interface LaunchConfigState {
  remote: RemoteSettings;
  targetGame: TargetGame;
  mode: LaunchMode;
  buildTarget: BuildTarget;
  map: string;
  gametype: number;
  port: string;
  playerName: string;
  noSound: boolean;
  startMinimized: boolean;
}

interface LaunchDeckProps {
  prNumber: number;
  headSha: string;
  ci: CiStatus;
  cachedBuild: CachedBuildInfo | null;
  preparing: boolean;
  progress: ProgressPayload | null;
  prepareError: string | null;
  assetsValid: boolean;
  signedIn: boolean;
  session: SessionSnapshot;
  launchConfig: LaunchConfigState;
  launchError: string | null;
  launching: boolean;
  stopping: boolean;
  onChangeConfig: (patch: Partial<LaunchConfigState>) => void;
  onDownloadCi: () => void;
  onBuildLocal: () => void;
  onExportLinux: () => void;
  linuxArchive: string | null;
  onCancelPrepare: () => void;
  onLaunch: (password?: string | null) => void;
  onLaunchExtraClient: () => void;
  onStopSession: () => void;
  onOpenAuth: () => void;
  onOpenSettings: () => void;
  onRemoteHelp: () => void;
}

function formatDuration(seconds: number) {
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

export function LaunchDeck({
  prNumber,
  headSha,
  ci,
  cachedBuild,
  preparing,
  progress,
  prepareError,
  assetsValid,
  signedIn,
  session,
  launchConfig,
  launchError,
  launching,
  stopping,
  onChangeConfig,
  onDownloadCi,
  onBuildLocal,
  onExportLinux,
  linuxArchive,
  onCancelPrepare,
  onLaunch,
  onLaunchExtraClient,
  onStopSession,
  onOpenAuth,
  onOpenSettings,
  onRemoteHelp,
}: LaunchDeckProps) {
  const isSessionForThisPr = session.active && session.pr_number === prNumber;
  const startup = isSessionForThisPr && session.server_running && !session.server_ready
    ? session.remote_startup : null;
  const buildPercent = startup && startup.total > 0
    ? Math.floor(100 * startup.completed / startup.total) : null;
  const matchingArtifact = ci.matching_artifact;
  const remoteMode = launchConfig.mode === "remote_server_and_client";
  const profile = launchConfig.remote;
  const [password, setPassword] = useState("");
  const [savedFor, setSavedFor] = useState("");
  const [storeError, setStoreError] = useState("");
  const [forgetting, setForgetting] = useState(false);
  const passwordMode = remoteMode && profile.password_login;
  const setRemote = (patch: Partial<RemoteSettings>) => {
    if ("password_login" in patch || "destination" in patch || "ssh_port" in patch) {
      setPassword("");
      setSavedFor("");
      setStoreError("");
    }
    onChangeConfig({ remote: { ...profile, ...patch } });
  };
  const destination = profile.destination.trim();
  const [user, host] = destination.includes("@") ? destination.split("@") : ["", destination];
  const rootLogin = user === "root";
  const validSsh = /^[a-z0-9_.][a-z0-9_.-]*(@[a-z0-9_.][a-z0-9_.-]*)?$/i.test(destination) &&
    destination.split("@").every((part) => part !== "." && part !== "..") &&
    (profile.ssh_port === null || (Number.isInteger(profile.ssh_port) && profile.ssh_port >= 1 && profile.ssh_port <= 65535));
  const sshPort = profile.ssh_port === null ? "" : ` -p ${profile.ssh_port}`;
  const account = passwordMode && validSsh && user && !rootLogin
    ? `${destination}:${profile.ssh_port ?? 22}` : "";
  const saved = !!account && savedFor === account && !password;
  useEffect(() => {
    if (!account || launching || isSessionForThisPr || forgetting) return;
    let cancelled = false;
    void hasSshPassword(destination, profile.ssh_port).then((exists) => {
      if (!cancelled) setSavedFor(exists ? account : "");
    }).catch(() => {
      if (!cancelled) setSavedFor("");
    });
    return () => { cancelled = true; };
  }, [account, destination, profile.ssh_port, launching, isSessionForThisPr, forgetting]);

  async function forgetPassword() {
    setForgetting(true);
    try {
      await forgetSshPassword();
      setStoreError("");
      setSavedFor("");
    } catch {
      setStoreError("Could not forget the password. Close Proving Ground to clear it.");
    } finally {
      setForgetting(false);
    }
  }

  function remoteLaunchHint() {
    if (!assetsValid) return "Choose your local MOHAA assets folder in Settings.";
    if (!host) return passwordMode ? "Enter the SSH host." : "Enter the SSH destination.";
    if (passwordMode && !user) return "Enter the SSH username.";
    if (rootLogin) return "Choose a non-root SSH account.";
    if (!validSsh) return "Check the SSH destination and port (1–65535).";
    if (!profile.assets_dir.trim().startsWith("/")) return "Enter the remote MOHAA folder, for example /srv/mohaa.";
    if (profile.game_host.trim() && !/^[a-z0-9_.][a-z0-9_.-]*$/i.test(profile.game_host.trim())) {
      return "Enter a game address without a port, or leave it blank.";
    }
    if (launchConfig.port && (Number(launchConfig.port) < 1 || Number(launchConfig.port) > 65535)) {
      return "Enter a UDP port from 1 to 65535.";
    }
    if (forgetting) return "Removing saved password…";
    if (passwordMode && !password && !saved) return "Enter your SSH password and press Enter to connect.";
    return "";
  }
  const remoteHint = remoteMode ? remoteLaunchHint() : "";
  const isServerOnlyBuild = cachedBuild !== null && cachedBuild.binaries.client_bin === null;
  const needsFullBuildForMode = isServerOnlyBuild && launchConfig.mode !== "server_only";

  const clientReady = remoteMode && !!cachedBuild?.binaries.client_bin;
  const startingRemote = remoteMode && launching && !isSessionForThisPr;

  const launch = () => {
    onLaunch(passwordMode ? (saved ? null : password) : undefined);
    setPassword("");
  };
  const passwordField = saved ? (
    <>
      <span>SSH password remembered until exit</span>
      <button type="button" className="btn btn-sm" disabled={forgetting || launching} onClick={() => void forgetPassword()}>
        Forget password
      </button>
    </>
  ) : (
    <label className="field">
      <span className="field-label">SSH password</span>
      <input className="input" type="password" autoComplete="off" value={password}
        disabled={launching || stopping} placeholder="SSH password" onChange={(e) => setPassword(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.repeat && clientReady && !remoteHint && !launching) launch();
        }} />
    </label>
  );

  let statusChipClass = "chip";
  let statusText = "Build not prepared";
  if (stopping) {
    statusChipClass = "chip chip-brass";
    statusText = "Stopping session";
  } else if (startup) {
    statusChipClass = "chip chip-brass";
    statusText = buildPercent === null ? startup.stage : `${startup.stage} · ${buildPercent}%`;
  } else if (isSessionForThisPr) {
    statusChipClass = "chip chip-ok";
    statusText = session.server_ready
      ? `Running on ${session.game_host ?? "127.0.0.1"}:${session.port ?? ""}`
      : session.game_host ? (session.server_running ? "Preparing Linux server over SSH" : "SSH session ended") : "Session starting";
  } else if (preparing) {
    statusChipClass = "chip chip-brass";
    statusText = progress?.stage === "linux_export"
      ? "Exporting Linux server"
      : progress?.stage === "local_cmake" ? "Building locally" : "Downloading CI build";
  } else if (startingRemote) {
    statusChipClass = "chip chip-brass";
    statusText = "Starting SSH session";
  } else if (clientReady) {
    statusChipClass = "chip chip-ok";
    statusText = `Local client ready (${formatShortSha(headSha)})`;
  } else if (cachedBuild) {
    statusChipClass = "chip chip-ok";
    statusText =
      cachedBuild.source === "ci_artifact"
        ? `Ready (CI artifact, ${formatShortSha(headSha)})`
        : cachedBuild.source === "local_cmake_server" || isServerOnlyBuild
          ? `Ready (Server-only build, ${formatShortSha(headSha)})`
          : `Ready (Local build, ${formatShortSha(headSha)})`;
  } else if (matchingArtifact) {
    statusChipClass = "chip chip-brass";
    statusText = `CI artifact available (${formatBytesMb(matchingArtifact.size_in_bytes)})`;
  }

  const localBuildLabel = remoteMode ? "Prepare local client" :
    launchConfig.buildTarget === "server_only"
      ? "Build server only"
      : isServerOnlyBuild
        ? "Build server + client"
        : "Build locally";

  return (
    <section className="launch-deck" aria-label="Build and launch controls">
      <div className="deck-top">
        <div className="deck-status-group">
          <div className="deck-title-line">
            <h2 className="deck-title">Test Session</h2>
            <span className={statusChipClass}>
              <span className="status-dot" aria-hidden="true" />
              {statusText}
            </span>
          </div>
          <p className="deck-subtitle" aria-live={startup ? "off" : "polite"}>
            {stopping ? "Waiting for shutdown before the next launch." : startup ? <>
              {startup.total > 0 && <>{startup.completed} of {startup.total} steps complete · </>}
              {formatDuration(startup.elapsed_secs)} elapsed · {formatDuration(startup.remaining_secs)} until timeout
            </> : isSessionForThisPr && session.game_host && session.server_ready
              ? `If the client cannot join, check that UDP port ${session.port} is reachable from this computer.`
              : preparing && progress
              ? progress.message
              : startingRemote
                ? "Follow the SSH connection in the Server tab. Check for a host verification prompt."
              : clientReady && !isSessionForThisPr
                ? remoteHint || "Click Start remote server + join. Follow the Linux build in the Server tab."
              : remoteMode && !cachedBuild
                ? "Prepare the local client here or download a full CI build. The Linux server builds when you start the session."
              : cachedBuild
                ? `Isolated sandbox for PR #${prNumber} (${formatShortSha(headSha)}). Your main game config stays untouched.`
                : ci.message}
          </p>
        </div>

        <div className="deck-actions">
          {stopping ? (
            <button type="button" className="btn" disabled>Stopping…</button>
          ) : preparing ? (
            <button type="button" className="btn btn-danger" onClick={onCancelPrepare}>
              Cancel
            </button>
          ) : isSessionForThisPr ? (
            <>
              {session.server_running && session.server_ready && !isServerOnlyBuild && (
                <button type="button" className="btn" onClick={onLaunchExtraClient}>
                  Launch 2nd client
                </button>
              )}
              <button type="button" className="btn btn-danger" onClick={onStopSession}>
                Stop session
              </button>
            </>
          ) : (
            <>
              {passwordMode && clientReady && passwordField}
              {cachedBuild && (
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={launching || !assetsValid || needsFullBuildForMode || !!remoteHint}
                  onClick={launch}
                >
                  {launching
                    ? "Starting"
                    : remoteMode
                      ? "Start remote server + join"
                    : launchConfig.mode === "server_and_client"
                      ? "Start server + client"
                      : launchConfig.mode === "server_only"
                        ? "Start server"
                        : "Start client"}
                </button>
              )}

              {!startingRemote && matchingArtifact &&
                (signedIn ? (
                  <button
                    type="button"
                    className={`btn ${cachedBuild ? "" : "btn-primary"}`}
                    onClick={onDownloadCi}
                  >
                    {cachedBuild?.source === "ci_artifact"
                      ? "Re-check CI build"
                      : "Download CI build"}
                  </button>
                ) : (
                  <button type="button" className="btn btn-primary" onClick={onOpenAuth}>
                    Link GitHub to download CI build
                  </button>
                ))}

              {!startingRemote && !(clientReady && cachedBuild?.source === "local_cmake") && (
                <button
                  type="button"
                  className={`btn ${(!cachedBuild || needsFullBuildForMode) && !matchingArtifact ? "btn-primary" : ""}`}
                  onClick={onBuildLocal}
                >
                  {localBuildLabel}
                </button>
              )}
            </>
          )}
        </div>
      </div>

      {!stopping && startup && (
        <div>
          {buildPercent !== null && (
            <div className="progress-track" role="progressbar" aria-label="Linux server build"
              aria-valuenow={startup.completed} aria-valuemin={0} aria-valuemax={startup.total}
              aria-valuetext={`${startup.completed} of ${startup.total} steps complete`}>
              <div className="progress-fill" style={{ width: `${100 * startup.completed / startup.total}%` }} />
            </div>
          )}
          <p className="deck-subtitle">
            {startup.total > 0 && <>Last step {startup.idle_secs}s ago · </>}
            {startup.last_update_secs >= 30 && startup.stage === "Building Linux server"
              ? `No update from Linux for ${startup.last_update_secs}s. Check the SSH connection.`
              : "Each completed build step resets the 20-minute timer. The client joins when the map is ready."}
          </p>
        </div>
      )}

      {preparing && (
        <div>
          <div
            className="progress-track"
            role="progressbar"
            aria-valuenow={progress?.percent ?? 0}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-label={progress?.message || "Preparing build"}
          >
            <div
              className="progress-fill"
              style={{ width: `${Math.max(4, Math.min(100, progress?.percent ?? 15))}%` }}
            />
          </div>
        </div>
      )}

      {linuxArchive && (
        <div className="notice notice-ok" role="status">
          <span style={{ overflowWrap: "anywhere" }}>Linux server saved to {linuxArchive}</span>
        </div>
      )}

      {needsFullBuildForMode && (
        <div className="notice notice-warn" role="status">
          <span>
            {remoteMode ? "Build the local client or download a full CI build before joining the remote server."
              : "Prepared build is server-only. Switch to Server only or rebuild with the client."}
          </span>
        </div>
      )}

      {!assetsValid && (
        <div className="notice notice-warn" role="status">
          <span>Set your MOHAA assets folder (containing main/) before launching a session.</span>
          <button type="button" className="btn btn-sm" onClick={onOpenSettings}>
            Choose assets folder
          </button>
        </div>
      )}

      {prepareError && (
        <div className="notice notice-bad" role="alert">
          <span>{prepareError}</span>
        </div>
      )}

      {launchError && (
        <div className="notice notice-bad" role="alert">
          <span>{launchError}</span>
        </div>
      )}

      <div className="deck-grid">
        <div className="field">
          <label htmlFor="launch-game" className="field-label">
            Game
          </label>
          <select
            id="launch-game"
            className="select"
            value={launchConfig.targetGame}
            onChange={(e) => {
              const next = e.target.value as TargetGame;
              const opt = TARGET_GAME_OPTIONS.find((o) => o.value === next);
              onChangeConfig({
                targetGame: next,
                map: opt ? opt.defaultMap : launchConfig.map,
              });
            }}
          >
            {TARGET_GAME_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        <div className="field">
          <label htmlFor="launch-mode" className="field-label">
            Launch mode
          </label>
          <select
            id="launch-mode"
            className="select"
            value={launchConfig.mode}
            disabled={forgetting || stopping || launching || isSessionForThisPr}
            onChange={(e) => {
              setPassword("");
              const mode = e.target.value as LaunchMode;
              onChangeConfig(mode === "remote_server_and_client"
                ? { mode, buildTarget: "server_and_client" } : { mode });
            }}
          >
            {LAUNCH_MODE_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        <div className="field">
          <label htmlFor="launch-map" className="field-label">
            Map
          </label>
          <input
            id="launch-map"
            type="text"
            className="input mono"
            value={launchConfig.map}
            onChange={(e) => onChangeConfig({ map: e.target.value })}
            placeholder="dm/mohdm1"
          />
        </div>

        <div className="field">
          <label htmlFor="launch-gametype" className="field-label">
            Gametype
          </label>
          <select
            id="launch-gametype"
            className="select"
            value={launchConfig.gametype}
            onChange={(e) => onChangeConfig({ gametype: Number(e.target.value) })}
          >
            {GAMETYPE_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        <div className="field">
          <label htmlFor="launch-port" className="field-label">
            UDP port (default 12203)
          </label>
          <input
            id="launch-port"
            type="text"
            inputMode="numeric"
            className="input mono tabular"
            value={launchConfig.port}
            onChange={(e) => onChangeConfig({ port: e.target.value.replace(/[^0-9]/g, "") })}
            placeholder="12203"
          />
        </div>

        <div className="field">
          <label htmlFor="launch-player" className="field-label">
            Player name
          </label>
          <input
            id="launch-player"
            type="text"
            className="input"
            value={launchConfig.playerName}
            onChange={(e) => onChangeConfig({ playerName: e.target.value })}
            placeholder="Tester"
          />
        </div>
      </div>

      {remoteMode && (
        <fieldset className="remote-profile" disabled={forgetting || stopping || launching || isSessionForThisPr}>
          <legend>Remote Linux server</legend>
          <label className="field">
            <span className="field-label">Server storage</span>
            <select className="select" value={profile.storage ?? "persistent"}
              onChange={(e) => setRemote({ storage: e.target.value === "sandbox" ? "sandbox" : "persistent" })}>
              <option value="persistent">Persistent</option>
              <option value="sandbox">Sandbox</option>
            </select>
          </label>
          <p>{profile.storage === "sandbox"
            ? "Uses a temporary server folder. Stop deletes session changes and leaves persistent settings untouched."
            : "Keeps imported admins and settings across restarts and updates to this PR. The Server log shows the folder."}</p>
          <div className="remote-fields">
            <label className="field">
              <span className="field-label">SSH login</span>
              <select className="select" value={passwordMode ? "password" : "key"}
                onChange={(e) => setRemote({ password_login: e.target.value === "password" })}>
                <option value="key">OpenSSH key</option>
                <option value="password">Password</option>
              </select>
            </label>
            {passwordMode ? <>
              <label className="field">
                <span className="field-label">SSH host</span>
                <input className="input mono" value={host} placeholder="IP address or hostname"
                  onChange={(e) => {
                    const value = e.target.value.trim();
                    setRemote({ destination: value.includes("@") ? value : user + "@" + value });
                  }} />
              </label>
              <label className="field">
                <span className="field-label">SSH username</span>
                <input className="input mono" value={user} placeholder="tester" autoComplete="off"
                  onChange={(e) => {
                    const value = e.target.value.trim();
                    if (!value.includes("@")) setRemote({ destination: value + "@" + host });
                  }} />
              </label>
              {!clientReady && passwordField}
            </> : <label className="field">
              <span className="field-label">SSH destination</span>
              <input className="input mono" value={profile.destination}
                placeholder="tester@ubuntu or SSH alias"
                onChange={(e) => setRemote({ destination: e.target.value })} />
            </label>}
            <label className="field">
              <span className="field-label">SSH port</span>
              <input className="input mono" inputMode="numeric" placeholder={passwordMode ? "22" : "SSH config"}
                value={profile.ssh_port ?? ""}
                onChange={(e) => {
                  const value = e.target.value.replace(/[^0-9]/g, "");
                  setRemote({ ssh_port: value ? Number(value) : null });
                }} />
            </label>
            <label className="field">
              <span className="field-label">Remote MOHAA folder</span>
              <input className="input mono" placeholder="/srv/mohaa" value={profile.assets_dir}
                onChange={(e) => setRemote({ assets_dir: e.target.value })} />
            </label>
            <label className="field">
              <span className="field-label">Game address (optional)</span>
              <input className="input mono" placeholder="Same as SSH host" value={profile.game_host}
                onChange={(e) => setRemote({ game_host: e.target.value })} />
            </label>
          </div>
          {rootLogin && <p role="alert">Use a non-root Ubuntu test account.</p>}
          {passwordMode && <p>Use a server that accepts SSH passwords. Verify its fingerprint when prompted.
            After a successful login, the password stays in memory until you forget it or close Proving Ground.</p>}
          {passwordMode && storeError && <p role="alert">{storeError}</p>}
          {!passwordMode && validSsh && !rootLogin && (
            <div className="field ssh-setup">
              <label className="field-label" htmlFor="ssh-setup">First SSH connection</label>
              <input id="ssh-setup" className="input mono" readOnly aria-describedby="ssh-setup-hint"
                value={`ssh -a -x -o ClearAllForwardings=yes${sshPort} ${destination} true`}
                onFocus={(event) => event.currentTarget.select()}
                onClick={(event) => event.currentTarget.select()} />
              <span id="ssh-setup-hint">Run once in PowerShell or Terminal. Accept only if the fingerprint matches the one from your administrator.</span>
            </div>
          )}
          <p>Use a trusted public PR and a non-root test account. The remote folder must
            contain main/. The client connects directly over UDP.{" "}
            {!passwordMode && "For an SSH alias, enter the reachable game address."}</p>
          <p>Host and account settings are saved on launch. Server logs and commands use SSH. Local server arguments stay local.{" "}
            <button type="button" className="btn btn-sm" onClick={onRemoteHelp}>Ubuntu setup</button>
          </p>
        </fieldset>
      )}

      <div className="deck-flags">
        <label className="checkbox-label">
          <input
            type="checkbox"
            checked={launchConfig.noSound}
            onChange={(e) => onChangeConfig({ noSound: e.target.checked })}
          />
          <span>No sound (volume 0, muted, dummy audio driver)</span>
        </label>
        <label className="checkbox-label">
          <input
            type="checkbox"
            checked={launchConfig.startMinimized}
            onChange={(e) => onChangeConfig({ startMinimized: e.target.checked })}
          />
          <span>Start minimized (windowed, no grab, auto-hide)</span>
        </label>
        {!remoteMode && <label className="checkbox-label">
          <input
            type="checkbox"
            checked={launchConfig.buildTarget === "server_only"}
            onChange={(e) => {
              const serverOnly = e.target.checked;
              const patch: Partial<LaunchConfigState> = {
                buildTarget: serverOnly ? "server_only" : "server_and_client",
              };
              if (serverOnly && launchConfig.mode !== "server_only") {
                patch.mode = "server_only";
              }
              onChangeConfig(patch);
            }}
          />
          <span>Build server binaries only (skip client)</span>
        </label>}
      </div>
      <div className="deck-flags">
        <button type="button" className="btn btn-sm" disabled={preparing || launching} onClick={onExportLinux}>
          Export Linux server
        </button>
        <span>Linux x86-64 · .tar.gz · Requires Docker with Linux containers. Game data excluded.</span>
      </div>
    </section>
  );
}
