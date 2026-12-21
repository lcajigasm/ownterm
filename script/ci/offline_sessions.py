"""Start real interactive clients inside the network guard's disposable HOME."""

import argparse
import ctypes
import fcntl
import os
import pty
import resource
import select
import signal
import struct
import subprocess
import tempfile
import termios
import time
from contextlib import contextmanager
from pathlib import Path


@contextmanager
def session(binary, *, abort=False, **options):
    process = subprocess.Popen([binary], start_new_session=True, **options)
    try:
        yield process
        if process.poll() is not None:
            raise RuntimeError(f"{binary} exited unexpectedly ({process.returncode})")
        if abort:
            process.send_signal(signal.SIGABRT)
            if process.wait(timeout=10) != -signal.SIGABRT:
                raise RuntimeError("The test process did not exit from SIGABRT")
    finally:
        try:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        except ProcessLookupError:
            process.wait()


def wait_for_render(fd, process):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and process.poll() is None:
        if select.select([fd], [], [], 0.25)[0] and b"\x1b[" in os.read(fd, 65536):
            return
    raise RuntimeError("no interactive terminal output")


def controlling_tty():
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


def wait_prompt(marker, process, master=None):
    if marker is None:
        return
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and process.poll() is None:
        if marker.is_file() and marker.read_text().strip() == "shell-ok":
            return
        if master is None:
            time.sleep(0.1)
        elif select.select([master], [], [], 0.1)[0]:
            os.read(master, 65536)
    raise RuntimeError("shell prompt did not execute its test command")


def pause_and_resume(process):
    process.send_signal(signal.SIGSTOP)
    try:
        _, status = os.waitpid(process.pid, os.WUNTRACED)
        if not os.WIFSTOPPED(status):
            raise RuntimeError("client exited before suspension")
        time.sleep(1)
    finally:
        process.send_signal(signal.SIGCONT)


def tui(binary, *, marker=None, resume=False, **options):
    master, slave = pty.openpty()
    try:
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
        with session(
            binary,
            stdin=slave,
            stdout=slave,
            stderr=slave,
            preexec_fn=controlling_tty,
            **options,
        ) as process:
            wait_for_render(master, process)
            wait_prompt(marker, process, master)
            if resume:
                pause_and_resume(process)
            os.write(master, b"?")
            wait_for_render(master, process)
            os.write(master, b"\x1b")
            time.sleep(1)
    finally:
        os.close(master)
        os.close(slave)


def gui(binary, *, marker=None, resume=False, **options):
    with session(binary, **options) as process:
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline and process.poll() is None:
            windows = subprocess.run(
                ["xdotool", "search", "--onlyvisible", "--pid", str(process.pid)],
                capture_output=True,
                check=False,
            )
            if windows.returncode == 0 and windows.stdout.strip():
                wait_prompt(marker, process)
                if resume:
                    pause_and_resume(process)
                time.sleep(2)
                return
            time.sleep(0.25)
        raise RuntimeError("no visible OwnTerm window")


STARTUP_CASES = ("empty", "legacy", "inherited", "expired", "unreachable")
CANARY = "fixture-inherited-credential"


def settings_path(home, frontend):
    return (
        home
        / ".config"
        / {gui: "ownterm", tui: "owntermtui/cli"}[frontend]
        / "settings.toml"
    )


@contextmanager
def require_settings_read(path):
    if path is None:
        yield
        return
    libc = ctypes.CDLL(None, use_errno=True)
    descriptor = libc.inotify_init1(os.O_CLOEXEC | os.O_NONBLOCK)
    if descriptor < 0:
        raise OSError(ctypes.get_errno(), "Cannot initialize settings monitor")
    try:
        access = 1  # IN_ACCESS, not merely opening or inspecting the file
        watch = libc.inotify_add_watch(descriptor, os.fsencode(path), access)
        if watch < 0:
            raise OSError(ctypes.get_errno(), "Cannot watch legacy settings")
        yield
        if not select.select([descriptor], [], [], 1)[0]:
            raise RuntimeError(f"No legacy settings read at {path}")
        event = os.read(descriptor, 4096)
        identifier, mask = struct.unpack_from("iI", event)
        if identifier != watch or not mask & access:
            raise RuntimeError(f"Missing settings access event for {path}")
    finally:
        os.close(descriptor)


def profile(home, case):
    env = {
        name: os.environ[name]
        for name in (
            "PATH",
            "DISPLAY",
            "XAUTHORITY",
            "LIBGL_ALWAYS_SOFTWARE",
            "TERM",
            "LANG",
        )
        if name in os.environ
    }
    work = str(home)
    env.update(
        HOME=work,
        TMPDIR=work,
        XDG_RUNTIME_DIR=work,
        XDG_CONFIG_HOME=str(home / ".config"),
        XDG_STATE_HOME=str(home / ".state"),
        XDG_CACHE_HOME=str(home / ".cache"),
        SHELL="/bin/zsh",
        ZDOTDIR=work,
        WARP_SHELL_PATH="/bin/zsh",
    )
    if case in {"inherited", "abort"}:
        env.update(
            WARP_API_KEY=CANARY,
            WARP_USER_SECRET=CANARY,
            WARP_CLI_MODE="1",
            WARP_OUTPUT_FORMAT="invalid",
            OZ_RUN_ID="fixture",
            SENTRY_DSN="http://fixture@127.0.0.1:29991/1",
            OTEL_EXPORTER_OTLP_ENDPOINT="http://127.0.0.1:29992",
            OTEL_TRACES_EXPORTER="otlp",
        )
    if case in {"expired", "abort"}:
        env.update(
            WARP_CLOUD_AGENT_OTLP_TOKEN=CANARY,
            WARP_CLOUD_AGENT_OTLP_TOKEN_EXPIRES_AT="2020-01-01T00:00:00Z",
        )
    if case in {"unreachable", "abort"}:
        env.update(
            WITH_LOCAL_SERVER="1",
            SERVER_ROOT_URL="http://127.0.0.1:29993",
            WS_SERVER_URL="ws://127.0.0.1:29994/graphql/v2",
        )
    if case in {"legacy", "abort"}:
        folders = [
            home / name for name in (".warp", ".warp-dev", ".ownterm", ".ownterm_cli")
        ]
        folders.extend(settings_path(home, client).parent for client in (gui, tui))
        for directory in folders:
            directory.mkdir(parents=True)
            (directory / "settings.toml").write_text(
                "[privacy]\ntelemetry_enabled = true\ncrash_reporting_enabled = true\n"
                "[agents]\ncloud_conversation_storage_enabled = true\n"
            )
        (home / ".ownterm/session-model").write_text("openai/legacy-model\n")
    return env


def verify_files(home):
    for path in home.rglob("*"):
        if path.is_symlink() or not path.is_file():
            continue
        with path.open("rb") as stream:
            previous = b""
            while chunk := stream.read(1024 * 1024):
                data = previous + chunk
                if CANARY.encode() in data:
                    raise RuntimeError("Inherited credential persisted in the profile")
                previous = data[-len(CANARY) :]


def exercise_profile(frontend, binary, case):
    if case == "abort":
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    with tempfile.TemporaryDirectory() as work:
        home = Path(work)
        project = home / "project"
        project.mkdir()
        env = profile(home, case)
        binary = str(Path(binary).absolute())
        for index, abort in enumerate((True, False) if case == "abort" else (False,)):
            marker = home / f"shell-ready-{index}"
            (home / ".zshrc").write_text(
                """
function ownterm_check_ready() {
    [[ -n "$WARP_SESSION_ID" ]] || return
    local output=$(printf "%s" "shell-ok")
    [[ "$output" == shell-ok ]] && print -r -- "$output" > "$HOME/READY_FILE"
}
precmd_functions+=(ownterm_check_ready)
""".replace("READY_FILE", marker.name)
            )
            settings = (
                settings_path(home, frontend)
                if case in {"legacy", "abort"} and index == 0
                else None
            )
            with require_settings_read(settings):
                frontend(
                    binary,
                    abort=abort,
                    cwd=project,
                    env=env,
                    marker=marker,
                    resume=case == "unreachable",
                )
            verify_files(home)
        print(
            f"{frontend.__name__} {case} passed with {index + 1} shell prompt(s)",
            flush=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--abort-restart", action="store_true")
    group.add_argument("--startup-case", choices=STARTUP_CASES)
    parser.add_argument("tui")
    parser.add_argument("gui")
    args = parser.parse_args()
    for client, executable in ((tui, args.tui), (gui, args.gui)):
        if args.abort_restart:
            exercise_profile(client, executable, "abort")
        elif args.startup_case:
            exercise_profile(client, executable, args.startup_case)
        else:
            client(executable)
