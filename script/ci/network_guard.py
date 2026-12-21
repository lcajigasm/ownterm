"""Audit Internet socket destinations, including failed attempts, inside Linux CI."""

import argparse
import http.server
import json
import pathlib
import re
import socket
import subprocess
import sys
import tempfile
import threading


def destinations(trace):
    for line in trace.splitlines():
        if not re.search(r"\b(connect|sendto|sendmsg|sendmmsg)(?:\(| resumed>)", line):
            continue
        yield from re.findall(r"sa_family=AF_INET6?\b[^}]*", line)


def require_executions(trace, binaries, minimum=1):
    started = {}
    pending = {}
    for line in trace.splitlines():
        # -f -o prefixes each syscall with the thread ID. Exec can resume after
        # a different thread has emitted another trace record.
        match = re.match(r'^\s*(\d+)\s+execve\("([^"]+)",', line)
        if match:
            pending[match[1]] = match[2]
            if "<unfinished ...>" in line:
                continue
        else:
            match = re.match(r"^\s*(\d+)\s+<\.\.\. execve resumed>", line)
            if not match:
                continue
        binary = pending.pop(match[1], None)
        if binary and re.search(r"= 0$", line):
            started.setdefault(binary, set()).add(match[1])
    if not started:
        raise RuntimeError("trace contains no successful process launch")
    for binary in binaries:
        if len(started.get(binary, ())) < minimum:
            raise RuntimeError(f"missing startup trace for {binary}")


def check_trace(trace, port=None):
    for address in destinations(trace):
        if (
            port
            and f"sin_port=htons({port})" in address
            and 'inet_addr("127.0.0.1")' in address
        ):
            continue
        raise RuntimeError(f"unexpected network destination {address}")


def traced(command, trace):
    return [
        "strace",
        "-f",
        "-qq",
        "-e",
        "trace=execve,connect,sendto,sendmsg,sendmmsg",
        "-s",
        "0",
        "-o",
        str(trace),
        "--",
        *command,
    ]


class Catalog(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append(self.path)
        if self.path != "/v1/models":
            self.send_error(404)
            return
        body = json.dumps({"data": [{"id": "offline-test-model"}]}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["deny", "control", "catalog", "sessions"])
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        trace = pathlib.Path(work, "trace")
        if args.mode == "control":
            probe = """
import errno
import socket
import subprocess
import sys
with socket.socket() as sock:
    sock.settimeout(1)
    if sock.connect_ex(("192.0.2.1", 443)) != errno.ENETUNREACH:
        raise SystemExit("external route available or unexpected network error")
subprocess.run(
    [sys.executable, "-c", "import socket; socket.socket(type=socket.SOCK_DGRAM).sendto(b'x', ('127.0.0.1', 9))"],
    check=True,
    start_new_session=True,
)
"""
            subprocess.run(traced([sys.executable, "-c", probe], trace), check=True)
            data = trace.read_text()
            require_executions(data, [sys.executable])
            for host in ("192.0.2.1", "127.0.0.1"):
                evidence = "\n".join(line for line in data.splitlines() if host in line)
                try:
                    check_trace(evidence)
                except RuntimeError as err:
                    if host in str(err):
                        continue
                    raise
                raise RuntimeError(f"negative control not rejected for {host}")
        elif args.mode == "catalog":
            with http.server.HTTPServer(("127.0.0.1", 0), Catalog) as server:
                server.requests = []
                threading.Thread(target=server.serve_forever, daemon=True).start()
                port = server.server_port
                command = [
                    *args.command,
                    "models",
                    "--provider",
                    "ollama",
                    "--live",
                    "--base-url",
                    f"http://127.0.0.1:{port}/v1",
                ]
                output = subprocess.check_output(
                    traced(command, trace), text=True, timeout=20
                )
                server.shutdown()
                if (
                    server.requests != ["/v1/models"]
                    or "offline-test-model" not in output.splitlines()
                ):
                    raise RuntimeError("local model discovery failed")
                data = trace.read_text()
                require_executions(data, [args.command[-1]])
                check_trace(data, port)
                if not any(destinations(data)):
                    raise RuntimeError("catalog request missing from trace")
            # Reserve a different port without listening. The client must fail, and its
            # failed connection must still be visible to the offline policy.
            with socket.socket() as blocked:
                blocked.bind(("127.0.0.1", 0))
                closed_port = blocked.getsockname()[1]
                command[-1] = f"http://127.0.0.1:{closed_port}/v1"
                failed = subprocess.run(
                    traced(command, trace), capture_output=True, timeout=20, check=False
                )
                if failed.returncode not in (1, 2):
                    raise RuntimeError("live catalog did not report a connection error")
                data = trace.read_text()
                require_executions(data, [args.command[-1]])
                check_trace(data, closed_port)
                try:
                    check_trace(data)
                except RuntimeError as err:
                    if f"htons({closed_port})" not in str(err):
                        raise
                else:
                    raise RuntimeError(
                        "failed catalog connection escaped offline detection"
                    )
        else:
            result = subprocess.run(traced(args.command, trace), check=False)
            data = trace.read_text()
            check_trace(data)
            if args.mode == "sessions":
                minimum = 2 if "--abort-restart" in args.command else 1
                require_executions(data, args.command[-2:], minimum)
            else:
                require_executions(data, [])
            sys.exit(result.returncode)


if __name__ == "__main__":
    main()
