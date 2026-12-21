"""Verify explicit catalog and paid inference probes against an isolated loopback server."""

import json
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

from network_guard import check_trace, require_executions
from tui_auto import isolated_command, require

KEY = "sk-fixture-profile-only"
DECOY = "sk-fixture-active-only"
PRIVATE_ROUTE = "private-probe-route"
PRIVATE_ERROR = "private-echo-do-not-print"
MODEL = "fixture-probe-model"
CATALOG = ("--catalog",)
INFERENCE = ("--inference", "--confirm-cost")


class Probe(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def respond(self):
        data = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.server.requests.append((self.command, self.path, self.headers, data))
        status = self.server.status
        if status != 200:
            reply = {"error": {"message": f"{PRIVATE_ERROR}: {KEY}"}}
        elif self.command == "GET":
            reply = {"object": "list", "data": [{"id": MODEL, "object": "model"}]}
        else:
            reply = {
                "id": "chatcmpl-fixture",
                "object": "chat.completion",
                "created": 1,
                "model": MODEL,
                "choices": [
                    {
                        "index": 0,
                        "message": {"role": "assistant", "content": "OK"},
                        "finish_reason": "stop",
                    }
                ],
                "usage": {
                    "prompt_tokens": 4,
                    "completion_tokens": 1,
                    "total_tokens": 5,
                },
            }
        body = json.dumps(reply).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_GET = do_POST = respond


def verify_request(request, method):
    actual, path, headers, body = request
    suffix = "models" if method == "GET" else "chat/completions"
    require(actual == method, "Catalog and inference used the wrong HTTP method")
    require(path == f"/{PRIVATE_ROUTE}/v1/{suffix}", "Wrong profile endpoint")
    require(
        headers.get_all("Authorization") == [f"Bearer {KEY}"],
        "Expected only the named profile's bearer credential",
    )
    require(DECOY not in str(headers), "Active profile credential used")
    if method == "GET":
        require(not body, "Catalog request sent a body")
        return
    require(headers.get_content_type() == "application/json", "Expected JSON")
    payload = json.loads(body)
    require(payload.pop("stream", False) is False, "Expected non-streaming response")
    require(
        payload
        == {
            "model": MODEL,
            "messages": [{"role": "user", "content": "Reply with OK."}],
            "max_tokens": 64,
        },
        "Wrong model, cost cap, prompt or unexpected history, tools or context",
    )
    require(
        KEY.encode() not in body and DECOY.encode() not in body, "Credential in body"
    )


def exercise(binary, home, server):
    env = {
        "HOME": str(home),
        "TMPDIR": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "SHELL": "/bin/bash",
        "TERM": "xterm-256color",
        "OWNTERM_LOCAL_ONLY": "1",
        "PROBE_MODEL_KEY": KEY,
        "OWNTERM_API_KEY": DECOY,
        "ACTIVE_MODEL_KEY": DECOY,
    }
    port = server.server_port
    command = isolated_command(binary, home, env, port)
    server.requests = []

    def cli(*args, method=None, status=200, reject=False):
        server.status = status
        before = len(server.requests)
        result = subprocess.run(
            [*command, *args],
            env=env,
            cwd=home,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            require_executions(trace, [str(binary)])
            check_trace(trace, port if method else None)
        output = result.stdout + result.stderr
        for secret in (KEY, DECOY, PRIVATE_ERROR, PRIVATE_ROUTE):
            require(secret not in output, "Probe disclosed sensitive output")
        require(
            0 < result.returncode < 126 if reject else result.returncode == 0,
            f"Unexpected exit {result.returncode} for {args[:3]}",
        )
        calls = server.requests[before:]
        require(
            len(calls) == int(method is not None), f"Unexpected calls for {args[:3]}"
        )
        if method:
            verify_request(calls[0], method)
            if reject:
                expected = (
                    "Catalog test failed"
                    if method == "GET"
                    else "Inference test failed"
                )
            else:
                expected = (
                    "Configured model listed" if method == "GET" else "Inference OK"
                )
            require(expected in output, f"Missing {method} test diagnosis")

    base = f"http://127.0.0.1:{port}"
    compatible = ["--provider", "compatible", "--base-url"]
    cli(
        "configure-provider",
        *compatible,
        f"{base}/active/v1",
        "--model",
        "active",
        "--api-key-env",
        "ACTIVE_MODEL_KEY",
    )
    active = home / ".ownterm/provider.env"
    original = active.read_bytes()
    for name, model in [("work", MODEL), ("automatic", "auto")]:
        cli(
            "profile",
            "create",
            name,
            *compatible,
            f"{base}/{PRIVATE_ROUTE}/v1",
            "--model",
            model,
            "--api-key-env",
            "PROBE_MODEL_KEY",
        )
    cli("profile", "test", "automatic", *INFERENCE, reject=True)
    saved = active.parent / "profiles/work.env"
    template = saved.read_bytes()

    def probe(*flags, **kwargs):
        cli("profile", "test", "work", *flags, **kwargs)
        require(active.read_bytes() == original, "Active provider changed")
        require(saved.read_bytes() == template, "Named profile changed")

    for flags in [
        (),
        ("--inference",),
        ("--confirm-cost",),
        (*CATALOG, "--confirm-cost"),
        (*CATALOG, *INFERENCE),
    ]:
        probe(*flags, reject=True)
    for flags, method in [(CATALOG, "GET"), (INFERENCE, "POST")]:
        probe(*flags, method=method)
        probe(*flags, method=method, status=401, reject=True)
    for path in home.rglob("*"):
        if path.is_file() and not path.is_symlink():
            contents = path.read_bytes()
            for secret in (KEY, DECOY, PRIVATE_ERROR):
                require(secret.encode() not in contents, "Private probe data persisted")
    print(
        "Explicit catalog and inference, cost consent, credential isolation and errors passed."
    )


if __name__ == "__main__":
    with (
        tempfile.TemporaryDirectory(prefix="ownterm-probe-") as workdir,
        HTTPServer(("127.0.0.1", 0), Probe) as server,
    ):
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            exercise(
                Path(sys.argv[1]).resolve(strict=True), Path(workdir).resolve(), server
            )
        finally:
            server.shutdown()
            thread.join(timeout=5)
