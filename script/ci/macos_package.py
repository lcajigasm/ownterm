"""Verify an OwnTerm DMG and its companion tarball. Execute only trusted, locally verified builds."""

import argparse
import ctypes
import errno
import hashlib
import json
import platform
import plistlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import uuid
from pathlib import Path

CLIENTS = {"ownterm", "ownterm-tui"}
NOTICES = {"LICENSE-AGPL", "LICENSE-MIT", "THIRD_PARTY_LICENSES.txt"}
ROOT = Path(__file__).resolve().parents[2]


def digest(path):
    with path.open("rb") as stream:
        checksum = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(block)
        return checksum.hexdigest()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def verify_bundle(app, version, notices):
    contents = app / "Contents"
    resources = contents / "Resources"
    require(
        not app.is_symlink() and not any(p.is_symlink() for p in app.rglob("*")),
        "Unexpected link in bundle",
    )
    with (contents / "Info.plist").open("rb") as stream:
        info = plistlib.load(stream)
    for key, value in {
        "CFBundleExecutable": "ownterm",
        "CFBundleIdentifier": "dev.ownterm.OwnTerm",
        "CFBundleName": "OwnTerm",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "CFBundleIconFile": "AppIcon",
        "CFBundlePackageType": "APPL",
    }.items():
        require(info.get(key) == value, f"Unexpected {key}")
    icon = resources / "AppIcon.icns"
    with icon.open("rb") as stream:
        require(stream.read(4) == b"icns", "Invalid icon")
        size = int.from_bytes(stream.read(4), "big")
        require(size == icon.stat().st_size and size > 16, "Truncated icon")
    for name in NOTICES:
        require(
            digest(resources / name) == digest(notices / name), f"Mismatched {name}"
        )
    binary = contents / "MacOS/ownterm"
    require(
        binary.is_file() and binary.stat().st_mode & 0o111, "Missing app executable"
    )
    return binary


def verify_tarball(archive, stage, install):
    expected = CLIENTS | NOTICES | {"README.md"}
    seen = set()
    with tarfile.open(archive, "r:gz") as tar:
        for entry in tar:
            if entry.isdir() and entry.name in {".", "./"}:
                continue
            name = entry.name.removeprefix("./")
            require(
                name in expected and name not in seen and entry.isfile(),
                f"Unexpected archive member {name}",
            )
            seen.add(name)
            source = stage / name
            require(
                entry.size == source.stat().st_size and entry.size > 0,
                f"Wrong size for {name}",
            )
            if name in CLIENTS:
                require(entry.mode & 0o111, f"Missing executable permission for {name}")
            target = install / name
            with tar.extractfile(entry) as stream, target.open("xb") as output:
                shutil.copyfileobj(stream, output)
            require(digest(target) == digest(source), f"Archive changed {name}")
            if name in CLIENTS:
                target.chmod(0o755)
    require(seen == expected, f"Missing files {expected - seen}")


def run(*args):
    subprocess.run(args, check=True, timeout=240)


def native_arch():
    # A translated Python reports x86_64 on Apple Silicon. In that case the
    # universal bundle and the thin CLI may even exercise different slices.
    arch = platform.machine()
    if arch != "x86_64":
        return arch
    translated = ctypes.c_int()
    size = ctypes.c_size_t(ctypes.sizeof(translated))
    status = ctypes.CDLL(None, use_errno=True).sysctlbyname(
        b"sysctl.proc_translated", ctypes.byref(translated), ctypes.byref(size), None, 0
    )
    if status != 0:
        error = ctypes.get_errno()
        if error != errno.ENOENT:
            raise OSError(error, "Cannot establish native execution")
    require(translated.value == 0, "Rerun the package audit without Rosetta")
    return arch


def slice_uuid(binary, arch):
    # Re-signing the universal app changes its byte digest, but preserves LC_UUID.
    output = subprocess.check_output(
        ["xcrun", "dwarfdump", "--uuid", binary], text=True, timeout=30
    )
    matches = []
    for line in output.splitlines():
        fields = line.split(maxsplit=3)
        if len(fields) >= 3 and fields[0] == "UUID:" and fields[2] == f"({arch})":
            matches.append(uuid.UUID(fields[1]))
    require(len(matches) == 1, f"Missing or ambiguous Mach-O UUID for {arch}")
    return matches[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--stage", type=Path, required=True)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--arch", choices=("arm64", "x86_64"), required=True)
    parser.add_argument(
        "--run-offline",
        action="store_true",
        help="Run the installed GUI and both tarball clients on an isolated test host",
    )
    args = parser.parse_args()
    require(sys.platform == "darwin", "Requires macOS")
    with tempfile.TemporaryDirectory() as work:
        root = Path(work).resolve()
        mount = root / "volume"
        clients = root / "cli"
        clients.mkdir()
        mount.mkdir()
        verify_tarball(args.archive, args.stage, clients)
        app = root / "OwnTerm.app"
        run("hdiutil", "verify", args.image)
        run(
            "hdiutil",
            "attach",
            "-nobrowse",
            "-readonly",
            "-mountpoint",
            mount,
            args.image,
        )
        try:
            require(
                (mount / "Applications").readlink() == Path("/Applications"),
                "Missing Applications shortcut",
            )
            run("ditto", mount / "OwnTerm.app", app)
        finally:
            run("hdiutil", "detach", mount)
        gui = verify_bundle(app, args.version, args.stage)
        for binary in (gui, clients / "ownterm", clients / "ownterm-tui"):
            run("lipo", binary, "-verify_arch", args.arch)
        if args.image.name == "ownterm-macos-universal.dmg":
            run("lipo", gui, "-verify_arch", "arm64", "x86_64")
        build_id = slice_uuid(gui, args.arch)
        require(
            build_id == slice_uuid(clients / "ownterm", args.arch),
            "DMG and archive contain different GUI builds",
        )
        if args.run_offline:
            require(native_arch() == args.arch, "Native host architecture required")
            probe = ROOT / "scripts/macos_oss_audit.py"
            run(
                sys.executable,
                "-I",
                "-B",
                probe,
                "--gui",
                gui,
                "--tui",
                clients / "ownterm-tui",
                "--catalog",
                clients / "ownterm-tui",
                "--case",
                "empty",
                "--case",
                "legacy",
                "--case",
                "database",
                "--case",
                "quit",
            )
            run(
                sys.executable,
                "-I",
                "-B",
                probe,
                "--gui",
                clients / "ownterm",
                "--case",
                "empty",
                "--case",
                "quit",
            )
        print(
            json.dumps(
                {
                    "arch": args.arch,
                    "gui_uuid": str(build_id),
                    "version": args.version,
                    "offline": args.run_offline,
                    "native_host": args.arch if args.run_offline else None,
                    "macos_version": platform.mac_ver()[0],
                    "sha256": {p.name: digest(p) for p in (args.image, args.archive)},
                }
            )
        )


if __name__ == "__main__":
    main()
