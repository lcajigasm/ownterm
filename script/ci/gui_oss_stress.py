"""Exercise a restored split in the macOS GUI without global keyboard or clipboard access.

Run python3 -B script/ci/gui_oss_stress.py target/debug/ownterm from the workspace.
The busy pane emits bounded ANSI output. The other pane checks device-status replies,
SIGINT delivery and ZLE commands. This does not measure native paste or GPU frame latency.
"""

import sqlite3
import sys
import tempfile
import time
import uuid
from contextlib import closing
from pathlib import Path

from gui_oss_recovery import launch, lines, plain, wait_for_shell_exit

# The child sees only the disposable HOME. Its writes are bounded even if the driver fails.
WORKER = r"""
import os
import select
import signal
import sys
import termios
import time
import tty
from pathlib import Path

home = Path(__file__).resolve().parent
if home != Path.home().resolve():
    sys.exit(9)
if Path.cwd() == home / "flood":
    burst = (b"\x1b[34m" + b"x" * 50 + b"\x1b[0m\n") * 256
    (home / "burst-size").write_text(str(len(burst)))
    deadline = time.monotonic() + 60
    with (home / "bursts").open("wb", buffering=0) as progress:
        for i in range(4096):
            if time.monotonic() >= deadline:
                break
            sys.stdout.buffer.write(burst)
            sys.stdout.buffer.flush()
            progress.write(b"x")
            time.sleep(0.01)
    sys.exit(1)

if Path.cwd() != home / "input":
    sys.exit(2)
progress = home / "bursts"
deadline = time.monotonic() + 20
while not progress.exists() or progress.stat().st_size < 128:
    if time.monotonic() >= deadline:
        sys.exit(3)
    time.sleep(0.01)
(home / "before").write_text(str(progress.stat().st_size))
original = termios.tcgetattr(0)
try:
    tty.setraw(0)
    started = time.monotonic()
    for i in range(256):
        if time.monotonic() - started > 15:
            sys.exit(7)
        expected = b"\x1b[0n" * 1024
        sys.stdout.buffer.write(b"\x1b[5n" * 1024)
        sys.stdout.buffer.flush()
        reply = bytearray()
        while len(reply) < len(expected):
            if not select.select([0], [], [], 3)[0]:
                sys.exit(4)
            data = os.read(0, len(expected) - len(reply))
            if not data:
                sys.exit(8)
            reply.extend(data)
        if reply != expected:
            sys.exit(5)
    (home / "received").write_text(str(256 * len(expected)))
    (home / "elapsed").write_text(str(time.monotonic() - started))
    # Isolate the signal test to this foreground PTY. Its cursor report ends in R.
    attrs = termios.tcgetattr(0)
    attrs[3] |= termios.ISIG
    attrs[6][termios.VINTR] = b"R"
    termios.tcsetattr(0, termios.TCSANOW, attrs)
    signal.signal(signal.SIGINT, signal.default_int_handler)
    try:
        os.write(1, b"\x1b[6n")
        time.sleep(4)
    except KeyboardInterrupt:
        (home / "interrupt").write_text(str(progress.stat().st_size))
        sys.exit(130)
    sys.exit(6)
finally:
    termios.tcsetattr(0, termios.TCSAFLUSH, original)
"""


def wait(process, message, test, timeout=40):
    deadline = time.monotonic() + timeout
    while process.poll() is None and time.monotonic() < deadline:
        if result := test():
            return result
        time.sleep(0.1)
    raise RuntimeError(f"{message}, GUI status {process.poll()}")


def setup_split(binary, root):
    (root / "input").mkdir()
    (root / "flood").mkdir()
    with launch(binary, root, "seed", ["print seed"]) as process:

        def seed():
            if not (root / "seed.prompt").exists():
                return None
            (path,) = root.rglob("warp.sqlite")
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                if db.execute("SELECT count(*) FROM blocks").fetchone()[0]:
                    return path
            return None

        path = wait(process, "no seed pane", seed)
    wait_for_shell_exit(lines(root / "seed.prompt")[0].split(":")[0])
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("PRAGMA foreign_keys=ON")
        ((leaf, tab),) = db.execute("SELECT id,tab_id FROM pane_nodes").fetchall()
        branch = db.execute(
            "INSERT INTO pane_nodes(tab_id,is_leaf) VALUES (?,0)", (tab,)
        ).lastrowid
        db.execute(
            "INSERT INTO pane_branches(pane_node_id,horizontal) VALUES (?,1)", (branch,)
        )
        db.execute(
            "UPDATE pane_nodes SET parent_pane_node_id=?,flex=0.5 WHERE id=?",
            (branch, leaf),
        )
        db.execute("UPDATE terminal_panes SET cwd=?", (str(root / "input"),))
        sibling = db.execute(
            "INSERT INTO pane_nodes(tab_id,parent_pane_node_id,flex,is_leaf) VALUES (?,?,0.5,1)",
            (tab, branch),
        ).lastrowid
        db.execute(
            "INSERT INTO pane_leaves(pane_node_id,kind,is_focused) VALUES (?,'terminal',0)",
            (sibling,),
        )
        flood_id = uuid.uuid4().bytes
        db.execute(
            "INSERT INTO terminal_panes(id,uuid,cwd,is_active) VALUES (?,?,?,0)",
            (sibling, flood_id, str(root / "flood")),
        )
    return path, flood_id


def check(binary, root):
    path, flood_id = setup_split(binary, root)
    worker = root / "worker"
    worker.write_text(f"#!{sys.executable} -I\n" + WORKER)
    worker.chmod(0o700)
    submitted = [f'print -r -- {i} >> "$HOME/typed"' for i in range(24)]
    commands = [
        'if [[ $PWD == "$HOME/flood" ]]; then exec "$HOME/worker"; fi',
        '"$HOME/worker"',
        'print -r -- $? >> "$HOME/status"',
        *submitted,
        "print still-responsive",
        'while [[ ! -e "$HOME/close" ]]; do sleep 0.1; done; exit',
    ]
    with launch(binary, root, "split", commands) as process:

        def query(sql):
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
                return db.execute(sql).fetchall()

        def finished():
            status = lines(root / "status")
            if status and status != ["130"]:
                raise RuntimeError(f"probe returned {status}")
            blocks = query(
                "SELECT stylized_command,stylized_output,exit_code FROM blocks WHERE did_execute"
            )
            cancelled = any(
                plain(cmd) == commands[1] and code == 130 for cmd, _, code in blocks
            )
            responsive = any(
                plain(output) == "still-responsive" and code == 0
                for _, output, code in blocks
            )
            return cancelled and responsive

        wait(process, "no response after signal", finished)
        prompts = [line.split(":", 1) for line in lines(root / "split.prompt")]
        if len(prompts) != 2 or {cwd for _, cwd in prompts} != {
            str(root / "input"),
            str(root / "flood"),
        }:
            raise RuntimeError("expected exactly two restored shells")
        if lines(root / "typed") != [str(i) for i in range(len(submitted))]:
            raise RuntimeError(
                "a command was lost, duplicated or executed out of order"
            )
        received = int((root / "received").read_text())
        if received != 1024 * 1024:
            raise RuntimeError("missing PTY responses")
        before = int((root / "before").read_text())
        interrupt = int((root / "interrupt").read_text())
        bursts = root / "bursts"
        if interrupt <= before or bursts.stat().st_size <= interrupt:
            raise RuntimeError(
                "the writer did not progress during the probe and command stream"
            )

        (root / "close").touch()
        wait(
            process,
            "input pane did not close",
            lambda: (
                query("SELECT uuid,cwd FROM terminal_panes")
                == [(flood_id, str(root / "flood"))]
            ),
            timeout=12,
        )
        after_close = bursts.stat().st_size
        wait(
            process,
            "remaining pane stalled",
            lambda: bursts.stat().st_size >= after_close + 4,
        )
        emitted = bursts.stat().st_size * int((root / "burst-size").read_text())
        elapsed = float((root / "elapsed").read_text())
    for pid, _ in prompts:
        wait_for_shell_exit(pid)
    print(
        f"Split GUI received {received} PTY reply bytes in {elapsed:.3f}s, "
        f"handled SIGINT and executed {len(submitted)} ordered commands. "
        f"Writer emitted {emitted} bytes and continued after the other pane closed."
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        check(Path(sys.argv[1]).resolve(strict=True), Path(work).resolve())
