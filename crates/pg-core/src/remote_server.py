# SPDX-License-Identifier: GPL-3.0-only
"""Run as the test user on Linux. SSH stdin owns the build and server lifetime."""
import hashlib
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time


def stop(*_):
    raise SystemExit(0)


def build_jobs():
    # Keep at most four compilers, and leave room for the OS on smaller hosts.
    jobs = min(4, len(os.sched_getaffinity(0)))
    try:
        available = int(Path("/proc/meminfo").read_text().split("MemAvailable:")[1].split()[0]) * 1024
        jobs = min(jobs, max(1, available // (1024 ** 3)))
    except (OSError, ValueError, IndexError):
        pass
    group = Path("/sys/fs/cgroup")
    try:
        limit = int((group / "memory.max").read_text())
        used = int((group / "memory.current").read_text())
        jobs = min(jobs, max(1, (limit - used) // (1024 ** 3)))
    except (OSError, ValueError):
        pass
    try:
        quota, period = (group / "cpu.max").read_text().split()
        jobs = min(jobs, max(1, int(quota) // int(period)))
    except (OSError, ValueError, ZeroDivisionError):
        pass
    return jobs


class BuildProgress:
    """Sample Ninja's completed edges without disturbing the subprocess log offset."""

    def __init__(self, log):
        self.fd = log.fileno()
        self.offset = os.fstat(self.fd).st_size
        self.partial = b""
        self.steps = self.reported = None
        self.started = self.changed = self.sent = time.monotonic()

    def update(self, final=False):
        now = time.monotonic()
        end = os.fstat(self.fd).st_size
        while self.offset < end:
            chunk = os.pread(self.fd, min(65536, end - self.offset), self.offset)
            if not chunk:
                break
            self.offset += len(chunk)
            lines = (self.partial + chunk).split(b"\n")
            self.partial = lines.pop()[:64]
            for line in lines:
                match = re.match(rb"PG_STEP (\d{1,9})/(\d{1,9}) ", line)
                if match:
                    done, total = map(int, match.groups())
                    if 0 < done <= total and (not self.steps or done > self.steps[0]):
                        self.steps = (done, total)
                        self.changed = now

        advanced = self.steps != self.reported
        report_step = advanced and (final or not self.reported or now - self.sent >= 2)
        heartbeat = not final and now - self.sent >= 10
        if not (report_step or heartbeat):
            return
        elapsed = int(now - self.started)
        detail = "%d/%d steps complete" % self.steps if self.steps else "waiting for first step"
        idle = int(now - self.changed)
        quiet = f" \u00b7 no new step in {idle}s" if idle >= 10 else ""
        print(f"Linux build \u00b7 {detail} \u00b7 {elapsed}s elapsed{quiet}", flush=True)
        self.sent, self.reported = now, self.steps


def supervise(args, cwd, log=None):
    # Build steps must never consume the interactive console input.
    server = log is None
    progress = BuildProgress(log) if args[:2] == ("cmake", "--build") else None
    env = {**os.environ, "GIT_TERMINAL_PROMPT": "0"}
    if progress:
        env["NINJA_STATUS"] = "PG_STEP %f/%t "
    child = subprocess.Popen(
        args, cwd=cwd, stdin=subprocess.PIPE if server else subprocess.DEVNULL,
        stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
        env=env,
    )
    try:
        while child.poll() is None:
            if progress:
                progress.update()
            if select.select([sys.stdin], [], [], 0.25)[0]:
                data = os.read(0, 4096)
                if not data:
                    if server:
                        # Give the engine a chance to save and shut down before signalling it.
                        try:
                            child.stdin.write(b"quit\n")
                            child.stdin.flush()
                            child.wait(timeout=2)
                        except (BrokenPipeError, subprocess.TimeoutExpired):
                            pass
                    stop()
                if server:
                    child.stdin.write(data)
                    child.stdin.flush()
                elif data.strip() == b"quit":
                    stop()
        if progress:
            progress.update(final=True)
        if child.returncode:
            if log:
                log.seek(max(0, log.tell() - 4096))
                tail = log.read().decode(errors="replace")
                print(tail, file=sys.stderr)
                if "Killed signal terminated program" in tail or "out of memory" in tail.lower():
                    raise SystemExit("The Linux compiler was killed. Check available RAM and the server's memory limit before retrying.")
            raise SystemExit(f"{args[0]} exited with code {child.returncode}")
    finally:
        if child.poll() is None:
            os.killpg(child.pid, signal.SIGTERM)
            try:
                child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()


def build(req, root, work):
    sha = req["sha"]
    dest = root / sha
    if all((dest / name).is_file() for name in ("omohaaded", "game.so")):
        print(f"Using cached Linux server {sha[:8]}")
        return dest
    missing = [tool for tool in ("git", "cmake", "ninja", "g++", "gcc", "bison", "flex")
               if not shutil.which(tool)]
    if missing:
        raise SystemExit("Missing remote build tools: " + ", ".join(missing)
                         + ". Ask the Ubuntu administrator to install git cmake ninja-build build-essential bison flex.")
    src = work / "source"
    src.mkdir()
    with tempfile.TemporaryFile() as log:
        def run(*cmd):
            supervise(cmd, src, log)

        print(f"Fetching PR #{req['pr']} ({sha[:8]}) on Linux...")
        run("git", "init", "-q")
        run("git", "fetch", "--depth=1", f"https://github.com/{req['repo']}.git",
            f"refs/pull/{req['pr']}/head")
        head = subprocess.check_output(["git", "rev-parse", "FETCH_HEAD"], cwd=src).decode().strip()
        if head != sha:
            raise SystemExit("PR changed. Refresh the PR and rebuild the local client.")
        run("git", "checkout", "-q", "--detach", sha)
        print("Configuring dedicated server...")
        jobs = build_jobs()
        # GCC's -flto=auto can start more workers than Ninja's --parallel limit.
        options = []
        if jobs < 4:
            print("Limiting memory use by skipping link-time optimization on this host.")
            options.append("-DCMAKE_INTERPROCEDURAL_OPTIMIZATION_RELEASE=OFF")
        run("cmake", "-G", "Ninja", "-B", "build", "-DCMAKE_BUILD_TYPE=Release",
            "-DBUILD_SERVER=ON", "-DBUILD_CLIENT=OFF", "-DBUILD_GAME_LIBRARIES=ON",
            "-DBUILD_RENDERER_GL1=OFF", "-DBUILD_RENDERER_GL2=OFF", "-DBUILD_TESTING=OFF", *options)
        print(f"Building omohaaded and game.so on Linux (parallel jobs: {jobs}).")
        run("cmake", "--build", "build", "--parallel", str(jobs), "--target", "omohaaded", "game")
    stage = work / "bin"
    stage.mkdir()
    for name in ("omohaaded", "game.so"):
        shutil.copy2(src / "build" / "Release" / name, stage / name)
    try:
        stage.rename(dest)
    except OSError:
        if not all((dest / name).is_file() for name in ("omohaaded", "game.so")):
            raise
    return dest


def server_home(req, work):
    mode = req.get("storage", "persistent")
    if mode == "sandbox":
        return work
    if mode != "persistent":
        raise SystemExit("Unknown server storage mode. Choose Persistent or Sandbox.")

    # Keep the same home across commits, separate from disposable build work.
    identity = [req["repo"].lower(), str(Path(req["assets"]).resolve()), req["game"]]
    key = hashlib.sha256(json.dumps(identity).encode()).hexdigest()[:16]
    root = Path.home() / ".local" / "share" / "proving-ground" / "servers"
    home = root / f"pr-{int(req['pr'])}-port-{int(req['port'])}-{key}"
    try:
        home.mkdir(mode=0o700, parents=True, exist_ok=True)
        if home.is_symlink() or home.stat().st_uid != os.getuid() or not os.access(home, os.W_OK | os.X_OK):
            raise PermissionError("Expected a writable directory owned by the SSH user")
    except OSError as err:
        raise SystemExit(f"Cannot use persistent server folder {home}: {err}. Check permissions or choose Sandbox.") from err
    return home


def main():
    if os.getuid() == 0:
        raise SystemExit("Choose a non-root SSH test account.")
    signal.signal(signal.SIGHUP, stop)
    signal.signal(signal.SIGTERM, stop)
    req = json.loads(sys.stdin.buffer.readline())
    assets = Path(req["assets"])
    for game in {"main", ("main", "mainta", "maintt")[int(req["game"])]}:
        folder = assets / game
        if not os.access(folder, os.R_OK | os.X_OK) or not folder.is_dir() or not any(
            p.suffix.lower() == ".pk3" and p.is_file() and os.access(p, os.R_OK)
            for p in folder.iterdir()
        ):
            raise SystemExit(f"No readable .pk3 files in {folder}. Select the Linux folder containing main/ and check file access.")
    root = Path.home() / ".cache" / "proving-ground" / "servers"
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root, prefix="session-") as tmp:
        home = server_home(req, Path(tmp))
        mode = req.get("storage", "persistent")
        print(f"Server storage: {mode} ({home})")
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
            try:
                probe.bind(("0.0.0.0", req["port"]))
            except OSError as err:
                raise SystemExit(f"Remote UDP port {req['port']} unavailable: {err}. Choose another game port or stop the other server.")
            # Keep the requested port reserved until the server is ready to bind it.
            binary = build(req, root, Path(tmp))
        print(f"Starting remote server on UDP {req['port']}...")
        supervise(["stdbuf", "-oL", "-eL", "./omohaaded",
                   "+set", "dedicated", "1", "+set", "com_target_game", req["game"],
                   "+set", "fs_basepath", str(assets), "+set", "fs_homepath", str(home),
                   "+set", "net_ip", "0.0.0.0", "+set", "net_port", str(req["port"]),
                   "+set", "sv_pure", "0", "+set", "sv_hostname", f"Proving Ground PR #{req['pr']}",
                   "+set", "g_gametype", str(req["gametype"]), "+map", req["map"]], binary)


if __name__ == "__main__":
    main()
