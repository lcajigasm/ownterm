"""Drive one isolated TUI per preset against a synthetic streaming endpoint."""

import argparse
import importlib.util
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

import provider_streams as frames

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "script/ci"))
from network_guard import check_trace, require_executions
from tui_auto import isolated_command

spec = importlib.util.spec_from_file_location(
    "contracts", ROOT / "scripts/provider-contracts.py"
)
contracts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(contracts)


class Session(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        server = self.server
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        server.calls += 1
        turn = server.calls
        names = {
            "authorization",
            "api-key",
            "x-api-key",
            "anthropic-version",
            "anthropic-beta",
            "http-referer",
            "x-title",
        }
        headers = {n.lower(): v for n, v in self.headers.items() if n.lower() in names}
        if (
            turn > 3
            or body.get("stream") is not True
            or body.get("model") != server.model
            or self.path != server.route
            or headers != server.headers_expected
            or f"session-check-{turn}"
            not in str(body.get("messages", body.get("input")))
            or (turn == 3 and "run_shell_command" not in str(body.get("tools")))
        ):
            server.failure = f"request {turn} mismatch: path {self.path}, header names {sorted(headers)}, model {body.get('model')}"
            self.send_error(400)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if turn == 3:
            self.wfile.write(frames.tool(server.protocol, server.model))
            return
        text = "PARTIAL_SESSION" if turn == 1 else "RECOVERED_SESSION"
        self.wfile.write(frames.start(server.protocol, server.model, text))
        self.wfile.flush()
        if turn == 2:
            self.wfile.write(frames.finish(server.protocol, server.model, text))
            return
        self.connection.settimeout(15)
        try:
            if self.connection.recv(1):
                return
        except ConnectionResetError:
            pass
        server.cancelled.set()


def exercise(binary, provider, protocol, home, server):
    env = contracts.isolated(home)
    env.update(
        TMPDIR=str(home),
        OWNTERM_EXCLUDE_CONTEXT="paths,system,rules",
        LANG="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8",
    )
    model = ("org/" if provider in contracts.GATEWAYS else "") + f"mock-{provider}-a"
    prefix = f"/openai/deployments/{model}" if provider == "azure" else "/profiles/a/v1"
    suffix = "?api-version=2024-10-21" if provider == "azure" else ""
    route = {
        frames.CHAT: "chat/completions",
        frames.MESSAGES: "messages",
        frames.RESPONSES: "responses",
    }[protocol]
    server.route = f"{prefix}/{route}{suffix}"
    server.protocol, server.model = protocol, model
    server.calls, server.failure = 0, None
    server.cancelled = threading.Event()
    server.headers_expected = {}
    if provider not in contracts.LOCAL:
        env["FIXTURE_TOKEN"] = "fixture-only-key"
        server.headers_expected = contracts.auth(
            provider, protocol, env["FIXTURE_TOKEN"]
        )
    base = f"http://127.0.0.1:{server.server_port}{prefix}{suffix}"
    profile = home / ".ownterm"
    profile.mkdir(mode=0o700)
    (profile / "provider.env").write_text(
        f"provider={provider}\nmodel={model}\nbase_url={base}\napi_key_env=FIXTURE_TOKEN\n"
    )
    command = isolated_command(binary, home, env, server.server_port)

    def tmux(*args, check=True):
        return subprocess.run(
            [shutil.which("tmux"), "-S", str(home / "s"), "-f", "/dev/null", *args],
            cwd=home,
            env=env,
            text=True,
            capture_output=True,
            timeout=10,
            check=check,
        ).stdout

    def wait(marker):
        deadline = time.monotonic() + 14
        while time.monotonic() < deadline:
            if server.failure:
                raise RuntimeError(server.failure)
            screen = tmux("capture-pane", "-p")
            if "fixture-only-key" in screen:
                raise RuntimeError("credential displayed")
            if marker in screen:
                return screen
            time.sleep(0.1)
        raise RuntimeError(
            f"{provider} missing {marker}, {server.calls} requests, {screen.strip()[:340]}"
        )

    try:
        tmux("new-session", "-d", "-x", "130", "-y", "40", shlex.join(command))
        for turn in (1, 2, 3):
            wait("OwnTerm" if turn == 1 else "Ask the agent")
            prompt = f"session-check-{turn}"
            tmux("send-keys", "-l", prompt)
            wait(prompt)
            time.sleep(1.1)
            tmux("send-keys", "Enter")
            if turn == 1:
                wait("PARTIAL_SESSION")
                tmux("send-keys", "C-c")
                contracts.check(server.cancelled.wait(8), "stream not cancelled")
            elif turn == 2:
                wait("RECOVERED_SESSION")
            else:
                contracts.check(frames.COMMAND in wait("Esc to cancel"), "wrong tool")
                tmux("send-keys", "Escape")
                wait("Ask the agent")
                time.sleep(0.5)
        contracts.check(
            not (home / "ownterm-test-marker").exists()
            and server.calls == 3
            and not server.failure,
            "tool ran or unexpected request",
        )
    finally:
        tmux("kill-server", check=False)
    if sys.platform.startswith("linux"):
        trace = (home / "trace").read_text()
        require_executions(trace, [str(binary)])
        check_trace(trace, server.server_port)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tui", type=Path, default=ROOT / "target/debug/ownterm-tui")
    parser.add_argument("--preset", action="append", choices=contracts.presets())
    args = parser.parse_args()
    for provider, protocol in contracts.presets().items():
        if args.preset and provider not in args.preset:
            continue
        with (
            tempfile.TemporaryDirectory() as work,
            ThreadingHTTPServer(("127.0.0.1", 0), Session) as server,
        ):
            worker = threading.Thread(
                target=server.serve_forever, args=(0.05,), daemon=True
            )
            worker.start()
            try:
                exercise(
                    args.tui.resolve(strict=True),
                    provider,
                    protocol,
                    Path(work).resolve(),
                    server,
                )
            finally:
                server.shutdown()
                worker.join()
            print(
                f"{provider}: stream cancelled, new turn answered, tool denied",
                flush=True,
            )


if __name__ == "__main__":
    main()
