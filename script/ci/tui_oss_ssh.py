"""Reconnect a real OpenSSH client to an OwnTerm TUI pane via private Unix sockets."""

import fcntl
import json
import os
import pty
import runpy
import select
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import paramiko
from gui_oss_ssh import Probe
from gui_shell_matrix import SANDBOX

HELPER = Path(__file__).resolve().parents[2] / "scripts/test-tui-tmux.py"
TMUX = runpy.run_path(str(HELPER))
require = TMUX["require"]
wait_until = TMUX["wait_until"]
DRAFT = "draft-72"
IDENTITY = "#{session_id}:#{pane_id}:#{pane_tty}:#{pane_pid}"


class Terminal(Probe):
    size = None

    def check_channel_pty_request(self, channel, term, width, height, pw, ph, modes):
        self.size = width, height
        return True


def bridge(channel, size, args, home, env):
    master, slave = pty.openpty()
    try:
        cols, rows = size
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        with subprocess.Popen(
            [sys.executable, "-I", "-c", TMUX["ATTACH"], *args],
            cwd=home,
            env=env,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            start_new_session=True,
        ) as client:
            try:
                channel.settimeout(4)
                deadline = time.monotonic() + 55
                while time.monotonic() < deadline:
                    ready = select.select([channel, master], [], [], 0.1)[0]
                    if channel in ready:
                        data = channel.recv(8192)
                        if not data:
                            return
                        require(os.write(master, data) == len(data), "Short PTY write")
                    if master in ready:
                        channel.sendall(os.read(master, 65536))
                    if client.poll() is not None:
                        channel.send_exit_status(client.returncode)
                        channel.close()
                        return
                raise TimeoutError("tmux client did not exit")
            finally:
                if client.poll() is None:
                    client.kill()
    finally:
        os.close(slave)
        os.close(master)


def serve(listener, key, home, env, prefix, binary, stop):
    for index, size in enumerate([(32, 12), (120, 36)]):
        while not stop.is_set():
            try:
                peer, _ = listener.accept()
                break
            except TimeoutError:
                continue
        else:
            return
        with peer, paramiko.Transport(peer) as transport:
            transport.add_server_key(key)
            probe = Terminal()
            transport.start_server(server=probe)
            channel = transport.accept(8)
            require(channel and probe.started.wait(8), "Missing SSH session")
            require(probe.size == size, f"Unexpected remote PTY size {probe.size}")
            # Never interpret a command from the peer. The second connection can only attach.
            if index == 0:
                command = [
                    "new-session",
                    "-s",
                    "work",
                    sys.executable,
                    "-I",
                    str(HELPER),
                    "--pane",
                    str(binary),
                    "reconnect",
                ]
            else:
                command = ["attach-session", "-t", "work"]
            bridge(channel, size, [*prefix, *command], home, env)


def exercise(binary, home):
    tmux = shutil.which("tmux")
    require(tmux, "Install tmux")
    env = {
        "HOME": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "TMPDIR": str(home),
        "SHELL": "/bin/bash",
        "LANG": "en_US.UTF-8",
        "TERM": "xterm-256color",
        "OWNTERM_LOCAL_ONLY": "1",
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "XDG_STATE_HOME": str(home / ".state"),
    }
    config = home / "tmux.conf"
    config.write_text("set -g status off\nset -g destroy-unattached off\n")
    prefix = ["/usr/bin/sandbox-exec", "-p", SANDBOX, tmux]
    remote = [*prefix, "-S", str(home / "remote.sock"), "-f", str(config)]
    local = [*prefix, "-S", str(home / "local.sock"), "-f", str(config)]
    key = paramiko.RSAKey.generate(2048)
    path = home / "ssh.sock"
    (home / "hosts").write_text(
        f"ownterm-fixture {key.get_name()} {key.get_base64()}\n"
    )
    (home / "ssh_config").write_text(
        f"""Host ownterm-fixture
    User probe
    ProxyCommand /usr/bin/nc -U {path}
    GlobalKnownHostsFile /dev/null
    UserKnownHostsFile {home}/hosts
    StrictHostKeyChecking yes
    IdentityAgent none
    IdentityFile none
    BatchMode yes
    RequestTTY force
    ConnectTimeout 8
"""
    )

    def run(target, *args, check=True):
        proc = subprocess.run(
            [*target, *args],
            check=False,
            env=env,
            cwd=home,
            text=True,
            capture_output=True,
            timeout=8,
        )
        if check and proc.returncode:
            raise RuntimeError(f"{args[0]}: {proc.stderr.strip()}")
        return proc.stdout.rstrip()

    def info(fmt):
        return run(remote, "display-message", "-p", fmt)

    def send(*args):
        run(local, "send-keys", *args)

    def frame(marker):
        def rendered():
            if server.done():
                server.result()
            return marker in run(local, "capture-pane", "-p", check=False)

        try:
            wait_until(rendered, f"SSH frame {marker!r}")
        except Exception:
            print(run(local, "capture-pane", "-p", check=False), file=sys.stderr)
            raise

    def shell_marker(label):
        send("-l", "!")
        frame("Shell mode")
        send("-l", f"echo SSH_''{label}")
        frame(label)
        require("Shell mode" in run(local, "capture-pane", "-p"), "Expected shell")
        send("Enter")
        frame(f"SSH_{label}")

    def connect(cols, rows):
        run(
            local,
            "new-session",
            "-d",
            "-s",
            "client",
            "-x",
            str(cols),
            "-y",
            str(rows),
            "/usr/bin/ssh",
            "-F",
            str(home / "ssh_config"),
            "ownterm-fixture",
        )

    stop = threading.Event()
    with socket.socket(socket.AF_UNIX) as listener, ThreadPoolExecutor(1) as pool:
        listener.bind(str(path))
        listener.listen(1)
        listener.settimeout(0.5)
        server = pool.submit(serve, listener, key, home, env, remote, binary, stop)
        try:
            connect(32, 12)
            frame("OwnTerm")
            wait_until(lambda: info("#{alternate_on}") == "1", "TUI alternate screen")
            identity = info(IDENTITY)
            pid = int((home / "child").read_text())
            shell_marker("BEFORE")
            send("-l", DRAFT)
            frame(DRAFT)
            print(run(local, "capture-pane", "-p"), flush=True)
            run(local, "kill-server")
            wait_until(
                lambda: info("#{session_attached}") == "0", "lost SSH connection"
            )
            require(DRAFT in run(remote, "capture-pane", "-p"), "Lost unsent draft")
            connect(120, 36)
            frame(DRAFT)
            frame("SSH_BEFORE")
            require(info(IDENTITY) == identity, "New session, pane or PTY")
            require(info("#{pane_width}:#{pane_height}") == "120:36", "Wrong resize")
            require(int((home / "child").read_text()) == pid, "TUI PID changed")
            os.kill(pid, 0)
            send("C-c")
            wait_until(
                lambda: DRAFT not in run(local, "capture-pane", "-p"), "clear draft"
            )
            shell_marker("RESUMED")
            print(run(local, "capture-pane", "-p"), flush=True)
            send("C-d")
            wait_until(lambda: (home / "result").is_file(), "normal exit")
            result = json.loads((home / "result").read_text())
            require(result["status"] == 0 and result["termios_restored"], result)
            require(
                info(TMUX["FLAGS"]) == "1:0:0:0:0:0:0", "Terminal state not restored"
            )
            run(remote, "detach-client", "-s", "work")
            server.result(timeout=8)
            print(
                f"SSH reconnect: {identity}, PID {pid}, draft, shell and terminal restored"
            )
        finally:
            stop.set()
            run(local, "kill-server", check=False)
            run(remote, "kill-server", check=False)


if __name__ == "__main__":
    require(sys.platform == "darwin", "Requires macOS with sandbox-exec")
    with tempfile.TemporaryDirectory(prefix="ot-ssh-", dir="/tmp") as work:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
