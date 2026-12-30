# MOHCentral Proving Ground

Desktop PR playtesting workbench for [MOHCentral/openmohaa](https://github.com/MOHCentral/openmohaa). Built with Tauri v2, Rust (`crates/pg-core`), and React + TypeScript for Windows, Linux, and macOS.

## Installing on Linux (x86-64)

Download the package for your distribution from the [latest release](https://github.com/MOHCentral/Proving-Ground/releases/latest). Open the `.deb` on Debian or Ubuntu, or the `.rpm` on Fedora, with your software installer.

For the portable AppImage, run these commands from the download directory with just one Proving Ground AppImage present.

```bash
chmod +x Proving.Ground_*.AppImage
./Proving.Ground_*.AppImage
```

If FUSE is unavailable, run `./Proving.Ground_*.AppImage --appimage-extract-and-run` instead.

## Remote testing over SSH

Run the PR server on a Linux host and play from Windows, macOS or Linux. This workflow needs no Docker or installed Proving Ground on the server.

### Prepare Ubuntu once

Use a dedicated non-root SSH account on an isolated test host. Building and running a PR executes its code as that account, so only select PRs you trust. On Ubuntu 24.04, have the host administrator install the build tools and SSH server.

```bash
sudo apt update
sudo apt install openssh-server python3 ca-certificates git cmake ninja-build build-essential bison flex
```

- Put your own game files on both machines. For example, if the host has `/srv/mohaa/main/`, the remote folder is `/srv/mohaa`. Include `mainta/` or `maintt/` for the expansions. Proving Ground does not upload game data.
- The game listens on IPv4 interfaces. Allow only your testers to reach the game UDP port (default `12203`) through the firewall or VPN. SSH carries the console and build logs. Gameplay goes directly over UDP.

### First SSH connection

Choose **Linux server (SSH) + local client** and select an **SSH login** method. The app remembers the host, account, port and folder.

#### Password

1. Enter the Ubuntu hostname or IP address, non-root username and SSH password. Use the SSH port configured on the server (default `22`). Enter the remote MOHAA folder, for example `/srv/mohaa`.
2. Click **Start remote server + join**. For a new host, compare the displayed fingerprint with the administrator's copy before clicking **Trust server**. Cancel if they differ. The app checks saved keys on later launches and stops if the key changes.
3. After a successful login, Proving Ground remembers the password in memory for the last username, host and SSH port. After **Stop session**, click **Start remote server + join** to reconnect. Choose **Forget password** to clear it sooner. Closing Proving Ground clears it automatically. The SSH password is never written to settings or the OS credential store.

Password mode connects directly to the host without a terminal or a local OpenSSH installation. The Ubuntu account must support SSH password authentication. Use **OpenSSH key** for key-only servers, SSH config aliases and jump hosts.

#### OpenSSH key

Set up key authentication in your desktop SSH client. Confirm that `ssh -o BatchMode=yes tester@ubuntu true` works without prompting. Substitute your own account and host.

If you see `No ED25519 host key is known` or `Host key verification failed`, the SSH client needs to verify the server before the build can start.

1. Ask the administrator for the host fingerprint through a trusted channel. For ED25519 they can run `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on the Ubuntu console.
2. Enter the SSH destination and optional SSH port in Proving Ground. Copy **First SSH connection** into PowerShell or Terminal on the same desktop account. For example, `ssh -a -x -o ClearAllForwardings=yes -p 2222 tester@ubuntu true` connects on SSH port 2222 and exits automatically. Leave the port blank in the app to use your SSH config. The game UDP port is separate.
3. Compare the fingerprint with the administrator's copy. Type `yes` only if they match. If SSH warns that the host key **changed**, stop and contact the administrator.
4. Retry **Start remote server + join**. If the Server tab now shows `Permission denied (publickey)`, check that your key is available to OpenSSH and authorized for the selected Ubuntu account.

### Start a session

1. Select the PR and **Linux server (SSH) + local client** under **Launch mode**. If **Local client ready** appears, skip the local build. Otherwise choose **Prepare local client** or **Download CI build**. A cached local build is already complete. The Ubuntu session starts only when you click **Start remote server + join**.
2. Select your SSH login method, fill in the connection details and set the remote folder. Set **Game address** to the reachable IP or DNS name if the SSH alias differs from the game address.
3. Choose **Start remote server + join**. Watch the Server log while Ubuntu fetches and verifies the commit, builds `omohaaded` and `game.so`, and loads the map. The local client joins when the server is ready.
4. Type `status` in the console to check the players. **Stop session** closes the local client and stops the server. If SSH disconnects, the helper stops its own processes when it detects the closed connection.

### Remote server storage

Choose **Server storage** under **Remote Linux server**. Proving Ground saves your choice on launch. Local launches keep their existing isolated PR folders.

- **Persistent** is the default for new and existing SSH profiles. Imported admins, bans and other files written to the game home survive Stop and updates to the same PR. Each repository, PR, game edition, remote game folder and UDP port gets a separate home under `~/.local/share/proving-ground/servers/` on the SSH account.
- **Sandbox** uses a fresh temporary home and removes it on exit. Switching back to Persistent restores the previous home. Both modes can read the original game data. Sandbox isolates configuration changes, not executable code.

Filter the Server console for `Server storage` to see the exact directory. For PR #289, `sv_admin_import admins.ini` writes hashed accounts to `main/admins.cfg` under that directory for Allied Assault. The original source stays in place. Verify the import with `sv_admin_list` after restarting, then remove any unneeded plaintext copy yourself. Old temporary homes already removed by earlier versions cannot be recovered.

### While the Linux server builds

The first launch compiles the dedicated server on Linux. Proving Ground chooses up to four parallel jobs based on available CPUs and memory. When fewer than four jobs fit, the Release build skips link-time optimization to limit peak memory use. The progress bar counts finished build steps. A large compile or link can take much longer than other steps, so the percentage describes work completed, not an estimate of time remaining.

- **Test Session** shows elapsed time, the last completed step and time left before timeout. Each increase in the completed count restarts the 20-minute timer.
- **Server** reports progress roughly every two seconds while steps finish. During a long step, the Linux helper sends an update every ten seconds. These updates alone do not reset the timer. If they stop, check the SSH connection.
- **Stop session** cancels a build. On timeout, check the Server log, free memory and disk space before retrying. The client joins automatically after the map loads. If it cannot connect, check the game address and UDP port from the tester's computer.

Server binaries are cached by commit in `~/.cache/proving-ground/servers/` on the host. Local extra server arguments are not forwarded. Remote session logs are excluded from GitHub reports. To include logs from a later local test, clear the console after stopping the remote session.

## Server console and logs

Scroll up in **Server** to pause the view. Scroll back to the bottom or click **Resume scroll** to follow new lines. **Filter lines** searches the current console view. The console keeps a limited history.

**Open log** opens the latest server session in your computer's default log viewer, even after Stop. Each launch creates a separate file on the tester's computer. It receives new server output even while the console is paused or filtered. Some text editors require a reload to see changes. **Clear** clears the console view only.

- Windows: `%LOCALAPPDATA%\org.mohcentral.proving-ground\logs\servers`
- Linux: `$XDG_DATA_HOME/org.mohcentral.proving-ground/logs/servers` (usually under `~/.local/share`)

The files exclude typed commands and lines mentioning passwords. They can still contain player names, IP addresses, chat and local paths. Review them before sharing and remove old files when no longer needed.

## Exporting a Linux dedicated server

On Windows, macOS or Linux, start Docker Desktop or Docker Engine in Linux container mode. Select a public OpenMoHAA PR you trust, click **Export Linux server**, and choose a destination folder. The export downloads the build tools and PR source inside a temporary Debian container. It checks the full commit SHA before compiling. If the PR changed, refresh it and try again.

Copy the resulting `openmohaa-pr<number>-<commit>-linux-x86_64.tar.gz` to your Linux x86-64 host. Extract it into an empty directory, keep `omohaaded` and `game.so` together, and add your own `main/` game data. Follow the enclosed `README.txt` to test on loopback UDP port 12203. The host needs glibc and libstdc++ compatible with Debian 12. It can run the binaries without Docker or Proving Ground.

The export leaves your local launch configuration and prepared build intact. Use **Build server binaries only** for a server that runs on the same machine as Proving Ground.

## What it does

- Browse open, closed, or all pull requests from `MOHCentral/openmohaa` (or any configured owner/repo).
- Inspect PR descriptions, changed files, CI build status, and existing Proving Ground test reports.
- Prepare a playable build for any PR commit in two ways:
  1. **CI Artifact download:** finds the matching `Builds` workflow artifact for your OS and architecture (`out-windows-x64`, `out-windows-x86`, `out-windows-arm64`, `out-macos-multiarch-arm64-x86_64`, `out-linux-amd64`, `out-linux-arm64`, `out-linux-i686`, `out-linux-armhf`), extracts it safely, sets executable permissions, and removes macOS quarantine attributes.
  2. **Local Branch Build:** fetches `pull/<N>/head` into a dedicated checkout and compiles server + client with CMake (useful when a PR has no CI run yet).
- Launch a sandboxed local dedicated server (`omohaaded`) and client (`openmohaa`) with isolated `fs_homepath` so your normal game config is never overwritten.
- Support optional **No sound** (`+set s_volume 0 +set s_muted 1` and `SDL_AUDIODRIVER=dummy`, keeping `s_initsound` enabled so `cgame` sound registration does not crash) and **Start minimized** (`+set r_fullscreen 0 +set in_nograb 1 +set r_mode 3` plus OS window hide/minimize).
- Spawn a second client connected to the same local server and send console commands to `omohaaded` stdin.
- Submit structured pass/issue/notes test reports as GitHub PR reviews containing the exact tested commit SHA, OS/arch, game, map, mode, build source, notes, and optional console log excerpt. When reviewing your own PR, GitHub rejects self-approvals so Proving Ground posts the report as a `COMMENT` review and tells you why.

## Linking GitHub

Linking GitHub is needed to download Actions artifacts and post test reports under your username. Tokens are stored in your OS keychain (Windows Credential Manager, macOS Keychain, or Linux Secret Service, with a `0600` file fallback when no keychain service is running).

Three sign-in methods are supported:

1. **GitHub CLI (`gh`):** one-click import from an active `gh auth login` session.
2. **OAuth Device Flow:** configure a GitHub OAuth App Client ID (with Device Flow enabled) in Settings or at build time via `PROVING_GROUND_GITHUB_CLIENT_ID`.
3. **Personal Access Token:** classic token with `public_repo` and `read:user` scopes.

## Game assets

Point Proving Ground to your existing MOHAA parent folder containing `main/` (and optionally `mainta/` for Spearhead and `maintt/` for Breakthrough). On startup, standard Windows, macOS, and Linux installation directories are checked automatically.

## Development

Prerequisites:

- Rust stable (1.94+)
- Node.js 20+ and npm
- On Linux: `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev`, `patchelf`, `libsecret-1-dev`, `libdbus-1-dev`, `pkg-config`

Commands:

```bash
npm install
npm run typecheck
npm test
npm run build

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Run desktop app in development
npx tauri dev

# Start the desktop window minimized
PROVING_GROUND_START_MINIMIZED=1 npx tauri dev
```

## License

GPL-3.0-only. See [LICENSE](LICENSE).
