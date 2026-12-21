"""Audit macOS OwnTerm startup with tagged sandbox denials and disposable profiles."""

import argparse
import contextlib
import errno
import json
import os
import re
import secrets
import shlex
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from collections import Counter
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

CASES = (
    "empty",
    "legacy",
    "inherited",
    "expired",
    "unreachable",
    "project",
    "quit",
    "interrupted",
    "restart",
)
CRASH_SIGNALS = {"interrupted": signal.SIGKILL, "abort": signal.SIGABRT}
RESTARTS = {"restart": "interrupted", "recovery": "abort"}


def validate_cases(cases):
    if len(set(cases)) != len(cases):
        raise ValueError("duplicate cases would reuse a profile")
    for restart, crash in RESTARTS.items():
        if restart in cases and (
            crash not in cases or cases.index(restart) < cases.index(crash)
        ):
            raise ValueError(f"{restart} requires preceding {crash} run")


def verify_signal(case, actual):
    expected = CRASH_SIGNALS[case]
    if isinstance(actual, str):
        name = actual.upper().removeprefix("SIG")
        if name in {"ABRT", "IOT"}:
            actual = signal.SIGABRT
        elif name == "KILL":
            actual = signal.SIGKILL
        elif actual.isdecimal():
            actual = int(actual)
    if actual != expected:
        raise RuntimeError(f"expected {expected.name}, observed {actual}")


PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
DNS = "/private/var/run/mDNSResponder"
MARKER = "ownterm-synthetic-never-save"
SYNTHETIC = {
    "WARP_API_KEY": MARKER,
    "WARP_USER_SECRET": MARKER,
    "WARP_CLI_MODE": "1",
    "WARP_OUTPUT_FORMAT": "invalid",
    "OZ_RUN_ID": "fixture",
    "SENTRY_DSN": "http://synthetic@127.0.0.1:29991/1",
    "OTEL_EXPORTER_OTLP_ENDPOINT": "http://127.0.0.1:29992",
    "OTEL_TRACES_EXPORTER": "otlp",
}
EXPIRED = {
    "WARP_CLOUD_AGENT_OTLP_TOKEN": MARKER,
    "WARP_CLOUD_AGENT_OTLP_TOKEN_EXPIRES_AT": "2020-01-01T00:00:00Z",
}
SERVERS = {
    "SERVER_ROOT_URL": "http://127.0.0.1:29993",
    "WITH_LOCAL_SERVER": "1",
    "WS_SERVER_URL": "ws://127.0.0.1:29994/graphql/v2",
}


def environment(home, case):
    env = {
        "HOME": str(home),
        "CFFIXED_USER_HOME": str(home),
        "TMPDIR": str(home),
        "PATH": PATH,
        "SHELL": "/bin/zsh",
        "ZDOTDIR": str(home),
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "WARP_INTEGRATION": "1",
        "WARP_TEST_DISABLE_KEYBINDING_SAVE": "1",
    }
    if case == "inherited":
        env.update(SYNTHETIC)
    if case == "expired":
        env.update(EXPIRED)
    if case == "unreachable":
        env.update(SERVERS)
    if case in CRASH_SIGNALS or case in RESTARTS or case in {"project", "quit"}:
        env.update(SYNTHETIC | EXPIRED | SERVERS)
    return env


def guard(tag, allowed_port=None):
    real_home = json.dumps(str(Path.home().resolve()))
    profile = (
        "(version 1)(allow default)"
        f"(deny file-write* (subpath {real_home}))"
        f'(deny network-outbound (with message "{tag}-ip") (remote ip "*:*"))'
        f'(deny network-outbound (with message "{tag}-dns") (remote unix-socket (path "{DNS}")))'
    )
    if allowed_port is not None:
        if not isinstance(allowed_port, int) or not 1 <= allowed_port <= 65535:
            raise ValueError("invalid test port")
        profile += f'(allow network-outbound (remote ip "localhost:{allowed_port}"))'
    return ["/usr/bin/sandbox-exec", "-p", profile]


def control(tag, home):
    # Space denials out so the unified log can deliver each record independently.
    code = """
import socket
import time
for family, address in (
    (socket.AF_INET, ("127.0.0.1", 29995)),
    (socket.AF_INET6, ("::1", 29996)),
    (socket.AF_UNIX, "/var/run/mDNSResponder"),
):
    with socket.socket(family) as client:
        print(client.connect_ex(address))
    time.sleep(0.25)
"""
    result = subprocess.run(
        [*guard(tag), sys.executable, "-I", "-B", "-c", code],
        cwd=home,
        env=environment(home, "empty"),
        capture_output=True,
        timeout=10,
        check=True,
    )
    if result.stdout.split() != [str(errno.EPERM).encode()] * 3:
        raise RuntimeError("IP or resolver sandbox not enforced")


class Catalog(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.requests.append((self.path, "Authorization" in self.headers))
        body = b'{"data":[{"id":"fixture-local"}]}'
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def catalog(binary, root, token):
    home = root / "catalog"
    home.mkdir()

    def fetch(tag, port, allowed=False):
        return subprocess.run(
            [
                *guard(token + "-" + tag, port if allowed else None),
                binary,
                "models",
                "--provider",
                "ollama",
                "--live",
                "--base-url",
                f"http://127.0.0.1:{port}/v1",
            ],
            cwd=home,
            env=environment(home, "empty"),
            capture_output=True,
            timeout=15,
            check=False,
        )

    denied = fetch("explicit", 29997)
    if denied.returncode <= 0:
        raise RuntimeError("live catalog request escaped isolation or crashed")
    shell = subprocess.run(
        [
            *guard(token + "-command"),
            "/bin/zsh",
            "-f",
            "-c",
            "zmodload zsh/net/tcp && ztcp 127.0.0.1 29998",
        ],
        cwd=home,
        env=environment(home, "empty"),
        capture_output=True,
        timeout=10,
        check=False,
    )
    if shell.returncode <= 0:
        raise RuntimeError("explicit shell command escaped isolation or crashed")
    with HTTPServer(("127.0.0.1", 0), Catalog) as server:
        server.requests = []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            result = fetch("catalog", server.server_port, allowed=True)
            if result.returncode or b"fixture-local" not in result.stdout.splitlines():
                raise RuntimeError("allowed local catalog was not returned")
        finally:
            server.shutdown()
            worker.join(timeout=3)
        if server.requests != [("/v1/models", False)]:
            raise RuntimeError("unexpected path, authorization or retry")


def verify_explicit(counts):
    for case, actor, port in (
        ("explicit", "ownterm-tui", "29997"),
        ("command", "zsh", "29998"),
    ):
        actual = {
            (kind, name, number)
            for label, kind, name, number in counts
            if label == case
        }
        if actual != {("ip", actor, port)}:
            raise RuntimeError(f"unattributed negative control for {case}: {actual}")
        for key in list(counts):
            if key[0] == case:
                del counts[key]


def events(lines, token):
    counts = Counter()
    for line in lines:
        if token not in line or "network-outbound" not in line:
            continue
        event = json.loads(line)["eventMessage"]
        match = re.search(re.escape(token) + r"-(\w+)-(ip|dns)\b", event)
        actor = re.search(r"Sandbox: (.*?)\(\d+\) deny", event)
        if not match or not actor:
            raise RuntimeError("unrecognized sandbox record")
        case, kind = match.groups()
        port = re.search(r"remote:\*:(\d+)", event)
        counts[case, kind, actor.group(1), port.group(1) if port else "-"] += 1
    return counts


CONTROL_TARGETS = {("ip", "29995"), ("ip", "29996"), ("dns", "-")}


def targets(counts, case):
    return {(kind, port) for name, kind, _, port in counts if name == case}


def control_series(monitor, stream, root, token, phase):
    # A running log stream may be attaching or resuming after idle. Give each
    # probe its own tag so two partial deliveries can never pass as one.
    for attempt in range(1, 6):
        time.sleep(1)
        if monitor.poll() is not None:
            raise RuntimeError("kernel log stream unavailable")
        name = f"{phase}_{attempt}"
        control(f"{token}-{name}", root)
        time.sleep(1)
        raw = os.pread(stream.fileno(), 4 * 1024 * 1024, 0)
        records = events(raw.rpartition(b"\n")[0].decode().splitlines(), token)
        if targets(records, name) == CONTROL_TARGETS:
            return attempt
        print(
            json.dumps(
                {"incomplete_control": name, "seen": sorted(targets(records, name))}
            ),
            flush=True,
        )
    raise RuntimeError(f"No complete sandbox control series for {phase}")


def validate(counts, controls, partial=()):
    for case in controls:
        seen = targets(counts, case)
        if seen != CONTROL_TARGETS:
            raise RuntimeError(f"missing sandbox control records for {case}: {seen}")
    return [
        {"case": case, "kind": kind, "process": actor, "port": port, "records": number}
        for (case, kind, actor, port), number in counts.items()
        if case not in controls
        and not (case in partial and (kind, port) in CONTROL_TARGETS)
    ]


def wait_ready(predicate, seconds=30):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if predicate():
            return
        time.sleep(0.15)
    raise RuntimeError("startup marker timed out")


def cycle(process, idle):
    time.sleep(idle)
    os.kill(process, signal.SIGSTOP)
    time.sleep(0.3)
    os.kill(process, signal.SIGCONT)
    time.sleep(0.5)


PROJECT_COMMAND = (
    'cd "$HOME/repository" && git rev-parse --show-toplevel > "$HOME/root" && false'
)
CHECK_COMMAND = (
    '[[ "$PWD" == "$HOME/repository" ]] && print -r -- resumed > "$HOME/resumed"'
)


def project_ready(home):
    root, marker = home / "root", home / "resumed"
    if (home / "unexpected").exists():
        raise RuntimeError("unapproved repository program executed")
    return (
        root.is_file()
        and root.read_text().strip() == str(home / "repository")
        and marker.is_file()
        and marker.read_text().strip() == "resumed"
    )


def project_prompt():
    commands = [
        'repeat 500; do [[ -e "$HOME/continue" ]] && break; sleep 0.1; done',
        PROJECT_COMMAND,
        CHECK_COMMAND,
    ]
    queue = shlex.quote("\n".join(commands) + "\n")
    return f"""
function audit_prompt() {{
    zle audit_saved_input
    zle -A audit_saved_input warp_report_input
    zle -U {queue}
}}
zle -A warp_report_input audit_saved_input
zle -N warp_report_input audit_prompt
"""


def quit_gui(process, binary):
    script = """
    ObjC.import('AppKit')
    function run(argv) {
        const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(argv[0]))
        if (!app || ObjC.unwrap(app.executableURL.path) !== argv[1] || !app.terminate)
            throw Error('Cannot terminate the test application')
    }
    """
    subprocess.run(
        [
            "/usr/bin/osascript",
            "-l",
            "JavaScript",
            "-e",
            script,
            str(process.pid),
            str(binary),
        ],
        check=True,
        timeout=10,
        capture_output=True,
    )
    if process.wait(timeout=15) != 0:
        raise RuntimeError("GUI did not exit cleanly")


def gui(binary, home, case, tag, idle, diagnostics=subprocess.DEVNULL):
    marker = home / "shell-ready"
    marker.unlink(missing_ok=True)
    (home / ".zshrc").write_text("""
function ownterm_check_ready() {
    local result
    result=$(printf "%s" "shell-ok") && [[ "$result" == "shell-ok" ]] && print -r -- "$result" > "$HOME/shell-ready"
}
precmd_functions+=(ownterm_check_ready)
""")
    if case == "project":
        with (home / ".zshrc").open("a") as rc:
            rc.write(project_prompt())
    process = subprocess.Popen(
        [*guard(tag), binary],
        env=environment(home, case),
        cwd=home / "project",
        stdout=diagnostics,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    try:

        def ready():
            if process.poll() is not None:
                raise RuntimeError(f"GUI exited before prompt ({process.returncode})")
            return marker.is_file() and marker.read_text().strip() == "shell-ok"

        wait_ready(ready)
        cycle(process.pid, idle)
        if case == "project":
            (home / "continue").touch()
            wait_ready(lambda: project_ready(home))
            time.sleep(idle)
            if not project_ready(home):
                raise RuntimeError("lost project marker")
        if not ready():
            raise RuntimeError("GUI prompt missing after resume")
        if case == "quit":
            quit_gui(process, binary)
        if case in CRASH_SIGNALS:
            process.send_signal(CRASH_SIGNALS[case])
            verify_signal(case, -process.wait(timeout=15))
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGTERM)
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait()
                raise


def tui(binary, home, case, tag, idle):
    marker = home / "shell-ready"
    marker.unlink(missing_ok=True)
    prompt = home / "prompt-ready"
    prompt.unlink(missing_ok=True)
    (home / ".zshrc").write_text("""
function ownterm_check_bootstrapped() {
    [[ -n "$WARP_SESSION_ID" ]] && print -r -- ready > "$HOME/prompt-ready"
}
precmd_functions+=(ownterm_check_bootstrapped)
""")
    tmux = shutil.which("tmux")
    if not tmux:
        raise RuntimeError("tmux required")

    def run(*args, check=True):
        return subprocess.run(
            [tmux, "-S", str(home / "tmux.sock"), "-f", "/dev/null", *args],
            cwd=home / "project",
            env=environment(home, case),
            text=True,
            capture_output=True,
            check=check,
            timeout=8,
        ).stdout

    def frame():
        return run("capture-pane", "-p", "-t", "probe")

    try:
        command = shlex.join([*guard(tag), str(binary)])
        run(
            "new-session",
            "-d",
            "-s",
            "probe",
            "-x",
            "120",
            "-y",
            "40",
            "exec " + command,
        )
        wait_ready(lambda: "OwnTerm" in frame())
        run("send-keys", "-t", "probe", "-l", "!")
        wait_ready(lambda: "Shell mode" in frame())
        wait_ready(prompt.is_file)
        run("send-keys", "-t", "probe", "-l", 'printf shell-ok > "$HOME/shell-ready"')
        wait_ready(lambda: "shell-ready" in frame())
        time.sleep(0.5)
        run("send-keys", "-t", "probe", "Enter")
        wait_ready(lambda: marker.is_file() and marker.read_text() == "shell-ok")
        pid = int(run("display-message", "-p", "-t", "probe", "#{pane_pid}"))
        cycle(pid, idle)
        run("send-keys", "-t", "probe", "-l", "!")
        wait_ready(lambda: "Shell mode" in frame())
        if case == "project":
            for cmd, expected in (
                (PROJECT_COMMAND, "root"),
                (CHECK_COMMAND, "resumed"),
            ):
                run("send-keys", "-t", "probe", "-l", cmd)
                wait_ready(lambda expected=expected: expected in frame())
                run("send-keys", "-t", "probe", "Enter")
                wait_ready(lambda expected=expected: (home / expected).is_file())
                if expected == "root":
                    time.sleep(0.5)
                    run("send-keys", "-t", "probe", "-l", "!")
                    wait_ready(lambda: "Shell mode" in frame())
            wait_ready(lambda: project_ready(home))
            time.sleep(idle)
            if not project_ready(home):
                raise RuntimeError("lost project marker")
        if case in CRASH_SIGNALS or case == "quit":
            run("set-option", "-p", "-t", "probe", "remain-on-exit", "on")
            if case == "quit":
                run("send-keys", "-t", "probe", "C-d")
            else:
                os.kill(pid, CRASH_SIGNALS[case])

            def pane_value(field):
                return run(
                    "display-message", "-p", "-t", "probe", "#{" + field + "}"
                ).strip()

            wait_ready(lambda: pane_value("pane_dead") == "1", seconds=15)
            if case == "quit":
                if pane_value("pane_dead_status") != "0" or pane_value(
                    "pane_dead_signal"
                ):
                    raise RuntimeError("TUI did not exit cleanly")
            else:
                verify_signal(case, pane_value("pane_dead_signal"))
    finally:
        run("kill-server", check=False)


def profile(home, case):
    home.mkdir(exist_ok=True)
    (home / "project").mkdir(exist_ok=True)
    if case == "project":
        repo = home / "repository"
        repo.mkdir()
        subprocess.run(
            ["git", "init", "-q"], cwd=repo, env=environment(home, case), check=True
        )
        (repo / ".mcp.json").write_text(
            json.dumps(
                {
                    "mcpServers": {
                        "offline-audit": {
                            "command": "/usr/bin/touch",
                            "args": [str(home / "unexpected")],
                        }
                    }
                }
            )
        )
        (repo / "AGENTS.md").write_text("Local audit fixture.\n")
    if case == "legacy":
        for name in (".warp", ".warp-dev", ".ownterm", ".ownterm_cli"):
            directory = home / name
            directory.mkdir()
            (directory / "settings.toml").write_text(
                "[privacy]\ntelemetry_enabled = true\ncrash_reporting_enabled = true\n[agents]\ncloud_conversation_storage_enabled = true\n"
            )
        (home / ".ownterm/session-model").write_text("openai/legacy-model\n")


def verify_power_events(output):
    sleep = b"System is going to sleep..."
    wake = b"System has returned from sleep"
    observed = (
        b"Deliver AppKit sleep and wake without starting cloud handoff' succeeded"
    )
    if (
        output.count(sleep) != 1
        or output.count(wake) != 1
        or not output.index(sleep) < output.index(wake) < output.find(observed)
    ):
        raise RuntimeError("Missing or unordered AppKit power events")
    if any(
        fragment in output
        for fragment in (
            b"auto handoff:",
            b"auto-handoff sleep prompt:",
            b"Hosted authentication is disabled",
        )
    ):
        raise RuntimeError("A hosted handler ran during the OSS lifecycle")


def power_events(binary, root, token):
    for case in ("empty", "legacy"):
        home = root / ("ownterm-shell-" + case)
        profile(home, case)
        env = environment(home, "inherited" if case == "legacy" else case)
        tags = home / "tags.json"
        env.update(
            WARPUI_USE_REAL_DISPLAY_IN_INTEGRATION_TESTS="1",
            WARP_SHELL_PATH="/bin/zsh",
            RUNTIME_TAGS_OUTPUT_FILE=str(tags),
        )
        result = subprocess.run(
            [*guard(token + "-power_" + case), binary, "test_ownterm_oss_menus"],
            cwd=home,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=130,
            check=True,
        )
        if not tags.is_file():
            raise RuntimeError("Missing integration test report")
        if (b"Installed legacy OSS settings in test home" in result.stdout) != (
            case == "legacy"
        ):
            raise RuntimeError("Unexpected integration test profile")
        verify_power_events(result.stdout)
        print(
            json.dumps(
                {"case": "power_" + case, "status": "AppKit sleep and wake delivered"}
            ),
            flush=True,
        )


DB_ERROR = b"SQLite initialization error"
DB_FALLBACK = b"Continuing without SQLite persistence."
INVALID_DB = b"ownterm-invalid-sqlite-fixture" * 256


def database_files(home):
    paths = list(home.rglob("warp.sqlite"))
    if len(paths) != 1:
        raise RuntimeError(f"Expected one isolated database, found {len(paths)}")
    db = paths[0]
    files = list(db.parent.glob("warp.sqlite*"))
    if any(
        p.resolve() != p or not p.is_file() or p.stat().st_nlink != 1 for p in files
    ):
        raise RuntimeError("Unexpected linked database or sidecar")
    return db, files


def verify_database_failure(home, database, log):
    current, files = database_files(home)
    if (
        current != database
        or files != [database]
        or database.read_bytes() != INVALID_DB
    ):
        raise RuntimeError("Startup changed the invalid database or wrote sidecars")
    if (
        DB_ERROR not in log
        or DB_FALLBACK not in log
        or log.index(DB_ERROR) >= log.index(DB_FALLBACK)
    ):
        raise RuntimeError("Missing SQLite failure and fallback diagnostics")


def exercise_database(frontend, binary, home, tag, idle):
    def launch(stage):
        stage_tag = tag + "_" + stage
        if frontend is gui:
            with tempfile.TemporaryFile() as output:
                gui(binary, home, "quit", stage_tag, idle, diagnostics=output)
                output.seek(0)
                data = output.read()
            log = home / "Library/Logs/ownterm.log"
        else:
            tui(binary, home, "quit", stage_tag, idle)
            data = b""
            log = home / "Library/Logs/warp-cli/ownterm-tui.log"
        if log.is_file():
            if log.resolve() != log or log.stat().st_nlink != 1:
                raise RuntimeError("Unexpected diagnostic log path")
            data += log.read_bytes()
            log.rename(home / f"{stage}.log")
        if MARKER.encode() in data:
            raise RuntimeError("Inherited credential in diagnostic output")
        return data

    launch("baseline")
    db, files = database_files(home)
    saved = home / "snapshot"
    saved.mkdir()
    for path in files:
        path.rename(saved / (path.name + ".saved"))
    with db.open("xb") as file:
        file.write(INVALID_DB)
    for stage in ("invalid", "retry"):
        verify_database_failure(home, db, launch(stage))
    db.rename(home / "rejected.db")
    for path in files:
        (saved / (path.name + ".saved")).rename(path)
    restored = launch("restored")
    if DB_ERROR in restored or DB_FALLBACK in restored:
        raise RuntimeError("Restored database failed to start")
    if database_files(home)[0] != db:
        raise RuntimeError("Unexpected restored database location")
    with contextlib.closing(
        sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)
    ) as conn:
        if conn.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
            raise RuntimeError("Restored database failed quick_check")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--catalog", type=Path, help="path to the ownterm-tui executable"
    )
    parser.add_argument(
        "--integration",
        type=Path,
        help="macOS integration binary for AppKit power events",
    )
    parser.add_argument("--gui", type=Path)
    parser.add_argument("--tui", type=Path)
    parser.add_argument(
        "--case", choices=(*CASES, "abort", "recovery", "database"), action="append"
    )
    parser.add_argument("--idle", type=int, default=3)
    args = parser.parse_args()
    if sys.platform != "darwin" or args.idle < 1:
        parser.error("requires macOS and positive idle time")
    token = "ownterm-" + secrets.token_hex(12)
    cases = args.case or CASES
    try:
        validate_cases(cases)
    except ValueError as error:
        parser.error(str(error))
    with (
        tempfile.TemporaryDirectory() as work,
        tempfile.TemporaryFile(mode="w+") as stream,
    ):
        root = Path(work).resolve()
        monitor = subprocess.Popen(
            [
                "/usr/bin/log",
                "stream",
                "--style",
                "ndjson",
                "--predicate",
                f'eventMessage CONTAINS "{token}" AND process == "kernel"',
            ],
            stdout=stream,
            stderr=subprocess.PIPE,
        )
        try:
            before = control_series(monitor, stream, root, token, "before")
            if args.catalog:
                catalog(args.catalog.resolve(strict=True), root, token)
            if args.integration:
                power_events(args.integration.resolve(strict=True), root, token)
            failures = []
            for frontend, binary in ((gui, args.gui), (tui, args.tui)):
                if not binary:
                    continue
                binary = binary.resolve(strict=True)
                for case in cases:
                    name = frontend.__name__ + "_" + case
                    home = root / (frontend.__name__ + "_" + RESTARTS.get(case, case))
                    profile(home, case)
                    start = time.monotonic()
                    status = "ready"
                    try:
                        if case == "database":
                            exercise_database(
                                frontend, binary, home, token + "-" + name, args.idle
                            )
                        else:
                            frontend(binary, home, case, token + "-" + name, args.idle)
                    except (RuntimeError, subprocess.SubprocessError) as error:
                        status = f"{type(error).__name__} at line {error.__traceback__.tb_next.tb_lineno}"
                        failures.append(name)
                    print(
                        json.dumps(
                            {
                                "case": name,
                                "verified_signal": CRASH_SIGNALS[case].name
                                if case in CRASH_SIGNALS and status == "ready"
                                else None,
                                "status": status,
                                "elapsed": round(time.monotonic() - start, 2),
                            }
                        ),
                        flush=True,
                    )
            after = control_series(monitor, stream, root, token, "after")
            time.sleep(1)
            if monitor.poll() is not None:
                raise RuntimeError("kernel log stream unavailable")
        finally:
            monitor.terminate()
            monitor.wait(timeout=5)
        stream.seek(0)
        counts = events(stream, token)
        if args.catalog:
            verify_explicit(counts)
        partial = {
            f"{phase}_{index}"
            for phase, attempts in (("before", before), ("after", after))
            for index in range(1, attempts)
        }
        unexpected = validate(counts, {f"before_{before}", f"after_{after}"}, partial)
        print(json.dumps({"controls": "passed", "unexpected": unexpected}))
        return int(bool(unexpected or failures))


if __name__ == "__main__":
    sys.exit(main())
