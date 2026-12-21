"""Audit the packaged client on a disposable Windows runner, including early startup."""

import json
import os
import socket
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

KINDS = {"dns", "tcp4", "tcp6", "udp4", "udp6"}
PROVIDERS = """Microsoft-Windows-Kernel-Process 0x10 4
Microsoft-Windows-Kernel-Network 0x30 5
Microsoft-Windows-DNS-Client 0xffffffffffffffff 5
"""
# Keep the ETL local. Only emit process lifetimes and operation categories.
READ_EVENTS = r"""
$ErrorActionPreference = 'Stop'
$network = @{10='tcp4';12='tcp4';26='tcp6';28='tcp6';42='udp4';58='udp6'}
Get-WinEvent -Path $env:OWNTERM_ETL -Oldest | ForEach-Object {
    $event = $_
    $kind = $null
    $image = ''
    switch ($event.ProviderName) {
        'Microsoft-Windows-Kernel-Process' {
            if ($event.Id -eq 1) { $kind = 'start' }
            if ($event.Id -eq 2) { $kind = 'stop' }
        }
        'Microsoft-Windows-Kernel-Network' { $kind = $network[[int]$event.Id] }
        'Microsoft-Windows-DNS-Client' {
            if ($event.Id -eq 3006) { $kind = 'dns' }
        }
    }
    if ($kind) {
        if ($kind -eq 'dns') {
            $owner = $event.ProcessId
        } else {
            $fields = @{}
            ([xml]$event.ToXml()).Event.EventData.Data | ForEach-Object {
                $fields[$_.GetAttribute('Name')] = $_.InnerText
            }
            if ($kind -in 'start','stop') {
                $owner = $fields['ProcessID']
                if ($kind -eq 'start') {
                    $image = [IO.Path]::GetFileName($fields['ImageName'])
                    if ($image -notin 'ownterm.exe','ownterm-tui.exe','python.exe') {
                        $image = 'other'
                    }
                }
            } else {
                $owner = $fields['PID']
            }
        }
        if ($null -eq $owner) { throw 'Missing event owner' }
        ConvertTo-Json -Compress -InputObject @($kind,[long]$owner,$image)
    }
}
"""


def validate(records, client, controls):
    if len(controls) != 2 or len(set(controls)) != 2:
        raise RuntimeError("Need distinct control processes")
    live = {}
    seen = set()
    phase = 0
    launches = 0
    for kind, pid, image in records:
        if kind == "start":
            if pid in live:
                raise RuntimeError("Overlapping process lifetimes")
            if image.lower() == client.lower():
                if phase != 2 or pid <= 0 or live:
                    raise RuntimeError("Client outside controlled interval")
                live[pid] = "client"
            elif image.lower() == "python.exe" and pid in controls:
                if phase not in (0, 2) or pid != controls[phase // 2] or live:
                    raise RuntimeError("Invalid control order")
                seen.clear()
                live[pid] = "control"
                phase += 1
        elif kind == "stop":
            role = live.pop(pid, None)
            if role == "client":
                launches += 1
            elif role == "control":
                if seen != KINDS:
                    raise RuntimeError(f"Incomplete network control: {sorted(seen)}")
                phase += 1
        elif kind in KINDS:
            if live.get(pid) == "client":
                raise RuntimeError(f"Unexpected {kind} from {client} (PID {pid})")
            if live.get(pid) == "control":
                seen.add(kind)
        else:
            raise RuntimeError("Unknown event type")
    if phase != 4 or launches != 3 or live:
        raise RuntimeError(
            f"Incomplete trace for {client}: {launches} completed launches"
        )


def control():
    for family, host in [(socket.AF_INET, "127.0.0.1"), (socket.AF_INET6, "::1")]:
        for protocol in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
            with (
                socket.socket(family, protocol) as peer,
                socket.socket(family, protocol) as sender,
            ):
                peer.settimeout(4)
                sender.settimeout(4)
                peer.bind((host, 0))
                if protocol == socket.SOCK_STREAM:
                    peer.listen()
                sender.connect(peer.getsockname())
                sender.sendall(b"x")
                if protocol == socket.SOCK_STREAM:
                    with peer.accept()[0] as incoming:
                        incoming.settimeout(4)
                        incoming.recv(1)
                else:
                    peer.recv(1)
    try:
        socket.getaddrinfo(f"{uuid.uuid4().hex}.invalid.", 80)
    except socket.gaierror:
        pass


def pulse():
    # The venv launcher may spawn a separate interpreter with a different PID.
    with subprocess.Popen([sys._base_executable, __file__, "--control"]) as child:
        try:
            if child.wait(timeout=45):
                raise RuntimeError("Network control failed")
            return child.pid
        finally:
            if child.poll() is None:
                child.kill()


def require_runner():
    if (
        sys.platform != "win32"
        or os.getenv("RUNNER_ENVIRONMENT") != "github-hosted"
        or os.getenv("GITHUB_ACTIONS") != "true"
    ):
        raise RuntimeError("Requires disposable Windows runner")


def audit(driver, args):
    require_runner()
    client = {"windows_gui.py": "ownterm.exe", "windows_tui.py": "ownterm-tui.exe"}[
        driver
    ]
    if Path(args[-1]).name.lower() != client:
        raise RuntimeError("Wrong executable for network audit")
    with tempfile.TemporaryDirectory() as work:
        providers = Path(work) / "providers.txt"
        providers.write_text(PROVIDERS, encoding="ascii")
        trace = Path(work) / "client.etl"
        name = "OwnTerm-" + uuid.uuid4().hex
        subprocess.run(
            [
                "logman",
                "create",
                "trace",
                name,
                "-pf",
                providers,
                "-o",
                trace,
                "-bs",
                "64",
                "-nb",
                "32",
                "128",
                "-ets",
            ],
            check=True,
        )
        try:
            before = pulse()
            subprocess.run(
                [sys.executable, "-B", Path(__file__).with_name(driver), *args],
                check=True,
                timeout=420,
            )
            after = pulse()
        finally:
            try:
                subprocess.run(
                    [str(Path("stop_trace.exe").resolve(strict=True)), name], check=True
                )
            except Exception:
                subprocess.run(["logman", "stop", name, "-ets"], check=False)
                raise
        result = subprocess.run(
            ["pwsh", "-NoProfile", "-NonInteractive", "-Command", READ_EVENTS],
            env=os.environ | {"OWNTERM_ETL": str(trace)},
            stdout=subprocess.PIPE,
            check=True,
            timeout=120,
        )
        validate(
            (json.loads(line) for line in result.stdout.splitlines()),
            client,
            (before, after),
        )
        print(
            f"{client}: three launches, both DNS/TCP/UDP controls passed, no client events"
        )


if __name__ == "__main__":
    if sys.argv[1:] == ["--control"]:
        require_runner()
        control()
    else:
        audit(sys.argv[1], sys.argv[2:])
