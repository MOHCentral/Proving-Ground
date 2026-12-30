import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { ConsoleDrawer } from "./components/ConsoleDrawer";
import type { BootstrapPayload, PrDetail, PrSummary } from "./types";

const mockInvoke = vi.fn();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mockInvoke(...args),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn().mockResolvedValue(undefined),
}));

const samplePr: PrSummary = {
  number: 278,
  title: "Harden server voting with whitelists",
  state: "open",
  draft: false,
  author_login: "Appelpitje",
  author_avatar: "https://avatars.githubusercontent.com/u/1?v=4",
  head_ref: "feat/m6-263-hardened-voting",
  head_sha: "32b1acea8834302ceea6530e5bdccfeef7086db8",
  base_ref: "main",
  updated_at: "2026-12-29T13:14:49Z",
  html_url: "https://github.com/MOHCentral/openmohaa/pull/278",
  labels: [{ name: "voting", color: "d9a648" }],
  comments_count: 1,
};

const draftPr: PrSummary = {
  ...samplePr,
  number: 279,
  title: "Draft WIP bot navigation tweak",
  draft: true,
  author_login: "contributor",
  head_ref: "wip/bot-nav",
  head_sha: "abcdef1234567890abcdef1234567890abcdef12",
};

const sampleDetail: PrDetail = {
  summary: samplePr,
  body: "## How to test\nRun `vote map dm/mohdm1` and verify timeout.",
  created_at: "2026-12-29T13:00:00Z",
  changed_files: [
    { filename: "code/fgame/g_cmds.cpp", status: "modified", additions: 42, deletions: 10 },
  ],
  ci: {
    state: "missing",
    run_id: null,
    run_name: null,
    run_url: null,
    conclusion: null,
    matching_artifact: null,
    all_artifacts: [],
    message: "No CI Builds workflow run found for this commit.",
  },
  reports: [],
};

const sampleBootstrap: BootstrapPayload = {
  settings: {
    remote: { destination: "", ssh_port: null, assets_dir: "", game_host: "" },
    repo_owner: "MOHCentral",
    repo_name: "openmohaa",
    mohaa_assets_dir: "/games/mohaa",
    cache_dir: "/tmp/pg-cache",
    local_repo_override: "",
    github_client_id: "",
    theme: "dark",
    default_target_game: "base",
    default_map: "dm/mohdm1",
    default_gametype: 1,
    default_no_sound: true,
    default_start_minimized: true,
    default_server_only_build: false,
    extra_server_cvars: "",
    extra_client_cvars: "",
  },
  host: {
    os: "macos",
    arch: "aarch64",
    preferred_artifacts: ["out-macos-multiarch-arm64-x86_64"],
  },
  auth_user: {
    login: "tester",
    name: "QA Tester",
    avatar_url: "https://avatars.githubusercontent.com/u/2?v=4",
    html_url: "https://github.com/tester",
  },
  auth_token_present: true,
  assets: {
    path: "/games/mohaa",
    valid: true,
    has_base: true,
    has_spearhead: true,
    has_breakthrough: false,
    base_pk3_count: 6,
    message: "Ready: Allied Assault (6 pk3)",
  },
  session: {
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
    no_sound: true,
    start_minimized: true,
  },
  gh_cli_available: true,
  oauth_client_id_configured: false,
};

describe("Proving Ground App click-through", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    Object.defineProperty(window, "__TAURI_INTERNALS__", {
      value: {},
      configurable: true,
    });
    mockInvoke.mockImplementation(async (cmd: string) => {
      switch (cmd) {
        case "get_app_bootstrap":
          return sampleBootstrap;
        case "list_prs":
          return [samplePr, draftPr];
        case "get_pr_detail":
          return [sampleDetail, null];
        case "export_linux_server":
          return "/exports/openmohaa-pr278-32b1acea-linux-x86_64.tar.gz";
        case "save_settings":
          return sampleBootstrap.assets;
        case "get_session_status":
          return sampleBootstrap.session;
        case "submit_pr_report":
          return {
            html_url: "https://github.com/MOHCentral/openmohaa/pull/278#review-1",
            event_used: "APPROVE",
            fallback_notice: null,
          };
        default:
          return null;
      }
    });
  });

  it("exercises PR queue filters, detail tabs, launch deck, console, modals, and theme without console errors", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const user = userEvent.setup();
    render(<App />);

    // Both PRs load in queue.
    const prBtn = await screen.findByRole("button", { name: /#278/i });
    expect(screen.getByRole("button", { name: /#279/i })).toBeInTheDocument();

    // Hide draft toggle filters out #279.
    await user.click(screen.getByLabelText(/Hide draft pull requests/i));
    expect(screen.queryByRole("button", { name: /#279/i })).not.toBeInTheDocument();
    await user.click(screen.getByLabelText(/Hide draft pull requests/i));
    expect(screen.getByRole("button", { name: /#279/i })).toBeInTheDocument();

    // Search filter narrows queue.
    const searchInput = screen.getByLabelText(/Search pull requests/i);
    await user.type(searchInput, "278");
    expect(screen.queryByRole("button", { name: /#279/i })).not.toBeInTheDocument();
    await user.clear(searchInput);

    // State filter buttons trigger list_prs with matching state.
    const prStateGroup = within(screen.getByRole("group", { name: /Pull request state/i }));
    await user.click(prStateGroup.getByRole("button", { name: /^Closed$/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("list_prs", { prState: "closed", page: 1 });
    });
    await user.click(prStateGroup.getByRole("button", { name: /^All$/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("list_prs", { prState: "all", page: 1 });
    });
    await user.click(prStateGroup.getByRole("button", { name: /^Open$/i }));

    // Select PR #278.
    await user.click(prBtn);
    expect(
      await screen.findByRole("heading", { name: /Harden server voting/i }),
    ).toBeInTheDocument();
    expect(screen.getByText(/vote map dm\/mohdm1/i)).toBeInTheDocument();

    // LaunchDeck controls update state.
    const gameSelect = screen.getByLabelText(/^Game$/i);
    await user.selectOptions(gameSelect, "spearhead");
    expect(screen.getByLabelText(/^Map$/i)).toHaveValue("dm/mp_bahnhof_dm");
    await user.selectOptions(gameSelect, "base");
    expect(screen.getByLabelText(/^Map$/i)).toHaveValue("dm/mohdm1");

    const modeSelect = screen.getByLabelText(/Launch mode/i);
    await user.selectOptions(modeSelect, "server_only");
    expect(modeSelect).toHaveValue("server_only");

    const portInput = screen.getByLabelText(/UDP port/i);
    expect(portInput).toHaveValue("12203");
    await user.clear(portInput);
    await user.type(portInput, "12204");
    expect(portInput).toHaveValue("12204");

    const noSoundCheckbox = screen.getByLabelText(/No sound/i);
    const minimizedCheckbox = screen.getByLabelText(/Start minimized/i);
    expect(noSoundCheckbox).toBeChecked();
    expect(minimizedCheckbox).toBeChecked();

    // Switch detail tabs.
    await user.click(screen.getByRole("tab", { name: /Changed files/i }));
    expect(screen.getByText("code/fgame/g_cmds.cpp")).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /Test reports/i }));
    expect(screen.getByText(/No Proving Ground reports yet/i)).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /QA Sign-off/i }));
    await user.type(screen.getByLabelText(/Tester notes/i), "Verified whitelist behavior");
    await user.click(screen.getByRole("button", { name: /Submit report to GitHub/i }));
    expect(await screen.findByText(/Report submitted as APPROVE/i)).toBeInTheDocument();

    // Theme toggle switches dark <-> light.
    await user.click(screen.getByRole("button", { name: /Switch to light theme/i }));
    expect(document.documentElement.getAttribute("data-theme")).toBe("light");
    await user.click(screen.getByRole("button", { name: /Switch to dark theme/i }));
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");

    // Auth modal opens, switches all 3 tabs, and closes with Escape.
    await user.click(screen.getByRole("button", { name: /@tester/i }));
    expect(screen.getByRole("dialog", { name: /Link GitHub account/i })).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: /Device Flow/i }));
    expect(screen.getByLabelText(/GitHub OAuth App Client ID/i)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: /Personal Token/i }));
    expect(screen.getByLabelText(/Personal access token/i)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: /GitHub CLI/i }));
    expect(screen.getByRole("button", { name: /Import token from gh CLI/i })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });

    // Settings modal opens and closes with Escape.
    await user.click(screen.getByRole("button", { name: /^Settings$/i }));
    expect(screen.getByRole("dialog", { name: /Settings/i })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });

    // Console drawer source tabs, pause scroll toggle, and collapse/expand.
    const consoleGroup = within(screen.getByRole("group", { name: /Console source filter/i }));
    await user.click(consoleGroup.getByRole("button", { name: /^Build$/i }));
    await user.click(consoleGroup.getByRole("button", { name: /^Server$/i }));
    await user.click(consoleGroup.getByRole("button", { name: /^Client$/i }));
    await user.click(consoleGroup.getByRole("button", { name: /^All$/i }));
    await user.click(screen.getByRole("button", { name: /Pause scroll/i }));
    expect(screen.getByRole("button", { name: /Resume scroll/i })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Hide console/i }));
    expect(screen.getByRole("button", { name: /Show console/i })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Show console/i }));
    expect(screen.getByLabelText(/Dedicated server console command/i)).toBeDisabled();

    // Mobile queue drawer opens and closes with Escape.
    await user.click(screen.getByRole("button", { name: /Open PR queue/i }));
    expect(document.getElementById("pr-queue-sidebar")).toHaveClass("open");
    await user.keyboard("{Escape}");
    expect(document.getElementById("pr-queue-sidebar")).not.toHaveClass("open");

    expect(errorSpy).not.toHaveBeenCalled();
    errorSpy.mockRestore();
  });

  it("finishes local preparation and points to the separate SSH launch", async () => {
    const user = userEvent.setup();
    const previous = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "prepare_pr_build") return {
        pr_number: samplePr.number, head_sha: samplePr.head_sha, source: "local_cmake",
        binaries: { client_bin: "openmohaa.exe", server_bin: "omohaaded.exe" },
      };
      return previous(cmd);
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    await user.selectOptions(await screen.findByLabelText("Launch mode"), "remote_server_and_client");
    await user.click(screen.getByRole("button", { name: "Prepare local client" }));
    expect(await screen.findByText(/Local client ready/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Prepare local client" })).not.toBeInTheDocument();
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    const start = screen.getByRole("button", { name: "Start remote server + join" });
    expect(start).toBeDisabled();
    expect(screen.getByText("Enter the SSH destination.")).toBeInTheDocument();
    await user.type(screen.getByLabelText("SSH destination"), "qa@ubuntu");
    expect(screen.getByText(/Enter the remote MOHAA folder/)).toBeInTheDocument();
    await user.type(screen.getByLabelText("Remote MOHAA folder"), "/srv/mohaa");
    expect(start).toBeEnabled();
    expect(screen.getByText(/Click Start remote server/)).toBeInTheDocument();
    expect(mockInvoke.mock.calls.some(([cmd]) => cmd === "start_test_session")).toBe(false);
  });

  it("configures SSH separately from the game address and joins with the local client", async () => {
    const user = userEvent.setup();
    const previous = mockInvoke.getMockImplementation()!;
    let hostKnown = false;
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_pr_detail") return [sampleDetail, {
        pr_number: samplePr.number, head_sha: samplePr.head_sha, source: "local_cmake",
        binaries: { client_bin: "openmohaa", server_bin: "omohaaded" },
      }];
      if (cmd === "start_test_session" && !hostKnown) throw new Error("Host key verification failed.");
      if (cmd === "start_test_session") return {
        ...sampleBootstrap.session, active: true, server_ready: true, server_running: true,
        game_host: "game.example.org", port: 12203, pr_number: samplePr.number,
        mode: "remote_server_and_client", client_count: 1,
      };
      return previous(cmd);
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    await user.selectOptions(await screen.findByLabelText("Launch mode"), "remote_server_and_client");
    const start = screen.getByRole("button", { name: "Start remote server + join" });
    expect(start).toBeDisabled();
    const storage = screen.getByLabelText("Server storage");
    expect(storage).toHaveValue("persistent");
    await user.selectOptions(storage, "sandbox");
    expect(screen.getByText(/temporary server folder/)).toBeInTheDocument();
    await user.type(screen.getByLabelText("SSH destination"), "qa@ubuntu");
    const setupCommand = screen.getByLabelText("First SSH connection");
    expect(setupCommand).toHaveValue("ssh -a -x -o ClearAllForwardings=yes qa@ubuntu true");
    await user.type(screen.getByLabelText("SSH port"), "2222");
    await user.type(screen.getByLabelText("Remote MOHAA folder"), "/srv/mohaa");
    await user.type(screen.getByLabelText(/Game address/), "game.example.org");
    const consoleTabs = within(screen.getByRole("group", { name: /Console source filter/i }));
    await user.click(consoleTabs.getByRole("button", { name: "Build" }));
    await user.click(start);
    await waitFor(() => expect(consoleTabs.getByRole("button", { name: "Server" })).toHaveAttribute("aria-pressed", "true"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Host key verification failed.");
    expect(setupCommand).toHaveValue("ssh -a -x -o ClearAllForwardings=yes -p 2222 qa@ubuntu true");
    hostKnown = true;
    await user.click(start);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(mockInvoke).toHaveBeenCalledWith("save_settings", {
      settings: expect.objectContaining({ remote: {
        storage: "sandbox", destination: "qa@ubuntu", ssh_port: 2222, assets_dir: "/srv/mohaa", game_host: "game.example.org",
      }}),
    });
    expect(mockInvoke).toHaveBeenCalledWith("start_test_session", {
      input: expect.objectContaining({ pr_number: 278, head_sha: samplePr.head_sha,
        mode: "remote_server_and_client", port: 12203 }),
    });
    expect(await screen.findByText("Running on game.example.org:12203")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop session" })).toBeEnabled();
  });

  it("shows steps, time left and Stop during an active remote build", async () => {
    const user = userEvent.setup();
    const previous = mockInvoke.getMockImplementation()!;
    const building = {
      ...sampleBootstrap.session, active: true, server_running: true, pr_number: samplePr.number,
      mode: "remote_server_and_client", game_host: "game.example.org", port: 12203,
      remote_startup: {
        stage: "Building Linux server", elapsed_secs: 1264, remaining_secs: 1178,
        idle_secs: 22, last_update_secs: 2, completed: 134, total: 351,
      },
    };
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_app_bootstrap") return { ...sampleBootstrap, session: building };
      if (cmd === "get_session_status") return building;
      if (cmd === "stop_test_session") return sampleBootstrap.session;
      return previous(cmd);
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    const bar = await screen.findByRole("progressbar", { name: "Linux server build" });
    expect(bar).toHaveAttribute("aria-valuenow", "134");
    expect(bar).toHaveAttribute("aria-valuemax", "351");
    expect(screen.getByText(/134 of 351 steps complete/)).toHaveTextContent("21:04 elapsed · 19:38 until timeout");
    expect(screen.getByText(/Last step 22s ago/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Build" }));
    await user.click(screen.getByRole("button", { name: /View Linux progress/ }));
    expect(screen.getByRole("button", { name: "Server" })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Stop session" }));
    expect(mockInvoke).toHaveBeenCalledWith("stop_test_session");
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
  });

  it("waits for Stop and restarts the same remote session with a fresh password", async () => {
    const user = userEvent.setup();
    const previous = mockInvoke.getMockImplementation()!;
    let finishStop!: () => void;
    let active = false;
    const running = { ...sampleBootstrap.session, active: true, server_ready: true,
      server_running: true, pr_number: samplePr.number, game_host: "ubuntu", port: 12203 };
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_app_bootstrap") return { ...sampleBootstrap, settings: {
        ...sampleBootstrap.settings, remote: { destination: "qa@ubuntu", ssh_port: null,
          assets_dir: "/srv/mohaa", game_host: "", password_login: true },
      }};
      if (cmd === "get_pr_detail") return [sampleDetail, {
        pr_number: samplePr.number, head_sha: samplePr.head_sha, source: "local_cmake",
        binaries: { client_bin: "openmohaa", server_bin: "omohaaded" },
      }];
      if (cmd === "start_test_session") { active = true; return running; }
      if (cmd === "get_session_status" && active) return running;
      if (cmd === "stop_test_session") {
        active = false;
        await new Promise<void>((resolve) => { finishStop = resolve; });
        return sampleBootstrap.session;
      }
      return previous(cmd);
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    await user.selectOptions(await screen.findByLabelText("Launch mode"), "remote_server_and_client");
    await user.type(screen.getByLabelText("SSH password"), "first");
    await user.click(screen.getByRole("button", { name: "Start remote server + join" }));
    await user.click(await screen.findByRole("button", { name: "Stop session" }));
    expect(screen.getByRole("button", { name: "Stopping…" })).toBeDisabled();
    finishStop();
    const field = await screen.findByLabelText("SSH password");
    expect(field).toHaveValue("");
    await user.type(field, "second{Enter}");
    expect(await screen.findByRole("button", { name: "Stop session" })).toBeEnabled();
    const launches = mockInvoke.mock.calls.filter(([cmd]) => cmd === "start_test_session");
    expect(launches.map(([, args]) => args.sshLogin.password)).toEqual(["first", "second"]);
    expect(launches[1][1].input).toEqual(launches[0][1].input);
  });

  it("reuses the SSH password until forgotten without sending it back to the UI", async () => {
    const user = userEvent.setup();
    const previous = mockInvoke.getMockImplementation()!;
    let remembered = false;
    let active = false;
    const running = { ...sampleBootstrap.session, active: true, server_ready: true,
      server_running: true, pr_number: samplePr.number, game_host: "ubuntu", port: 12203 };
    mockInvoke.mockImplementation(async (cmd: string, args) => {
      if (cmd === "get_app_bootstrap") return { ...sampleBootstrap, settings: {
        ...sampleBootstrap.settings, remote: { destination: "qa@ubuntu", ssh_port: null,
          assets_dir: "/srv/mohaa", game_host: "", password_login: true },
      }};
      if (cmd === "get_pr_detail") return [sampleDetail, {
        pr_number: samplePr.number, head_sha: samplePr.head_sha, source: "local_cmake",
        binaries: { client_bin: "openmohaa", server_bin: "omohaaded" },
      }];
      if (cmd === "has_ssh_password") return remembered && args.destination === "qa@ubuntu" && args.port === null;
      if (cmd === "forget_ssh_password") { remembered = false; return; }
      if (cmd === "start_test_session") { active = remembered = true; return running; }
      if (cmd === "get_session_status" && active) return running;
      if (cmd === "stop_test_session") { active = false; return sampleBootstrap.session; }
      return previous(cmd);
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    await user.selectOptions(await screen.findByLabelText("Launch mode"), "remote_server_and_client");
    await user.type(screen.getByLabelText("SSH password"), "fixture{Enter}");
    await user.click(await screen.findByRole("button", { name: "Stop session" }));
    await screen.findByText("SSH password remembered until exit");
    expect(screen.queryByLabelText("SSH password")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Start remote server + join" }));
    await user.click(await screen.findByRole("button", { name: "Stop session" }));
    const launches = mockInvoke.mock.calls.filter(([cmd]) => cmd === "start_test_session");
    expect(launches.map(([, args]) => args.sshLogin.password)).toEqual(["fixture", null]);
    await user.click(await screen.findByRole("button", { name: "Forget password" }));
    expect(await screen.findByLabelText("SSH password")).toHaveValue("");
    expect(screen.getByRole("button", { name: "Start remote server + join" })).toBeDisabled();
  });

  it("keeps failed passwords out of settings without falling back to key login", async () => {
    const user = userEvent.setup();
    const previous = mockInvoke.getMockImplementation()!;
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_pr_detail") return [sampleDetail, {
        pr_number: samplePr.number, head_sha: samplePr.head_sha, source: "local_cmake",
        binaries: { client_bin: "openmohaa", server_bin: "omohaaded" },
      }];
      if (cmd === "start_test_session") throw new Error("SSH login failed.");
      return previous(cmd);
    });
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    await user.selectOptions(await screen.findByLabelText("Launch mode"), "remote_server_and_client");
    await user.selectOptions(screen.getByLabelText("SSH login"), "password");
    const start = screen.getByRole("button", { name: "Start remote server + join" });
    const password = screen.getByLabelText("SSH password");
    expect(password).toHaveAttribute("type", "password");
    await user.type(screen.getByLabelText("SSH host"), "ubuntu.example.org");
    await user.type(screen.getByLabelText("SSH username"), "root");
    await user.type(screen.getByLabelText("Remote MOHAA folder"), "/srv/mohaa");
    await user.type(password, "discard");
    expect(start).toBeDisabled();
    expect(screen.getByRole("alert")).toHaveTextContent("non-root");
    await user.clear(screen.getByLabelText("SSH username"));
    await user.type(screen.getByLabelText("SSH username"), "tester");
    expect(password).toHaveValue("");
    expect(start).toBeDisabled();
    expect(screen.queryByLabelText("First SSH connection")).not.toBeInTheDocument();
    expect(screen.getByText("Enter your SSH password and press Enter to connect.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Prepare local client" })).not.toBeInTheDocument();
    const secret = " test-only & stuff ";
    await user.type(password, secret);
    await user.click(start);
    expect(await screen.findByRole("alert")).toHaveTextContent("SSH login failed.");
    expect(password).toHaveValue("");
    expect(start).toBeDisabled();
    const saved = mockInvoke.mock.calls.filter(([cmd]) => cmd === "save_settings");
    expect(saved).toHaveLength(1);
    expect(JSON.stringify(saved)).not.toContain(secret);
    expect(saved[0][1].settings.remote).toMatchObject({
      destination: "tester@ubuntu.example.org", password_login: true,
    });
    expect(mockInvoke).toHaveBeenCalledWith("start_test_session", {
      input: expect.objectContaining({ mode: "remote_server_and_client" }),
      sshLogin: { destination: "tester@ubuntu.example.org", ssh_port: null, password: secret },
    });
  });

  it("exports the exact PR revision without creating a local launch target", async () => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    await user.click(await screen.findByRole("button", { name: "Export Linux server" }));
    expect(mockInvoke).toHaveBeenCalledWith("export_linux_server", {
      prNumber: 278, headSha: samplePr.head_sha,
    });
    expect(await screen.findByText(/Linux server saved to .*32b1acea-linux-x86_64/)).toBeInTheDocument();
    expect(screen.getByLabelText(/Launch mode/i)).toHaveValue("server_and_client");
    expect(screen.queryByRole("button", { name: /^Start server/i })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Build locally" })).toBeEnabled();
  });

  it("supports building server binaries only and blocks client launch on server-only builds", async () => {
    const user = userEvent.setup();
    mockInvoke.mockImplementation(async (cmd: string) => {
      switch (cmd) {
        case "get_app_bootstrap":
          return sampleBootstrap;
        case "list_prs":
          return [samplePr];
        case "get_pr_detail":
          return [sampleDetail, null];
        case "prepare_pr_build":
          return {
            pr_number: samplePr.number,
            head_sha: samplePr.head_sha,
            source: "local_cmake_server",
            binaries: {
              server_bin: "/tmp/builds/pr-278-32b1acea-server/omohaaded",
              client_bin: null,
              lib_dir: "/tmp/builds/pr-278-32b1acea-server",
              root_dir: "/tmp/builds/pr-278-32b1acea-server",
            },
          };
        case "get_session_status":
          return sampleBootstrap.session;
        default:
          return null;
      }
    });

    render(<App />);
    await user.click(await screen.findByRole("button", { name: /#278/i }));
    expect(
      await screen.findByRole("heading", { name: /Harden server voting/i }),
    ).toBeInTheDocument();

    const modeSelect = screen.getByLabelText(/Launch mode/i);
    expect(modeSelect).toHaveValue("server_and_client");

    const serverOnlyCheckbox = screen.getByLabelText(/Build server binaries only/i);
    await user.click(serverOnlyCheckbox);
    expect(serverOnlyCheckbox).toBeChecked();
    expect(modeSelect).toHaveValue("server_only");

    await user.click(screen.getByRole("button", { name: /^Build server only$/i }));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("prepare_pr_build", {
        input: {
          pr_number: 278,
          head_sha: samplePr.head_sha,
          source: "local_cmake",
          artifact_url: null,
          build_target: "server_only",
        },
      });
    });

    expect(await screen.findByText(/Server-only build/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Start server$/i })).toBeEnabled();

    await user.selectOptions(modeSelect, "server_and_client");
    expect(screen.getByText(/Prepared build is server-only/i)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Start server \+ client/i })).toBeDisabled();
  });

  it("keeps scrollback stable, filters lines and opens the local server log", async () => {
    const user = userEvent.setup();
    const props = { remoteLaunch: 1, remoteStarting: false, serverRunning: true,
      onClearLogs: vi.fn(), onSendCommand: vi.fn() };
    const entry = (line: string) => ({ source: "server", stream: "stdout", line });
    const { rerender } = render(<ConsoleDrawer {...props} logs={[entry("first")]} />);
    const output = screen.getByRole("log");
    Object.defineProperties(output, { scrollHeight: { value: 800 }, clientHeight: { value: 190 } });
    fireEvent.scroll(output, { target: { scrollTop: 80 } });
    rerender(<ConsoleDrawer {...props} logs={[entry("map loaded"), entry("joined")]} />);
    expect(output.scrollTop).toBe(80);
    expect(output).toHaveTextContent("first");
    await user.click(screen.getByRole("button", { name: "Resume scroll" }));
    expect(output).toHaveTextContent("joined");
    expect(output.scrollTop).toBe(800);
    await user.type(screen.getByLabelText("Filter console lines"), "MAP");
    expect(output).toHaveTextContent("map loaded");
    expect(output).not.toHaveTextContent("joined");
    await user.click(screen.getByRole("button", { name: "Open log" }));
    expect(mockInvoke).toHaveBeenCalledWith("open_server_log");
  });

  it("sends console commands and switches filter from build to server", async () => {
    const user = userEvent.setup();
    const activeSession = {
      ...sampleBootstrap.session,
      active: true,
      pr_number: 278,
      port: 12203,
      map: "dm/mohdm1",
      mode: "server_only" as const,
      server_running: true,
      server_ready: true,
      server_pid: 4242,
    };
    mockInvoke.mockImplementation(async (cmd: string) => {
      switch (cmd) {
        case "get_app_bootstrap":
          return { ...sampleBootstrap, session: activeSession };
        case "list_prs":
          return [samplePr];
        case "get_session_status":
          return activeSession;
        case "send_server_command":
          return null;
        default:
          return null;
      }
    });

    render(<App />);
    const consoleGroup = within(await screen.findByRole("group", { name: /Console source filter/i }));
    const buildBtn = consoleGroup.getByRole("button", { name: /^Build$/i });
    const serverBtn = consoleGroup.getByRole("button", { name: /^Server$/i });
    await user.click(buildBtn);
    expect(buildBtn).toHaveAttribute("aria-pressed", "true");

    const cmdInput = screen.getByLabelText(/Dedicated server console command/i);
    await waitFor(() => {
      expect(cmdInput).toBeEnabled();
    });
    await user.type(cmdInput, "  status  ");
    await user.click(screen.getByRole("button", { name: /^Send$/i }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith("send_server_command", { command: "status" });
    });
    expect(serverBtn).toHaveAttribute("aria-pressed", "true");
  });
});
