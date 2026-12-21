"""Exercise separate accounts, credential rotation and revocation without a real key."""

import json
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from network_guard import check_trace, destinations, require_executions
from tui_auto import isolated_command


class Catalog(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        credential = self.headers.get("Authorization", "")
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.chats.append((self.path, credential, body.get("model")))
        messages = str(body.get("messages", []))
        if self.server.prompt not in messages or any(
            old in messages for old in self.server.previous
        ):
            self.send_error(400)
            return
        if credential != self.server.expected or body.get("model") != self.server.model:
            self.send_error(401)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        reply = {
            "choices": [
                {
                    "index": 0,
                    "delta": {"content": self.server.answer},
                    "finish_reason": "stop",
                }
            ]
        }
        self.wfile.write(f"data: {json.dumps(reply)}\n\ndata: [DONE]\n\n".encode())

    def do_GET(self):
        credential = self.headers.get("Authorization", "")
        self.server.calls.append((self.path, credential))
        accepted = self.path == "/v1/models" and credential == self.server.expected
        self.send_response(200 if accepted else 401)
        self.end_headers()
        if accepted:
            self.wfile.write(json.dumps({"data": [{"id": self.server.model}]}).encode())
        else:
            self.wfile.write(f"private-echo {credential}".encode())


def check(binary, server, home):
    url = f"http://127.0.0.1:{server.server_port}/v1"
    values = ["fixture-alpha-01", "fixture-beta-01", "fixture-alpha-02"]
    env = {
        "HOME": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "OWNTERM_LOCAL_ONLY": "1",
        "SHELL": "/bin/bash",
        "TERM": "xterm-256color",
        "ALPHA_KEY": values[0],
        "BETA_KEY": values[1],
    }

    def run(*args, failure=None):
        result = subprocess.run(
            [*isolated_command(binary, home, env, server.server_port), *args],
            env=env,
            cwd=home,
            capture_output=True,
            text=True,
            timeout=20,
            check=False,
        )
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            require_executions(trace, [str(binary)])
            check_trace(trace, server.server_port if "--live" in args else None)
        output = result.stdout + result.stderr
        if any(secret in output for secret in [*values, "private-echo"]):
            raise RuntimeError("credential or raw error body visible")
        if (result.returncode != 0) != bool(failure) or (
            failure and failure not in output
        ):
            raise RuntimeError("unexpected credential status")
        return result.stdout.splitlines()

    def profile(account):
        env["OWNTERM_PROVIDER_FILE"] = str(home / f"{account}.env")

    def live(expected, model, failure=None):
        server.expected = f"Bearer {expected}"
        server.model = model
        lines = run("models", "--provider", "compatible", "--live", failure=failure)
        if not failure and model not in lines:
            raise RuntimeError("wrong account catalog")

    server.previous = []

    def chat(account, label):
        server.prompt = f"fixture-chat-{label}"
        server.answer = f"PROFILE_OK_{label}"
        before = len(server.chats)
        config = Path(env["OWNTERM_PROVIDER_FILE"])
        saved = config.read_bytes()
        socket = str(home / f"{account}.sock")
        tmux = shutil.which("tmux")
        command = isolated_command(binary, home, env, server.server_port)

        def run_tmux(*args, check=True):
            return subprocess.run(
                [tmux, "-S", socket, "-f", "/dev/null", *args],
                env=env,
                cwd=home,
                capture_output=True,
                text=True,
                timeout=10,
                check=check,
            ).stdout

        def wait_for(marker):
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                screen = run_tmux("capture-pane", "-p", "-t", "profiles")
                if any(value in screen for value in values):
                    raise RuntimeError("credential appeared in the terminal")
                if marker in screen and "Starting shell..." not in screen:
                    return
                time.sleep(0.1)
            raise RuntimeError(f"No {marker} in the {account} session")

        try:
            run_tmux(
                "new-session", "-d", "-s", "profiles", "-x", "120", "-y", "40", *command
            )
            wait_for("OwnTerm")
            run_tmux("send-keys", "-t", "profiles", "-l", server.prompt)
            wait_for(server.prompt)
            time.sleep(1)
            run_tmux("send-keys", "-t", "profiles", "Enter")
            wait_for(server.answer)
            wait_for("Ask the agent")
            output = home / f"conversation-{label}.md"
            run_tmux("send-keys", "-t", "profiles", "-l", f"/export-to-file {output}")
            wait_for(output.name)
            time.sleep(1)
            run_tmux("send-keys", "-t", "profiles", "Enter")
            deadline = time.monotonic() + 10
            while not output.exists() and time.monotonic() < deadline:
                time.sleep(0.1)
            if not output.is_file() or output.stat().st_mode & 0o077:
                raise RuntimeError("Expected a private conversation export")
            text = output.read_text()
            if (
                server.prompt not in text
                or server.answer not in text
                or any(old in text for old in server.previous)
            ):
                raise RuntimeError("Missing exchange in exported conversation")
        finally:
            run_tmux("kill-server", check=False)
        if sys.platform.startswith("linux"):
            trace = (home / "trace").read_text()
            require_executions(trace, [str(binary)])
            if not any(destinations(trace)):
                raise RuntimeError("Missing chat trace")
            check_trace(trace, server.server_port)

        if len(server.chats) != before + 1 or saved != config.read_bytes():
            raise RuntimeError("Unexpected inference count or changed configuration")
        server.previous.extend([server.prompt, server.answer])

    for account, credential in zip(("alpha", "beta"), values[:2], strict=True):
        profile(account)
        run(
            "configure-provider",
            "--provider",
            "compatible",
            "--base-url",
            url,
            "--model",
            account,
            "--api-key-env",
            f"{account.upper()}_KEY",
        )
        live(credential, account)
        chat(account, account)

    if server.chats != [
        ("/v1/chat/completions", f"Bearer {values[i]}", name)
        for i, name in enumerate(("alpha", "beta"))
    ]:
        raise RuntimeError("wrong account, model, route or request count")

    profile("alpha")
    live(values[2], "rotated", failure="401")
    env["ALPHA_KEY"] = values[2]
    live(values[2], "rotated")
    server.model = "alpha"
    chat("alpha", "restart")
    if server.chats[-1] != ("/v1/chat/completions", f"Bearer {values[2]}", "alpha"):
        raise RuntimeError("Restart reused the wrong credential or model")
    live(values[2], f"model-{values[2]}", failure="discarded")
    live("revoked", "removed", failure="401")
    for account, expected in (("alpha", "rotated"), ("beta", "beta")):
        profile(account)
        lines = run("models", "--provider", "compatible")
        if [line for line in lines if not line.startswith("#")] != [expected]:
            raise RuntimeError("a profile lost its last good catalog")
    if server.calls != [
        ("/v1/models", f"Bearer {values[index]}") for index in (0, 1, 0, 2, 2, 2)
    ]:
        raise RuntimeError("credential was reused or sent to the wrong catalog")
    for path in home.rglob("*"):
        if (
            path.is_file()
            and not path.is_symlink()
            and any(
                secret.encode() in path.read_bytes()
                for secret in [*values, "private-echo"]
            )
        ):
            raise RuntimeError("credential persisted")
    print(
        "Two accounts on one URL, matching chat and catalog credentials, restart with rotated chat key, revocation and offline catalogs passed."
    )


if __name__ == "__main__":
    with (
        tempfile.TemporaryDirectory() as work,
        ThreadingHTTPServer(("127.0.0.1", 0), Catalog) as server,
    ):
        server.chats = []
        server.calls = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            check(Path(sys.argv[1]).resolve(), server, Path(work))
        finally:
            server.shutdown()
