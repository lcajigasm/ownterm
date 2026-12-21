"""SSH foreground jobs for the macOS agent cancellation fixture."""

import os
import pty
import select
import socket
import subprocess
import sys
import termios
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager

import paramiko
from gui_oss_ssh import Probe
from gui_shell_matrix import SANDBOX
from tui_cancel_tool import active

# Never accept code or paths from the SSH peer. The cooperative pair must observe SIGINT,
# even if the SSH client is killed or the session leader would otherwise send SIGHUP.
REMOTE = r"""
import fcntl
import os
from pathlib import Path
import signal
import termios
import time

fcntl.ioctl(0, termios.TIOCSCTTY, 0)
assert os.tcgetpgrp(0) == os.getpgrp() == os.getpid()
assert "FIXTURE_KEY" not in os.environ
with open("executions", "a") as out:
    print("run", file=out)
signal.signal(signal.SIGHUP, signal.SIG_IGN)
child = os.fork()
role = "parent" if child else "child"

def interrupt(signum, frame):
    Path(role + ".interrupted").touch()
    if Path("resist").exists():
        return
    # Keep the controlling session alive until the foreground child has also handled SIGINT.
    if child:
        _, status = os.waitpid(child, 0)
        if os.waitstatus_to_exitcode(status) != 130:
            os._exit(1)
    os._exit(130)

signal.signal(signal.SIGINT, interrupt)
with open(role, "w") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    print(os.getpid(), file=lock, flush=True)
    if child:
        print("REMOTE_READY", flush=True)
    deadline = time.monotonic() + 20
    while not Path("stop").exists() and time.monotonic() < deadline:
        time.sleep(0.05)
raise SystemExit(1)
"""


class ForegroundProbe(Probe):
    requested_pty = False

    def check_channel_pty_request(self, channel, term, width, height, pw, ph, modes):
        self.requested_pty = width > 0 and height > 0
        return self.requested_pty


def interrupt_job(root, channel, mode):
    master, slave = pty.openpty()
    try:
        attrs = termios.tcgetattr(slave)
        attrs[3] |= termios.ISIG
        attrs[3] &= ~(termios.ECHO | termios.ECHONL)
        attrs[6][termios.VINTR] = b"\x03"
        termios.tcsetattr(slave, termios.TCSANOW, attrs)
        with subprocess.Popen(
            [
                "/usr/bin/sandbox-exec",
                "-p",
                SANDBOX,
                sys.executable,
                "-I",
                "-c",
                REMOTE,
            ],
            env={"HOME": str(root), "PATH": "/usr/bin:/bin", "TMPDIR": str(root)},
            cwd=root,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            start_new_session=True,
        ) as leader:
            try:
                if not select.select([master], [], [], 6)[0]:
                    raise TimeoutError("Remote foreground process failed to start")
                ready = os.read(master, 8192)
                if ready.strip() != b"REMOTE_READY":
                    raise RuntimeError(f"Unexpected remote startup: {ready[:200]!r}")
                channel.settimeout(8)
                channel.sendall(ready)
                (root / "ssh-ready").touch()
                data = channel.recv(8192)
                if data != b"\x03" or not (root / "running").exists():
                    raise RuntimeError(
                        f"Expected one Ctrl+C after approval, got {data!r}"
                    )
                start = time.monotonic()
                arrival = time.time()
                if mode == "ssh-drop":
                    channel.get_transport().sock.shutdown(socket.SHUT_RDWR)
                elif os.write(master, data) != 1:
                    raise RuntimeError("Failed to forward Ctrl+C to the remote PTY")
                if mode == "ssh-resist":
                    extra = channel.recv(4096)
                    elapsed = time.monotonic() - start
                    local_interrupt = (root / "interrupt-started").stat().st_mtime
                    local_elapsed = time.time() - local_interrupt
                    print(
                        f"SSH ETX transit {arrival - local_interrupt:.3f}s, remote wait {elapsed:.3f}s, local wait {local_elapsed:.3f}s."
                    )
                    if extra or local_elapsed < 0.9:
                        raise RuntimeError(
                            f"Unexpected SSH input or premature EOF after {local_elapsed:.3f}s: {extra[:32]!r}"
                        )
                if mode != "ssh":
                    (root / "ssh-dropped").touch()
                    while not (root / "recovered").exists():
                        if time.monotonic() - start > 12 or (root / "stop").exists():
                            raise TimeoutError("No second model after SSH loss")
                        time.sleep(0.02)
                    for role in ("parent", "child"):
                        if not active(root, role) or (
                            root / f"{role}.interrupted"
                        ).exists() != (mode == "ssh-resist"):
                            raise RuntimeError(f"Expected surviving remote {role}")
                    (root / "stop").touch()
                    leader.wait(timeout=3)
                    for role in ("parent", "child"):
                        while active(root, role) and time.monotonic() - start < 16:
                            time.sleep(0.02)
                        if active(root, role):
                            raise RuntimeError(f"Fixture failed to release {role}")
                    (root / "ssh-done").touch()
                    print(
                        "Both remote jobs survived local recovery and were cleaned up by the fixture."
                    )
                    return
                # Darwin can delay process exit while the controlling PTY still has output.
                while leader.poll() is None and time.monotonic() - start < 3:
                    if select.select([master], [], [], 0.02)[0]:
                        channel.sendall(os.read(master, 8192))
                if leader.returncode != 130:
                    raise RuntimeError("Remote tool did not exit on SIGINT")
                for role in ("parent", "child"):
                    while active(root, role) and time.monotonic() - start < 3:
                        time.sleep(0.01)
                    if (
                        active(root, role)
                        or not (root / f"{role}.interrupted").is_file()
                    ):
                        raise RuntimeError(f"Remote {role} did not receive SIGINT")
                elapsed = time.monotonic() - start
                # Report completion before waiting for the client to stop writing.
                if channel.closed or not channel.get_transport().is_active():
                    raise RuntimeError("SSH disconnected before remote status")
                channel.send_exit_status(130)
                channel.shutdown_write()
                channel.settimeout(3)
                extra = channel.recv(4096)
                if extra:
                    raise RuntimeError(
                        f"Unexpected SSH bytes {extra[:32]!r} after {elapsed:.3f}s"
                    )
                print(
                    f"SSH delivered one ETX. Both processes caught SIGINT in {elapsed:.2f}s."
                )
            finally:
                if leader.poll() is None:
                    (root / "stop").touch()
                    leader.kill()
                    os.close(master)
                    master = None
    finally:
        if master is not None:
            os.close(master)
        os.close(slave)


def serve(listener, key, root, mode):
    peer, _ = listener.accept()
    with peer, paramiko.Transport(peer) as transport:
        transport.add_server_key(key)
        probe = ForegroundProbe()
        transport.start_server(server=probe)
        channel = transport.accept(8)
        if channel is None or not probe.started.wait(8) or not probe.requested_pty:
            raise TimeoutError("Missing SSH shell request")
        interrupt_job(root, channel, mode)
        if mode != "ssh":
            return
        channel.close()
        transport.join(3)
        (root / "ssh-done").touch()


@contextmanager
def ssh_tool(root, mode):
    if mode == "ssh-resist":
        (root / "resist").touch()
    key = paramiko.RSAKey.generate(2048)
    path = root / "probe.sock"
    (root / "hosts").write_text(
        f"ownterm-fixture {key.get_name()} {key.get_base64()}\n"
    )
    config = root / "ssh_config"
    config.write_text(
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
        server = pool.submit(serve, listener, key, root, mode)
        try:
            yield ["/usr/bin/ssh", "-F", str(config), "ownterm-fixture"]
        finally:
            server.result(timeout=30)
