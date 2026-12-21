"""Identify the pair of binaries tested before packaging and compare them again at staging."""

import argparse
import hashlib
import json
import struct
from pathlib import Path

TARGETS = {
    "ownterm-linux-x86_64": ("ELF", 62),
    "ownterm-linux-arm64": ("ELF", 183),
    "ownterm-macos-x86_64": ("Mach-O", 0x01000007),
    "ownterm-macos-arm64": ("Mach-O", 0x0100000C),
    "ownterm-windows-x86_64": ("PE", 0x8664),
}


WINDOWS_RUNTIME = {
    **{
        name: f"app/assets/windows/x64/{name}"
        for name in (
            "conpty.dll",
            "dxcompiler.dll",
            "dxil.dll",
            "msvcp140.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        )
    },
    "x64/OpenConsole.exe": "app/assets/windows/x64/OpenConsole.exe",
    "pwsh.ps1": "app/assets/bundled/bootstrap/pwsh.ps1",
    "LICENSE-WINDOWS-TERMINAL": "app/assets/windows/LICENSE-WINDOWS-TERMINAL",
    "LICENSE-DXC": "app/assets/windows/LICENSE-DXC",
}


def identify(stream):
    header = stream.read(64)
    if len(header) != 64:
        raise ValueError("truncated executable")
    if header.startswith(b"\x7fELF\x02\x01"):
        return "ELF", struct.unpack_from("<H", header, 18)[0]
    if header.startswith(b"\xcf\xfa\xed\xfe"):
        return "Mach-O", struct.unpack_from("<I", header, 4)[0]
    if header.startswith(b"MZ"):
        stream.seek(struct.unpack_from("<I", header, 60)[0])
        signature = stream.read(26)
        if (
            len(signature) == 26
            and signature.startswith(b"PE\0\0")
            and signature[24:] == b"\x0b\x02"
        ):
            return "PE", struct.unpack_from("<H", signature, 4)[0]
    raise ValueError("unsupported executable format")


def inventory(root, artifact, revision):
    target = TARGETS[artifact]
    suffix = ".exe" if target[0] == "PE" else ""
    files = {}
    clients = ("ownterm" + suffix, "ownterm-tui" + suffix)
    names = [*clients, *WINDOWS_RUNTIME] if suffix else clients
    for name in names:
        path = root / name
        if (
            path.parent.is_symlink()
            or path.is_symlink()
            or not path.is_file()
            or not path.stat().st_size
        ):
            raise ValueError(f"missing regular file {name}")
        with path.open("rb") as stream:
            if name in clients or name.endswith((".dll", ".exe")):
                if identify(stream) != target:
                    raise ValueError(
                        f"{name} has the wrong architecture for {artifact}"
                    )
                stream.seek(0)
            digest = hashlib.sha256()
            while chunk := stream.read(1024 * 1024):
                digest.update(chunk)
            files[name] = digest.hexdigest()
    if files[clients[0]] == files[clients[1]]:
        raise ValueError("GUI and TUI are identical")
    return {"artifact": artifact, "revision": revision, "sha256": files}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("artifact", choices=TARGETS)
    parser.add_argument("revision")
    parser.add_argument("--check", type=Path)
    args = parser.parse_args()
    measured = inventory(args.root, args.artifact, args.revision)
    if args.check and measured != json.loads(args.check.read_text()):
        raise SystemExit("Candidate binaries differ from the audited pair")
    print(json.dumps(measured, sort_keys=True))


if __name__ == "__main__":
    main()
