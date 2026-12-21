"""Verify native OSS shell startup and the credential boundary in a disposable HOME."""

import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def check(binary, root, inherited=False, temporary=False):
    env = {
        "HOME": str(root),
        "PATH": os.environ["PATH"],
        "SHELL": "/bin/zsh",
        "ZDOTDIR": str(root),
        "LANG": "en_US.UTF-8",
        "TERM": "xterm-256color",
        "USER_EXPORTED_API_KEY": "synthetic-user-export",
        "WARP_INTEGRATION": "1",
    }
    if temporary:
        env["OWNTERM_TEMPORARY_SESSION"] = "1"
    if inherited:
        env.update(
            {
                "SENTRY_DSN": "http://synthetic@127.0.0.1:29991/1",
                "OTEL_EXPORTER_OTLP_ENDPOINT": "http://127.0.0.1:29991",
                "WARP_CLOUD_AGENT_OTLP_TOKEN": "synthetic-client-secret",
                "WARP_CLOUD_AGENT_OTLP_TOKEN_EXPIRES_AT": "2020-01-01T00:00:00Z",
                "SERVER_ROOT_URL": "http://127.0.0.1:29991",
                "OWNTERM_COMPATIBLE_API_KEY": "synthetic-client-secret",
                "OWNTERM_API_KEY": "synthetic-client-secret",
                "WARP_USER_SECRET": "synthetic-client-secret",
                "WARP_API_KEY": "synthetic-client-secret",
            }
        )
    marker = root / "shell-ready"
    marker.unlink(missing_ok=True)
    (root / ".zshrc").write_text("""
function ownterm_check_ready() {
    if [[ -z ${OWNTERM_API_KEY+x} && -z ${WARP_USER_SECRET+x} && -z ${WARP_API_KEY+x} && -z ${OWNTERM_COMPATIBLE_API_KEY+x} && -z ${WARP_CLOUD_AGENT_OTLP_TOKEN+x} && -n ${USER_EXPORTED_API_KEY+x} ]]; then
        print -r -- ready > "$HOME/shell-ready"
    else
        print -r -- failed > "$HOME/shell-ready"
    fi
}
precmd_functions+=(ownterm_check_ready)
""")
    command = [
        "sandbox-exec",
        "-p",
        '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))',
        str(binary),
    ]
    with (root / "output").open("wb") as stream:
        process = subprocess.Popen(
            command,
            env=env,
            cwd=root,
            stdout=stream,
            stderr=stream,
            start_new_session=True,
        )
        try:
            deadline = time.monotonic() + 40
            while time.monotonic() < deadline and process.poll() is None:
                if marker.exists() and marker.read_text().strip():
                    if marker.read_text().strip() != "ready":
                        raise RuntimeError("credential boundary check failed")
                    print(
                        "Shell prompt ready. Client keys absent and user export available."
                    )
                    break
                time.sleep(0.2)
            else:
                for log in [root / "output", *root.rglob("*.log")]:
                    for line in log.read_text(errors="replace").splitlines()[-25:]:
                        print(
                            line[:290].replace("synthetic-client-secret", "[filtered]")
                        )
                raise RuntimeError(f"No shell prompt, status {process.poll()}")
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM if inherited else signal.SIGKILL)
                process.wait(timeout=10)
    for path in root.rglob("*"):
        if (
            path.is_file()
            and not path.is_symlink()
            and b"synthetic-client-secret" in path.read_bytes()
        ):
            raise RuntimeError("client key persisted in temporary profile")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        binary, root = Path(sys.argv[1]).resolve(), Path(work).resolve()
        check(binary, root)
        check(binary, root, inherited=True)
        print("Clean startup and restart after abrupt termination passed.")

        def snapshot():
            return {
                p.relative_to(root): (p.stat().st_mtime_ns, p.read_bytes())
                for p in root.rglob("warp.sqlite*")
                if p.is_file() and not p.is_symlink()
            }

        previous = snapshot()
        if not any(path.name == "warp.sqlite" for path in previous):
            raise RuntimeError("no disposable SQLite baseline found")
        check(binary, root, inherited=True, temporary=True)
        if previous != snapshot():
            raise RuntimeError(
                "temporary session changed an existing database or sidecar"
            )
        print("Temporary GUI session left the database and sidecars unchanged.")

    if sys.platform == "darwin":
        from gui_oss_recovery import check_recovery

        check_recovery(binary)
