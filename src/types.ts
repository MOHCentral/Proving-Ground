// SPDX-License-Identifier: GPL-3.0-only

export type ThemeMode = "dark" | "light";
export type TargetGame = "base" | "spearhead" | "breakthrough";
export type LaunchMode = "server_and_client" | "remote_server_and_client" | "server_only" | "client_only";
export type BuildTarget = "server_and_client" | "server_only";
export type TestVerdict = "passed" | "failed" | "comment";

export interface RemoteSettings {
  storage?: "persistent" | "sandbox";
  password_login?: boolean;
  destination: string;
  ssh_port: number | null;
  game_host: string;
  assets_dir: string;
}

export interface AppSettings {
  remote: RemoteSettings;
  repo_owner: string;
  repo_name: string;
  mohaa_assets_dir: string;
  cache_dir: string;
  local_repo_override: string;
  github_client_id: string;
  theme: ThemeMode;
  default_target_game: TargetGame;
  default_map: string;
  default_gametype: number;
  default_no_sound: boolean;
  default_start_minimized: boolean;
  default_server_only_build: boolean;
  extra_server_cvars: string;
  extra_client_cvars: string;
}

export interface HostPlatform {
  os: string;
  arch: string;
  preferred_artifacts: string[];
}

export interface AuthenticatedUser {
  login: string;
  name: string | null;
  avatar_url: string;
  html_url: string;
}

export interface AssetsInspection {
  path: string;
  valid: boolean;
  has_base: boolean;
  has_spearhead: boolean;
  has_breakthrough: boolean;
  base_pk3_count: number;
  message: string;
}

export interface RemoteStartup {
  stage: string;
  elapsed_secs: number;
  remaining_secs: number;
  last_update_secs: number;
  idle_secs: number;
  completed: number;
  total: number;
}

export interface SessionSnapshot {
  remote_startup?: RemoteStartup | null;
  game_host?: string | null;
  active: boolean;
  pr_number: number | null;
  port: number | null;
  map: string | null;
  mode: LaunchMode | null;
  server_running: boolean;
  server_ready: boolean;
  server_pid: number | null;
  client_count: number;
  client_pids: number[];
  no_sound: boolean;
  start_minimized: boolean;
}

export interface BootstrapPayload {
  settings: AppSettings;
  host: HostPlatform;
  auth_user: AuthenticatedUser | null;
  auth_token_present: boolean;
  assets: AssetsInspection;
  session: SessionSnapshot;
  gh_cli_available: boolean;
  oauth_client_id_configured: boolean;
}

export interface PrLabel {
  name: string;
  color: string;
}

export interface PrSummary {
  number: number;
  title: string;
  state: string;
  draft: boolean;
  author_login: string;
  author_avatar: string;
  head_ref: string;
  head_sha: string;
  base_ref: string;
  updated_at: string;
  html_url: string;
  labels: PrLabel[];
  comments_count: number;
}

export interface PrFileChange {
  filename: string;
  status: string;
  additions: number;
  deletions: number;
}

export interface CiArtifact {
  id: number;
  name: string;
  size_in_bytes: number;
  archive_download_url: string;
  expired: boolean;
  run_id: number;
  run_url: string;
  matched_host: boolean;
}

export interface CiStatus {
  state: string;
  run_id: number | null;
  run_name: string | null;
  run_url: string | null;
  conclusion: string | null;
  matching_artifact: CiArtifact | null;
  all_artifacts: CiArtifact[];
  message: string;
}

export interface TestReportMetadata {
  status: TestVerdict;
  sha: string;
  os: string;
  arch: string;
  game: string;
  map: string;
  build_source: string;
  mode: string;
}

export interface ParsedTestReport {
  author: string;
  avatar_url: string;
  submitted_at: string;
  html_url: string;
  review_state: string;
  metadata: TestReportMetadata;
  notes_excerpt: string;
  is_current_sha: boolean;
}

export interface PrDetail {
  summary: PrSummary;
  body: string;
  created_at: string;
  changed_files: PrFileChange[];
  ci: CiStatus;
  reports: ParsedTestReport[];
}

export interface LocatedBinaries {
  server_bin: string;
  client_bin: string | null;
  lib_dir: string;
  root_dir: string;
}

export interface CachedBuildInfo {
  pr_number: number;
  head_sha: string;
  source: string;
  binaries: LocatedBinaries;
}

export interface ProgressPayload {
  pr_number: number;
  stage: string;
  message: string;
  percent: number | null;
}

export interface LogEvent {
  source: string;
  stream: string;
  line: string;
}

export interface DeviceCodeResponse {
  device_code: string;
  user_code: string;
  verification_uri: string;
  expires_in: number;
  interval: number;
}

export type DevicePollResult =
  | { status: "pending" }
  | { status: "slow_down" }
  | { status: "expired" }
  | { status: "denied" }
  | { status: "authorized"; access_token: string };

export interface SubmittedReport {
  html_url: string;
  event_used: string;
  fallback_notice: string | null;
}

export const TARGET_GAME_OPTIONS: { value: TargetGame; label: string; defaultMap: string }[] = [
  { value: "base", label: "Allied Assault", defaultMap: "dm/mohdm1" },
  { value: "spearhead", label: "Spearhead", defaultMap: "dm/mp_bahnhof_dm" },
  { value: "breakthrough", label: "Breakthrough", defaultMap: "dm/mp_bologna_dm" },
];

export const LAUNCH_MODE_OPTIONS: { value: LaunchMode; label: string }[] = [
  { value: "server_and_client", label: "Server + Client" },
  { value: "remote_server_and_client", label: "Linux server (SSH) + local client" },
  { value: "server_only", label: "Server only" },
  { value: "client_only", label: "Client only" },
];

export const GAMETYPE_OPTIONS: { value: number; label: string }[] = [
  { value: 1, label: "Free For All (1)" },
  { value: 2, label: "Team Match (2)" },
  { value: 3, label: "Round Based (3)" },
  { value: 4, label: "Objective (4)" },
  { value: 5, label: "Tug of War (5)" },
  { value: 6, label: "Liberation (6)" },
];
