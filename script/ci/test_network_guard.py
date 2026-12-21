import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from network_guard import check_trace, require_executions
from offline_sessions import (
    CANARY,
    STARTUP_CASES,
    profile,
    require_settings_read,
    verify_files,
)


class StartupProfileTests(unittest.TestCase):
    @patch.dict("os.environ", {"OPENAI_API_KEY": "host", "WARP_API_KEY": "host"})
    def test_isolated_profiles(self):
        for case in (*STARTUP_CASES, "abort"):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as work:
                home = Path(work)
                env = profile(home, case)
                self.assertEqual(env["HOME"], work)
                self.assertNotIn("host", env.values())
                self.assertNotIn("OPENAI_API_KEY", env)
                for key, expected in (
                    ("WARP_API_KEY", "inherited"),
                    ("WARP_CLOUD_AGENT_OTLP_TOKEN", "expired"),
                    ("SERVER_ROOT_URL", "unreachable"),
                ):
                    self.assertEqual(key in env, case in (expected, "abort"))
                self.assertEqual(
                    (home / ".warp/settings.toml").exists(), case in ("legacy", "abort")
                )
                for relative in (
                    "ownterm/settings.toml",
                    "owntermtui/cli/settings.toml",
                ):
                    path = Path(env["XDG_CONFIG_HOME"]) / relative
                    self.assertEqual(path.exists(), case in ("legacy", "abort"))
                    if path.exists():
                        self.assertIn("telemetry_enabled = true", path.read_text())
                verify_files(home)

    @unittest.skipUnless(sys.platform == "linux", "inotify is Linux-specific")
    def test_probe_requires_content_access_on_the_right_file(self):
        with tempfile.TemporaryDirectory() as work:
            home = Path(work)
            profile(home, "legacy")
            gui = home / ".config/ownterm/settings.toml"
            tui = home / ".config/owntermtui/cli/settings.toml"
            with require_settings_read(gui):
                gui.read_bytes()
            with (
                self.assertRaisesRegex(RuntimeError, "No legacy settings read"),
                require_settings_read(gui),
            ):
                gui.stat()
                tui.read_bytes()

    def test_detects_persisted_key_across_chunk_boundary(self):
        with tempfile.TemporaryDirectory() as work:
            home = Path(work)
            (home / "data.db").write_bytes(b"x" * (1024 * 1024 - 1) + CANARY.encode())
            with self.assertRaisesRegex(RuntimeError, "credential persisted"):
                verify_files(home)


class NetworkTraceTests(unittest.TestCase):
    def test_denies_even_failed_attempts_and_datagrams(self):
        for call in ("connect", "sendto", "sendmsg", "sendmmsg"):
            with self.subTest(call=call), self.assertRaises(RuntimeError):
                check_trace(
                    f"123 {call}(3, {{sa_family=AF_INET, sin_port=htons(53), "
                    'sin_addr=inet_addr("192.0.2.1")}, 16) = -1 ENETUNREACH'
                )

    def test_denies_resumed_and_mixed_datagrams(self):
        local = (
            'sa_family=AF_INET, sin_port=htons(8452), sin_addr=inet_addr("127.0.0.1")'
        )
        remote = local.replace("127.0.0.1", "192.0.2.1")
        with self.assertRaises(RuntimeError):
            check_trace(
                f"12 <... sendmmsg resumed>[{{{local}}}, {{{remote}}}], 2, 0) = 2", 8452
            )

    def test_requires_both_successful_client_launches(self):
        tui = '12 execve("./tui", [...], 0x0) = 0'
        gui = '13 execve("./gui", [...], 0x0) = 0'
        for trace in ("", tui, gui, tui + "\n" + gui.replace("= 0", "= -1 ENOENT")):
            with self.subTest(trace=trace), self.assertRaises(RuntimeError):
                require_executions(trace, ["./tui", "./gui"])
        require_executions(tui + "\n" + gui, ["./tui", "./gui"])

    def test_restart_requires_a_new_process(self):
        first = '12 execve("/tui", [...], 0x0) = 0\n'
        with self.assertRaises(RuntimeError):
            require_executions(first * 2, ["/tui"], 2)
        require_executions(first + first.replace("12 ", "13 "), ["/tui"], 2)

    def test_resumed_execve_must_match_process(self):
        trace = (
            '12 execve("/gui", [...], 0x0 <unfinished ...>\n'
            '13 execve("/tui", [...], 0x0) = 0\n'
            "12 <... execve resumed>) = 0"
        )
        require_executions(trace, ["/tui", "/gui"])
        with self.assertRaises(RuntimeError):
            require_executions(trace.replace("12 <...", "14 <..."), ["/tui", "/gui"])

    def test_denies_ipv6(self):
        with self.assertRaises(RuntimeError):
            check_trace(
                "connect(4, {sa_family=AF_INET6, sin6_port=htons(443), "
                'inet_pton(AF_INET6, "::1", &sin6_addr)}, 28) = 0'
            )

    def test_only_exact_loopback_catalog_is_allowed(self):
        call = (
            "connect(5, {sa_family=AF_INET, sin_port=htons(8452), "
            'sin_addr=inet_addr("127.0.0.1")}, 16) = 0'
        )
        check_trace(call, 8452)
        for port in (None, 8453):
            with self.subTest(port=port), self.assertRaises(RuntimeError):
                check_trace(call, port)
        with self.assertRaises(RuntimeError):
            check_trace(call.replace("127.0.0.1", "192.0.2.1"), 8452)

    def test_allows_unix_sockets(self):
        check_trace('connect(3, {sa_family=AF_UNIX, sun_path="/tmp/socket"}, 14) = 0')


if __name__ == "__main__":
    unittest.main()
