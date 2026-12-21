"""Check OS menus, block actions and the command palette with disposable macOS settings."""

import argparse
import sys
from pathlib import Path

from gui_shell_matrix import run

if __name__ == "__main__":
    if sys.platform != "darwin":
        raise RuntimeError("Requires macOS with a real display and sandbox-exec")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--capture", type=Path)
    args = parser.parse_args()
    for legacy in (False, True):
        result = run(
            args.binary.resolve(strict=True),
            Path("/bin/zsh"),
            "test_ownterm_oss_menus",
            palette_capture=None if legacy else args.capture,
            legacy_menu=legacy,
        )
        print({"profile": "legacy" if legacy else "clean", **result}, flush=True)
        if result["status"] != "passed":
            sys.exit(1)
