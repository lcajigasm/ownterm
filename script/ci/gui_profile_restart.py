"""Check two native macOS GUI launches with the same unmodified provider file.

Use a filesystem with access times enabled. GUI inference against loopback is
covered separately by gui_oss_profiles.py, which uses the integration binary.
"""

import argparse
import os
import signal
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from gui_oss_recovery import wait_for_shell_exit
from gui_shell_matrix import SANDBOX

POLICY = (
    SANDBOX
    + r"""
(deny mach-lookup
    (global-name "com.apple.securityd")
    (global-name "com.apple.securityd.xpc")
    (global-name "com.apple.securityd.system")
    (global-name "com.apple.secd")
    (global-name "com.apple.security.agent"))
(deny file-read* file-write* (regex #"/Library/Keychains(/|$)"))
"""
)
PROFILE = b"provider=ollama\nmodel=llama3.3\nbase_url=http://127.0.0.1:11434/v1\n"


def metadata(path):
    info = path.stat(follow_symlinks=False)
    return (info.st_ino, info.st_mtime_ns, info.st_size, stat.S_IMODE(info.st_mode))


def launch(binary, home, profile, control, phase):
    marker = home / "ready"
    marker.unlink(missing_ok=True)
    env = {
        "HOME": str(home),
        "TMPDIR": str(home),
        "ZDOTDIR": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "LANG": "en_US.UTF-8",
        "SHELL": "/bin/zsh",
        "WARP_SHELL_PATH": "/bin/zsh",
        "TERM": "xterm-256color",
        "WARP_INTEGRATION": "1",
        "OWNTERM_LOCAL_ONLY": "1",
    }
    # Age both files so relatime can report each read. A sibling that the GUI
    # never consults detects unrelated directory-wide reads, e.g. indexing.
    aged = time.time_ns() - 3 * 86400 * 10**9
    for path in (profile, control):
        os.utime(path, ns=(aged, path.stat().st_mtime_ns))
    untouched = control.stat().st_atime_ns
    if profile.stat().st_atime_ns != untouched:
        raise RuntimeError("access time probe setup failed")
    started = time.time_ns()
    with (home / f"{phase}.log").open("wb") as stream:
        process = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", POLICY, str(binary)],
            cwd=home,
            env=env,
            stdout=stream,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            deadline = time.monotonic() + 35
            while process.poll() is None and time.monotonic() < deadline:
                if (
                    marker.is_file()
                    and marker.read_text().strip().isdigit()
                    and profile.stat().st_atime_ns >= started
                ):
                    break
                time.sleep(0.15)
            else:
                raise RuntimeError(
                    f"{phase}: GUI status {process.poll()}, shell ready {marker.exists()}, profile read {profile.stat().st_atime_ns >= started}"
                )
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
            if marker.exists():
                wait_for_shell_exit(marker.read_text().strip())
    if control.stat().st_atime_ns != untouched:
        raise RuntimeError("control file was read, profile access is ambiguous")
    if process.returncode != -signal.SIGKILL:
        raise RuntimeError("unexpected GUI exit")
    return process.pid, marker.read_text().strip()


def check(binary):
    if sys.platform != "darwin":
        raise RuntimeError("Requires a real macOS display and sandbox-exec")
    with tempfile.TemporaryDirectory(prefix="ownterm-restart-", dir="/tmp") as work:
        home = Path(work).resolve()
        (home / ".zshrc").write_text("""
function check_ready() {
    print -r -- "$$" > "$HOME/ready"
}
precmd_functions+=(check_ready)
""")
        profile = home / ".ownterm" / "provider.env"
        profile.parent.mkdir(mode=0o700)
        control = profile.with_name("unused.env")
        for path in (profile, control):
            path.write_bytes(PROFILE)
            path.chmod(0o600)
        expected = metadata(profile)
        previous = None
        for phase in ("first", "restart"):
            current = launch(binary, home, profile, control, phase)
            if previous and (previous[0] == current[0] or previous[1] == current[1]):
                raise RuntimeError("the process or shell was reused")
            if metadata(profile) != expected or profile.read_bytes() != PROFILE:
                raise RuntimeError("provider profile changed")
            previous = current
            print(
                f"{phase}: native GUI read ~/.ownterm/provider.env and reached shell; same inode, mode 0600, mtime and bytes",
                flush=True,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve(strict=True))
