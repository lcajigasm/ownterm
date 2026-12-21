"""Run the WarpUI paste fixture over OpenSSH and an isolated Paramiko server."""

import socket
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import paramiko
from gui_oss_keyboard import exercise


class Probe(paramiko.ServerInterface):
    def __init__(self):
        self.started = threading.Event()

    def check_auth_none(self, username):
        return paramiko.AUTH_SUCCESSFUL if username == "probe" else paramiko.AUTH_FAILED

    def check_channel_request(self, kind, chanid):
        if kind == "session" and chanid == 0:
            return paramiko.OPEN_SUCCEEDED
        return paramiko.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED

    def check_channel_pty_request(self, channel, term, width, height, pw, ph, modes):
        return True

    def check_channel_shell_request(self, channel):
        self.started.set()
        return True


def serve(listener, key, root):
    peer, _ = listener.accept()
    with peer, paramiko.Transport(peer) as transport:
        transport.add_server_key(key)
        probe = Probe()
        transport.start_server(server=probe)
        channel = transport.accept(10)
        if channel is None or not probe.started.wait(10):
            raise TimeoutError("OpenSSH did not start a shell")
        channel.settimeout(20)
        channel.sendall(
            b"\x1b]0;remote-title\x07\x1b]52;c;cmVtb3Rl\x07"
            b"\x1b]8;;file:///tmp/remote.txt\x07link\x1b]8;;\x07"
            b"\x1b[?1049h\x1b[?2004l"
        )
        for name in ("plain", "bracketed"):
            if name == "bracketed":
                channel.sendall(b"\x1b[?2004h")
            data = bytearray()
            while b"!" not in data:
                chunk = channel.recv(4096)
                if not chunk or len(data) + len(chunk) > 4096:
                    raise RuntimeError(f"Unexpected SSH input in {name}")
                data.extend(chunk)
            (root / name).write_bytes(data)
        channel.settimeout(0.35)
        try:
            if channel.recv(1):
                raise RuntimeError("Unexpected trailing SSH input")
        except TimeoutError:
            pass
        channel.sendall(b"\x1b[?2004l\x1b[?1049l")
        channel.send_exit_status(0)
        channel.close()
        (root / "done").touch()
        transport.join(3)


def run(binary, root):
    key = paramiko.RSAKey.generate(2048)
    path = root / "probe.sock"
    (root / "hosts").write_text(
        f"ownterm-fixture {key.get_name()} {key.get_base64()}\n"
    )
    (root / "ssh_config").write_text(
        f"""Host ownterm-fixture
    User probe
    ProxyCommand /usr/bin/nc -U {path}
    GlobalKnownHostsFile /dev/null
    UserKnownHostsFile {root}/hosts
    StrictHostKeyChecking yes
    IdentityAgent none
    IdentityFile none
    BatchMode yes
    RequestTTY force
    ConnectTimeout 8
"""
    )
    with socket.socket(socket.AF_UNIX) as listener, ThreadPoolExecutor(1) as pool:
        listener.bind(str(path))
        listener.listen(1)
        listener.settimeout(25)
        server = pool.submit(serve, listener, key, root)
        try:
            exercise(binary, root)
        finally:
            server.result(timeout=30)
    print("SSH input and local OSC policy restored after disconnect.")


if __name__ == "__main__":
    if sys.platform != "darwin":
        raise RuntimeError("Requires macOS with a real display and sandbox-exec")
    with tempfile.TemporaryDirectory(prefix="ownterm-keyboard-", dir="/tmp") as work:
        run(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
