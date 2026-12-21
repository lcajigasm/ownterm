"""Reject, request again, then approve tools in a real, isolated macOS OSS GUI."""

import argparse
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
from http.server import ThreadingHTTPServer
from pathlib import Path

from gui_oss_agent import TOKEN
from gui_shell_matrix import SANDBOX, outcome
from tui_auto import require
from tui_permission_matrix import CONTENT, FILE, MCP, STDIO, Model

CASE = "test_ownterm_agent_permissions"
EXPECTED = {
    "read_files": ("quartz-fixture-789",),
    "grep": (FILE,),
    "file_glob": (FILE,),
    "apply_file_diffs": ("Applied diffs",),
    MCP: ("Untrusted MCP data", "PRIVATE_TOOL_RESULT"),
}


class Provider(Model):
    def do_POST(self):
        server = self.server
        server.boundaries.append(
            (
                self.path,
                (server.root / "retry").exists(),
                (server.root / "approved").exists(),
            )
        )
        super().do_POST()
        if len(server.calls) == 3:
            (server.root / "completed").touch()


def prepare_mcp(root):
    script = root / "stdio.py"
    script.write_text(
        STDIO.replace(
            'elif method == "tools/call":',
            """    Path(sys.argv[2]).touch()
    elif method == "tools/call":
        assert msg["params"]["name"] == "fixture_action"
        assert msg["params"]["arguments"]["target"] == "example-target"
        assert Path(sys.argv[3]).is_file()""",
        )
    )
    compile(script.read_text(), str(script), "exec")
    server = {
        "command": sys.executable,
        "env": {"PATH": "/usr/bin:/bin"},
        "args": [
            "-I",
            str(script),
            str(root / "mcp-called"),
            str(root / "mcp-ready"),
            str(root / "approved"),
        ],
    }
    (root / "fixture-mcp.json").write_text(
        json.dumps({"mcpServers": {"matrix-server": server}})
    )


def verify(server):
    tool = server.tool
    root = server.root
    require(
        server.boundaries
        == [
            ("/v1/chat/completions", False, False),
            ("/v1/chat/completions", True, False),
            ("/v1/chat/completions", True, True),
        ],
        f"Unexpected request order {server.boundaries!r}",
    )
    require(len(server.calls) == 3, "Expected exactly three model requests")
    for request in server.calls:
        require(request.get("model") == "fixture-before", "Unexpected model")
    for request, prompt in zip(
        server.calls[:2], ("fixture-check", "fixture-request-again")
    ):
        tools = {
            item["function"]["name"]: item["function"]
            for item in request.get("tools", [])
        }
        require(tool in tools, f"{tool} missing from advertised tools")
        if tool == MCP:
            require(
                "Untrusted MCP data" in tools[MCP]["description"],
                "MCP instructions not isolated",
            )
        messages = request["messages"]
        require(
            any(m["role"] == "user" and prompt in str(m["content"]) for m in messages),
            f"Missing explicit instruction {prompt}",
        )
        require(
            not any(
                marker in json.dumps(messages)
                for marker in (FILE, "quartz-fixture-789", "PRIVATE_TOOL_RESULT")
            ),
            "Private content reached the provider before permission",
        )
    results = [m for m in server.calls[-1]["messages"] if m["role"] == "tool"]
    require(
        results and all(value in results[-1]["content"] for value in EXPECTED[tool]),
        "Missing approved tool result",
    )
    require(
        (root / "repo/data/edit.txt").read_text()
        == ("after\n" if tool == "apply_file_diffs" else "before\n"),
        "Unexpected edit",
    )
    marker = root / "mcp-called"
    require(
        (marker.read_text().splitlines() if marker.exists() else [])
        == (["called"] if tool == MCP else []),
        "Wrong MCP dispatch count",
    )


def exercise(binary, server):
    root, tool, port = server.root, server.tool, server.server_port
    project = root / "repo"
    data = project / "data"
    data.mkdir(parents=True)
    (data / FILE).write_text("matrix-needle\n")
    (data / "source.txt").write_text(CONTENT)
    edit = data / "edit.txt"
    edit.write_text("before\n")
    baseline = edit.stat()
    if tool == MCP:
        prepare_mcp(root)
    tags = root / "tags.json"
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
        "OWNTERM_AGENT_FIXTURE_DIR": str(root),
        "OWNTERM_AGENT_FIXTURE_PORT": str(port),
        "OWNTERM_PERMISSION_TOOL": tool,
        "OWNTERM_LOCAL_ONLY": "1",
        "GIT_CONFIG_NOSYSTEM": "1",
        "FIXTURE_KEY": TOKEN,
    }
    subprocess.run(["git", "init", "-q"], env=env, cwd=project, check=True, timeout=5)
    policy = SANDBOX + f'(allow network-outbound (remote ip "localhost:{port}"))'
    log = root / "runner.log"
    with log.open("wb") as stream:
        process = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", policy, binary, CASE],
            env=env,
            cwd=root,
            stdout=stream,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            deadline = time.monotonic() + 75
            while process.poll() is None:
                require(time.monotonic() < deadline, "GUI timed out")
                if not (root / "approved").exists():
                    status = edit.stat()
                    require(
                        (status.st_ino, status.st_mtime_ns)
                        == (baseline.st_ino, baseline.st_mtime_ns),
                        "Edited before approval",
                    )
                    require(
                        not (root / "mcp-called").exists(),
                        "MCP executed without approval",
                    )
                time.sleep(0.03)
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
    output = log.read_bytes()
    result = outcome(process.returncode, output, tags)
    if result != "passed":
        lines = output.decode(errors="replace").splitlines()
        for line in [
            line for line in lines if "mcp" in line.lower() or "typed action" in line
        ][-12:] + lines[-20:]:
            print(line[:280].replace(TOKEN, "[filtered]"))
        raise RuntimeError(f"GUI {result}: {server.boundaries!r}")
    verify(server)
    print(
        f"GUI {tool}: rejected, prompted again, approved once, verified result and effects. Three POSTs.",
        flush=True,
    )


def run(binary, tool):
    with (
        tempfile.TemporaryDirectory(prefix="ownterm-permission-", dir="/tmp") as work,
        ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server,
    ):
        server.root = Path(work).resolve()
        server.tool = tool
        server.decision = "retry"
        server.calls = []
        server.boundaries = []
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            exercise(binary, server)
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("tools", nargs="*")
    args = parser.parse_args()
    require(sys.platform == "darwin", "Requires macOS")
    errors = []
    for tool in args.tools or EXPECTED:
        require(tool in EXPECTED, f"Unknown tool {tool}")
        try:
            run(args.binary.resolve(strict=True), tool)
        except (RuntimeError, subprocess.SubprocessError) as error:
            print(f"GUI {tool}: {error}", flush=True)
            errors.append(tool)
    require(not errors, f"GUI permission checks failed for {errors}")
