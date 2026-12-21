"""Probe a real OwnTerm TUI using an isolated tmux server, PTY clients and no model."""

import argparse
import fcntl
import json
import os
import pty
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
from contextlib import contextmanager
from pathlib import Path

SIGNALS = {
    "terminate": signal.SIGTERM,
    "hangup": signal.SIGHUP,
    "sigint": signal.SIGINT,
}
MODES = ["reconnect", "shell", "interrupt", "error", *SIGNALS]
NAME = "ownterm-probe"
MARKER = "draft-72"
FLAGS = "#{cursor_flag}:#{mouse_any_flag}:#{mouse_button_flag}:#{mouse_standard_flag}:#{mouse_utf8_flag}:#{mouse_sgr_flag}:#{alternate_on}"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def wait_until(predicate, label, timeout=15):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        result = predicate()
        if result:
            return result
        time.sleep(0.08)
    raise RuntimeError(f"Timed out: {label}")


def pane(binary, mode):
    # Stay alive after the child exits to inspect the pane before tmux resets it.
    require(
        Path.cwd() == Path.home()
        and "TMUX" in os.environ
        and Path.cwd().name.startswith("ot-"),
        "The internal helper requires the disposable tmux profile",
    )
    before = termios.tcgetattr(0)
    args = [binary, "--invalid-probe-option"] if mode == "error" else [binary]
    with subprocess.Popen(args) as child:
        Path("child").write_text(str(child.pid))
        while child.poll() is None:
            if mode in SIGNALS and Path("terminate").is_file():
                child.send_signal(SIGNALS[mode])
                break
            time.sleep(0.05)
        code = child.wait()
    after = termios.tcgetattr(0)
    # PENDIN is kernel input state on Darwin, not a configured terminal mode.
    for attrs in [before, after]:
        attrs[3] &= ~getattr(termios, "PENDIN", 0)
    changed = {
        key: [repr(old), repr(new)]
        for key, old, new in zip(
            ("iflag", "oflag", "cflag", "lflag", "ispeed", "ospeed", "cc"),
            before,
            after,
        )
        if old != new
    }
    Path("result.tmp").write_text(
        json.dumps(
            {"status": code, "termios_restored": not changed, "changed": changed}
        )
    )
    Path("result.tmp").rename("result")
    time.sleep(30)


ATTACH = """import fcntl, os, sys, termios
fcntl.ioctl(0, termios.TIOCSCTTY, 0)
os.execv(sys.argv[1], sys.argv[1:])
"""


@contextmanager
def client(prefix, home, env):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
        proc = subprocess.Popen(
            [sys.executable, "-I", "-c", ATTACH, *prefix, "attach-session", "-t", NAME],
            cwd=home,
            env=env,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            start_new_session=True,
        )
        stop = threading.Event()

        def drain():
            while not stop.is_set():
                if select.select([master], [], [], 0.1)[0] and not os.read(
                    master, 65536
                ):
                    break

        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        try:
            yield proc
        finally:
            try:
                if proc.poll() is None:
                    proc.kill()
                proc.wait(timeout=5)
            finally:
                stop.set()
                reader.join(timeout=1)
    finally:
        os.close(slave)
        os.close(master)


def probe(binary, tmux, home, mode, verbose=False):
    sock = home / "tmux.sock"
    prefix = [tmux, "-S", str(sock), "-f", "/dev/null"]
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(home),
        "SHELL": "/bin/bash",
        "LANG": "en_US.UTF-8",
        "TERM": "xterm-256color",
        "OWNTERM_LOCAL_ONLY": "1",
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_STATE_HOME": str(home / ".state"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "TMPDIR": str(home),
    }
    require(
        home.stat().st_uid == os.getuid() and home.stat().st_mode & 0o077 == 0,
        "Expected a private temporary directory",
    )

    def run(*args, check=True):
        result = subprocess.run(
            [*prefix, *args],
            cwd=home,
            env=env,
            text=True,
            capture_output=True,
            check=False,
            timeout=8,
        )
        if check and result.returncode:
            raise RuntimeError(f"tmux {args[0]}: {result.stderr.strip()}")
        return result.stdout.rstrip()

    def info(fmt):
        return run("display-message", "-t", NAME, "-p", fmt)

    def screen():
        return run("capture-pane", "-p", "-t", NAME)

    def frame(marker):
        wait_until(lambda: marker in screen(), f"render {marker}")
        text = screen()
        require(
            "Sign in to continue" not in text and "panicked" not in text,
            "Unexpected UI",
        )
        if verbose:
            print(text, flush=True)

    def send(*args):
        run("send-keys", "-t", NAME, *args)

    def command(text):
        send("-l", "!")
        frame("Shell mode")
        send("-l", text)
        frame(text[-12:])
        time.sleep(0.3)
        require(
            "Shell mode" in screen(),
            "Refusing to submit outside shell mode",
        )
        send("Enter")

    def running():
        lock = home / "foreground"
        if not lock.exists():
            return False
        with lock.open("r+") as stream:
            try:
                fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return True
            return False

    try:
        run(
            "new-session",
            "-d",
            "-s",
            NAME,
            "-x",
            "120",
            "-y",
            "36",
            sys.executable,
            "-I",
            str(Path(__file__).resolve()),
            "--pane",
            str(binary),
            mode,
        )
        require(
            sock.is_socket() and sock.stat().st_uid == os.getuid(),
            "Unexpected tmux socket",
        )
        run("set-option", "-t", NAME, "status", "off")
        run("set-option", "-t", NAME, "destroy-unattached", "off")
        wait_until(lambda: (home / "child").is_file(), "child launch")
        if mode != "error":
            wait_until(
                lambda: "OwnTerm" in screen() and "Starting shell..." not in screen(),
                "shell ready",
            )
            frame("OwnTerm")
            require(
                info("#{alternate_on}") == "1", "Expected an active alternate screen"
            )
            pid = int((home / "child").read_text())
            require(pid > 0, "Invalid process id")
            if mode == "reconnect":
                original = info("#{session_id}:#{pane_id}:#{pane_tty}")
                with client(prefix, home, env) as first:
                    wait_until(
                        lambda: info("#{session_attached}") == "1", "first attachment"
                    )
                    run("resize-window", "-t", NAME, "-x", "32", "-y", "12")
                    wait_until(
                        lambda: info("#{pane_width}:#{pane_height}") == "32:12",
                        "narrow pane",
                    )
                    send("-l", MARKER)
                    frame(MARKER)
                    first.kill()
                    first.wait(timeout=5)
                wait_until(
                    lambda: info("#{session_attached}") == "0", "client disconnect"
                )
                require(MARKER in screen(), "Draft lost after disconnect")
                with client(prefix, home, env):
                    wait_until(
                        lambda: info("#{session_attached}") == "1", "reattachment"
                    )
                    run("resize-window", "-t", NAME, "-x", "120", "-y", "36")
                    wait_until(
                        lambda: info("#{pane_width}:#{pane_height}") == "120:36",
                        "wide pane",
                    )
                    frame(MARKER)
                    require(
                        info("#{session_id}:#{pane_id}:#{pane_tty}") == original,
                        "Reconnection replaced the pane",
                    )
                    os.kill(pid, 0)
                    send("C-c")
                    wait_until(
                        lambda: MARKER not in screen(), "Ctrl+C clears unsent draft"
                    )
                    send("-l", "new-draft")
                    frame("new-draft")
                    send("C-c")
                    wait_until(
                        lambda: "new-draft" not in screen(), "clear second draft"
                    )
                    run("detach-client", "-s", NAME)
                send("C-d")
            elif mode == "shell":
                command(f"touch {home}/started; sleep 20")
                wait_until(
                    lambda: (home / "started").is_file(), "shell command started"
                )
                send("C-c")
                time.sleep(0.8)
                command(f"touch {home}/ready")
                wait_until(
                    lambda: (home / "ready").is_file(),
                    "shell accepts input after interrupt",
                    timeout=5,
                )
                send("C-d")
            elif mode == "interrupt":
                send("C-c")
                send("C-c")
            else:
                # Hold a kernel lock for the lifetime of a real foreground job. The
                # watchdog bounds a failed probe even if the TUI leaves an orphan.
                worker = home / "foreground-job"
                worker.write_text(
                    f"#!{sys.executable} -I\n"
                    "import fcntl, os, time\n"
                    "with open(os.path.expanduser('~/foreground'), 'w') as stream:\n"
                    "    fcntl.flock(stream, fcntl.LOCK_EX)\n"
                    "    time.sleep(45)\n"
                )
                worker.chmod(0o700)
                command(str(worker))
                wait_until(running, "foreground job holds its lock")
                (home / "terminate").touch()
        wait_until(lambda: (home / "result").is_file(), "TUI exit")
        result = json.loads((home / "result").read_text())
        flags = info(FLAGS)
        print(
            f"{mode}: {result}, cursor:mouse(any,button,standard,utf8,sgr):alternate={flags}",
            flush=True,
        )
        status = result["status"]
        if mode in SIGNALS:
            wait_until(lambda: not running(), "foreground job cleanup", timeout=4)
            require(
                status in (0, -SIGNALS[mode], 128 + SIGNALS[mode]),
                "Unexpected signal status",
            )
        else:
            require(
                status > 0 if mode == "error" else status == 0, "Unexpected exit status"
            )
        require(result["termios_restored"], "Terminal modes changed after exit")
        require(flags == "1:0:0:0:0:0:0", f"Terminal flags not restored: {flags}")
    finally:
        run("kill-server", check=False)
        wait_until(
            lambda: not run("list-sessions", check=False),
            "private server cleanup",
            timeout=5,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--mode", choices=[*MODES, "all"], default="reconnect")
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    tmux = shutil.which("tmux")
    require(tmux is not None, "Install tmux")
    modes = MODES if args.mode == "all" else [args.mode]
    for mode in modes:
        with tempfile.TemporaryDirectory(prefix="ot-", dir="/tmp") as work:
            probe(binary, tmux, Path(work).resolve(), mode, args.verbose)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--pane":
        pane(sys.argv[2], sys.argv[3])
    else:
        main()
