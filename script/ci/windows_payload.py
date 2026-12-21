"""Stage runtime files from the same revision as the clients and verify the portable ZIP."""

import argparse
import hashlib
import shutil
import stat
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

from release_clients import TARGETS, WINDOWS_RUNTIME, identify, inventory

TARGET = "ownterm-windows-x86_64"
NOTICES = {"README.md", "LICENSE-AGPL", "LICENSE-MIT", "THIRD_PARTY_LICENSES.txt"}
CONTENTS = {"ownterm.exe", "ownterm-tui.exe", *WINDOWS_RUNTIME, *NOTICES}


def stage(source, root):
    root.mkdir(exist_ok=False)
    for name, relative in WINDOWS_RUNTIME.items():
        path = source / relative
        if not path.is_file() or path.resolve() != source.resolve() / relative:
            raise ValueError(f"Missing regular runtime file {relative}")
        if not path.stat().st_size:
            raise ValueError(f"Empty runtime file {relative}")
        if name.endswith((".exe", ".dll")):
            with path.open("rb") as stream:
                if identify(stream) != TARGETS[TARGET]:
                    raise ValueError(f"Wrong architecture for {relative}")
        dest = root / name
        dest.parent.mkdir(exist_ok=True)
        shutil.copyfile(path, dest)


def check(archive, expected=None):
    with ZipFile(archive) as payload:
        if sorted(payload.namelist()) != sorted(CONTENTS):
            raise ValueError("Unexpected entries or missing files in portable ZIP")
        for item in payload.infolist():
            name = item.filename
            kind = stat.S_IFMT(item.external_attr >> 16)
            if not item.file_size or kind not in (0, stat.S_IFREG):
                raise ValueError(f"Missing content or non-file: {name}")
            with payload.open(item) as stream:
                if name.endswith((".exe", ".dll")):
                    if identify(stream) != TARGETS[TARGET]:
                        raise ValueError(f"Expected x64 PE: {name}")
                    stream.seek(0)
                digest = hashlib.sha256()
                while chunk := stream.read(1024 * 1024):
                    digest.update(chunk)
                if expected is not None and digest.hexdigest() != expected[name]:
                    raise ValueError(f"ZIP bytes differ from staging: {name}")


def package(root, archive):
    expected = inventory(root, TARGET, "staging")["sha256"]
    for name in NOTICES:
        path = root / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Missing regular notice: {name}")
        expected[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    with ZipFile(archive, "x", ZIP_DEFLATED) as payload:
        for name in sorted(CONTENTS):
            payload.write(root / name, name)
    check(archive, expected)


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="action", required=True)
    copy = commands.add_parser("stage")
    copy.add_argument("source", type=Path)
    copy.add_argument("root", type=Path)
    build = commands.add_parser("package")
    build.add_argument("root", type=Path)
    build.add_argument("archive", type=Path)
    verify = commands.add_parser("check")
    verify.add_argument("archive", type=Path)
    args = parser.parse_args()
    if args.action == "stage":
        stage(args.source, args.root)
    elif args.action == "package":
        package(args.root, args.archive)
    else:
        check(args.archive)


if __name__ == "__main__":
    main()
