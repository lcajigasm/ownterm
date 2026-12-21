import ctypes
import errno
import plistlib
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from macos_package import (
    CLIENTS,
    NOTICES,
    native_arch,
    slice_uuid,
    verify_bundle,
    verify_tarball,
)


class PackageTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        root = Path(work.name)
        self.stage = root / "stage"
        self.stage.mkdir()
        self.install = root / "installed"
        self.install.mkdir()
        self.archive = root / "clients.tar.gz"
        for name in CLIENTS | NOTICES | {"README.md"}:
            file = self.stage / name
            file.write_text(name)
            if name in CLIENTS:
                file.chmod(0o755)
        self.app = root / "OwnTerm.app"
        self.contents = self.app / "Contents"
        self.resources = self.contents / "Resources"
        self.resources.mkdir(parents=True)
        for name in NOTICES:
            (self.resources / name).write_text(name)
        (self.resources / "AppIcon.icns").write_bytes(
            b"icns" + (24).to_bytes(4, "big") + bytes(16)
        )
        binary = self.contents / "MacOS/ownterm"
        binary.parent.mkdir()
        binary.write_bytes(b"gui")
        binary.chmod(0o755)
        (self.contents / "Info.plist").write_bytes(
            plistlib.dumps(
                {
                    "CFBundleExecutable": "ownterm",
                    "CFBundleIdentifier": "dev.ownterm.OwnTerm",
                    "CFBundleName": "OwnTerm",
                    "CFBundleShortVersionString": "1.2.3",
                    "CFBundleVersion": "1.2.3",
                    "CFBundleIconFile": "AppIcon",
                    "CFBundlePackageType": "APPL",
                }
            )
        )

    def pack(self, extra=None):
        with tarfile.open(self.archive, "w:gz") as archive:
            archive.add(self.stage, arcname=".")
            if extra:
                archive.add(self.stage / "ownterm", arcname=extra)

    @patch("macos_package.subprocess.check_output")
    def test_slice_identity_selects_exactly_one_architecture(self, output):
        identity = "69e21542-83fa-4a56-9c17-bb9efc031215"
        output.return_value = f"UUID: {identity} (arm64) /tmp/test build\n"
        self.assertEqual(str(slice_uuid(self.app, "arm64")), identity)
        with self.assertRaises(ValueError):
            slice_uuid(self.app, "x86_64")
        output.return_value *= 2
        with self.assertRaises(ValueError):
            slice_uuid(self.app, "arm64")

    @patch("macos_package.platform.machine", return_value="x86_64")
    @patch("macos_package.ctypes.CDLL")
    def test_translated_interpreter_is_not_native_intel(self, library, _machine):
        def translated(key, value, *_):
            self.assertEqual(key, b"sysctl.proc_translated")
            ctypes.cast(value, ctypes.POINTER(ctypes.c_int))[0] = 1
            return 0

        library.return_value.sysctlbyname.side_effect = translated
        with self.assertRaisesRegex(ValueError, "Rosetta"):
            native_arch()

    @patch("macos_package.platform.machine", return_value="x86_64")
    @patch("macos_package.ctypes.CDLL")
    def test_absent_translation_flag_and_unexpected_failure(self, library, _machine):
        library.return_value.sysctlbyname.return_value = -1
        with patch("ctypes.get_errno", return_value=errno.ENOENT):
            self.assertEqual(native_arch(), "x86_64")
        with (
            patch("ctypes.get_errno", return_value=errno.EPERM),
            self.assertRaises(OSError),
        ):
            native_arch()

    def test_both_clients_and_notices(self):
        self.pack()
        verify_tarball(self.archive, self.stage, self.install)
        verify_bundle(self.app, "1.2.3", self.stage)
        self.assertTrue((self.install / "ownterm-tui").stat().st_mode & 0o111)

    def test_missing_or_changed_client(self):
        self.pack()
        (self.stage / "ownterm-tui").write_text("different!!")
        with self.assertRaises(ValueError):
            verify_tarball(self.archive, self.stage, self.install)

    def test_duplicate(self):
        self.pack("ownterm")
        with self.assertRaises(ValueError):
            verify_tarball(self.archive, self.stage, self.install)

    def test_no_traversal(self):
        self.pack("../outside")
        with self.assertRaises(ValueError):
            verify_tarball(self.archive, self.stage, self.install)
        self.assertFalse((self.install.parent / "outside").exists())

    def test_bundle_version_notices_and_icon(self):
        with self.assertRaises(ValueError):
            verify_bundle(self.app, "1.2.4", self.stage)
        (self.resources / "LICENSE-MIT").write_text("wrong")
        with self.assertRaises(ValueError):
            verify_bundle(self.app, "1.2.3", self.stage)
        (self.resources / "LICENSE-MIT").write_text("LICENSE-MIT")
        (self.resources / "AppIcon.icns").write_bytes(b"icns")
        with self.assertRaises(ValueError):
            verify_bundle(self.app, "1.2.3", self.stage)


if __name__ == "__main__":
    unittest.main()
