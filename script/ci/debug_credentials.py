"""Probe diagnostic subprocess isolation using a disposable uname on macOS."""

import subprocess
import sys
import tempfile
from pathlib import Path


def check(binary):
    with tempfile.TemporaryDirectory() as work:
        home = Path(work)
        canaries = ("diag-generic-41", "diag-standard-42", "diag-profile-43")
        profile = home / "provider.env"
        profile.write_text(
            "provider=compatible\nbase_url=http://127.0.0.1:8123/v1\nmodel=fixture\napi_key_env=DIAGNOSTIC_KEY\n"
        )
        helper = home / "uname"
        helper.write_text(
            "#!/bin/sh\n"
            'if [ -n "$OWNTERM_API_KEY$OPENAI_API_KEY$DIAGNOSTIC_KEY" ]; then echo INHERITED; fi\n'
            "echo TEST_DIAGNOSTIC\n"
            f'echo "{canaries[0]} {canaries[1]}"\n'
            f'echo "{canaries[2]}" >&2\n'
        )
        helper.chmod(0o700)
        proc = subprocess.run(
            [
                "/usr/bin/sandbox-exec",
                "-p",
                "(version 1)(allow default)(deny network*)",
                binary,
                "--dump-debug-info",
            ],
            cwd=home,
            env={
                "PATH": f"{home}:/usr/bin:/bin",
                "HOME": str(home),
                "SHELL": "/bin/bash",
                "TMPDIR": str(home),
                "OWNTERM_PROVIDER_FILE": str(profile),
                "OWNTERM_API_KEY": canaries[0],
                "OPENAI_API_KEY": canaries[1],
                "DIAGNOSTIC_KEY": canaries[2],
            },
            capture_output=True,
            timeout=30,
            check=False,
        )
        report = (proc.stdout + proc.stderr).decode(errors="replace")
        if proc.returncode or "TEST_DIAGNOSTIC" not in report:
            raise RuntimeError("Diagnostic helper was not exercised")
        if "INHERITED" in report or any(key in report for key in canaries):
            raise RuntimeError("Credential leaked into diagnostic helper or report")
        if report.count("[REDACTED]") < 3:
            raise RuntimeError("Missing redactions from stdout or stderr")
        for path in home.rglob("*"):
            if (
                path != helper
                and path.is_file()
                and not path.is_symlink()
                and any(key.encode() in path.read_bytes() for key in canaries)
            ):
                raise RuntimeError("Credential written into diagnostic state")
        print("Diagnostic helpers received no keys. Both output streams redacted.")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve(strict=True))
