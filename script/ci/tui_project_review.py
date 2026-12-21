"""Exercise project trust with an isolated ownterm-tui, tmux and stdio MCP server."""

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from network_guard import check_trace
from tui_auto import isolated_command, require

SESSION = "review"
SERVER = "ownterm-review-fixture"
CANARY = "fixture-secret-never-render"
HOOK = ".cursor/hooks.json"
PREVIEW = "Review project MCP server"
MCP = """import json, sys
from pathlib import Path

def record(event):
    with Path(sys.argv[1]).open("a") as out:
        print(sys.argv[2], event, file=out)

record("start")
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    record(method)
    if sys.argv[2] == "malformed":
        print('{"result": "PRIVATE_MALFORMED_FIXTURE"', flush=True)
        sys.exit(0)
    if sys.argv[2] == "exited":
        sys.exit(37)
    if method == "server/discover":
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"],
                          "error": {"code": -32601, "message": "Method not found"}}), flush=True)
        continue
    if method == "initialize":
        result = {"protocolVersion": msg["params"]["protocolVersion"],
                  "capabilities": {"tools": {}},
                  "serverInfo": {"name": "review", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": []}
    else:
        result = {}
    if "id" in msg:
        print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
"""


def check(binary, home):
    tmux = shutil.which("tmux")
    require(tmux, "tmux is required")
    project = home / "repo"
    project.mkdir()
    profile = home / ".ownterm"
    profile.mkdir(mode=0o700)
    (profile / "provider.env").write_text(
        "provider=ollama\nmodel=fixture\nbase_url=http://127.0.0.1:1/v1\n"
    )
    env = {
        "HOME": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "SHELL": "/bin/bash",
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "TMPDIR": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_STATE_HOME": str(home / ".state"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "OWNTERM_LOCAL_ONLY": "1",
        "GIT_CONFIG_NOSYSTEM": "1",
    }

    def run(*cmd, success=True):
        return subprocess.run(
            cmd,
            cwd=project,
            env=env,
            text=True,
            capture_output=True,
            timeout=12,
            check=success,
        )

    run("git", "init", "--quiet")
    log = home / "started"
    hook = project / HOOK
    hook.parent.mkdir()
    hook.write_text(
        json.dumps(
            {
                "version": 1,
                "hooks": {
                    "sessionStart": [{"command": f"touch {home / 'hook-ran'}"}],
                },
            }
        )
    )
    command = isolated_command(binary, home, env, None)
    listing = run(*command, "rules", "list", "--file", HOOK)
    digest = hashlib.sha256(hook.read_bytes()).hexdigest()
    require(
        all(
            word in listing.stdout for word in ("preview only", "sessionStart", digest)
        ),
        "Missing hook contents, status or digest",
    )
    rejected = run(
        *command, "rules", "trust", "--file", HOOK, "--sha256", digest, success=False
    )
    require(
        rejected.returncode and "preview only" in rejected.stderr + rejected.stdout,
        "Expected hook-specific rejection before any approval prompt",
    )
    print("Hook preview and refusal to approve as rules passed", flush=True)

    script = home / "server.py"
    script.write_text(MCP)

    def install(version, name=SERVER):
        config = {
            "mcpServers": {
                name: {
                    "command": sys.executable,
                    "args": ["-I", str(script), str(log), version],
                    "env": {"FIXTURE_TOKEN": CANARY},
                }
            }
        }
        (project / ".mcp.json").write_text(json.dumps(config))

    def events():
        return log.read_text().splitlines() if log.exists() else []

    def mux(*args, success=True):
        return run(
            tmux,
            "-S",
            str(home / "test.sock"),
            "-f",
            "/dev/null",
            *args,
            success=success,
        ).stdout

    def send(*keys):
        mux("send-keys", "-t", SESSION, *keys)

    def frame(marker, absent=None):
        deadline = time.monotonic() + 18
        while time.monotonic() < deadline:
            text = mux("capture-pane", "-p", "-t", SESSION)
            require(CANARY not in text, "MCP env value exposed in TUI")
            require("PRIVATE_MALFORMED_FIXTURE" not in text, "MCP response leaked")
            if marker in text and (not absent or absent not in text):
                return text
            time.sleep(0.1)
        lines = [
            " ".join(line.split())
            for line in text.splitlines()
            if any(c.isalpha() for c in line)
        ]
        raise RuntimeError(
            f"Expected {marker!r}, excluded {absent!r}, events={events()}: {lines}"
        )

    def open_menu(name):
        send("-l", "/mcp")
        time.sleep(0.7)
        send("Enter")
        frame(name)
        send("-l", name)
        time.sleep(0.25)

    def review(name=SERVER):
        open_menu(name)
        frame("offline")
        send("Enter")
        text = frame(PREVIEW)
        require(
            all(word in text for word in (name, "Target:", "env vars", "Type start")),
            "Missing review details",
        )

    def confirm():
        send("-l", "start")
        time.sleep(0.25)
        send("Enter")

    install("first")
    run("git", "add", ".mcp.json", HOOK)
    run(
        "git",
        "-c",
        "user.name=Fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "commit",
        "-qm",
        "Project configuration",
    )
    try:
        mux(
            "new-session",
            "-d",
            "-s",
            SESSION,
            "-x",
            "180",
            "-y",
            "52",
            "-c",
            str(project),
            *command,
        )
        frame("1 offline")
        review()
        send("Enter")
        time.sleep(0.35)
        frame(PREVIEW)
        send("Escape")
        frame("OwnTerm", absent=PREVIEW)
        require(not events(), "Discovery, repeated Enter or Escape ran the server")
        print("Project MCP discovery and rejection passed", flush=True)

        review()
        install("replacement")
        time.sleep(2)
        confirm()
        frame("MCP configuration changed")
        require(not events(), "Stale approval executed a server")
        send("Escape")
        frame("OwnTerm", absent=PREVIEW)
        print("Changed args invalidated the pending review", flush=True)

        review()
        confirm()
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline and "replacement tools/list" not in events():
            time.sleep(0.1)
        time.sleep(0.5)
        require(
            events().count("replacement start") == 1
            and events().count("replacement initialize") == 1
            and "replacement tools/list" in events()
            and all(line.startswith("replacement ") for line in events()),
            f"Expected exactly one approved stdio handshake, got {events()}",
        )
        require(not (home / "hook-ran").exists(), "Project hook ran")
        print("Fresh confirmation launched only the replacement MCP server", flush=True)
        for mode in ["malformed", "exited"]:
            name = f"fixture-{mode}"
            install(mode, name)
            time.sleep(1)
            review(name)
            confirm()
            frame("OwnTerm", absent=PREVIEW)
            open_menu(name)
            frame("failed ·")
            for _ in range(20):
                frame("failed ·")
                time.sleep(0.1)
            require(
                events().count(f"{mode} start") == 1, f"Unexpected retry: {events()}"
            )
            require(
                any(
                    e.startswith(f"{mode} ") and not e.endswith("start")
                    for e in events()
                ),
                "Missing MCP handshake attempt",
            )
            send("Escape")
            frame("OwnTerm", absent=name)
            print(
                f"{mode} MCP handshake failed safely without automatic retry",
                flush=True,
            )
    finally:
        mux("kill-server", success=False)
    if sys.platform.startswith("linux"):
        check_trace((home / "trace").read_text())


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="review-", dir="/tmp") as work:
        check(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
