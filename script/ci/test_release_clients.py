"""Portable format, architecture and candidate identity regression tests."""

import io
import json
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

from release_clients import TARGETS, WINDOWS_RUNTIME, identify, inventory
from windows_payload import CONTENTS, NOTICES, TARGET, check, package, stage


def executable(fmt, machine):
    data = bytearray(128)
    if fmt == "ELF":
        data[:6] = b"\x7fELF\x02\x01"
        struct.pack_into("<H", data, 18, machine)
    elif fmt == "Mach-O":
        struct.pack_into("<II", data, 0, 0xFEEDFACF, machine)
    elif fmt == "PE":
        data[:2] = b"MZ"
        struct.pack_into("<I", data, 60, 64)
        struct.pack_into("<4sH", data, 64, b"PE\0\0", machine)
        struct.pack_into("<H", data, 88, 0x020B)
    return bytes(data)


class ReleaseClients(unittest.TestCase):
    def test_all_architectures(self):
        for target in TARGETS.values():
            with self.subTest(target=target):
                self.assertEqual(identify(io.BytesIO(executable(*target))), target)

    def test_rejects_truncated_headers_and_32_bit_formats(self):
        for data in (
            b"",
            bytes(90),
            executable("PE", 0x8664)[:89],
            executable("PE", 0x8664)[:88] + b"\x0b\x01",
            executable("ELF", 62).replace(b"ELF\x02", b"ELF\x01"),
        ):
            with self.assertRaises(ValueError):
                identify(io.BytesIO(data))

    def test_both_executables_required_and_distinct(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            artifact = "ownterm-windows-x86_64"
            (root / "ownterm.exe").write_bytes(executable("PE", 0x8664))
            for invalid in (None, executable("PE", 0x8664), executable("ELF", 62)):
                if invalid:
                    (root / "ownterm-tui.exe").write_bytes(invalid)
                with self.assertRaises(ValueError):
                    inventory(root, artifact, "revision")

    def test_windows_runtime_matches_source_and_nested_portable_zip(self):
        with tempfile.TemporaryDirectory() as work:
            source = Path(work) / "source"
            root = Path(work) / "portable release"
            header = executable(*TARGETS[TARGET])
            for relative in WINDOWS_RUNTIME.values():
                path = source / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(header + relative.encode())
            stage(source, root)
            for name in NOTICES:
                (root / name).write_bytes(name.encode())
            for name in ("ownterm.exe", "ownterm-tui.exe"):
                (root / name).write_bytes(header + name.encode())
            measured = inventory(root, TARGET, "revision")
            self.assertEqual(set(measured["sha256"]), CONTENTS - NOTICES)
            archive = Path(work) / "ownterm-windows-x86_64.zip"
            package(root, archive)
            with ZipFile(archive) as payload:
                self.assertEqual(set(payload.namelist()), CONTENTS)
                for name, relative in WINDOWS_RUNTIME.items():
                    self.assertEqual(
                        payload.read(name), (source / relative).read_bytes()
                    )
            with ZipFile(archive, "a") as payload:
                payload.writestr("other.exe", header)
            with self.assertRaises(ValueError):
                check(archive)
            (root / "pwsh.ps1").write_bytes(b"edited")
            self.assertNotEqual(measured, inventory(root, TARGET, "revision"))
            dll = root / "conpty.dll"
            for replacement in (b"", executable("PE", 0xAA64)):
                dll.write_bytes(replacement)
                with self.assertRaises(ValueError):
                    inventory(root, TARGET, "revision")
            dll.unlink()
            with self.assertRaises(ValueError):
                inventory(root, TARGET, "revision")

    def test_windows_nested_runtime_cannot_escape_staging(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            for name in ("ownterm.exe", "ownterm-tui.exe", *WINDOWS_RUNTIME):
                if "/" not in name:
                    (root / name).write_bytes(
                        executable(*TARGETS[TARGET]) + name.encode()
                    )
            (root / "OpenConsole.exe").write_bytes(executable(*TARGETS[TARGET]))
            (root / "x64").symlink_to(root, target_is_directory=True)
            with self.assertRaises(ValueError):
                inventory(root, TARGET, "revision")

    def test_staged_bytes_and_source_match_audited_pair(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            header = executable("Mach-O", 0x0100000C)
            for name in ("ownterm", "ownterm-tui"):
                (root / name).write_bytes(header + name.encode())
            cmd = [
                sys.executable,
                str(Path(__file__).with_name("release_clients.py")),
                work,
                "ownterm-macos-arm64",
            ]
            report = root / "report.json"
            report.write_bytes(subprocess.check_output([*cmd, "revision"]))
            self.assertEqual(len(json.loads(report.read_bytes())["sha256"]), 2)
            for revision, expected in (("revision", 0), ("other", 1), ("revision", 1)):
                if expected and revision == "revision":
                    (root / "ownterm").write_bytes(header + b"changed")
                result = subprocess.run(
                    [*cmd, revision, "--check", str(report)],
                    capture_output=True,
                    check=False,
                )
                self.assertEqual(result.returncode, expected)
                if expected:
                    self.assertIn(b"differ", result.stderr)


if __name__ == "__main__":
    unittest.main()
