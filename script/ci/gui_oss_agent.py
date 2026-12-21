"""Verify agent context, permissions and cancellation in real macOS OwnTerm windows."""

import argparse
import json
import os
import shlex
import signal
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from gui_shell_matrix import SANDBOX, outcome
from tui_cancel_tool import TOOL, active, verify_fixture_group

CANCEL = "test_ownterm_agent_cancel"
CONTEXT = "test_ownterm_agent_context"
COMMAND = "test_ownterm_agent_tool"
TOKEN = "fixture-only-local"
SSH_SURVIVORS = ("ssh-drop", "ssh-resist")


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.errors.append("unexpected GET")
        self.send_error(404)

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.models.append(body.get("model"))
        count = len(self.server.models)
        prompts = {
            CONTEXT: ("fixture prior question", "fixture public"),
            CANCEL: ("fixture cancel first request", "fixture recover second request"),
            COMMAND: ("fixture request shell tool", "fixture recover second request"),
        }[self.server.case]
        snapshot = self.server.late and count == 2
        if (
            "private-queue-canary" in str(body)
            or count > 2 + self.server.late
            or self.path != "/v1/chat/completions"
            or self.headers.get("Authorization") != f"Bearer {TOKEN}"
            or body.get("stream") is not True
            or (
                not snapshot
                and prompts[0 if count == 1 else 1] not in str(body["messages"][-1])
            )
            or (
                snapshot
                and not any(msg.get("role") == "tool" for msg in body["messages"])
            )
        ):
            self.server.errors.append("unexpected or repeated request")
            self.send_error(400)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if self.server.case == CONTEXT:
            self.context_response(body, count)
            return
        if snapshot:
            self.wait_for_cancel()
            return
        if count > 1:
            if not (self.server.root / "cancelled").exists():
                self.server.errors.append("recovery before cancellation")
            self.chunk("OWNTERM_GUI_RECOVERED", "stop")
            self.wfile.write(b"data: [DONE]\n\n")
            (self.server.root / "recovered").touch()
            return

        if self.server.case == COMMAND:
            command = str(self.server.root / "temporary-tool")
            call = {
                "index": 0,
                "id": "gui-command",
                "type": "function",
                "function": {
                    "name": "run_shell_command",
                    "arguments": json.dumps({"command": command}),
                },
            }
            choice = {
                "index": 0,
                "delta": {"tool_calls": [call]},
                "finish_reason": "tool_calls",
            }
            data = json.dumps({"choices": [choice]})
            self.wfile.write(f"data: {data}\n\ndata: [DONE]\n\n".encode())
            return

        self.wait_for_cancel()

    def wait_for_cancel(self):
        self.chunk("OWNTERM_GUI_PARTIAL")
        started = time.monotonic()
        self.server.partial_at = started
        (self.server.root / "partial").touch()
        self.connection.settimeout(15)
        try:
            if self.connection.recv(1):
                self.server.errors.append("unexpected data on open stream")
                return
        except ConnectionResetError:
            pass
        except TimeoutError:
            self.server.errors.append("provider did not observe cancellation")
            return
        self.server.elapsed = time.monotonic() - started
        if self.server.elapsed < 0.4:
            self.server.errors.append("client disconnected before Ctrl+C")
            return
        if self.server.late:
            self.server.stream_closed = True
        else:
            switch_model(self.server.root)

    def context_response(self, body, count):
        text = json.dumps(body)
        if count == 1:
            if "GUI_RULE_FIXTURE" not in text or not body.get("tools"):
                self.server.errors.append("missing positive control for rules or tools")
            reply = "GUI_PRIOR_RESPONSE"
        else:
            preview = self.server.root / "preview.json"
            if not preview.is_file() or json.loads(preview.read_text()) != body:
                self.server.errors.append("wire body differs from approved preview")
            excluded = (
                "fixture prior question",
                "fixture private draft",
                "GUI_PRIOR_RESPONSE",
                "GUI_RULE_FIXTURE",
                "Local preview",
                "[[preview]]",
                "[[omit=",
                "Working directory:",
                "Operating system:",
                "Shell:",
                TOKEN,
                str(self.server.root),
            )
            if (
                any(marker in text for marker in excluded)
                or "tools" in body
                or [msg.get("role") for msg in body["messages"]] != ["system", "user"]
                or body["messages"][-1]["content"] != "fixture public"
            ):
                self.server.errors.append("excluded context in request")
            reply = "GUI_CONTEXT_ACCEPTED"
        self.chunk(reply, "stop")
        self.wfile.write(b"data: [DONE]\n\n")

    def chunk(self, text, finish=None):
        data = {
            "choices": [
                {"index": 0, "delta": {"content": text}, "finish_reason": finish}
            ]
        }
        self.wfile.write(f"data: {json.dumps(data)}\n\n".encode())
        self.wfile.flush()


def switch_model(root):
    config = root / "provider.env"
    config.write_text(config.read_text().replace("fixture-before", "fixture-after"))
    (root / "cancelled").touch()


def prepare_tool(root, ssh_command=None):
    tool = root / "temporary-tool"
    tool.write_text(
        "#!/bin/sh\n"
        'echo attempt >> "$0.attempted"\n'
        'test -f "$(dirname "$0")/approved" || exit 99\n'
        + "exec "
        + shlex.join(ssh_command or [sys.executable, "-I", str(root / "tool.py")])
        + "\n"
    )
    tool.chmod(0o700)
    if ssh_command is None:
        (root / "tool.py").write_text(TOOL)


def observe_tool(root, server, process):
    deadline = time.monotonic() + 55
    ready_at = None
    term_at = None
    while process.poll() is None:
        if time.monotonic() >= deadline:
            raise TimeoutError("GUI tool test did not finish")
        parent, child = (active(root, role) for role in ("parent", "child"))
        if (
            ready_at is None
            and parent
            and child
            and (not server.mode.startswith("ssh") or (root / "ssh-ready").exists())
            and (
                not server.late
                or (
                    server.partial_at is not None
                    and time.monotonic() - server.partial_at >= 0.45
                )
            )
        ):
            if server.stream_closed:
                server.errors.append("stream closed before user interrupt")
            verify_fixture_group(root)
            ready_at = time.monotonic()
            (root / "running").touch()
        if (
            server.preserve_child
            and not (root / "stop").exists()
            and (root / "child.terminated").exists()
        ):
            term_at = term_at or time.monotonic()
            if time.monotonic() - term_at >= 1.5:
                if parent or not child:
                    raise AssertionError("Only the out-of-scope child should survive")
                if server.mode == "leave-group":
                    child_pid = int((root / "child").read_text())
                    if (
                        not (root / "moved").exists()
                        or os.getpgid(child_pid) != child_pid
                    ):
                        raise AssertionError(
                            "Child failed to leave the foreground group"
                        )
                (root / "survived").touch()
                (root / "stop").touch()
        if (
            (root / "interrupted").exists()
            and (
                (not parent and not child)
                if server.mode not in SSH_SURVIVORS
                else (parent and child and (root / "ssh-dropped").exists())
            )
            and not (root / "cancelled").exists()
            and (server.mode == "deny" or (root / "running").exists())
            and (not server.late or server.stream_closed)
            and (server.mode != "ssh" or (root / "ssh-done").exists())
        ):
            if server.ignore_int and time.monotonic() - ready_at < (
                1.9 if server.ignore_term else 0.9
            ):
                server.errors.append("Escalation was not preceded by a grace period")
            switch_model(root)
        time.sleep(0.03)


def exercise(binary, root, server, ssh_command=None):
    server.root, server.models, server.errors = root, [], []
    tags = root / "tags.json"
    port = server.server_port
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
        "FIXTURE_KEY": TOKEN,
    }
    if server.case == CONTEXT:
        env["OWNTERM_SYSTEM_PROMPT"] = "GUI_RULE_FIXTURE"
        env["OWNTERM_AGENT_INPUT"] = server.mode
    if server.case == COMMAND:
        prepare_tool(root, ssh_command)
        env["OWNTERM_AGENT_TOOL"] = "deny" if server.mode == "deny" else "approve"
        if server.ignore_int:
            (root / "ignore-int").touch()
        if server.ignore_term:
            (root / "ignore-term").touch()
        if server.preserve_child:
            (root / server.mode).touch()
    policy = SANDBOX + f'(allow network-outbound (remote ip "localhost:{port}"))'
    with (root / "runner.log").open("wb") as stream:
        process = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", policy, binary, server.case],
            env=env,
            cwd=root,
            stdout=stream,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            if server.case == COMMAND:
                observe_tool(root, server, process)
            else:
                process.wait(timeout=65)
        finally:
            if server.case == COMMAND:
                if server.mode in SSH_SURVIVORS and (root / "recovered").exists():
                    deadline = time.monotonic() + 4
                    while (
                        not (root / "ssh-done").exists() and time.monotonic() < deadline
                    ):
                        time.sleep(0.02)
                    if not (root / "ssh-done").exists():
                        server.errors.append("Missing remote cleanup after disconnect")
                if any(active(root, role) for role in ("parent", "child")):
                    server.errors.append("foreground tool survived cancellation")
                (root / "stop").touch()
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)

    output = (root / "runner.log").read_bytes()
    result = outcome(process.returncode, output, tags)
    if server.case == COMMAND:
        approved = server.mode != "deny"
        if server.preserve_child and not (root / "survived").exists():
            server.errors.append("Unverified child stopped without authorization")
        if server.late and not server.stream_closed:
            server.errors.append("partial command stream remained open")
        if server.ignore_int:
            for role in ("parent", "child"):
                if not (root / f"{role}.terminated").is_file():
                    server.errors.append(f"{role} did not receive SIGTERM")
        execution = root / "executions"
        attempts = root / "temporary-tool.attempted"
        if (attempts.read_text() if attempts.exists() else "") != (
            "attempt\n" if approved else ""
        ):
            server.errors.append(
                "command attempted without approval, repeated, or did not run"
            )
        if (execution.read_text() if execution.exists() else "") != (
            "run\n" if approved else ""
        ):
            server.errors.append("unexpected execution count")
        if approved and not (root / "running").exists():
            server.errors.append("missing parent and child")
    context = server.case == CONTEXT
    if (
        result != "passed"
        or server.errors
        or server.models
        != ["fixture-before"] * (1 + server.late)
        + ["fixture-before" if context else "fixture-after"]
        or (not context and not (root / "cancelled").is_file())
    ):
        for line in output.decode(errors="replace").splitlines()[-24:]:
            print(line[:280].replace(TOKEN, "[filtered]"))
        raise RuntimeError(f"GUI {result}: {server.models!r}, {server.errors!r}")
    if server.case == COMMAND:
        print(
            f"GUI tool {server.mode}: exact command reviewed, effects verified, second model replied, {len(server.models)} POSTs."
        )
        return
    if context:
        print(
            f"GUI {server.mode} context: two local previews, exact JSON matched after exclusions, two POSTs."
        )
        return
    print(
        f"GUI closed SSE after {server.elapsed:.2f}s from first chunk and recovered with another model. Two requests."
    )


def main(binary, case, mode="conversation"):
    if sys.platform != "darwin":
        raise RuntimeError("Requires a real macOS display and sandbox-exec")
    with (
        tempfile.TemporaryDirectory(prefix="ownterm-gui-agent-", dir="/tmp") as work,
        ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server,
    ):
        server.case = case
        server.mode = mode
        server.late = "late" in mode
        server.preserve_child = mode in ("leave-group", "leader-exit")
        server.ignore_term = "ignore-term" in mode or server.preserve_child
        server.ignore_int = "ignore-int" in mode or server.ignore_term
        server.stream_closed = False
        server.partial_at = None
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            root = Path(work).resolve()
            if mode in ("ssh", *SSH_SURVIVORS):
                from gui_oss_agent_ssh import ssh_tool

                with ssh_tool(root, mode) as command:
                    exercise(binary, root, server, command)
            else:
                exercise(binary, root, server)
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    tool_modes = (
        "deny",
        "approve",
        "late",
        "ignore-int",
        "late-ignore-int",
        "ignore-term",
        "late-ignore-term",
        "leave-group",
        "leader-exit",
    )
    parser.add_argument("--tool", choices=(*tool_modes, "ssh", *SSH_SURVIVORS))
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.tool:
        main(binary, COMMAND, args.tool)
    else:
        for mode in tool_modes:
            main(binary, COMMAND, mode)
        main(binary, CONTEXT)
        main(binary, CONTEXT, "separate")
        main(binary, CANCEL)
