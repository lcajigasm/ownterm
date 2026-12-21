"""Check offline named-provider CLI operations in a disposable, network-denied profile."""

import subprocess
import sys
import tempfile
from pathlib import Path

from network_guard import check_trace, require_executions
from tui_auto import isolated_command, require


def exercise(binary, home):
    marker = "sk-fixture-must-never-be-stored"
    env = {
        "HOME": str(home),
        "TMPDIR": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "SHELL": "/bin/bash",
        "TERM": "xterm-256color",
        "OWNTERM_LOCAL_ONLY": "1",
        "PROJECT_MODEL_KEY": marker,
    }
    command = isolated_command(binary, home, env, None)

    def cli(*args, fail=False, active=None):
        config = env.copy()
        if active:
            config["OWNTERM_PROVIDER_FILE"] = str(active)
        result = subprocess.run(
            [*command, *args],
            cwd=home,
            env=config,
            text=True,
            capture_output=True,
            timeout=15,
            check=False,
        )
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            require_executions(trace, [str(binary)])
            check_trace(trace)
        require(marker not in result.stdout + result.stderr, "Credential printed")
        require(
            (result.returncode != 0) == fail and result.returncode >= 0,
            f"Unexpected exit {result.returncode} for {args[:2]}",
        )
        return result.stdout.strip()

    base = "http://127.0.0.1:12345/private-route/v1"
    template = ["--provider", "compatible", "--base-url", base, "--model", "one"]
    credential = ["--api-key-env", "PROJECT_MODEL_KEY"]
    cli("configure-provider", *template, *credential)
    source = home / ".ownterm" / "provider.env"
    original = source.read_bytes()
    diagnostic = cli("profile", "diagnose")
    for field in (
        "Provider: compatible (active file)",
        "127.0.0.1:12345",
        "Credential: environment (PROJECT_MODEL_KEY)",
        "one",
    ):
        require(field in diagnostic, f"Missing {field} in active diagnosis")
    require("private-route" not in diagnostic, "Active diagnosis disclosed URL path")
    require(source.read_bytes() == original, "Active diagnosis changed provider file")
    implicit = home / "implicit.env"
    implicit.write_text(f"model=one\nbase_url={base}\n")
    implicit.chmod(0o600)
    require(
        "Provider: compatible (implicit compatible provider)"
        in cli("profile", "diagnose", active=implicit),
        "Implicit provider was attributed to the file",
    )
    reserved = source.parent / "profiles" / "reserved.env"
    cli("profile", "create", "reserved", *template, active=reserved, fail=True)
    require(not reserved.exists(), "Creating a template activated a missing profile")
    cli("profile", "import", "personal")
    cli("profile", "create", "work", *template, *credential)
    cli("profile", "duplicate", "work", "backup")
    cli("profile", "duplicate", "work", "personal", fail=True)
    cli("profile", "create", "WORK", *template, fail=True)
    cli("profile", "create", "../escape", *template, fail=True)
    work = Path(cli("profile", "path", "work"))
    require(work.parent == home / ".ownterm" / "profiles", "Unexpected path")
    require(work.read_bytes() == original, "Wrong template")
    require(work.stat().st_mode & 0o077 == 0, "Insecure template permissions")
    summary = cli("profile", "show", "work")
    for field in ("compatible", "127.0.0.1", "PROJECT_MODEL_KEY", "one"):
        require(field in summary, f"Missing {field} in offline diagnosis")
    require("private-route" not in summary, "Diagnostic disclosed the URL path")
    cli("profile", "delete", "work", fail=True)
    cli("profile", "delete", "work", "--yes", active=work, fail=True)
    require(work.read_bytes() == original, "Active profile removed or overwritten")

    cli("configure-provider", *template[:-1], "two", active=work)
    updated = work.read_text()
    require("model=two" in updated, "Model was not updated")
    require("api_key_env=PROJECT_MODEL_KEY" in updated, "Credential variable lost")
    cli("profile", "import", "active", active=work)
    cli("profile", "import", "explicit", str(source), active=work)
    require("two" in cli("profile", "show", "active"), "Implicit source ignored")
    require("one" in cli("profile", "show", "explicit"), "Explicit source ignored")
    require(source.read_bytes() == original, "Original file was changed")
    bad = home / "invalid.env"
    bad.write_text(f"provider=ollama\nmodel=fixture\napi_key={marker}\n")
    cli("profile", "import", "bad", str(bad), fail=True)
    names = cli("profile", "list").splitlines()
    require(names == ["active", "backup", "explicit", "personal", "work"], "Bad list")
    for name in names:
        path = Path(cli("profile", "path", name))
        require(marker not in path.read_text(), "Credential written to disk")
        cli("profile", "delete", name, "--yes")
        require(not path.exists(), "Deleted profile still on disk")
    cli("profile", "path", "work", fail=True)
    require(not cli("profile", "list"), "Unexpected profiles after deletion")
    print("Offline profile lifecycle, diagnosis and credential isolation passed.")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="ownterm-profiles-cli-") as workdir:
        exercise(Path(sys.argv[1]).resolve(strict=True), Path(workdir).resolve())
