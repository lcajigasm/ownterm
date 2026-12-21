"""Run macOS WarpUI mouse, clipboard and keyboard stress with two isolated PTYs."""

import os
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

from gui_shell_matrix import SANDBOX, outcome

CASE = "test_ownterm_pty_dispatch"
WORKER = r"""
import os
import select
import signal
import sys
import termios
import time
import tty
from pathlib import Path

root = Path(__file__).resolve().parent
role = sys.argv[1]
deadline = time.monotonic() + 70
signal.signal(signal.SIGINT, signal.default_int_handler)
progress = root / "bursts"

if role == "writer":
    burst = (b"x" * 100 + b"\n") * 64
    try:
        with progress.open("wb", buffering=0) as counter:
            for index in range(6000):
                if time.monotonic() >= deadline:
                    break
                sys.stdout.buffer.write(burst)
                sys.stdout.buffer.flush()
                counter.write(b"x")
                if index == 32:
                    (root / "writing").touch()
                time.sleep(0.012)
    except KeyboardInterrupt:
        (root / "writer-cancelled").touch()
        sys.exit(130)
    sys.exit(1)

if role != "reader":
    sys.exit(2)
expected = (root / "paste").read_bytes()
original = termios.tcgetattr(0)
try:
    tty.setraw(0)
    attrs = termios.tcgetattr(0)
    attrs[3] |= termios.ISIG
    attrs[6][termios.VINTR] = b"\x03"
    termios.tcsetattr(0, termios.TCSANOW, attrs)
    os.write(1, b"\x1b[?2004l")
    (root / "reading").write_text(str(progress.stat().st_size))
    data = bytearray()
    while len(data) < len(expected) and time.monotonic() < deadline:
        if not select.select([0], [], [], 20)[0]:
            break
        chunk = os.read(0, 65536)
        if not chunk:
            break
        data.extend(chunk)
    if data != expected or select.select([0], [], [], 0.1)[0]:
        (root / "mismatch").write_text(str(len(data)))
        sys.exit(3)
    (root / "received").write_text(str(progress.stat().st_size))
    try:
        time.sleep(20)
    except KeyboardInterrupt:
        (root / "reader-cancelled").touch()
        sys.exit(130)
    sys.exit(4)
finally:
    termios.tcsetattr(0, termios.TCSAFLUSH, original)
"""


def exercise(binary, root):
    tags = root / "tags.json"
    worker = root / "worker"
    worker.write_text(f"#!{sys.executable} -I\n" + WORKER)
    worker.chmod(0o700)
    # Unique offsets catch reordering and duplication even at PTY buffer boundaries.
    payload = "".join(f"{i:08x}" for i in range(131072))
    (root / "paste").write_text(payload)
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
        "OWNTERM_DISPATCH_DIR": str(root),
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
            process.wait(timeout=95)
        except subprocess.TimeoutExpired:
            for name in (
                "writing",
                "reading",
                "received",
                "reader-cancelled",
                "writer-cancelled",
                "bursts",
            ):
                marker = root / name
                print(name, marker.stat().st_size if marker.exists() else "missing")
            for line in log.read_bytes().decode(errors="replace").splitlines()[-12:]:
                print(line[:280])
            raise
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
    output = log.read_bytes()
    if b"Hosted authentication is disabled" in output:
        raise RuntimeError("The OSS stress test attempted hosted authentication")
    result = outcome(process.returncode, output, tags)
    required = (
        "writing",
        "reading",
        "received",
        "reader-cancelled",
        "writer-cancelled",
    )
    missing = [key for key in required if not (root / key).is_file()]
    if result != "passed" or missing:
        for line in output.decode(errors="replace").splitlines()[-32:]:
            print(line[:280])
        mismatch = root / "mismatch"
        if mismatch.exists():
            print("Unexpected PTY payload, byte count:", mismatch.read_text())
        raise RuntimeError(f"WarpUI stress {result}, missing {missing}")
    before = int((root / "reading").read_text())
    after = int((root / "received").read_text())
    final = (root / "bursts").stat().st_size
    if not 0 < before < after < final:
        raise RuntimeError(
            f"writer made insufficient progress: {before}, {after}, {final}"
        )
    print(
        f"WarpUI selected live output, pasted {len(payload)} exact bytes, "
        f"cancelled both jobs and closed a split. Writer bursts {before}/{after}/{final}."
    )


if __name__ == "__main__":
    if sys.platform != "darwin":
        raise RuntimeError("Requires macOS with a real display and sandbox-exec")
    with tempfile.TemporaryDirectory(prefix="ownterm-pty-dispatch-") as work:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
