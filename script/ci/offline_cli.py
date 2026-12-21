"""Exercise the installed OSS command surface in a fresh, synthetic profile."""

import hashlib
import os
import subprocess
import sys
import tempfile
from pathlib import Path


def check(binary, gui):
    with tempfile.TemporaryDirectory() as work:
        root = Path(work).resolve()
        home = root / "home"
        home.mkdir()
        state = home / ".ownterm"
        state.mkdir()
        marker = "synthetic-credential-do-not-store"
        env = {
            "HOME": str(home),
            "USERPROFILE": str(home),
            "PATH": os.defpath,
            "SHELL": "/bin/bash",
            "TERM": "xterm-256color",
            "LANG": "C",
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_STATE_HOME": str(home / ".state"),
            "OWNTERM_OPENAI_API_KEY": marker,
            "WARP_USER_SECRET": marker,
            "OWNTERM_LOCAL_ONLY": "1",
        }

        if os.name == "nt":
            system = Path(os.environ["SystemRoot"])
            env.update(
                SystemRoot=str(system),
                WINDIR=str(system),
                PATH=str(system / "System32"),
                COMSPEC=str(system / "System32/cmd.exe"),
                APPDATA=str(home / "AppData/Roaming"),
                LOCALAPPDATA=str(home / "AppData/Local"),
                TEMP=str(root),
                TMP=str(root),
            )
            env.pop("SHELL")
            for name in ("APPDATA", "LOCALAPPDATA"):
                Path(env[name]).mkdir(parents=True)

        def command(*args, reject=False, program=binary):
            result = subprocess.run(
                [program, *args],
                env=env,
                cwd=root,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                check=False,
                timeout=25,
                text=True,
            )
            if marker in result.stdout or marker in result.stderr:
                raise RuntimeError("credential present in process output")
            if result.returncode not in ((1, 2) if reject else (0,)):
                raise RuntimeError(
                    f"{args} returned {result.returncode}: {result.stderr[:300]}"
                )
            return result.stdout

        if gui:
            command("login", reject=True, program=gui)
            command("agent", reject=True, program=gui)
        command("get-git-access-jwt", "test", reject=True)
        command("pin-model", "openai/gpt-4o-mini", reject=True)
        command("configure-provider", "--provider", "ollama", "--model", "auto")
        command(
            "configure-provider",
            "--provider",
            "compatible",
            "--model",
            "remote",
            "--base-url",
            "https://example.invalid/v1",
            reject=True,
        )
        if "provider=ollama" not in (state / "provider.env").read_text():
            raise RuntimeError("invalid edit replaced last working profile")
        command(
            "models",
            "--provider",
            "compatible",
            "--base-url",
            "http://192.168.1.1",
            reject=True,
        )
        command("models", "--provider", "openai", "--live", reject=True)
        for index in ("11", "22", "33"):
            command("pin-model", "--session", index, "ollama/model-" + index)
        command("pin-model", "--session", "22", "auto")
        for index in ("11", "33"):
            if (
                state / "session-models" / index
            ).read_text().strip() != "ollama/model-" + index:
                raise RuntimeError("session selection leaked across processes")
        if (state / "session-models/22").exists():
            raise RuntimeError("session selection was not cleared")
        rules = root / "AGENTS.md"
        rules.write_bytes(b"synthetic rule\n")
        digest = hashlib.sha256(rules.read_bytes()).hexdigest()
        preview = command("rules", "list")
        if digest not in preview or "(untrusted)" not in preview:
            raise RuntimeError("new rule did not require trust")
        command("rules", "trust", "--file", rules.name, "--sha256", digest, reject=True)
        if "(untrusted)" not in command("rules", "list"):
            raise RuntimeError("non-interactive approval persisted")
        command("rules", "revoke", "--file", rules.name)
        command(
            "workflow", "add", "--name", "Status", "--command", "git status --short"
        )
        if "Status" not in command("workflow", "list"):
            raise RuntimeError("saved workflow is missing")
        for path in home.rglob("*"):
            if path.is_file() and marker.encode() in path.read_bytes():
                raise RuntimeError("credential present in saved data")
        print("Offline command checks passed")


if __name__ == "__main__":
    check(
        Path(sys.argv[1]).resolve(),
        Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else None,
    )
