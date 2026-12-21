"""Portable checks for the Windows GUI test. Never launch a real process."""

import os
import socket
import subprocess
import tempfile
import unittest
from contextlib import nullcontext
from pathlib import Path
from unittest.mock import Mock, patch

import windows_gui as gui
from windows_profile import observe_endpoints

HOSTED = {
    "GITHUB_ACTIONS": "true",
    "RUNNER_OS": "Windows",
    "RUNNER_ENVIRONMENT": "github-hosted",
}
BOOT = b"INFO Shell is bootstrapped with session_id 123\r\n"


class WindowsGui(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.local = self.root / "Local"
        self.roaming = self.root / "Roaming"
        self.log = self.root / "ownterm.log"
        self.binary = self.root / "ownterm.exe"
        self.binary.touch()
        self.env = {"WARP_SHELL_PATH": str(self.root / "pwsh.exe")}

    def fresh(self, app_name="OwnTerm", env=HOSTED):
        with (
            patch("windows_profile.sys.platform", "win32"),
            patch.dict(os.environ, env, clear=True),
            patch(
                "windows_profile.known_folder", side_effect=[self.local, self.roaming]
            ),
        ):
            return gui.require_fresh_profile(app_name)

    def test_closed_connection_is_detected_even_without_payload(self):
        with (
            self.assertRaisesRegex(RuntimeError, "inherited service"),
            observe_endpoints() as port,
            socket.create_connection(("127.0.0.1", port), timeout=2),
        ):
            pass
        with observe_endpoints() as port:
            self.assertGreater(port, 0)

    def test_refuses_untrusted_runners_and_bad_names(self):
        for env in (
            {},
            HOSTED | {"RUNNER_ENVIRONMENT": "self-hosted"},
            HOSTED | {"GITHUB_ACTIONS": "false"},
            HOSTED | {"RUNNER_OS": "Linux"},
        ):
            with self.subTest(env=env), self.assertRaises(RuntimeError):
                self.fresh(env=env)
        with self.assertRaises(ValueError):
            self.fresh("..")

    def test_real_known_folder_must_be_fresh_for_each_app(self):
        for app in ("OwnTerm", "OwnTermTui"):
            self.assertEqual(self.fresh(app), self.local / "ownterm" / app / "data")
        for base, app in ((self.local, "OwnTerm"), (self.roaming, "OwnTermTui")):
            folder = base / "ownterm" / app
            folder.mkdir(parents=True)
            marker = folder / "existing"
            marker.write_bytes(b"untouched")
            with self.assertRaises(RuntimeError):
                self.fresh(app)
            self.assertEqual(marker.read_bytes(), b"untouched")

    @unittest.skipIf(os.name == "nt", "Creating a symlink can require elevated rights")
    def test_refuses_linked_parent_and_dangling_leaf(self):
        self.local.mkdir()
        (self.local / "ownterm").symlink_to(self.root, target_is_directory=True)
        with self.assertRaises(RuntimeError):
            self.fresh()
        (self.local / "ownterm").unlink()
        (self.local / "ownterm").mkdir()
        (self.local / "ownterm/OwnTerm").symlink_to(self.root / "missing")
        with self.assertRaises(RuntimeError):
            self.fresh()

    def test_needs_bootstrap_and_rejects_leaked_marker(self):
        self.assertFalse(gui.shell_ready(self.log))
        self.log.write_bytes(b"Starting direct shell process: pwsh.exe")
        self.assertFalse(gui.shell_ready(self.log))
        self.log.write_bytes(BOOT)
        self.assertTrue(gui.shell_ready(self.log))
        self.log.write_bytes(BOOT + gui.MARKER.encode())
        with self.assertRaises(RuntimeError):
            gui.shell_ready(self.log)

    @patch("windows_gui.subprocess.run")
    def test_probe_targets_only_fresh_live_process(self, run):
        process = Mock(pid=321)
        process.poll.return_value = 1
        with self.assertRaises(RuntimeError):
            gui.verify(process, self.binary, self.root, self.env, self.log)
        run.assert_not_called()
        self.log.write_bytes(BOOT)
        process.poll.return_value = None
        process.wait.return_value = 0
        run.return_value = subprocess.CompletedProcess([], 0, stdout=b"")
        with self.assertRaises(RuntimeError):
            gui.verify(process, self.binary, self.root, self.env, self.log)
        run.return_value.stdout = b"ownterm-window-closed\r\n"
        gui.verify(process, self.binary, self.root, self.env, self.log)
        args, kwargs = run.call_args
        self.assertEqual(args[0][0], self.env["WARP_SHELL_PATH"])
        self.assertIn("-NoProfile", args[0])
        self.assertEqual(kwargs["env"]["GUI_PID"], "321")
        self.assertEqual(kwargs["env"]["GUI_PATH"], str(self.binary))
        self.assertEqual(kwargs["stdin"], subprocess.DEVNULL)
        process.wait.return_value = 1
        with self.assertRaises(RuntimeError):
            gui.verify(process, self.binary, self.root, self.env, self.log)

    def test_restart_requires_new_bootstrap_and_checks_old_log_for_leaks(self):
        self.log.write_bytes(BOOT)
        previous = gui.bootstrap_records(self.log)
        self.log.write_bytes(BOOT + b"starting again\r\n")
        self.assertFalse(gui.shell_ready(self.log, previous))
        restart = BOOT.replace(b"123", b"456")
        for data in (BOOT + restart, restart):
            self.log.write_bytes(data)
            self.assertTrue(gui.shell_ready(self.log, previous))
        self.log.write_bytes(BOOT + gui.MARKER.encode() + restart)
        with self.assertRaises(RuntimeError):
            gui.shell_ready(self.log, previous)

    @patch("windows_gui.subprocess.run")
    def test_forced_exit_requires_both_probe_and_nonzero_child_status(self, run):
        process = Mock(pid=321)
        process.poll.return_value = None
        self.log.write_bytes(BOOT)
        args = process, self.binary, self.root, self.env, self.log
        run.return_value = subprocess.CompletedProcess(
            [], 0, stdout=b"ownterm-window-killed"
        )
        process.wait.return_value = 0
        with self.assertRaises(RuntimeError):
            gui.verify(*args, force=True)
        process.wait.return_value = 1
        gui.verify(*args, force=True)
        self.assertEqual(run.call_args.kwargs["env"]["GUI_STOP"], "force")
        run.return_value.stdout = b"ownterm-window-closed"
        with self.assertRaises(RuntimeError):
            gui.verify(*args, force=True)

    def test_recovery_keeps_profile_and_observer_across_forced_exit(self):
        inherited = self.env | {"WARP_API_KEY": gui.MARKER}
        with (
            patch("windows_gui.require_fresh_profile", return_value=self.local),
            patch(
                "windows_gui.profile",
                side_effect=[nullcontext(self.env), nullcontext(inherited)],
            ) as profile,
            patch("windows_gui.launch") as launch,
            patch("builtins.print"),
        ):
            gui.main(self.binary)
        self.assertEqual(
            [c.kwargs["inherited"] for c in profile.call_args_list], [False, True]
        )
        clean, killed, recovered = launch.call_args_list
        self.assertEqual(
            [c.kwargs["force"] for c in launch.call_args_list], [False, True, False]
        )
        self.assertEqual(clean.args[1], killed.args[1])
        self.assertEqual(killed.args, recovered.args)
        self.assertIs(killed.args[2], inherited)
        self.assertIs(recovered.args[2], inherited)

    def test_fallback_only_kills_the_owned_live_process_and_fails(self):
        with (
            patch("windows_gui.require_fresh_profile", return_value=self.local),
            patch(
                "windows_gui.profile",
                side_effect=lambda *a, **kw: nullcontext(self.env),
            ),
            patch("windows_gui.verify", side_effect=RuntimeError("probe failed")),
            patch("windows_gui.subprocess.Popen") as popen,
        ):
            process = popen.return_value.__enter__.return_value
            process.poll.return_value = None
            with self.assertRaisesRegex(RuntimeError, "probe failed"):
                gui.main(self.binary)
            process.kill.assert_called_once_with()
            process.wait.assert_called_once_with(timeout=10)
            process.reset_mock()
            process.poll.return_value = 0
            with self.assertRaisesRegex(RuntimeError, "probe failed"):
                gui.main(self.binary)
            process.kill.assert_not_called()


if __name__ == "__main__":
    unittest.main()
