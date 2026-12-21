"""Run macOS OSS profile and recovery cases against synthetic loopback providers.

BYOK and restart use the same persistent temporary HOME and a read-only
provider.env. The second launch rotates only the synthetic credential.
gui_profile_restart.py separately checks the desktop binary after SIGKILL.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
from http.server import ThreadingHTTPServer
from pathlib import Path

from gui_oss_agent import CANCEL, CONTEXT, SANDBOX, Provider, outcome, switch_model
from gui_profile_restart import metadata

AUTO_MODEL = "llama3.3"
SAVED_MODEL = "fixture-persisted"
CANARY = "fixture-cloud-key-should-never-be-sent"
KEYS = ("fixture-profile-token-one", "fixture-profile-token-two")
CASES = ("byok", "restart", "local", "auto", "401", "429", "307")


class Profiles(Provider):
    def reject(self, reason):
        self.server.errors.append(reason)
        self.send_error(400)

    def do_GET(self):
        if (
            self.server.case != "auto"
            or self.path != "/v1/models"
            or "Authorization" in self.headers
            or int(self.headers.get("Content-Length", 0))
            or self.server.requests.count("GET") >= 2
        ):
            return self.reject("unexpected catalog request")
        self.server.requests.append("GET")
        payload = json.dumps({"data": [{"id": AUTO_MODEL}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_POST(self):
        server = self.server
        size = int(self.headers.get("Content-Length", 0))
        if not 0 < size < 4 * 1024 * 1024:
            return self.reject("missing or oversized request")
        raw = self.rfile.read(size)
        body = json.loads(raw)
        server.requests.append("POST")
        count = server.requests.count("POST")
        if (
            count > 2
            or self.path != "/v1/chat/completions"
            or self.headers.get_all("Authorization", []) != server.auth
            or body.get("stream") is not True
            or body.get("model") != server.models[count - 1]
            or server.prompts[count - 1] not in str(body["messages"][-1])
            or any(secret.encode() in raw for secret in (*KEYS, CANARY))
        ):
            return self.reject("invalid destination, authorization, body or duplicate")
        if server.case.isdigit() and count == 1:
            # The existing cancel fixture presses Ctrl+C after the first response,
            # then requires a working prompt and a completed second exchange.
            payload = json.dumps({"error": {"message": KEYS[1]}}).encode()
            self.send_response(int(server.case))
            if server.case == "307":
                # Keep the decoy on the allowed port. A redirect must fail even
                # when the network sandbox would permit it.
                self.send_header("Location", "/must-not-follow")
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            self.wfile.flush()
            switch_model(server.root)
            (server.root / "partial").touch()
            return

        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if server.case == "auto" and count == 1:
            self.wait_for_cancel()
            return
        if server.recovery:
            if not (server.root / "cancelled").exists():
                return self.reject("unexpected retry")
            self.chunk("OWNTERM_GUI_RECOVERED", "stop")
            self.wfile.write(b"data: [DONE]\n\n")
            (server.root / "recovered").touch()
        elif server.case == "restart" and count == 1:
            # Cmd+Enter resumes the previous conversation, whose last submitted
            # query excluded history, rules, tools and paths. These restrictions
            # remain in force when the provider key changes.
            if (
                len(body["messages"]) != 2
                or "tools" in body
                or any(
                    marker.encode() in raw
                    for marker in (
                        "GUI_RULE_FIXTURE",
                        "GUI_PRIOR_RESPONSE",
                        "GUI_CONTEXT_ACCEPTED",
                        "Working directory:",
                        str(server.root),
                    )
                )
            ):
                server.errors.append(
                    "restored conversation lost its context exclusions"
                )
            self.chunk("GUI_PRIOR_RESPONSE", "stop")
            self.wfile.write(b"data: [DONE]\n\n")
        else:
            self.context_response(body, count)


def run(binary, root, server, case):
    server.root, server.case = root, case
    server.requests, server.errors = [], []
    server.late = False
    server.recovery = case == "auto" or case.isdigit()
    port = server.server_port
    tags = root / "tags.json"
    for marker in ("partial", "cancelled", "recovered", "preview.json", tags.name):
        (root / marker).unlink(missing_ok=True)
    env = {
        "HOME": str(root),
        "TMPDIR": str(root),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "LANG": "en_US.UTF-8",
        "SHELL": "/bin/zsh",
        "WARP_SHELL_PATH": "/bin/zsh",
        "WARP_INTEGRATION": "1",
        "WARPUI_USE_REAL_DISPLAY_IN_INTEGRATION_TESTS": "1",
        "RUNTIME_TAGS_OUTPUT_FILE": str(tags),
        "OWNTERM_AGENT_FIXTURE_DIR": str(root),
        "OWNTERM_AGENT_FIXTURE_PORT": str(port),
        "OWNTERM_SYSTEM_PROMPT": "GUI_RULE_FIXTURE",
        "OWNTERM_LOCAL_ONLY": "1",
        "OWNTERM_OPENAI_API_KEY": CANARY,
    }
    server.models = [
        "fixture-before",
        "fixture-after" if case.isdigit() else "fixture-before",
    ]
    server.prompts = (
        ("fixture cancel first request", "fixture recover second request")
        if server.recovery
        else ("fixture prior question", "fixture public")
    )
    profile = root / "profile-home" / ".ownterm" / "provider.env"
    if case in ("byok", "restart"):
        env.pop("OWNTERM_AGENT_FIXTURE_PORT")
        env["OWNTERM_AGENT_PROFILE_HOME"] = str(profile.parent.parent)
        server.models = [SAVED_MODEL] * 2
        expected_profile = (
            f"provider=compatible\nmodel={SAVED_MODEL}\n"
            f"base_url=http://127.0.0.1:{port}/v1\napi_key_env=FIXTURE_KEY\n"
        ).encode()
        if case == "byok" and not profile.exists():
            profile.parent.parent.mkdir(mode=0o700)
            profile.parent.mkdir(mode=0o700)
            profile.write_bytes(expected_profile)
            profile.chmod(0o600)
            server.saved_metadata = metadata(profile)
        if (
            metadata(profile) != server.saved_metadata
            or profile.read_bytes() != expected_profile
        ):
            raise RuntimeError("saved profile changed before launch")
    if case in ("local", "auto"):
        env.update(
            OWNTERM_PROVIDER="ollama",
            OWNTERM_BASE_URL=f"http://127.0.0.1:{port}/v1",
            OWNTERM_AUTO_PROVIDERS="ollama,openai",
            OWNTERM_MODEL="auto" if case == "auto" else AUTO_MODEL,
        )
        server.auth = []
        server.models = [AUTO_MODEL] * 2
    else:
        env["FIXTURE_KEY"] = KEYS[0 if case == "byok" else 1]
        server.auth = ["Bearer " + env["FIXTURE_KEY"]]

    policy = SANDBOX + f'(allow network-outbound (remote tcp "localhost:{port}"))'
    if case in ("byok", "restart"):
        policy += f'(deny file-write* (literal "{profile}"))'
    runner = CANCEL if server.recovery else CONTEXT
    log = root / "runner.log"
    with log.open("wb") as stream:
        process = subprocess.Popen(
            ["/usr/bin/sandbox-exec", "-p", policy, str(binary), runner],
            env=env,
            cwd=root,
            stdout=stream,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        try:
            process.wait(timeout=65)
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)
    output = log.read_bytes()
    if case in ("byok", "restart"):
        expected_home = (
            f"Setting env var HOME to {profile.parent.parent} for test".encode()
        )
        if (
            expected_home not in output
            or b"Setting env var OWNTERM_PROVIDER_FILE" in output
        ):
            raise RuntimeError("runner did not use the isolated persistent HOME")
        if (
            metadata(profile) != server.saved_metadata
            or profile.read_bytes() != expected_profile
        ):
            raise RuntimeError("saved profile changed during launch")
    result = outcome(process.returncode, output, tags)
    expected = ["GET", "POST"] * 2 if case == "auto" else ["POST"] * 2
    for path in root.rglob("*"):
        if not path.is_symlink() and path.is_file():
            data = path.read_bytes()
            if any(secret.encode() in data for secret in (*KEYS, CANARY)):
                raise RuntimeError(
                    f"{case}: synthetic credential persisted in {path.suffix or 'artifact'}"
                )
    if result != "passed" or server.requests != expected or server.errors:
        for line in output.decode(errors="replace").splitlines():
            if line.startswith("Test step ") and " failed after " in line:
                print(line.split(" failed after ")[0][:140])
        raise RuntimeError(f"{case}: {result}, {server.requests}, {server.errors}")
    print(
        f"{case}: 127.0.0.1:{port}/v1 {server.requests}, models {server.models}, final GUI exchange verified",
        flush=True,
    )


def main(binary, cases):
    if "restart" in cases and (
        "byok" not in cases or cases.index("restart") < cases.index("byok")
    ):
        cases = ("byok", *cases)
    if sys.platform != "darwin":
        raise RuntimeError("Requires a real macOS display and sandbox-exec")
    with (
        tempfile.TemporaryDirectory(prefix="ownterm-profiles-", dir="/tmp") as work,
        ThreadingHTTPServer(("127.0.0.1", 0), Profiles) as server,
    ):
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for case in cases:
                run(binary, Path(work).resolve(), server, case)
        finally:
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--case", choices=CASES, action="append")
    args = parser.parse_args()
    main(args.binary.resolve(strict=True), args.case or CASES)
