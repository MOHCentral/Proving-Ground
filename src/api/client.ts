// SPDX-License-Identifier: GPL-3.0-only

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";

import type {
  AppSettings,
  AssetsInspection,
  AuthenticatedUser,
  BootstrapPayload,
  BuildTarget,
  CachedBuildInfo,
  DeviceCodeResponse,
  DevicePollResult,
  LaunchMode,
  LogEvent,
  PrDetail,
  PrSummary,
  ProgressPayload,
  SessionSnapshot,
  SubmittedReport,
  TargetGame,
  TestVerdict,
} from "../types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function requireTauri(): void {
  if (!isTauriRuntime()) {
    throw new Error(
      "This action requires the Proving Ground desktop app (Tauri runtime not detected).",
    );
  }
}

export async function getAppBootstrap(): Promise<BootstrapPayload> {
  requireTauri();
  return invoke<BootstrapPayload>("get_app_bootstrap");
}

export async function saveSettings(settings: AppSettings): Promise<AssetsInspection> {
  requireTauri();
  return invoke<AssetsInspection>("save_settings", { settings });
}

export async function detectAssetsPath(): Promise<string | null> {
  requireTauri();
  return invoke<string | null>("detect_assets_path");
}

export async function inspectAssetsPath(path: string): Promise<AssetsInspection> {
  requireTauri();
  return invoke<AssetsInspection>("inspect_assets_path", { path });
}

export async function pickFolder(title: string): Promise<string | null> {
  requireTauri();
  const selected = await open({ directory: true, multiple: false, title });
  return typeof selected === "string" ? selected : null;
}

export async function openExternalUrl(url: string): Promise<void> {
  if (!url.startsWith("https://") && !url.startsWith("http://")) {
    return;
  }
  if (isTauriRuntime()) {
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}

export async function startDeviceFlow(clientIdOverride?: string): Promise<DeviceCodeResponse> {
  requireTauri();
  return invoke<DeviceCodeResponse>("auth_start_device_flow", {
    clientIdOverride: clientIdOverride || null,
  });
}

export async function pollDeviceFlow(
  deviceCode: string,
  clientIdOverride?: string,
): Promise<[DevicePollResult, AuthenticatedUser | null]> {
  requireTauri();
  return invoke<[DevicePollResult, AuthenticatedUser | null]>("auth_poll_device_flow", {
    deviceCode,
    clientIdOverride: clientIdOverride || null,
  });
}

export async function loginWithPat(token: string): Promise<AuthenticatedUser> {
  requireTauri();
  return invoke<AuthenticatedUser>("auth_login_with_pat", { token });
}

export async function importGhCli(): Promise<AuthenticatedUser> {
  requireTauri();
  return invoke<AuthenticatedUser>("auth_import_gh_cli");
}

export async function logoutGitHub(): Promise<void> {
  requireTauri();
  return invoke<void>("auth_logout");
}

export async function listPrs(prState: string, page = 1): Promise<PrSummary[]> {
  requireTauri();
  return invoke<PrSummary[]>("list_prs", { prState, page });
}

export async function getPrDetail(prNumber: number): Promise<[PrDetail, CachedBuildInfo | null]> {
  requireTauri();
  return invoke<[PrDetail, CachedBuildInfo | null]>("get_pr_detail", { prNumber });
}

export async function preparePrBuild(input: {
  pr_number: number;
  head_sha: string;
  source: "ci_artifact" | "local_cmake";
  artifact_url: string | null;
  build_target?: BuildTarget;
}): Promise<CachedBuildInfo> {
  requireTauri();
  return invoke<CachedBuildInfo>("prepare_pr_build", { input });
}

export async function exportLinuxServer(prNumber: number, headSha: string): Promise<string | null> {
  requireTauri();
  return invoke<string | null>("export_linux_server", { prNumber, headSha });
}

export async function cancelPrepareBuild(): Promise<void> {
  requireTauri();
  return invoke<void>("cancel_prepare_build");
}

export async function clearPrCache(): Promise<void> {
  requireTauri();
  return invoke<void>("clear_pr_cache");
}

export function hasSshPassword(destination: string, port: number | null) {
  return invoke<boolean>("has_ssh_password", { destination, port });
}

export function forgetSshPassword() {
  return invoke<void>("forget_ssh_password");
}

export async function startTestSession(input: {
  pr_number: number;
  head_sha: string;
  target_game: TargetGame;
  mode: LaunchMode;
  map: string;
  gametype: number;
  port: number | null;
  player_name: string;
  no_sound: boolean;
  start_minimized: boolean;
  extra_server_cvars: string;
  extra_client_cvars: string;
}, sshLogin?: { destination: string; ssh_port: number | null; password: string | null }): Promise<SessionSnapshot> {
  requireTauri();
  return invoke<SessionSnapshot>("start_test_session", sshLogin ? { input, sshLogin } : { input });
}

export async function launchExtraClient(nameSuffix?: string): Promise<SessionSnapshot> {
  requireTauri();
  return invoke<SessionSnapshot>("launch_extra_client", {
    nameSuffix: nameSuffix || null,
  });
}

export function openServerLog() {
  return invoke<void>("open_server_log");
}

export async function stopTestSession(): Promise<SessionSnapshot> {
  requireTauri();
  return invoke<SessionSnapshot>("stop_test_session");
}

export async function sendServerCommand(command: string): Promise<void> {
  requireTauri();
  return invoke<void>("send_server_command", { command });
}

export async function getSessionStatus(): Promise<SessionSnapshot> {
  requireTauri();
  return invoke<SessionSnapshot>("get_session_status");
}

export async function submitPrReport(input: {
  pr_number: number;
  pr_author: string;
  head_sha: string;
  verdict: TestVerdict;
  game: string;
  map: string;
  mode: string;
  build_source: string;
  notes: string;
  log_excerpt: string | null;
}): Promise<SubmittedReport> {
  requireTauri();
  return invoke<SubmittedReport>("submit_pr_report", { input });
}

export async function listenLogEvents(handler: (event: LogEvent) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<LogEvent>("pg://log", (ev) => handler(ev.payload));
}

export async function listenProgressEvents(
  handler: (event: ProgressPayload) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<ProgressPayload>("pg://progress", (ev) => handler(ev.payload));
}
