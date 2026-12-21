"""Opt-in native Ollama smoke test using only a temporary model store."""

import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

MODEL = "qwen2.5:0.5b"


def exercise(binary, home, host, env):
    url = f"http://{host}/v1"
    result = subprocess.run(
        [binary, "models", "--provider", "ollama", "--base-url", url, "--live"],
        env=env,
        cwd=home,
        capture_output=True,
        timeout=30,
        check=True,
        text=True,
    )
    if MODEL not in result.stdout.splitlines():
        raise RuntimeError("live catalog missing the downloaded model")
    print(f"OwnTerm catalog confirmed {MODEL}", flush=True)
    subprocess.run(
        [
            binary,
            "configure-provider",
            "--provider",
            "ollama",
            "--base-url",
            url,
            "--model",
            MODEL,
        ],
        env=env,
        cwd=home,
        check=True,
        timeout=30,
    )
    tmux = shutil.which("tmux")

    def run(*args, check=True):
        return subprocess.run(
            [tmux, "-S", str(home / "test.sock"), "-f", "/dev/null", *args],
            env=env,
            cwd=home,
            timeout=10,
            capture_output=True,
            text=True,
            check=check,
        ).stdout

    def wait_for(marker):
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            screen = run("capture-pane", "-p", "-t", "local")
            if marker in screen:
                return screen
            time.sleep(0.25)
        raise RuntimeError(f"No {marker!r} in local session: {screen[-1800:]}")

    try:
        run("new-session", "-d", "-s", "local", "-x", "120", "-y", "35", str(binary))
        wait_for("OwnTerm")
        for turn, prompt in enumerate(
            [
                "What is 131 plus 103? Give only the number.",
                "Now add one to your previous answer. Give only the number.",
            ],
            1,
        ):
            run("send-keys", "-t", "local", "-l", prompt)
            wait_for(prompt)
            time.sleep(0.7)
            run("send-keys", "-t", "local", "Enter")
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                screen = run("capture-pane", "-p", "-t", "local")
                output = screen.partition(prompt)[2].split("∷")[0].strip()
                requests = [
                    line
                    for line in (home / "server.log")
                    .read_text(errors="replace")
                    .splitlines()
                    if "POST" in line
                    and "/v1/chat/completions" in line
                    and "[GIN]" in line
                ]
                if len(requests) > turn or "exited with code" in screen:
                    raise RuntimeError("unexpected tool execution or retry")
                if (
                    len(requests) == turn
                    and "200" in requests[-1]
                    and "Ask the agent" in screen
                    and output
                    and "∷" in screen.partition(prompt)[2]
                ):
                    print("Local answer", turn, repr(output[:300]), flush=True)
                    break
                time.sleep(0.25)
            else:
                raise RuntimeError("No completed local response")
    finally:
        run("kill-server", check=False)


def main(binary):
    with tempfile.TemporaryDirectory() as work, socket.socket() as sock:
        home = Path(work).resolve()
        sock.bind(("127.0.0.1", 0))
        host = f"127.0.0.1:{sock.getsockname()[1]}"
        sock.close()
        env = {
            "HOME": str(home),
            "PATH": os.environ["PATH"],
            "OLLAMA_HOST": host,
            "OLLAMA_MODELS": str(home / "models"),
            "OLLAMA_NO_CLOUD": "1",
            "OLLAMA_KEEP_ALIVE": "0",
            "SHELL": "/bin/bash",
            "TERM": "xterm-256color",
            "LANG": "en_US.UTF-8",
            "OWNTERM_LOCAL_ONLY": "1",
            "OWNTERM_EXCLUDE_CONTEXT": "blocks,text,files,paths,rules,system,results,tools",
        }
        with (home / "server.log").open("wb") as log:
            server = subprocess.Popen(
                ["ollama", "serve"],
                env=env,
                cwd=home,
                stdout=log,
                stderr=log,
                start_new_session=True,
            )
            try:
                local = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                for _ in range(60):
                    if server.poll() is not None:
                        raise RuntimeError("Ollama failed to start")
                    try:
                        with local.open(
                            f"http://{host}/api/version", timeout=1
                        ) as response:
                            print("Ollama", json.load(response)["version"], flush=True)
                        break
                    except OSError:
                        time.sleep(0.25)
                else:
                    raise RuntimeError("Ollama not responding")
                pull = subprocess.run(
                    ["ollama", "pull", MODEL],
                    env=env,
                    cwd=home,
                    timeout=240,
                    capture_output=True,
                    check=False,
                )
                if pull.returncode:
                    raise RuntimeError(pull.stderr.decode(errors="replace")[-400:])
                exercise(binary, home, host, env)
            finally:
                if server.poll() is None:
                    os.killpg(server.pid, signal.SIGTERM)
                    server.wait(timeout=15)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] != "--download-temporary-model":
        raise SystemExit(
            "usage: ollama_local.py --download-temporary-model PATH_TO_OWNTERM_TUI"
        )
    main(Path(sys.argv[2]).resolve())
