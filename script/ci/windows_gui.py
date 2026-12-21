"""Check the GUI's own shell and window on a fresh GitHub-hosted Windows VM."""

import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from windows_profile import MARKER, profile, require_fresh_profile

BOOTSTRAPPED = re.compile(rb"Shell is bootstrapped with session_id [^\r\n ]+")
MAX_LOG = 16 * 1024 * 1024

# Capture live process handles and verify ownership before stopping this
# window. The probe is a sibling of the GUI, so cannot qualify as its PowerShell child.
PROBE = r"""
$ErrorActionPreference = 'Stop'
$gui = [Diagnostics.Process]::GetProcessById([int]$env:GUI_PID)
$null = $gui.Handle
if ($gui.Path -ne $env:GUI_PATH) { throw 'Unexpected GUI image' }
$children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($gui.Id) AND Name = 'pwsh.exe'" |
    Where-Object { $_.ExecutablePath -eq $env:WARP_SHELL_PATH -and $_.CommandLine -match '(?<!\w)-NoExit\b' })
if ($children.Count -ne 1) { throw 'Expected one interactive PowerShell child' }
$shell = [Diagnostics.Process]::GetProcessById($children[0].ProcessId)
$null = $shell.Handle
if ($shell.Path -ne $env:WARP_SHELL_PATH -or $shell.StartTime -lt $gui.StartTime) {
    throw 'Unexpected shell image or start time'
}
if ($shell.WaitForExit(1500) -or $gui.HasExited -or $gui.MainWindowHandle -eq 0) {
    throw 'Shell or GUI unavailable after bootstrap'
}
if ($env:GUI_STOP -eq 'force') {
    $gui.Kill()
} elseif ($env:GUI_STOP -eq 'close') {
    if (-not $gui.CloseMainWindow()) { throw 'Window rejected close request' }
} else {
    throw 'Invalid shutdown mode'
}
if (-not $gui.WaitForExit(20000)) { throw 'GUI did not exit' }
if (-not $shell.WaitForExit(10000)) { throw 'Shell outlived GUI' }
if ($env:GUI_STOP -eq 'force') {
    if ($gui.ExitCode -eq 0) { throw 'Unexpected graceful shutdown' }
    Write-Output 'ownterm-window-killed'
} else {
    Write-Output 'ownterm-window-closed'
}
"""


def bootstrap_records(log):
    try:
        with log.open("rb") as stream:
            data = stream.read(MAX_LOG + 1)
    except FileNotFoundError:
        return set()
    if len(data) > MAX_LOG or MARKER.encode() in data:
        raise RuntimeError("Excessive GUI log or exposed synthetic credential")
    return {line for line in data.splitlines() if BOOTSTRAPPED.search(line)}


def shell_ready(log, previous=frozenset()):
    return bool(bootstrap_records(log) - previous)


def verify(process, binary, home, env, log, *, force=False, previous=frozenset()):
    deadline = time.monotonic() + 60
    while not shell_ready(log, previous):
        if process.poll() is not None:
            raise RuntimeError("GUI exited before shell bootstrap")
        if time.monotonic() >= deadline:
            raise RuntimeError("Missing shell bootstrap in new GUI log")
        time.sleep(0.25)
    if process.poll() is not None:
        raise RuntimeError("GUI exited before live process check")

    probe = subprocess.run(
        [
            env["WARP_SHELL_PATH"],
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            PROBE,
        ],
        cwd=home,
        env=env
        | {
            "GUI_PID": str(process.pid),
            "GUI_PATH": str(binary),
            "GUI_STOP": "force" if force else "close",
        },
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
        timeout=45,
    )
    expected = b"ownterm-window-killed" if force else b"ownterm-window-closed"
    if probe.returncode or probe.stdout.strip() != expected:
        raise RuntimeError("Live PowerShell child or GUI shutdown check failed")
    if (process.wait(timeout=5) != 0) != force or not shell_ready(log, previous):
        raise RuntimeError("Unexpected GUI exit status or missing fresh bootstrap")


def launch(binary, home, env, log, *, force):
    previous = bootstrap_records(log)
    with subprocess.Popen(
        [binary],
        cwd=home,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    ) as process:
        try:
            verify(process, binary, home, env, log, force=force, previous=previous)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)


def main(client):
    state = require_fresh_profile("OwnTerm")
    binary = Path(client).resolve(strict=True)
    if binary.name.lower() != "ownterm.exe" or not binary.is_file():
        raise RuntimeError("Expected the packaged OwnTerm executable")
    with tempfile.TemporaryDirectory(prefix="ownterm-gui-") as work:
        home = Path(work).resolve()
        log = state / "logs" / "ownterm.log"
        with profile(home, inherited=False) as env:
            launch(binary, home, env, log, force=False)
        with profile(home, inherited=True) as env:
            launch(binary, home, env, log, force=True)
            launch(binary, home, env, log, force=False)
    print(
        "GUI clean start, forced exit and recovery verified with live PowerShell shells."
    )


if __name__ == "__main__":
    main(*sys.argv[1:])
