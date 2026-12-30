# SPDX-License-Identifier: GPL-3.0-only
"""Run as the test user on Linux. SSH stdin owns the build and server lifetime."""
import json
import os
from pathlib import Path
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile


def stop(*_):
    raise SystemExit(0)


def supervise(args, cwd, log=None):
    # Build steps must never consume the interactive console input.
    server = log is None
    child = subprocess.Popen(
        args, cwd=cwd, stdin=subprocess.PIPE if server else subprocess.DEVNULL,
        stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
        env={**os.environ, "GIT_TERMINAL_PROMPT": "0"},
    )
    try:
        while child.poll() is None:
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
        if child.returncode:
            if log:
                log.seek(max(0, log.tell() - 4096))
                print(log.read().decode(errors="replace"), file=sys.stderr)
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
        raise SystemExit("Missing remote build tools: " + ", ".join(missing))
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
        run("cmake", "-G", "Ninja", "-B", "build", "-DCMAKE_BUILD_TYPE=Release",
            "-DBUILD_SERVER=ON", "-DBUILD_CLIENT=OFF", "-DBUILD_GAME_LIBRARIES=ON",
            "-DBUILD_RENDERER_GL1=OFF", "-DBUILD_RENDERER_GL2=OFF", "-DBUILD_TESTING=OFF")
        print("Building omohaaded and game.so on Linux. This may take several minutes.")
        run("cmake", "--build", "build", "--parallel", "4", "--target", "omohaaded", "game")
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


def main():
    if os.getuid() == 0:
        raise SystemExit("Choose a non-root SSH test account.")
    signal.signal(signal.SIGHUP, stop)
    signal.signal(signal.SIGTERM, stop)
    req = json.loads(sys.stdin.buffer.readline())
    assets = Path(req["assets"])
    for game in {"main", ("main", "mainta", "maintt")[int(req["game"])]}:
        if not (assets / game).is_dir():
            raise SystemExit(f"Remote game data is missing {game}/")
    root = Path.home() / ".cache" / "proving-ground" / "servers"
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root, prefix="session-") as tmp:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
            try:
                probe.bind(("0.0.0.0", req["port"]))
            except OSError as err:
                raise SystemExit(f"Remote UDP port {req['port']} unavailable: {err}")
            # Keep the requested port reserved until the server is ready to bind it.
            binary = build(req, root, Path(tmp))
        print(f"Starting remote server on UDP {req['port']}...")
        supervise(["stdbuf", "-oL", "-eL", "./omohaaded",
                   "+set", "dedicated", "1", "+set", "com_target_game", req["game"],
                   "+set", "fs_basepath", str(assets), "+set", "fs_homepath", tmp,
                   "+set", "net_ip", "0.0.0.0", "+set", "net_port", str(req["port"]),
                   "+set", "sv_pure", "0", "+set", "sv_hostname", f"Proving Ground PR #{req['pr']}",
                   "+set", "g_gametype", str(req["gametype"]), "+map", req["map"]], binary)


main()
