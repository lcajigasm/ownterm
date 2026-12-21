"""Coordinate two native GUI tabs and an interactive TUI sharing one provider directory."""

import os
import subprocess
import time

from gui_shell_matrix import SANDBOX, outcome


def exercise(integration, tui, home, session, previous):
    report = home / ("restart" if previous else "initial")
    report.mkdir()
    tags = report / "tags.json"
    env = {
        "HOME": str(home),
        "PATH": os.environ["PATH"],
        "SHELL": "/bin/zsh",
        "TMPDIR": str(home),
        "WARP_INTEGRATION": "1",
        "WARP_SHELL_PATH": "/bin/zsh",
        "LANG": "en_US.UTF-8",
        "RUNTIME_TAGS_OUTPUT_FILE": str(tags),
        "OWNTERM_TEST_SESSION_DIR": str(report),
    }
    sandbox = ["/usr/bin/sandbox-exec", "-p", SANDBOX]
    directory = home / ".ownterm" / "session-models"

    def pin(identifier, model):
        subprocess.run(
            [*sandbox, tui, "pin-model", "--session", identifier, model],
            env=env,
            cwd=home,
            timeout=5,
            capture_output=True,
            check=True,
        )

    def verify(expected):
        for identifier, model in expected.items():
            path = directory / identifier
            actual = path.read_text().strip() if path.exists() else None
            if actual != model:
                raise RuntimeError("model selection crossed session boundaries")

    with (home / "gui-output").open("wb") as stream:
        process = subprocess.Popen(
            [*sandbox, integration, "test_live_pin_model_tabs"],
            env=env,
            cwd=home,
            stdout=stream,
            stderr=subprocess.STDOUT,
        )
        try:
            files = [report / f"gui-{index}" for index in range(2)]
            deadline = time.monotonic() + 40
            while not all(path.exists() and path.stat().st_size for path in files):
                if process.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("GUI tabs did not report both session IDs")
                time.sleep(0.1)
            first, second = [path.read_text().strip() for path in files]
            if len({first, second, session}) != 3 or not all(
                i.isdecimal() for i in (first, second, session)
            ):
                raise RuntimeError("invalid or reused session ID")
            if previous and previous.intersection({first, second, session}):
                raise RuntimeError("reused a previous terminal ID")
            expected = {
                first: "ollama/first",
                second: "ollama/second",
                session: "compatible/pinned-fixture",
            }
            for identifier, model in expected.items():
                pin(identifier, model)
            verify(expected)
            pin(first, "ollama/changed")
            pin(second, "auto")
            expected.update({first: "ollama/changed", second: None})
            verify(expected)
            if process.poll() is not None:
                raise RuntimeError("GUI closed before pins could be verified")
            process.wait(timeout=45)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
    if (
        outcome(process.returncode, (home / "gui-output").read_bytes(), tags)
        != "passed"
    ):
        raise RuntimeError("GUI integration case failed or skipped")
    verify(expected)
    print("Two live GUI tabs and one TUI kept separate model selections.")
    return set(expected)
