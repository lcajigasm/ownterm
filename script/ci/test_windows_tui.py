"""ConPTY driver contracts, with a synthetic VT stream and no child processes."""

import tempfile
import unittest
from contextlib import nullcontext
from pathlib import Path
from queue import Queue
from unittest.mock import Mock, patch

import windows_tui as tui


class Console:
    def __init__(self, home):
        self.home = home
        self.stdin = self.stdout = self
        self.frames = Queue()
        self.frames.put(b"? for shortcuts")
        self.wait = Mock(return_value=0)
        self.poll = Mock(return_value=0)
        self.close = Mock(side_effect=lambda: self.frames.put(b""))
        self.restart = False
        self.early = self.silent = False

    def read(self, _):
        return self.frames.get()

    def write(self, payload):
        marker = self.home / ("restart.txt" if self.restart else "probe.txt")
        if payload == b"!":
            self.frames.put(b"\x1b[2J\x1b[1;1HShell mode")
        elif payload.startswith(b"echo"):
            expected = (
                b"echo restart_ok > ./restart.txt"
                if self.restart
                else b"echo conpty_ok > ./probe.txt"
            )
            if payload != expected:
                raise AssertionError("Unexpected shell command")
            if self.early:
                marker.write_bytes(b"conpty_ok")
            for column, byte in enumerate(payload, 1):
                self.frames.put(
                    f"\x1b[3;{column}H".encode() + bytes([byte]) + b"\x1b[2;1H*"
                )
        elif payload == b"\r":
            if not self.silent:
                marker.write_bytes(
                    b"restart_ok\r\n" if self.restart else b"conpty_ok\r\n"
                )
            self.frames.put(b"\x1b[4;1HAsk the agent")
        elif payload == b"\x04":
            self.frames.put(b"")
        else:
            raise AssertionError("Unexpected input")
        return len(payload)


@patch("windows_tui.time.sleep", return_value=None)
class DriverTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.home = Path(work.name)
        self.console = Console(self.home)
        self.addCleanup(self.console.frames.put, b"")

    def test_interleaved_animation_and_typed_command(self, _):
        tui.drive(self.console, self.home)
        self.console.wait.assert_called_once()

    def test_no_submission_on_paste(self, _):
        self.console.early = True
        with self.assertRaisesRegex(RuntimeError, "before Enter"):
            tui.drive(self.console, self.home)

    def test_echo_alone_is_insufficient(self, _):
        self.console.silent = True
        with self.assertRaises(FileNotFoundError):
            tui.drive(self.console, self.home)

    def test_visible_secret_stops_the_probe(self, _):
        self.console.frames.put(tui.MARKER.encode())
        with self.assertRaisesRegex(RuntimeError, "Credential"):
            tui.drive(self.console, self.home)

    def test_exit_failure(self, _):
        self.console.wait.return_value = 125
        with self.assertRaisesRegex(RuntimeError, "exit cleanly"):
            tui.drive(self.console, self.home)

    def test_inherited_restart_uses_same_profile_and_new_command(self, _):
        env = {"USERPROFILE": str(self.home)}
        self.console.wait.return_value = 137
        restart = Console(self.home)
        restart.restart = True
        self.addCleanup(restart.frames.put, b"")
        with patch(
            "windows_tui.subprocess.Popen",
            side_effect=[nullcontext(self.console), nullcontext(restart)],
        ) as launch:
            tui.exercise("bridge", "client", self.home, env, True)
        first, second = launch.call_args_list
        self.assertEqual(first.args[0], ["bridge", "client", "--terminate-on-eof"])
        self.assertEqual(second.args[0], ["bridge", "client"])
        for call in (first, second):
            self.assertIs(call.kwargs["env"], env)
            self.assertEqual(call.kwargs["cwd"], self.home)
        self.console.close.assert_called_once()
        restart.close.assert_not_called()
        self.assertEqual(
            (self.home / "restart.txt").read_bytes().strip(), b"restart_ok"
        )

    def test_unexpected_status_prevents_restart(self, _):
        for code in (0, 1, 124, 125):
            with self.subTest(code=code), tempfile.TemporaryDirectory() as work:
                console = Console(Path(work))
                console.wait.return_value = code
                with patch(
                    "windows_tui.subprocess.Popen", return_value=nullcontext(console)
                ) as launch:
                    with self.assertRaisesRegex(RuntimeError, "forced TUI exit status"):
                        tui.exercise("bridge", "client", console.home, {}, True)
                    launch.assert_called_once()

    def test_restart_requires_new_effect(self, _):
        (self.home / "probe.txt").write_bytes(b"conpty_ok")
        self.console.restart = True
        self.console.silent = True
        with self.assertRaises(FileNotFoundError):
            tui.drive(self.console, self.home, restart=True)


if __name__ == "__main__":
    unittest.main()
