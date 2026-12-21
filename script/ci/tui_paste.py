"""Measure paste delivery in a real, raw foreground PTY with no shell evaluation."""

import os
import select
import shlex
import shutil
import subprocess
import sys
import tempfile
import termios
import time
import tty
from pathlib import Path


def reader():
    original = termios.tcgetattr(0)
    try:
        tty.setraw(0)
        os.write(1, b"\x1b[?1049h\x1b[?2004lPLAIN_READY")
        for stage in ("plain", "bracketed", "burst"):
            if stage == "bracketed":
                os.write(1, b"\x1b[?2004h\r\nBRACKETS_READY")
            if stage == "burst":
                os.write(1, b"\r\nBURST_READY")
            deadline = time.monotonic() + 15
            data = bytearray()
            while time.monotonic() < deadline:
                if select.select([0], [], [], 0.1)[0]:
                    data.extend(os.read(0, 4096))
                    if b"!" in data:
                        break
            Path(stage).write_bytes(data)
    finally:
        os.write(1, b"\x1b[?2004l\x1b[?1049l")
        termios.tcsetattr(0, termios.TCSANOW, original)


def exercise(binary, home):
    from network_guard import check_trace, require_executions
    from tui_auto import isolated_command

    shutil.copyfile(__file__, home / "reader.py")
    env = {
        "PATH": os.environ["PATH"],
        "HOME": str(home),
        "SHELL": "/bin/bash",
        "LANG": "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8",
        "TERM": "xterm-256color",
        "OWNTERM_LOCAL_ONLY": "1",
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_STATE_HOME": str(home / ".state"),
    }

    def run(*args, check=True):
        return subprocess.run(
            ["tmux", "-S", str(home / "test.sock"), "-f", "/dev/null", *args],
            env=env,
            cwd=home,
            capture_output=True,
            timeout=10,
            check=check,
        ).stdout

    def wait(marker):
        deadline = time.monotonic() + 18
        while time.monotonic() < deadline:
            if marker in run("capture-pane", "-p"):
                return
            time.sleep(0.1)
        raise RuntimeError(f"Missing {marker!r}")

    def paste(text):
        run("set-buffer", "--", text)
        run("paste-buffer", "-p", "-r")
        time.sleep(0.25)

    try:
        run(
            "new-session",
            "-d",
            "-x",
            "110",
            "-y",
            "35",
            shlex.join(isolated_command(binary, home, env, None)),
        )
        wait(b"OwnTerm")
        run("send-keys", "-l", "!")
        wait(b"Shell mode")
        run("send-keys", "-l", "python3 reader.py")
        wait(b"reader.py")
        time.sleep(1.1)
        run("send-keys", "Enter")
        wait(b"PLAIN_READY")
        paste("one\ntwo")
        paste("áñ€\r\n")
        run("send-keys", "-l", "!")
        wait(b"BRACKETS_READY")
        # paste-buffer quotes control bytes as printable caret sequences.
        raw = b"\x1b[200~a\x03b\x1b[201~"
        run("send-keys", "-H", *(f"{byte:02x}" for byte in raw))
        time.sleep(0.25)
        paste("áñ€\r\nb\nc")
        run("send-keys", "-l", "!")
        wait(b"BURST_READY")
        # Send ordinary keys and multi-line bracketed pastes together, without pacing.
        burst = "".join(f"k{i:03}\x1b[200~á{i}\nβ\x1b[201~" for i in range(64)) + "!"
        encoded = burst.encode()
        # Keep each tmux command below its transport limit, including hex separators.
        for start in range(0, len(encoded), 256):
            run(
                "send-keys",
                "-H",
                *(f"{byte:02x}" for byte in encoded[start : start + 256]),
            )
        deadline = time.monotonic() + 10
        while not (home / "burst").exists() and time.monotonic() < deadline:
            time.sleep(0.1)
        for stage, expected in (
            ("plain", "áñ€!"),
            ("burst", burst.replace("\n", "\r")),
            ("bracketed", "\x1b[200~áñ€\rb\rc\x1b[201~!"),
        ):
            actual = (home / stage).read_bytes()
            if actual != expected.encode():
                raise RuntimeError(f"{stage} unexpected PTY bytes: {actual!r}")
        print("TUI paste verified both modes and 64 unpaced interleaved pastes")
    finally:
        run("kill-server", check=False)
    if sys.platform.startswith("linux"):
        trace = (home / "trace").read_text()
        require_executions(trace, [str(binary)])
        check_trace(trace)


if __name__ == "__main__":
    if len(sys.argv) == 1:
        reader()
    else:
        with tempfile.TemporaryDirectory() as work:
            exercise(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
