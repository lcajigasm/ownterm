"""Exercise local Auto catalog removal and recovery with a real TUI and synthetic credentials."""

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from network_guard import check_trace, destinations, traced

MODEL = "llama3.3"
SESSION = "ownterm-auto-fixture"
SECRETS = {
    "OPENAI_API_KEY": "fixture-openai-secret",
    "ANTHROPIC_API_KEY": "fixture-anthropic-secret",
    "GEMINI_API_KEY": "fixture-gemini-secret",
}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


class Ollama(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.server.requests.append(("GET", self.path, self.headers, body))
        payload = json.dumps({"data": [{"id": self.server.available}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.server.requests.append(("POST", self.path, self.headers, body))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        reply = f"AUTO_MOCK_RESPONSE_{len(self.server.requests)}"
        event = {
            "choices": [
                {"index": 0, "delta": {"content": reply}, "finish_reason": "stop"}
            ]
        }
        if getattr(self.server, "metered", False):
            event["usage"] = {"prompt_tokens": 123, "completion_tokens": 7}
        self.wfile.write(f"data: {json.dumps(event)}\n\ndata: [DONE]\n\n".encode())


def isolated_command(binary, home, env, port, *, trace_name="trace"):
    if sys.platform == "darwin":
        real_home = Path.home().resolve()
        require(home.resolve() != real_home, "Use a temporary home")
        policy = (
            '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
            '(deny network-outbound (remote unix-socket (path "/private/var/run/mDNSResponder")))'
            '(deny mach-lookup (global-name "com.apple.securityd")'
            ' (global-name "com.apple.securityd.xpc") (global-name "com.apple.secd")'
            ' (global-name "com.apple.securityd.system") (global-name "com.apple.trustd.agent"))'
            f"(deny file-write* (subpath {json.dumps(str(real_home))}))"
            f"(deny file-read* (subpath {json.dumps(str(real_home / 'Library/Keychains'))}))"
        )
        if port is not None:
            require(type(port) is int and 0 < port < 65536, "Invalid local test port")
            policy += f'(allow network-outbound (remote tcp "localhost:{port}"))'
        prefix = ["/usr/bin/sandbox-exec", "-p", policy]
        with socket.socket() as other:
            other.bind(("127.0.0.1", 0))
            other.listen()
            # Verify denial on a second live loopback port before starting the actual TUI.
            control = """import socket, sys
try:
    socket.create_connection(('127.0.0.1', int(sys.argv[1])), 2)
except PermissionError:
    sys.exit(0)
sys.exit(1)
"""
            subprocess.run(
                [
                    *prefix,
                    sys.executable,
                    "-I",
                    "-c",
                    control,
                    str(other.getsockname()[1]),
                ],
                cwd=home,
                env=env,
                timeout=8,
                check=True,
            )
        return [*prefix, str(binary)]
    require(
        sys.platform.startswith("linux")
        and os.environ.get("OWNTERM_NETNS_READY") == "1",
        "Use the Linux test_network_denied.sh network namespace or macOS sandbox-exec",
    )
    require(
        {name for _, name in socket.if_nameindex()} == {"lo"},
        "Expected an isolated Linux network namespace",
    )
    return traced([str(binary)], home / trace_name)


def check(binary, server, home, *, capped=False, paid=False):
    port = server.server_port
    base = f"http://127.0.0.1:{port}/v1"
    profile = home / ".ownterm"
    profile.mkdir(mode=0o700)
    (profile / "provider.env").write_text(
        f"provider=ollama\nmodel=auto\nbase_url={base}\n"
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
        "OWNTERM_AUTO_PROVIDERS": "ollama,openai,anthropic,gemini",
        "OWNTERM_EXCLUDE_CONTEXT": "paths,system,rules",
        **SECRETS,
    }
    if capped:
        env["OWNTERM_SESSION_BUDGET_USD"] = "0"
    if paid:
        (profile / "provider.env").write_text("provider=openai\nmodel=gpt-4o-mini\n")
        env.pop("OWNTERM_LOCAL_ONLY")
        env.pop("OWNTERM_AUTO_PROVIDERS")
    if paid:
        rank = isolated_command(binary, home, env, None, trace_name="ranking")
        result = subprocess.run(
            [*rank, "auto", "--prompt", "explica el código del proyecto"],
            cwd=home,
            env=env,
            text=True,
            capture_output=True,
            timeout=10,
            check=True,
        )
        require("openai/" in result.stdout, "Offline ranking omitted the provider")
        require("catalog" in result.stdout, "Missing catalog date")
        require(not server.requests, "Ranking sent an HTTP request")
        require(
            not any(key in result.stdout + result.stderr for key in SECRETS.values()),
            "Offline ranking exposed a credential",
        )
        if sys.platform.startswith("linux"):
            check_trace((home / "ranking").read_text())
    command = isolated_command(binary, home, env, None if paid else port)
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

    def frame(marker):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            text = run("capture-pane", "-p", "-t", SESSION)
            require(
                not any(secret in text for secret in SECRETS.values()), "Secret in TUI"
            )
            if marker in text:
                return text
            time.sleep(0.1)
        safe = [line[:120] for line in text.splitlines() if line.strip()]
        raise RuntimeError(
            f"Missing {marker!r}, requests={len(server.requests)}: {safe[-20:]}"
        )

    def submit(prompt):
        run("send-keys", "-t", SESSION, "-l", prompt)
        frame(prompt)
        time.sleep(0.7)
        run("send-keys", "-t", SESSION, "Enter")

    def verify(expected):
        seen = [(method, path) for method, path, _, _ in server.requests]
        require(seen == expected, f"Unexpected request sequence: {seen}")
        for method, _, headers, body in server.requests:
            require(
                not any(
                    name in headers
                    for name in ("Authorization", "api-key", "x-api-key")
                ),
                "Local request carried credentials",
            )
            raw = str(headers) + body.decode()
            require(
                not any(secret in raw for secret in SECRETS.values()),
                "Secret in local request",
            )
            if method == "GET":
                require(
                    not body
                    and not any(
                        word in raw for word in ("draft-", "AUTO_MOCK_RESPONSE")
                    ),
                    "Catalog discovery carried context",
                )
            else:
                data = json.loads(body)
                require(
                    data["model"] == MODEL and data["stream"] is True,
                    "Incorrect model or stream",
                )
                require(str(home) not in raw, "Private profile path sent to inference")

    get = ("GET", "/v1/models")
    post = ("POST", "/v1/chat/completions")
    try:
        run("new-session", "-d", "-s", SESSION, "-x", "140", "-y", "44", *command)
        frame("OwnTerm")
        require(not server.requests, "Unexpected startup traffic")
        if paid:
            submit("draft-zero")
            frame("maximum cost")
            frame("Ask the agent")
            verify([])
            print("Zero budget refused a priced model before networking", flush=True)
            return
        if getattr(server, "metered", False):
            submit("draft-metered")
            frame("Estimated input")
            frame("Provider reported 123 input and 7 output tokens")
            frame("Ask the agent")
            verify([get, post])
            print("Free preset reconciled estimated and reported usage at zero budget")
            return
        if capped:
            submit("draft-budget")
            frame("verified price")
            frame("Ask the agent")
            verify([get])
            print("Budget blocked the unpriced custom endpoint before POST", flush=True)
            return
        for name in ("/handoff", "/upgrade", "/remote-control", "/queue /handoff"):
            draft = f"{name} private-hidden-command"
            submit(draft)
            screen = frame(f"{name.split()[-1]} is unavailable")
            require(draft in screen, f"{name} discarded the draft")
            verify([])
            run("send-keys", "-t", SESSION, *["BSpace"] * len(draft))
            frame("? for shortcuts")
        print(
            "Hidden commands preserved drafts without discovery or inference",
            flush=True,
        )
        submit("draft-present")
        frame("AUTO_MOCK_RESPONSE_2")
        frame("Ask the agent")
        verify([get, post])
        require(b"draft-present" in server.requests[1][3], "Missing first prompt")
        require(
            b"private-hidden-command" not in server.requests[1][3],
            "Rejected draft leaked to the next turn",
        )
        print(f"Auto {base}: available {MODEL}, GET + POST OK", flush=True)

        server.available = "not-in-the-auto-catalog"
        submit("draft-withdrawn")
        frame("The selected model is unavailable in Ollama")
        frame("Ask the agent")
        verify([get, post, get])
        print("Auto: unavailable, GET only and local diagnostic OK", flush=True)

        server.available = MODEL
        submit("draft-recovered")
        frame("AUTO_MOCK_RESPONSE_5")
        frame("Ask the agent")
        verify([get, post, get, get, post])
        body = server.requests[-1][3]
        require(b"draft-recovered" in body, "Missing recovery prompt")
        require(
            b"draft-present" in body and b"AUTO_MOCK_RESPONSE_2" in body,
            "Recovery lost the last successful turn",
        )
        print(
            "Auto: recovered in same TUI, 3 catalog GETs and 2 inference POSTs",
            flush=True,
        )

        server.shutdown()
        server.server_close()
        submit("draft-stopped")
        frame("Local-only mode:")
        frame("Ask the agent")
        verify([get, post, get, get, post])
        print(
            "Auto: stopped Ollama, local diagnostic despite three cloud credentials",
            flush=True,
        )

        reason = (profile / "last-auto.txt").read_text()
        require(
            f"ollama/{MODEL}" in reason and "draft-" not in reason,
            "Last Auto selection lacks model or contains prompt text",
        )
        run("send-keys", "-t", SESSION, "C-d")
        deadline = time.monotonic() + 10
        while run("list-sessions", check=False):
            require(time.monotonic() < deadline, "TUI failed to close after recovery")
            time.sleep(0.1)
        require(
            b"draft-withdrawn" not in body, "Unavailable turn leaked to recovered model"
        )
    finally:
        run("kill-server", check=False)
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            if paid:
                check_trace(trace)
            else:
                require(any(destinations(trace)), "Trace missed the local connection")
                check_trace(trace, port)
        for saved in home.rglob("*"):
            if saved.is_file() and not saved.is_symlink():
                with saved.open("rb") as source:
                    overlap = b""
                    while chunk := source.read(65536):
                        data = overlap + chunk
                        require(
                            not any(
                                secret.encode() in data for secret in SECRETS.values()
                            ),
                            "Cloud credential persisted in isolated TUI profile",
                        )
                        overlap = data[-64:]


if __name__ == "__main__":
    metered = sys.argv[2:] == ["--metered"]
    require(metered or len(sys.argv) == 2, "Expected BINARY [--metered]")
    with ThreadingHTTPServer(("127.0.0.1", 11434 if metered else 0), Ollama) as local:
        local.metered = metered
        local.requests = []
        local.available = MODEL
        threading.Thread(target=local.serve_forever, daemon=True).start()
        try:
            if metered:
                with tempfile.TemporaryDirectory(prefix="meter-", dir="/tmp") as work:
                    check(
                        Path(sys.argv[1]).resolve(strict=True),
                        local,
                        Path(work).resolve(),
                        capped=True,
                    )
                sys.exit(0)
            with tempfile.TemporaryDirectory(prefix="zero-", dir="/tmp") as work:
                check(
                    Path(sys.argv[1]).resolve(strict=True),
                    local,
                    Path(work).resolve(),
                    capped=True,
                    paid=True,
                )
            with tempfile.TemporaryDirectory(prefix="budget-", dir="/tmp") as work:
                check(
                    Path(sys.argv[1]).resolve(strict=True),
                    local,
                    Path(work).resolve(),
                    capped=True,
                )
            local.requests.clear()
            with tempfile.TemporaryDirectory(prefix="auto-", dir="/tmp") as work:
                check(
                    Path(sys.argv[1]).resolve(strict=True), local, Path(work).resolve()
                )
        finally:
            local.shutdown()
