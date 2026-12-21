"""Cancel a foreground shell tool and its child from a real, isolated TUI."""

import argparse
import fcntl
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from network_guard import check_trace, destinations
from tui_auto import isolated_command, require

SESSION = "cancel-fixture"
COMMAND = "./temporary-tool"
# Each process holds a separate lock until it exits. No PID from a file is ever signalled.
TOOL = """
import fcntl
import os
from pathlib import Path
import signal
import select
import time

os.chdir(Path(__file__).parent)
with open("executions", "a") as out:
    print("run", file=out)
resistant = Path("ignore-int").exists()
signal.signal(signal.SIGINT, signal.SIG_IGN if resistant else signal.SIG_DFL)
role = "child" if os.fork() == 0 else "parent"
if resistant:
    signal.signal(signal.SIGHUP, signal.SIG_IGN)
    def terminated(signum, frame):
        Path(role + ".terminated").touch()
        if role == "child" and Path("leave-group").exists():
            os.setpgid(0, 0)
            Path("moved").touch()
        if not Path("ignore-term").exists() or (role == "parent" and Path("leader-exit").exists()):
            raise SystemExit(128 + signum)
    signal.signal(signal.SIGTERM, terminated)
with open(role, "w") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    print(os.getpid(), file=lock, flush=True)
    end = time.monotonic() + 30
    while time.monotonic() < end and not Path("stop").exists():
        if role == "parent" and Path("interactive").exists():
            assert os.isatty(0) and os.tcgetpgrp(0) == os.getpgrp()
            if not Path("prompt").exists():
                print("Type a response:", flush=True)
                Path("prompt").touch()
            if select.select([0], [], [], 0.05)[0]:
                os.read(0, 256)
                Path("unexpected-input").touch()
                break
        else:
            time.sleep(0.05)
"""


class Model(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.calls.append((self.path, data))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if len(self.server.calls) == 1:
            call = {
                "index": 0,
                "id": "cancel-tool",
                "type": "function",
                "function": {
                    "name": "run_shell_command",
                    "arguments": json.dumps({"command": COMMAND}),
                },
            }
            choice = {"delta": {"tool_calls": [call]}, "finish_reason": "tool_calls"}
        elif self.server.late and len(self.server.calls) == 2:
            event = {"choices": [{"index": 0, "delta": {"content": "WAITING_ON_TOOL"}}]}
            self.wfile.write(f"data: {json.dumps(event)}\n\n".encode())
            self.connection.settimeout(12)
            try:
                disconnected = self.connection.recv(1) == b""
            except ConnectionResetError:
                disconnected = True
            except TimeoutError:
                disconnected = False
            if disconnected:
                self.server.released.set()
            return
        else:
            choice = {
                "delta": {"content": "RECOVERED_AFTER_CANCEL"},
                "finish_reason": "stop",
            }
        event = {"choices": [{"index": 0, **choice}]}
        self.wfile.write(f"data: {json.dumps(event)}\n\ndata: [DONE]\n\n".encode())


def active(home, role):
    path = home / role
    if not path.exists() or not path.read_text().strip().isdigit():
        return False
    with path.open() as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
    return False


def verify_fixture_group(home):
    leader, child = (int((home / role).read_text()) for role in ("parent", "child"))
    require(
        os.getpgid(leader) == os.getpgid(child) == leader
        and leader != os.getpgrp()
        and os.getsid(leader) != os.getsid(0),
        "The fixture must run in its own job in an isolated PTY",
    )


def check(binary, server, home):
    port = server.server_port
    profile = home / ".ownterm"
    profile.mkdir(mode=0o700)
    (profile / "provider.env").write_text(
        f"provider=compatible\nmodel=fixture-first\nbase_url=http://127.0.0.1:{port}/v1\n"
    )
    tool = home / "temporary-tool"
    tool.write_text(
        "#!/bin/sh\nexec "
        + shlex.quote(sys.executable)
        + " -I "
        + shlex.quote(str(home / "tool.py"))
        + "\n"
    )
    tool.chmod(0o700)
    (home / "tool.py").write_text(TOOL)
    (home / "interactive").touch()
    if server.ignore_int:
        (home / "ignore-int").touch()
    if server.ignore_term:
        (home / "ignore-term").touch()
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
    }
    command = isolated_command(binary, home, env, port)
    tmux = shutil.which("tmux")
    require(tmux, "tmux is required")

    def run(*args, check=True):
        return subprocess.run(
            [tmux, "-S", str(home / "test.sock"), "-f", "/dev/null", *args],
            cwd=home,
            env=env,
            text=True,
            capture_output=True,
            timeout=8,
            check=check,
        ).stdout

    def screen():
        return run("capture-pane", "-p", "-t", SESSION)

    def wait(test, label, timeout=15):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if test():
                return
            time.sleep(0.08)
        raise RuntimeError(
            f"Timeout: {label}, calls={len(server.calls)}\n{screen()[-1800:]}"
        )

    def frame(text):
        wait(lambda: text in screen(), text)

    def send(*keys):
        run("send-keys", "-t", SESSION, *keys)

    def submit(text):
        send("-l", text)
        frame(text)
        time.sleep(0.7)
        send("Enter")

    def stopped():
        return not any(active(home, role) for role in ("parent", "child"))

    try:
        run("new-session", "-d", "-s", SESSION, "-x", "140", "-y", "44", *command)
        frame("OwnTerm")
        wait(lambda: "Starting shell..." not in screen(), "shell bootstrap")
        send("-l", "!")
        frame("Shell mode")
        submit(
            'echo "$$" > "$HOME/before"; echo "$WARP_SESSION_ID" > "$HOME/session-id"'
        )
        frame("Ask the agent")
        session = (home / "session-id").read_text().strip()
        require(session.isdecimal(), "Missing session ID")
        submit("fixture-run")
        frame("Esc to cancel")
        frame("Session: local")
        frame("Allow once")
        frame("Directory: ")
        frame(home.name)
        require(
            COMMAND in screen() and "Enter to run" in screen(),
            "Invalid approval prompt",
        )
        require(not (home / "executions").exists(), "Tool started before approval")
        send("Enter")
        wait(
            lambda: active(home, "parent") and active(home, "child"), "parent and child"
        )
        wait(lambda: (home / "prompt").is_file(), "interactive input prompt")
        print("Approved once, foreground tool waiting for input", flush=True)
        if server.late:
            frame("WAITING_ON_TOOL")
            require(
                any(
                    message.get("role") == "tool"
                    for message in server.calls[1][1]["messages"]
                ),
                "Expected the command snapshot before cancellation",
            )
        verify_fixture_group(home)
        started = time.monotonic()
        send("C-c")
        wait(stopped, "Ctrl+C should stop the command and its child", timeout=5)
        if server.ignore_int:
            elapsed = time.monotonic() - started
            require(
                elapsed >= (1.9 if server.ignore_term else 0.9),
                "No grace period before escalation",
            )
            for role in ("parent", "child"):
                require((home / f"{role}.terminated").is_file(), f"{role}: no SIGTERM")
            print(
                f"Both processes received SIGTERM and stopped after {elapsed:.2f}s",
                flush=True,
            )
        frame("Ask the agent")
        time.sleep(1)
        if server.late:
            require(server.released.wait(5), "Second inference stream still connected")
        expected = 2 if server.late else 1
        require(
            len(server.calls) == expected,
            "Cancellation started another inference request",
        )
        pin = command if sys.platform == "darwin" else [binary]
        subprocess.run(
            [*pin, "pin-model", "--session", session, "compatible/fixture-second"],
            cwd=home,
            env=env,
            capture_output=True,
            check=True,
            timeout=8,
        )
        submit("fixture-resume")
        frame("RECOVERED_AFTER_CANCEL")
        frame("Ask the agent")
        require(len(server.calls) == expected + 1, "Unexpected number of requests")
        for (path, body), model in zip(
            server.calls, ["fixture-first"] * expected + ["fixture-second"]
        ):
            require(
                path == "/v1/chat/completions" and body["model"] == model,
                "Unexpected destination",
            )
        require("fixture-resume" in str(server.calls[-1][1]), "Missing continuation")
        require((home / "executions").read_text() == "run\n", "Duplicated command")
        require(stopped(), "Tool process restarted")
        require(not (home / "unexpected-input").exists(), "Approval leaked to stdin")
        send("-l", "!")
        frame("Shell mode")
        submit('echo "$$" > "$HOME/after"')
        wait(
            lambda: (home / "after").is_file() and (home / "after").read_text().strip(),
            "shell restored",
        )
        require(
            (home / "before").read_text() == (home / "after").read_text(),
            "Shell was replaced",
        )
        frame("Ask the agent")
        require(len(server.calls) == expected + 1, "Shell recovery triggered inference")
        send("C-d")
        wait(
            lambda: not run("list-sessions", check=False),
            "TUI exit after recovery",
            timeout=10,
        )
        print(
            f"Both processes exited, single effect, second model replied, {len(server.calls)} POSTs",
            flush=True,
        )
    finally:
        (home / "stop").touch()
        run("kill-server", check=False)
        wait(stopped, "cleanup", timeout=3)
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            require(any(destinations(trace)), "Trace missed the local connection")
            check_trace(trace, port)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument(
        "--late", action="store_true", help="cancel after a partial command snapshot"
    )
    parser.add_argument(
        "--ignore-int",
        action="store_true",
        help="both isolated processes ignore SIGINT",
    )
    parser.add_argument(
        "--ignore-term", action="store_true", help="ignore both SIGINT and SIGTERM"
    )
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as local:
        local.calls = []
        local.late = args.late
        local.ignore_int = args.ignore_int or args.ignore_term
        local.ignore_term = args.ignore_term
        local.released = threading.Event()
        threading.Thread(target=local.serve_forever, daemon=True).start()
        try:
            with tempfile.TemporaryDirectory(prefix="tool-", dir="/tmp") as work:
                check(args.binary.resolve(strict=True), local, Path(work).resolve())
        finally:
            local.shutdown()
