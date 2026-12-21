"""Throwaway environment and native known-folder guard for hosted Windows tests."""

import ctypes
import os
import socket
import stat
import sys
import threading
from contextlib import contextmanager
from pathlib import Path

MARKER = "ownterm-synthetic-never-save"
SYNTHETIC = {
    "WARP_API_KEY": MARKER,
    "WARP_USER_SECRET": MARKER,
    "WARP_CLI_MODE": "1",
    "WARP_OUTPUT_FORMAT": "invalid",
    "OZ_RUN_ID": "fixture",
    "SENTRY_DSN": "http://synthetic@127.0.0.1:{port}/1",
    "OTEL_EXPORTER_OTLP_ENDPOINT": "http://127.0.0.1:{port}",
    "OTEL_TRACES_EXPORTER": "otlp",
}
EXPIRED = {
    "WARP_CLOUD_AGENT_OTLP_TOKEN": MARKER,
    "WARP_CLOUD_AGENT_OTLP_TOKEN_EXPIRES_AT": "2020-01-01T00:00:00Z",
}
SERVERS = {
    "SERVER_ROOT_URL": "http://127.0.0.1:{port}",
    "WITH_LOCAL_SERVER": "1",
    "WS_SERVER_URL": "ws://127.0.0.1:{port}/graphql/v2",
}


@contextmanager
def observe_endpoints():
    """Detect TCP connections to inherited service overrides without reading payloads."""
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(0.1)
        address = listener.getsockname()
        seen = threading.Event()
        stopped = threading.Event()

        def watch():
            while not stopped.is_set():
                try:
                    client, _ = listener.accept()
                except TimeoutError:
                    continue
                except ConnectionResetError:
                    seen.set()
                else:
                    seen.set()
                    client.close()

        thread = threading.Thread(target=watch, daemon=True)
        thread.start()
        try:
            with socket.create_connection(address, timeout=2):
                if not seen.wait(2):
                    raise RuntimeError("TCP control connection was not detected")
            seen.clear()
            yield address[1]
            if seen.wait(0.2):
                raise RuntimeError("Connection to inherited service endpoint")
            if not thread.is_alive():
                raise RuntimeError("TCP observer exited early")
        finally:
            stopped.set()
            thread.join(timeout=2)


@contextmanager
def profile(home, inherited):
    system = Path(os.environ["SystemRoot"])
    shell = Path(os.environ["ProgramFiles"]) / "PowerShell/7/pwsh.exe"
    if not shell.is_file():
        raise RuntimeError("PowerShell 7 required")
    env = {
        "HOME": str(home),
        "USERPROFILE": str(home),
        "SystemRoot": str(system),
        "WINDIR": str(system),
        "PATH": os.pathsep.join(map(str, [system / "System32", system, shell.parent])),
        "COMSPEC": str(system / "System32/cmd.exe"),
        "ProgramFiles": os.environ["ProgramFiles"],
        "PATHEXT": ".COM;.EXE;.BAT;.CMD",
        "WARP_SHELL_PATH": str(shell),
        "TEMP": str(home),
        "TMP": str(home),
    }
    for key, subdir in [("APPDATA", "Roaming"), ("LOCALAPPDATA", "Local")]:
        directory = home / "AppData" / subdir
        directory.mkdir(parents=True, exist_ok=True)
        env[key] = str(directory)
    if not inherited:
        yield env
        return
    with observe_endpoints() as port:
        for key, value in (SYNTHETIC | EXPIRED | SERVERS).items():
            env[key] = value.format(port=port)
        yield env


def known_folder(csidl):
    # directories-rs uses known folders. HOME and APPDATA overrides alone do not redirect them.
    buffer = ctypes.create_unicode_buffer(260)
    if ctypes.windll.shell32.SHGetFolderPathW(None, csidl, None, 0, buffer) != 0:
        raise RuntimeError("Cannot resolve Windows profile")
    path = Path(buffer.value)
    if not path.is_absolute() or not path.is_dir():
        raise RuntimeError("Missing Windows profile directory")
    return path


def require_fresh_profile(app_name: str) -> Path:
    if (
        sys.platform != "win32"
        or os.getenv("GITHUB_ACTIONS") != "true"
        or os.getenv("RUNNER_OS") != "Windows"
        or os.getenv("RUNNER_ENVIRONMENT") != "github-hosted"
    ):
        raise RuntimeError("Requires a disposable GitHub-hosted Windows runner")
    if app_name not in {"OwnTerm", "OwnTermTui"}:
        raise ValueError("Invalid app name")
    local, roaming = known_folder(0x1C), known_folder(0x1A)
    for base in (local, roaming):
        parent = base / "ownterm"
        try:
            info = parent.lstat()
        except FileNotFoundError:
            continue
        if (
            not stat.S_ISDIR(info.st_mode)
            or getattr(info, "st_file_attributes", 0)
            & stat.FILE_ATTRIBUTE_REPARSE_POINT
        ):
            raise RuntimeError("Unsafe OwnTerm folder")
        try:
            (parent / app_name).lstat()
        except FileNotFoundError:
            continue
        raise RuntimeError("Refusing to reuse an existing OwnTerm profile")
    return local / "ownterm" / app_name / "data"
