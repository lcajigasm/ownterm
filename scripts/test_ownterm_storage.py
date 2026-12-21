import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from ownterm_storage import audit, link


class StorageAudit(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()

    def fixture(self, relative, size=7):
        path = self.home / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"x" * size)
        return path

    def test_linux_roots_and_age_without_payload_access(self):
        db = self.fixture("override/ownterm/warp.sqlite", 19)
        self.fixture("override/ownterm/warp.sqlite-wal", 13)
        self.fixture("override/ownterm/warp.sqlite-shm", 3)
        self.fixture("override/owntermtui/tui/warp.sqlite.pre-migration", 23)
        self.fixture(".ownterm/trusted-rules/SENSITIVE-NAME")
        self.fixture(".ownterm/session-models/SENSITIVE-NAME")
        self.fixture(".ownterm/remote-server/identity/data/warp.sqlite", 11)
        self.fixture(".warp-dev/remote-server/identity/data/warp.sqlite")
        self.fixture(".bash_history")
        self.fixture(".local/state/ownterm/warp.sqlite")
        os.utime(db, (100, 100))
        original_open = os.open

        def directories_only(*args, **kwargs):
            self.assertTrue(args[1] & os.O_DIRECTORY)
            self.assertTrue(args[1] & os.O_NOFOLLOW)
            return original_open(*args, **kwargs)

        with (
            patch("builtins.open", side_effect=AssertionError("read payload")),
            patch("io.open", side_effect=AssertionError("read payload")),
            patch("os.open", side_effect=directories_only),
        ):
            data = audit(
                self.home, "linux", {"state": self.home / "override"}, 1, now=100000
            )
        self.assertEqual(data["total_bytes"], 83)
        self.assertEqual(data["groups"]["gui/database"]["older_bytes"], 19)
        self.assertEqual(data["groups"]["gui/database-sidecars"]["bytes"], 16)
        self.assertEqual(data["groups"]["tui/migration-backup"]["bytes"], 23)
        self.assertEqual(data["groups"]["shared/database"]["bytes"], 11)
        self.assertNotIn("SENSITIVE-NAME", json.dumps(data))
        self.assertNotIn(str(self.home), json.dumps(data))

    def test_macos_shared_logs_and_app_group(self):
        self.fixture("Library/Logs/another-tool.log")
        self.fixture("Library/Logs/ownterm.log.old.2.in_session.1")
        self.fixture("Library/Logs/warp-cli/ownterm-tui.log")
        self.fixture("Library/Logs/ownterm-20260101-000000.zip")
        self.fixture("Library/Logs/ownterm.log.secret")
        self.fixture("Library/Application Support/dev.ownterm.OwnTerm/warp.sqlite")
        self.fixture(
            "Library/Group Containers/2BBY89MBSN.dev.warp/Library/Application Support/dev.ownterm.OwnTermTui/tui/warp.sqlite"
        )
        self.fixture(".ownterm_cli/.mcp.json")
        data = audit(self.home, "macos", {}, 30)
        self.assertEqual(data["groups"]["shared/logs"]["files"], 2)
        self.assertEqual(data["groups"]["shared/log-exports"]["files"], 1)
        self.assertEqual(data["groups"]["tui/database"]["files"], 1)
        self.assertEqual(data["total_bytes"], 42)

    def test_windows_reparse_points_are_links(self):
        info = SimpleNamespace(
            st_mode=stat.S_IFDIR, st_file_attributes=stat.FILE_ATTRIBUTE_REPARSE_POINT
        )
        self.assertTrue(link(info))

    def test_windows_roots_and_cli(self):
        self.fixture("AppData/Local/ownterm/OwnTerm/data/warp.sqlite")
        self.fixture("AppData/Local/ownterm/OwnTermTui/data/tui/warp.sqlite-wal")
        self.fixture("AppData/Local/ownterm/OwnTermTui/config/cli/settings.toml")
        self.fixture("AppData/Roaming/ownterm/OwnTerm/data/themes/test.yaml")
        self.fixture(
            "AppData/Roaming/Microsoft/Windows/PowerShell/PSReadLine/ConsoleHost_history.txt"
        )
        result = subprocess.run(
            [
                sys.executable,
                "-I",
                "-B",
                str(Path(__file__).with_name("ownterm_storage.py")),
                "--home",
                str(self.home),
                "--platform",
                "windows",
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        data = json.loads(result.stdout)
        self.assertEqual(data["total_bytes"], 28)
        self.assertEqual(data["groups"]["gui/themes"]["files"], 1)
        self.assertEqual(data["groups"]["tui/settings"]["files"], 1)
        self.assertNotIn(str(self.home), result.stdout)

    @unittest.skipIf(os.name == "nt", "requires POSIX links and FIFO")
    def test_skips_links_ancestor_redirects_special_files_and_duplicates(self):
        outside = self.fixture("other/ownterm/warp.sqlite", 99)
        (self.home / ".config").symlink_to(outside.parent.parent)
        item = self.fixture(".ownterm/workflows/private", 17)
        (item.parent / "dir").symlink_to(outside.parent)
        (item.parent / "secret").symlink_to(outside)
        os.mkfifo(item.parent / "stream")
        os.link(item, item.parent / "double")
        data = audit(self.home, "linux", {}, 30)
        self.assertEqual(data["total_bytes"], 17)
        self.assertEqual(
            data["skipped"], {"link": 2, "duplicate": 1, "unavailable": 2, "special": 1}
        )

    def test_limits_and_parent_traversal(self):
        self.fixture(".ownterm/rules.md")
        self.fixture(".ownterm/other")
        self.assertIn(
            "limit", audit(self.home, "linux", {}, 30, max_entries=1)["skipped"]
        )
        with self.assertRaises(ValueError):
            audit(self.home / "..", "linux", {}, 30)
        with self.assertRaises(ValueError):
            audit(Path("relative"), "linux", {}, 30)


if __name__ == "__main__":
    unittest.main()
