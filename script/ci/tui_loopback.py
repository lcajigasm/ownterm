"""Drive a real TUI under tmux with a temporary home and a local SSE endpoint."""

import json
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from network_guard import check_trace, require_executions
from tui_auto import isolated_command


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, self.headers.get("Authorization"), body))
        if len(self.server.calls) == 5:
            self.send_response(429)
            self.end_headers()
            self.wfile.write(b"private-echo synthetic-local-token")
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if "fixture-echo-check" in str(body["messages"][-1]):
            for fragment in ("OWNTERM_SAFE_TEXT synthetic-lo", "cal-token"):
                chunk = {"choices": [{"index": 0, "delta": {"content": fragment}}]}
                self.wfile.write(f"data: {json.dumps(chunk)}\n\n".encode())
                self.wfile.flush()
            return
        if len(self.server.calls) == 3:
            partial = {
                "choices": [
                    {"index": 0, "delta": {"content": self.server.partial_marker}}
                ]
            }
            self.wfile.write(f"data: {json.dumps(partial)}\n\n".encode())
            self.connection.settimeout(12)
            try:
                disconnected = self.connection.recv(1) == b""
            except ConnectionResetError:
                disconnected = True
            if disconnected:
                self.server.cancelled.set()
            return
        if len(self.server.calls) == 7:
            call = {
                "index": 0,
                "id": "test-call",
                "type": "function",
                "function": {
                    "name": "run_shell_command",
                    "arguments": json.dumps({"command": "touch ownterm-test-marker"}),
                },
            }
            chunk = {
                "choices": [
                    {
                        "index": 0,
                        "delta": {"tool_calls": [call]},
                        "finish_reason": "tool_calls",
                    }
                ]
            }
            self.wfile.write(f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n".encode())
            return
        reply = f"OWNTERM_REPLY_OK_{len(self.server.calls)}"
        chunk = {
            "choices": [
                {"index": 0, "delta": {"content": reply}, "finish_reason": "stop"}
            ]
        }
        self.wfile.write(f"data: {json.dumps(chunk)}\n\ndata: [DONE]\n\n".encode())


def check(binary, work, server, configured, previous=None):
    server.partial_marker = (
        "OWNTERM_PARTIAL_RESTART" if previous else "OWNTERM_PARTIAL_FIRST"
    )
    home = Path(work).resolve()
    profile = home / ".ownterm"
    profile.mkdir(exist_ok=True)
    (profile / "session-model").write_text("openai/gpt-4o-mini\n")
    (profile / "provider.env").write_text(
        f"provider=compatible\nmodel=synthetic-model\nbase_url=http://127.0.0.1:{server.server_port}/v1\n"
        "api_key_env=FIXTURE_KEY\n"
    )
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(home),
        "SHELL": "/bin/bash",
        "LANG": "en_US.UTF-8",
        "TERM": "xterm-256color",
        "OWNTERM_LOCAL_ONLY": "1",
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_STATE_HOME": str(home / ".state"),
        "FIXTURE_KEY": "synthetic-local-token",
        "OWNTERM_EXCLUDE_CONTEXT": "paths,system,rules",
    }
    if not configured:
        (profile / "provider.env").unlink()
        env["OWNTERM_OPENAI_API_KEY"] = "synthetic-only"
    tmux = shutil.which("tmux")
    socket = str(home / "test.sock")

    def run(*args, check=True):
        return subprocess.run(
            [tmux, "-S", socket, "-f", "/dev/null", *args],
            cwd=home,
            env=env,
            text=True,
            capture_output=True,
            timeout=10,
            check=check,
        ).stdout

    def frame_with(marker):
        deadline = time.monotonic() + 15
        frame = ""
        while time.monotonic() < deadline:
            frame = run("capture-pane", "-p", "-t", "ownterm")
            if marker in frame:
                return frame
            time.sleep(0.2)
        for log in home.rglob("*.log"):
            lines = log.read_text(errors="replace").splitlines()
            for line in [line for line in lines if "ERROR" in line or "WARN" in line][
                -8:
            ]:
                print(line[:200].replace(env["FIXTURE_KEY"], "[filtered]"))
        raise RuntimeError(f"Missing {marker!r}, requests={len(server.calls)}: {frame}")

    command = isolated_command(
        binary, home, env, server.server_port if configured else None
    )
    try:
        run(
            "new-session",
            "-d",
            "-s",
            "ownterm",
            "-x",
            "120",
            "-y",
            "40",
            shlex.join(command),
        )
        frame_with("OwnTerm")
        if configured:
            run("send-keys", "-t", "ownterm", "-l", "!")
            frame_with("Shell mode")
            run(
                "send-keys",
                "-t",
                "ownterm",
                "-l",
                'echo "$WARP_SESSION_ID" > "$HOME/session-id"',
            )
            frame_with("session-id")
            time.sleep(1.1)
            if "Shell mode" not in frame_with("session-id"):
                raise RuntimeError("Not in shell mode")
            run("send-keys", "-t", "ownterm", "Enter")
            frame_with("Ask the agent")
            session = (home / "session-id").read_text().strip()
            if not session.isdecimal():
                raise RuntimeError("No shell session identifier")
            if previous is not None and (
                session in previous or (profile / "session-models" / session).exists()
            ):
                raise RuntimeError("fresh session inherited a previous pin")
            if len(sys.argv) == 3:
                from live_pins import exercise

                ids = exercise(
                    Path(sys.argv[2]).resolve(strict=True),
                    binary,
                    home,
                    session,
                    previous,
                )
                if previous is not None:
                    print("Restart assigned new IDs and ignored the legacy cloud pin.")
            run(
                "send-keys",
                "-t",
                "ownterm",
                "-l",
                "[[preview]] [[omit=history]] draft-only",
            )
            frame_with("draft-only")
            time.sleep(1.1)
            run("send-keys", "-t", "ownterm", "Enter")
            frame_with("Ask the agent")
            time.sleep(0.6)
            if server.calls:
                raise RuntimeError("local preview sent a request")
        for turn in range(1, 7):
            if configured and turn in (1, 2):
                model = "compatible/pinned-fixture" if turn == 1 else "auto"
                subprocess.run(
                    [
                        *isolated_command(
                            binary, home, env, None, trace_name="pin.trace"
                        ),
                        "pin-model",
                        "--session",
                        session,
                        model,
                    ],
                    env=env,
                    cwd=home,
                    check=True,
                    timeout=10,
                )
                if sys.platform.startswith("linux"):
                    pin_trace = (home / "pin.trace").read_text()
                    require_executions(pin_trace, [str(binary)])
                    check_trace(pin_trace)
            prompt = f"fixture-prompt-{turn}"
            run("send-keys", "-t", "ownterm", "-l", prompt)
            frame_with(prompt)
            time.sleep(1.1)
            run("send-keys", "-t", "ownterm", "Enter")
            if not configured:
                frame = frame_with("configure-provider")
                if server.calls or any(
                    term in frame
                    for term in ("usage", "credits", "MultiAgentApi", "synthetic-only")
                ):
                    raise RuntimeError(
                        "unconfigured client contacted a model or showed account details"
                    )
                print("Unconfigured TUI requested a model without sending a prompt")
                return
            if turn == 3:
                frame_with(server.partial_marker)
                run("send-keys", "-t", "ownterm", "C-c")
                if not server.cancelled.wait(8):
                    screen = run("capture-pane", "-p", "-t", "ownterm")
                    raise RuntimeError(
                        "cancel did not release the active connection\n"
                        + screen.replace(env["FIXTURE_KEY"], "[filtered]")
                    )
                frame = frame_with("Ask the agent")
            elif turn == 5:
                frame = frame_with("HTTP 429")
            else:
                frame = frame_with(f"OWNTERM_REPLY_OK_{turn}")
            if any(
                token in frame
                for token in ("private-echo", "synthetic-local-token", "credits")
            ):
                raise RuntimeError("credential, error body or billing notice in TUI")
            if len(server.calls) != turn:
                raise RuntimeError("expected exactly one inference request per turn")
            path, authorization, body = server.calls[-1]
            if (
                path != "/v1/chat/completions"
                or authorization != "Bearer synthetic-local-token"
            ):
                raise RuntimeError("unexpected endpoint or credential")
            if body.get("model") != (
                "pinned-fixture" if turn == 1 else "synthetic-model"
            ) or prompt not in str(body):
                raise RuntimeError("model selection or prompt was lost")
            if turn == 2 and "Fixed model: compatible/synthetic-model" not in frame:
                raise RuntimeError(
                    "no fixed destination shown after clearing the session pin"
                )
            if "Fixed model: compatible/" in str(
                body
            ) or "Session pin: compatible/" in str(body):
                raise RuntimeError("routing notices were forwarded in history")
            if turn == 2 and "OWNTERM_REPLY_OK_1" not in str(body):
                raise RuntimeError("lost previous response")
            if any(
                value in str(body)
                for value in (
                    str(home),
                    "synthetic-local-token",
                    "draft-only",
                    "Local preview",
                )
            ):
                raise RuntimeError("excluded context in request")
            frame_with("Ask the agent")
        print("Two turns, Ctrl+C, HTTP 429 and recovery passed")
        run("send-keys", "-t", "ownterm", "-l", "fixture-approval")
        frame_with("fixture-approval")
        time.sleep(1.1)
        run("send-keys", "-t", "ownterm", "Enter")
        approval = frame_with("Esc to cancel")
        if "touch ownterm-test-marker" not in approval or len(server.calls) != 7:
            raise RuntimeError("expected an approval prompt with the exact command")
        run("send-keys", "-t", "ownterm", "Escape")
        frame_with("Ask the agent")
        time.sleep(0.8)
        if (home / "ownterm-test-marker").exists():
            raise RuntimeError("denied command ran")
        print("Command required approval. Escape prevented execution.")
        before_echo = len(server.calls)
        run("send-keys", "-t", "ownterm", "-l", "fixture-echo-check")
        frame_with("fixture-echo-check")
        time.sleep(1.1)
        run("send-keys", "-t", "ownterm", "Enter")
        frame = frame_with("echoed a credential")
        if (
            "synthetic-lo" in frame
            or "OWNTERM_SAFE_TEXT" not in frame
            or len(server.calls) != before_echo + 1
        ):
            raise RuntimeError("credential echo was not stopped safely")
        print("Split credential echo blocked before display.")
        return ids if len(sys.argv) == 3 else None
    finally:
        run("kill-server", check=False)
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            require_executions(trace, [str(binary)])
            check_trace(trace, server.server_port if configured else None)
        for saved in home.rglob("*"):
            if saved.is_file() and not saved.is_symlink():
                with saved.open("rb") as source:
                    overlap = b""
                    while chunk := source.read(65536):
                        data = overlap + chunk
                        if (
                            b"synthetic-local-token" in data
                            or b"synthetic-only" in data
                        ):
                            raise RuntimeError("credential persisted by TUI")
                        overlap = data[-32:]


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as local:
        local.calls = []
        local.cancelled = threading.Event()
        threading.Thread(target=local.serve_forever, daemon=True).start()
        try:
            for configured in (False, True):
                with tempfile.TemporaryDirectory() as profile:
                    binary = Path(sys.argv[1]).resolve()
                    previous = check(binary, profile, local, configured)
                    if previous is not None:
                        local.calls.clear()
                        local.cancelled.clear()
                        time.sleep(1)
                        check(binary, profile, local, configured, previous)
        finally:
            local.shutdown()
