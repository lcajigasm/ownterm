"""Crash and reopen a native macOS GUI using only an isolated zsh profile."""

import json
import os
import re
import shlex
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid
from contextlib import closing, contextmanager
from pathlib import Path

FIRST = "cd workspace && print -r -- FIRST >> events && print prior-${PWD:h:t}"
PENDING = (
    'print -r -- PENDING >> events && "$HOME/mcp-client"; '
    "print -r -- returned > pending-returned"
)
AFTER = "print -r -- AFTER >> events && print live-${PWD:h:t}"


# A stdio server with a real initialize exchange. The shell fixture owns the
# client so no third-party installation, credentials or MCP permissions are needed.
MCP_SERVER = r"""
import json
import os
from pathlib import Path
import sys

marker = Path(sys.argv[1])
with marker.open("a") as out:
    print(os.getpid(), file=out)
for line in sys.stdin:
    message = json.loads(line)
    if message["method"] == "initialize":
        result = {
            "protocolVersion": message["params"]["protocolVersion"],
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "recovery-probe", "version": "1"},
        }
    elif message["method"] == "tools/list":
        result = {"tools": []}
    else:
        continue
    print(json.dumps({"jsonrpc":"2.0", "id":message["id"], "result":result}), flush=True)
"""

MCP_CLIENT = r"""
import json
from pathlib import Path
import subprocess
import time

server = Path(__file__).with_name("mcp-server")
with subprocess.Popen(
    [server, Path.cwd() / "mcp-starts"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
) as process:
    print(json.dumps({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-03-26", "capabilities": {},
                   "clientInfo": {"name":"probe", "version":"1"}}
    }), file=process.stdin, flush=True)
    reply = json.loads(process.stdout.readline())
    if reply["result"]["serverInfo"]["name"] != "recovery-probe":
        raise RuntimeError("MCP initialization failed")
    print('{"jsonrpc":"2.0","method":"notifications/initialized"}', file=process.stdin, flush=True)
    Path("mcp-ready").write_text(str(process.pid))
    time.sleep(60)
"""


def record_running_servers(root, directories):
    (path,) = root.rglob("warp.sqlite")
    fixtures = {}
    with closing(sqlite3.connect(path)) as db, db:
        for index, directory in enumerate(directories):
            workspace = directory / "workspace"
            pid = (workspace / "mcp-ready").read_text()
            marker = workspace / "mcp-starts"
            if lines(marker) != [pid]:
                raise RuntimeError("MCP launch marker missing or duplicated")
            os.kill(int(pid), 0)
            name = f"recovery-probe-{index}"
            config = {"command": str(root / "mcp-server"), "args": [str(marker)]}
            installation = str(uuid.uuid4())
            template = json.dumps(
                {
                    "uuid": str(uuid.uuid4()),
                    "name": name,
                    "template": {"json": json.dumps({name: config}), "variables": []},
                    # Gallery templates remain installed without a cloud object.
                    "gallery_data": {
                        "gallery_item_id": str(uuid.uuid4()),
                        "version": 1,
                    },
                }
            )
            db.execute(
                """INSERT INTO mcp_server_installations
                (id, templatable_mcp_server, template_version_ts, variable_values,
                 restore_running, last_modified_at)
                VALUES (?, ?, CURRENT_TIMESTAMP, '{}', 1, CURRENT_TIMESTAMP)""",
                (installation, template),
            )
            db.execute(
                "INSERT INTO active_mcp_servers (mcp_server_uuid) VALUES (?)",
                (installation,),
            )
            fixtures[installation] = (pid, marker, template)
    return path, fixtures


def verify_servers(path, fixtures, before_restore):
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        for installation, (pid, marker, template) in fixtures.items():
            row = db.execute(
                "SELECT templatable_mcp_server, restore_running FROM mcp_server_installations WHERE id=?",
                (installation,),
            ).fetchone()
            if not row or json.loads(row[0]) != json.loads(template):
                raise RuntimeError("MCP installation lost during recovery")
            if before_restore and (
                not row[1]
                or not db.execute(
                    "SELECT 1 FROM active_mcp_servers WHERE mcp_server_uuid=?",
                    (installation,),
                ).fetchone()
            ):
                raise RuntimeError(
                    "Missing persisted MCP startup flag before restoration"
                )
            if lines(marker) != [pid]:
                raise RuntimeError("MCP server replayed")


@contextmanager
def launch(binary, root, phase, commands):
    # Queue input after the first ESC-i exchange. Earlier input can race the bootstrap and
    # echo the input-report request into the saved command. No global keyboard events are sent.
    queue = shlex.quote("\n".join(commands) + "\n")
    (root / ".zshrc").write_text(
        f"""
function recovery_preexec() {{
    if [[ "$1" == *'>> events'* ]]; then
        print -r -- "$1" >> "$HOME/preexec.$$"
    fi
}}
preexec_functions+=(recovery_preexec)
function recovery_prompt() {{
    zle recovery_saved_input
    zle -A recovery_saved_input warp_report_input
    print -r -- "$$:$PWD" >> "$HOME/{phase}.prompt"
    [[ "$PWD" == "$HOME" || "$PWD" == "$HOME"/* ]] || return
    zle -U {queue}
}}
zle -A warp_report_input recovery_saved_input
zle -N warp_report_input recovery_prompt
"""
    )
    env = {
        "HOME": str(root),
        "ZDOTDIR": str(root),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "LANG": "en_US.UTF-8",
        "SHELL": "/bin/zsh",
        "TERM": "xterm-256color",
        "WARP_INTEGRATION": "1",
    }
    with (root / f"{phase}.log").open("wb") as stream:
        process = subprocess.Popen(
            [
                "sandbox-exec",
                "-p",
                '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))',
                str(binary),
            ],
            cwd=root,
            env=env,
            stdout=stream,
            stderr=stream,
            start_new_session=True,
        )
        try:
            yield process
            if process.poll() is not None:
                raise RuntimeError(
                    f"{phase} GUI exited unexpectedly ({process.returncode})"
                )
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=10)


def lines(path):
    return path.read_text().splitlines() if path.exists() else []


def plain(blob):
    return re.sub(rb"\x1b\[[0-9;]*m", b"", blob).decode().strip()


def snapshot(path):
    with closing(
        sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=1)
    ) as db:
        db.execute("BEGIN")
        panes = db.execute(
            """
            SELECT p.uuid, p.cwd, p.is_active, b.horizontal, n.flex
            FROM windows w JOIN tabs t ON t.window_id = w.id
            JOIN pane_nodes n ON n.tab_id = t.id
            JOIN terminal_panes p ON p.id = n.id
            LEFT JOIN pane_nodes parent ON n.parent_pane_node_id = parent.id
            LEFT JOIN pane_branches b ON b.pane_node_id = parent.id
            WHERE n.is_leaf AND parent.parent_pane_node_id IS NULL
              AND (n.parent_pane_node_id IS NULL OR parent.tab_id = t.id)
              AND (SELECT count(*) FROM tabs) = 1 AND (SELECT count(*) FROM windows) = 1
            ORDER BY n.id
            """
        ).fetchall()
        blocks = db.execute(
            """
            SELECT pane_leaf_uuid, block_id, pwd, stylized_command, stylized_output
            FROM blocks WHERE did_execute AND exit_code = 0 ORDER BY id
            """
        ).fetchall()
    return panes, [
        (pane, block, pwd, plain(cmd), plain(output))
        for pane, block, pwd, cmd, output in blocks
    ]


def verify_effects(root, directory, first_pid, new_pid=None):
    expected = ["FIRST", "PENDING"]
    if new_pid:
        expected.append("AFTER")
    if lines(directory / "workspace" / "events") != expected:
        raise RuntimeError(f"unexpected side effects in {directory.name}")
    if lines(root / f"preexec.{first_pid}") != [FIRST, PENDING]:
        raise RuntimeError("original shell preexec history changed")
    if new_pid and lines(root / f"preexec.{new_pid}") != [AFTER]:
        raise RuntimeError("unexpected preexec calls on the restored shell")


def await_checkpoint(process, root, directories, previous=None):
    phase = "after" if previous else "first"
    deadline = time.monotonic() + 45
    state = "waiting for integrated zsh"
    while process.poll() is None and time.monotonic() < deadline:
        time.sleep(0.2)
        prompts = lines(root / f"{phase}.prompt")
        if len(prompts) < len(directories):
            continue
        pids = {Path(cwd): pid for pid, cwd in (line.split(":", 1) for line in prompts)}
        expected_dirs = [d / "workspace" if previous else d for d in directories]
        if len(prompts) != len(directories) or set(pids) != set(expected_dirs):
            raise RuntimeError(
                f"unexpected shell count or starting directory during {phase}"
            )
        ordered_pids = [pids[d] for d in expected_dirs]
        if len(set(ordered_pids)) != len(directories):
            raise RuntimeError("multiple panes reported the same shell")
        if previous and set(previous[0]).intersection(ordered_pids):
            raise RuntimeError("a pane reused its old shell")
        state = "waiting for shell effects"
        if any(
            len(lines(d / "workspace" / "events")) < (3 if previous else 2)
            for d in directories
        ):
            continue
        if not previous and any(
            not (d / "workspace" / "mcp-ready").exists() for d in directories
        ):
            continue
        (path,) = root.rglob("warp.sqlite")
        try:
            panes, blocks = snapshot(path)
        except sqlite3.OperationalError as error:
            state = str(error)
            continue
        state = f"{len(panes)} panes, {len(blocks)} completed blocks"
        if [row[1] for row in panes] != [str(d / "workspace") for d in directories]:
            continue
        if sum(row[2] for row in panes) != 1:
            raise RuntimeError("expected exactly one active terminal")
        if len(directories) == 2 and any(row[3] != 1 or row[4] <= 0 for row in panes):
            raise RuntimeError("expected horizontal split with two visible leaves")
        if previous and previous[1] != panes:
            raise RuntimeError(
                "pane UUID, directory, active pane or split proportions changed"
            )
        originals = []
        for i, directory in enumerate(directories):
            pid = ordered_pids[i]
            if previous:
                verify_effects(root, directory, previous[0][i], pid)
            else:
                verify_effects(root, directory, pid)
                if (directory / "workspace" / "pending-returned").exists():
                    raise RuntimeError("the pending command completed before the crash")
            pane = panes[i][0]
            transcript = [
                block
                for block in blocks
                if block[0] == pane and block[3] != "print seed"
            ]
            expected = [(str(directory), FIRST, f"prior-{directory.name}")]
            if previous:
                expected.append(
                    (str(directory / "workspace"), AFTER, f"live-{directory.name}")
                )
            if len(transcript) < len(expected):
                break
            if [block[2:] for block in transcript] != expected:
                raise RuntimeError(
                    f"wrong command, cwd or output in pane {i} during {phase}"
                )
            if previous and transcript[0] != previous[2][i]:
                raise RuntimeError(f"restored block identity changed in pane {i}")
            originals.append(transcript[0])
        else:
            return ordered_pids, panes, originals
    raise RuntimeError(
        f"{phase} did not reach checkpoint: {state}, status {process.poll()}"
    )


def wait_for_shell_exit(pid):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        try:
            os.kill(int(pid), 0)
        except ProcessLookupError:
            return
        time.sleep(0.1)
    raise RuntimeError("an integrated shell outlived its GUI")


def check(binary, root, directories):
    for directory in directories:
        (directory / "workspace").mkdir()
    for name, body in (("mcp-client", MCP_CLIENT), ("mcp-server", MCP_SERVER)):
        executable = root / name
        executable.write_text(f"#!{sys.executable} -I\n{body}")
        executable.chmod(0o700)
    with launch(binary, root, "first", [FIRST, PENDING]) as process:
        previous = await_checkpoint(process, root, directories)
        path, fixtures = record_running_servers(root, directories)
    for pid, _, _ in fixtures.values():
        wait_for_shell_exit(pid)
    verify_servers(path, fixtures, before_restore=True)
    for pid in previous[0]:
        wait_for_shell_exit(pid)
    print(
        f"Killed GUI with active commands and initialized MCP servers: {len(directories)}.",
        flush=True,
    )
    with launch(binary, root, "after", [AFTER]) as process:
        current = await_checkpoint(process, root, directories, previous)
        time.sleep(2)
        verify_servers(path, fixtures, before_restore=False)
    for i, pid in enumerate(current[0]):
        wait_for_shell_exit(pid)
        verify_effects(root, directories[i], previous[0][i], pid)
    verify_servers(path, fixtures, before_restore=False)
    print(
        f"Restored panes: {len(directories)}. Original cwd and blocks preserved, no command or MCP replay."
    )


def check_recovery(binary):
    # The stress fixture also imports the launch helpers from this module.
    from gui_oss_stress import setup_split

    with tempfile.TemporaryDirectory() as work:
        root = Path(work).resolve()
        check(binary, root, [root])
    with tempfile.TemporaryDirectory() as work:
        root = Path(work).resolve()
        setup_split(binary, root)
        check(binary, root, [root / "input", root / "flood"])


if __name__ == "__main__":
    check_recovery(Path(sys.argv[1]).resolve(strict=True))
