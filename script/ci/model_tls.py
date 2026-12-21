"""Reject an untrusted local TLS server even with a proxy configured."""

import os
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
from pathlib import Path


def unavailable_local_model(binary, home):
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1", 0))
        env = {
            "PATH": os.environ["PATH"],
            "HOME": str(home),
            "OWNTERM_LOCAL_ONLY": "1",
            "OWNTERM_PROVIDER": "ollama",
            "OWNTERM_MODEL": "auto",
            "OWNTERM_BASE_URL": f"http://127.0.0.1:{reserved.getsockname()[1]}/v1",
            "OWNTERM_AUTO_PROVIDERS": "ollama,openai,anthropic",
            "OPENAI_API_KEY": "fixture-secret",
            "ANTHROPIC_API_KEY": "fixture-secret",
        }
        result = subprocess.run(
            [binary, "auto", "--prompt", "private-query"],
            env=env,
            cwd=home,
            timeout=10,
            text=True,
            capture_output=True,
            check=False,
        )
        report = result.stdout + result.stderr
        if result.returncode <= 0 or "Cloud fallback is disabled" not in report:
            raise RuntimeError("expected local-only failure with no cloud candidate")
        if "fixture-secret" in report or "private-query" in report:
            raise RuntimeError("Auto printed private data")
        print("Offline Ollama stopped Auto even with two cloud keys present.")


def probe(binary, home):
    subprocess.run(
        [
            "openssl",
            "req",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-x509",
            "-keyout",
            "key",
            "-out",
            "cert",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
            "-addext",
            "subjectAltName=DNS:localhost",
        ],
        cwd=home,
        check=True,
        stderr=subprocess.PIPE,
    )
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(home / "cert", home / "key")
    with (
        socket.create_server(("127.0.0.1", 0)) as server,
        socket.create_server(("127.0.0.1", 0)) as proxy,
    ):
        server.settimeout(10)
        proxy.settimeout(0.2)
        rejected = threading.Event()

        def accept():
            conn, _ = server.accept()
            with conn:
                conn.settimeout(5)
                try:
                    tls.wrap_socket(conn, server_side=True).close()
                except ssl.SSLError as error:
                    if "ALERT" in str(error):
                        rejected.set()

        thread = threading.Thread(target=accept, daemon=True)
        thread.start()
        env = {
            "PATH": os.environ["PATH"],
            "HOME": str(home),
            "OWNTERM_LOCAL_ONLY": "1",
            "OWNTERM_OLLAMA_API_KEY": "fixture-secret",
            "HTTPS_PROXY": f"http://127.0.0.1:{proxy.getsockname()[1]}",
        }
        url = f"https://localhost:{server.getsockname()[1]}/v1"
        result = subprocess.run(
            [binary, "models", "--provider", "ollama", "--live", "--base-url", url],
            env=env,
            cwd=home,
            timeout=15,
            text=True,
            capture_output=True,
            check=False,
        )
        thread.join(timeout=10)
        if not rejected.is_set() or "fixture-secret" in result.stdout + result.stderr:
            raise RuntimeError("expected TLS rejection without exposing credentials")
        try:
            proxy.accept()[0].close()
        except TimeoutError:
            print("TLS rejected before HTTP. No proxy connection.")
        else:
            raise RuntimeError("model client contacted a proxy")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        unavailable_local_model(Path(sys.argv[1]).resolve(), Path(work))
        probe(Path(sys.argv[1]).resolve(), Path(work))
