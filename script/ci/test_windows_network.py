"""Portable event-stream contracts for the Windows network audit."""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import windows_network as monitor
from windows_network import validate

NETWORK = ("dns", "tcp4", "tcp6", "udp4", "udp6")
CONTROLS = (101, 105)
GUI = "ownterm.exe"
TUI = "ownterm-tui.exe"


def lifetime(pid, image, *events):
    return [
        ("start", pid, image),
        *((event, pid, "") for event in events),
        ("stop", pid, ""),
    ]


def control(pid):
    return lifetime(pid, "python.exe", *NETWORK)


def launches(client):
    return [record for pid in (102, 103, 104) for record in lifetime(pid, client)]


def bounded(records):
    return control(CONTROLS[0]) + records + control(CONTROLS[1])


class AuditTests(unittest.TestCase):
    def test_both_distributions(self):
        for client in (GUI, TUI):
            with self.subTest(client=client):
                validate(bounded(launches(client)), client, CONTROLS)

    def test_other_processes_may_use_network_while_client_runs(self):
        rows = launches(GUI)
        rows[1:1] = (
            lifetime(200, "pwsh.exe", *NETWORK)
            + lifetime(201, TUI, *NETWORK)
            + lifetime(202, "other-ownterm.exe", *NETWORK)
            + lifetime(203, "python.exe", *NETWORK)
        )
        validate(bounded(rows), GUI, CONTROLS)

    def test_reuse_after_stop_tracks_each_lifetime(self):
        rows = lifetime(102, GUI) + lifetime(102, "pwsh.exe", *NETWORK)
        rows += lifetime(102, GUI) * 2
        validate(bounded(rows), GUI, CONTROLS)
        rows[-1:-1] = [("dns", 102, "")]
        with self.assertRaises(RuntimeError):
            validate(bounded(rows), GUI, CONTROLS)

    def test_any_client_network_event_fails_even_on_restart(self):
        for client in (GUI, TUI):
            for index in (1, 3, 5):
                for kind in NETWORK:
                    with self.subTest(client=client, index=index, kind=kind):
                        rows = launches(client)
                        rows.insert(index, (kind, rows[index][1], ""))
                        with self.assertRaises(RuntimeError):
                            validate(bounded(rows), client, CONTROLS)

    def test_every_control_event_is_required_in_its_own_lifetime(self):
        for pid in CONTROLS:
            for kind in NETWORK:
                with self.subTest(pid=pid, kind=kind):
                    rows = bounded(launches(GUI))
                    rows.remove((kind, pid, ""))
                    # Traffic from another Python process cannot complete the control.
                    rows[1:1] = lifetime(200, "python.exe", kind)
                    with self.assertRaises(RuntimeError):
                        validate(rows, GUI, CONTROLS)

    def test_controls_cannot_use_traffic_before_start_or_after_stop(self):
        for pid in CONTROLS:
            for outside in ("before", "after"):
                with self.subTest(pid=pid, outside=outside):
                    rows = bounded(launches(GUI))
                    row = ("udp6", pid, "")
                    rows.remove(row)
                    if outside == "before":
                        rows.insert(rows.index(("start", pid, "python.exe")), row)
                    else:
                        rows.insert(rows.index(("stop", pid, "")) + 1, row)
                    with self.assertRaises(RuntimeError):
                        validate(rows, GUI, CONTROLS)

    def test_control_identity_and_order(self):
        rows = bounded(launches(GUI))
        for controls in (CONTROLS[::-1], (101, 101), (101, 999), (999, 105)):
            with self.subTest(controls=controls), self.assertRaises(RuntimeError):
                validate(rows, GUI, controls)
        for pid in CONTROLS:
            changed = rows.copy()
            changed[changed.index(("start", pid, "python.exe"))] = (
                "start",
                pid,
                "pwsh.exe",
            )
            with self.subTest(pid=pid), self.assertRaises(RuntimeError):
                validate(changed, GUI, CONTROLS)

    def test_missing_lifecycle_record(self):
        rows = bounded(launches(TUI))
        for index, (kind, pid, _) in enumerate(rows):
            if kind in ("start", "stop"):
                with self.subTest(kind=kind, pid=pid), self.assertRaises(RuntimeError):
                    validate(rows[:index] + rows[index + 1 :], TUI, CONTROLS)

    def test_controls_must_bracket_all_three_complete_runs(self):
        first, last = map(control, CONTROLS)
        runs = launches(GUI)
        for name, records in {
            "empty": [],
            "no client": first + last,
            "wrong client": bounded(launches(TUI)),
            "two runs": bounded(runs[:-2]),
            "extra run": bounded(runs + lifetime(106, GUI)),
            "early launch": runs[:2] + bounded(runs[2:]),
            "late launch": bounded(runs[:-2]) + runs[-2:],
            "first control still active": first[:-1]
            + runs[:1]
            + first[-1:]
            + runs[1:]
            + last,
            "last control too early": first
            + runs[:-1]
            + last[:1]
            + runs[-1:]
            + last[1:],
            "stop before start": bounded(runs[:2][::-1] + runs[2:]),
            "pid reuse while active": bounded(
                runs[:1] + lifetime(102, GUI) + runs[1:4]
            ),
        }.items():
            with self.subTest(name=name), self.assertRaises(RuntimeError):
                validate(records, GUI, CONTROLS)


class RunnerTests(unittest.TestCase):
    def test_refuses_untrusted_host(self):
        with (
            patch.dict(os.environ, {}, clear=True),
            patch.object(subprocess, "run") as run,
        ):
            with self.assertRaises(RuntimeError):
                monitor.audit("windows_gui.py", [GUI])
            run.assert_not_called()

    def exercise(self, failure=None):
        calls = []

        def run(args, **kwargs):
            key = str(args[0])
            if key == "logman":
                step = args[1]
            elif key.endswith("stop_trace.exe"):
                step = "finalize"
            elif key == "pwsh":
                step = "read"
            else:
                step = "drive"
            calls.append(step)
            if step == failure:
                raise subprocess.CalledProcessError(1, args)
            if step == "create":
                self.assertEqual(
                    Path(args[args.index("-pf") + 1]).read_text(), monitor.PROVIDERS
                )
            if step == "drive":
                self.assertEqual(args[-1], GUI)
            if step == "read":
                records = bounded(launches(GUI))
                if failure == "client":
                    records.insert(len(control(101)) + 1, ("dns", 102, ""))
                return subprocess.CompletedProcess(
                    args,
                    0,
                    stdout=b"".join(
                        json.dumps(row).encode() + b"\n" for row in records
                    ),
                )

        with tempfile.TemporaryDirectory() as work:
            helper = Path(work) / "stop_trace.exe"
            helper.touch()
            with (
                patch.object(monitor, "require_runner"),
                patch.object(monitor, "pulse", side_effect=CONTROLS),
                patch.object(subprocess, "run", side_effect=run),
                patch.object(Path, "resolve", return_value=helper),
                patch("builtins.print"),
            ):
                if failure:
                    with self.assertRaises(
                        RuntimeError
                        if failure == "client"
                        else subprocess.CalledProcessError
                    ):
                        monitor.audit("windows_gui.py", [GUI])
                else:
                    monitor.audit("windows_gui.py", [GUI])
        return calls

    def test_complete_run_and_network_failure(self):
        for failure in (None, "client"):
            self.assertEqual(
                self.exercise(failure), ["create", "drive", "finalize", "read"]
            )

    def test_cleanup_when_driver_or_finalization_fails(self):
        self.assertEqual(self.exercise("drive"), ["create", "drive", "finalize"])
        self.assertEqual(
            self.exercise("finalize"), ["create", "drive", "finalize", "stop"]
        )
        self.assertEqual(self.exercise("create"), ["create"])


if __name__ == "__main__":
    unittest.main()
