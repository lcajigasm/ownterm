"""Drive the Windows distribution via a dedicated ConPTY on a disposable runner."""

import queue
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from windows_profile import MARKER, profile, require_fresh_profile

FORCED_EXIT = 137


def drive(process, home, *, force=False, restart=False):
    data = queue.Queue(maxsize=256)

    def read():
        while chunk := process.stdout.read(4096):
            data.put(chunk)
        data.put(None)

    threading.Thread(target=read, daemon=True).start()
    import pyte

    screen = pyte.Screen(120, 36)
    stream = pyte.ByteStream(screen)

    def expect(text):
        deadline = time.monotonic() + 30
        total = 0
        while time.monotonic() < deadline:
            try:
                chunk = data.get(timeout=0.25)
            except queue.Empty:
                continue
            if chunk is None:
                raise RuntimeError(f"ConPTY closed before {text!r}")
            total += len(chunk)
            if total > 2**22:
                raise RuntimeError("Excessive TUI output")
            stream.feed(chunk)
            visible = "\n".join(screen.display)
            if MARKER in visible:
                raise RuntimeError("Credential displayed in terminal")
            if text in visible:
                return
        raise RuntimeError(f"Timed out waiting for {text!r}")

    def send(payload):
        if process.stdin.write(payload) != len(payload):
            raise RuntimeError("Incomplete ConPTY input")

    expect("for shortcuts")
    send(b"!")
    expect("Shell mode")
    # Require an on-disk effect. The editor echoes input before shell execution.
    marker = home / ("restart.txt" if restart else "probe.txt")
    value = "restart_ok" if restart else "conpty_ok"
    command = f"echo {value} > ./{marker.name}"
    send(command.encode())
    expect(command)
    time.sleep(0.8)
    if marker.exists():
        raise RuntimeError("Shell ran before Enter")
    send(b"\r")
    expect("Ask the agent")
    if marker.read_bytes().strip() != value.encode():
        raise RuntimeError("Missing shell output")
    if force:
        process.stdin.close()
        if process.wait(timeout=15) != FORCED_EXIT:
            raise RuntimeError("Unexpected forced TUI exit status")
        return
    send(b"\x04")
    if process.wait(timeout=15) != 0:
        raise RuntimeError("TUI failed to exit cleanly")


def exercise(bridge, client, home, env, inherited):
    for force in (True, False) if inherited else (False,):
        restart = inherited and not force
        args = [bridge, client]
        if force:
            args.append("--terminate-on-eof")
        if restart and (home / "probe.txt").read_bytes().strip() != b"conpty_ok":
            raise RuntimeError("First command missing before restart")
        with subprocess.Popen(
            args,
            cwd=home,
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            bufsize=0,
        ) as process:
            try:
                drive(process, home, force=force, restart=restart)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=10)


def main(bridge, client):
    require_fresh_profile("OwnTermTui")
    for inherited in (False, True):
        with tempfile.TemporaryDirectory(prefix="ownterm-") as work:
            home = Path(work).resolve()
            with profile(home, inherited) as env:
                exercise(bridge, client, home, env, inherited)
            print(
                f"ConPTY shell and exit passed, inherited={inherited}, forced restart={inherited}"
            )


if __name__ == "__main__":
    main(*(Path(arg).resolve(strict=True) for arg in sys.argv[1:]))
