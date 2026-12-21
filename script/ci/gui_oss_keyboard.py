"""Verify macOS WarpUI keyboard routing using a disposable raw PTY reader."""

import os
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

from gui_shell_matrix import SANDBOX, outcome

CASE = "test_ownterm_keyboard_routing"
EXPECTED = {
    "plain": "áñ€仮名éñ@€!".encode(),
    "bracketed": "\x1b[200~áñ€\rb\rc\x1b[201~!".encode(),
}
READER = r"""
import os
import select
import termios
import time
import tty
from pathlib import Path

root = Path(__file__).resolve().parent
original = termios.tcgetattr(0)
deadline = time.monotonic() + 55
try:
    tty.setraw(0)
    for name, mode in (("plain", b"\x1b[?1049h\x1b[?2004l"), ("bracketed", b"\x1b[?2004h")):
        os.write(1, mode)
        with (root / name).open("wb", buffering=0) as capture:
            while True:
                left = deadline - time.monotonic()
                if left <= 0 or not select.select([0], [], [], left)[0]:
                    raise TimeoutError(name)
                chunk = os.read(0, 4096)
                if not chunk:
                    raise EOFError(name)
                capture.write(chunk)
                if b"!" in chunk:
                    break
    if select.select([0], [], [], 0.25)[0]:
        raise RuntimeError("unexpected extra input")
finally:
    os.write(1, b"\x1b[?2004l\x1b[?1049l")
    termios.tcflush(0, termios.TCIFLUSH)
    termios.tcsetattr(0, termios.TCSANOW, original)
(root / "done").touch()
"""


def spanish_input(root):
    helper = root / "translate"
    subprocess.run(
        [
            "/usr/bin/clang",
            "-fobjc-arc",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-framework",
            "Carbon",
            "-framework",
            "Foundation",
            str(Path(__file__).with_name("spanish_keyboard.m")),
            "-o",
            str(helper),
        ],
        check=True,
        timeout=30,
    )
    layouts = subprocess.check_output(
        [helper], encoding="utf-8", timeout=10
    ).splitlines()
    if layouts != ["éñ@€", "éñ@€"]:
        raise RuntimeError(f"Unexpected Spanish layout translations {layouts!r}")
    return layouts[int((root / "ssh_config").exists())]


def exercise(binary, root):
    tags = root / "tags.json"
    worker = root / "reader"
    worker.write_text(f"#!{sys.executable} -I\n" + READER)
    worker.chmod(0o700)
    env = {
        "HOME": str(root),
        "TMPDIR": str(root),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "LANG": "en_US.UTF-8",
        "WARP_INTEGRATION": "1",
        "WARPUI_USE_REAL_DISPLAY_IN_INTEGRATION_TESTS": "1",
        "SHELL": "/bin/zsh",
        "WARP_SHELL_PATH": "/bin/zsh",
        "RUNTIME_TAGS_OUTPUT_FILE": str(tags),
        "OWNTERM_KEYBOARD_DIR": str(root),
        "OWNTERM_SPANISH_INPUT": spanish_input(root),
    }
    log = root / "runner.log"
    with log.open("wb") as stream:
        process = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", SANDBOX, binary, CASE],
            env=env,
            cwd=root,
            stdout=stream,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            process.wait(timeout=75)
        except subprocess.TimeoutExpired:
            steps = [
                line[:240]
                for line in log.read_text(errors="replace").splitlines()
                if "Running test step" in line or "panicked at" in line
            ]
            print("Keyboard timeout. Last steps", steps[-5:], flush=True)
            raise
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
    output = log.read_bytes()
    result = outcome(process.returncode, output, tags)

    errors = {}
    for key, expected in EXPECTED.items():
        path = root / key
        actual = path.read_bytes() if path.exists() else None
        if actual != expected:
            errors[key] = (expected, actual)
    if (
        b"Hosted authentication is disabled" in output
        or errors
        or result != "passed"
        or not (root / "done").exists()
    ):
        for line in output.decode(errors="replace").splitlines()[-32:]:
            print(line[:280])
        raise RuntimeError(
            f"WarpUI keyboard {result}, expected and actual bytes {errors!r}"
        )
    print("WarpUI keyboard routing passed, exact plain and bracketed bytes verified.")


if __name__ == "__main__":
    if sys.platform != "darwin":
        raise RuntimeError("Requires macOS with a real display and sandbox-exec")
    with tempfile.TemporaryDirectory(prefix="ownterm-keyboard-", dir="/tmp") as work:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
