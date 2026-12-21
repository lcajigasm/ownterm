"""Probe the local PTY input limit on macOS with the integration clipboard only.

Run python3 -B script/ci/gui_pty_input_budget.py target/debug/integration.
The same WarpUI test pastes one byte below and one byte above the admission
boundary in separate disposable homes. The raw foreground process deliberately
does not read for two seconds while another pane continues producing output.
"""

import argparse
import os
import select
import signal
import subprocess
import sys
import tempfile
import termios
import time
import tty
from pathlib import Path

PAYLOAD_LIMIT = 16 * 1024 * 1024 - 256


def reader(root):
    if not os.isatty(0) or not os.isatty(1):
        raise RuntimeError("The pressure probe requires a real PTY")
    expected = (root / "paste").read_bytes()
    reject = len(expected) > PAYLOAD_LIMIT
    bursts = root / "bursts"
    original = termios.tcgetattr(0)
    try:
        tty.setraw(0)
        attrs = termios.tcgetattr(0)
        attrs[3] |= termios.ISIG | termios.NOFLSH
        attrs[6][termios.VINTR] = b"\x03"
        termios.tcsetattr(0, termios.TCSANOW, attrs)
        os.write(1, b"\x1b[?2004l")
        before = bursts.stat().st_size
        (root / "reading").write_text(str(before))
        if not reject and not select.select([0], [], [], 6)[0]:
            raise RuntimeError("Expected the first byte of the admitted paste")
        time.sleep(2)
        if bursts.stat().st_size <= before:
            raise RuntimeError("The other pane stalled")
        count = 0
        if not reject:
            while count < len(expected):
                if not select.select([0], [], [], 3)[0]:
                    raise RuntimeError("Only a prefix of the paste arrived")
                chunk = os.read(0, 65536)
                if not chunk or chunk != expected[count : count + len(chunk)]:
                    raise RuntimeError("Missing or reordered bytes")
                count += len(chunk)
        if select.select([0], [], [], 0.25)[0]:
            raise RuntimeError("Unexpected paste bytes")
        try:
            (root / "received").write_text(str(bursts.stat().st_size))
            if select.select([0], [], [], 15)[0]:
                raise RuntimeError("Late bytes arrived before Ctrl+C")
            raise RuntimeError("No Ctrl+C delivered")
        except KeyboardInterrupt:
            if select.select([0], [], [], 0)[0]:
                raise RuntimeError("Bytes buffered after Ctrl+C") from None
            (root / "reader-cancelled").write_text(str(count))
            sys.exit(130)
    except Exception as error:
        # Keep the raw reader open until the driver stops the test. A failed
        # oversized paste must never reach an interactive shell.
        (root / "failure").write_text(str(error))
        time.sleep(30)
        raise
    finally:
        termios.tcsetattr(0, termios.TCSAFLUSH, original)


def run(binary, root, size):
    from gui_oss_dispatch import CASE, SANDBOX, WORKER, outcome

    for name, source in (
        ("worker", Path(__file__).read_text()),
        ("writer", WORKER),
    ):
        path = root / name
        path.write_text(f"#!{sys.executable} -I\n{source}")
        path.chmod(0o700)
    tags = root / "tags.json"
    with (root / "paste").open("wb") as stream:
        for i in range(0, size, 4096):
            stream.write((f"{i:08x}".encode() * 512)[: size - i])
    env = {
        "HOME": str(root),
        "TMPDIR": str(root),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "LANG": "en_US.UTF-8",
        "WARP_INTEGRATION": "1",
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
            deadline = time.monotonic() + 85
            while process.poll() is None and time.monotonic() < deadline:
                if (root / "failure").exists():
                    break
                time.sleep(0.1)
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
    if (root / "failure").exists():
        raise RuntimeError((root / "failure").read_text())
    output = log.read_bytes()
    result = outcome(process.returncode, output, tags)
    if result != "passed":
        for name in ("reading", "received", "reader-cancelled", "resumed"):
            if (root / name).exists():
                print(name, (root / name).read_text()[:100])
        for line in output.decode(errors="replace").splitlines()[-30:]:
            print(line[:200])
        raise RuntimeError(f"WarpUI stress {result}")
    received = int((root / "reader-cancelled").read_text())
    if received != (size if size <= PAYLOAD_LIMIT else 0):
        raise RuntimeError(f"Unexpected byte count {received}")
    if (
        not (root / "writer-cancelled").exists()
        or (root / "resumed").read_text() != "resumed\n"
    ):
        raise RuntimeError("Missing cancellation or shell recovery")
    print(f"PTY paste {size} bytes, delivered {received}, Ctrl+C and recovery OK")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--case", choices=["accept", "reject", "both"], default="both")
    args = parser.parse_args()
    if sys.platform != "darwin":
        raise RuntimeError("Requires macOS with a real display and sandbox-exec")
    for mode, delta in (("accept", -1), ("reject", 1)):
        if args.case in ("both", mode):
            with tempfile.TemporaryDirectory(prefix="ownterm-input-budget-") as work:
                run(
                    args.binary.resolve(strict=True),
                    Path(work).resolve(),
                    PAYLOAD_LIMIT + delta,
                )


if __name__ == "__main__":
    if Path(__file__).name == "worker":
        directory = Path(__file__).resolve().parent
        if sys.argv[1] == "writer":
            os.execv(directory / "writer", ["writer", "writer"])
        elif sys.argv[1] == "reader":
            reader(directory)
        else:
            raise RuntimeError("Unknown PTY probe")
    else:
        main()
