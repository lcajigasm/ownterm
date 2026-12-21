"""Measure OwnTerm file metadata without opening payloads or reporting their paths."""

import argparse
import json
import os
import re
import stat
import sys
import time
from collections import Counter
from contextlib import contextmanager
from pathlib import Path

LOG = re.compile(
    r"ownterm(?:-tui)?(?:\.log(?:\.(?:recovery|old\.(?:temp|\d+)|in_session\.\d+))*|-\d{8}-\d{6}\.zip)"
)
KNOWN = {
    "warp.sqlite": "database",
    "warp.sqlite-wal": "database-sidecars",
    "warp.sqlite-shm": "database-sidecars",
    "warp.sqlite-journal": "database-sidecars",
    "warp.sqlite.pre-migration": "migration-backup",
    "provider.env": "provider",
    "user_preferences.json": "settings",
    "profile.pb": "profiling",
    "heap-profile.pb": "profiling",
    "dhat-heap.json": "profiling",
    "rudder_telemetry_events.json": "legacy-events",
    "rules.md": "rules",
    ".mcp.json": "mcp",
    "settings.toml": "settings",
    "models-cache.json": "model-cache",
    "last-auto.txt": "model-choices",
}
DIRECTORIES = {
    "remote-server": "remote-server",
    "pty_recordings": "recordings",
    "trusted-rules": "rule-grants",
    "session-models": "model-choices",
    "workflows": "workflows",
    "skills": "skills",
    "themes": "themes",
}


def locations(home, platform, bases):
    yield home / ".ownterm", "shared", "config"
    if platform == "macos":
        yield home / ".ownterm_cli", "tui", "config"
        for directory in ("", "oz", "warp-cli"):
            yield home / "Library/Logs" / directory, "shared", "logs-only"
    for role, app in [("gui", "OwnTerm"), ("tui", "OwnTermTui")]:
        if platform == "macos":
            for base in (home, home / "Library/Group Containers/2BBY89MBSN.dev.warp"):
                yield (
                    base / "Library/Application Support" / ("dev.ownterm." + app),
                    role,
                    "state",
                )
        elif platform == "linux":
            for kind, default in [
                ("state", ".local/state"),
                ("config", ".config"),
                ("cache", ".cache"),
                ("data", ".local/share"),
            ]:
                yield bases.get(kind, home / default) / app.lower(), role, kind
        elif platform == "windows":
            local = bases.get("local", home / "AppData/Local") / "ownterm" / app
            roaming = bases.get("roaming", home / "AppData/Roaming") / "ownterm" / app
            yield local / "data", role, "state"
            yield local / "config", role, "config"
            yield local / "cache", role, "cache"
            yield roaming / "data", role, "data"


def link(info):
    return stat.S_ISLNK(info.st_mode) or bool(
        getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    )


@contextmanager
def directory(root, parent=None):
    if os.name == "nt":
        path = root if parent is None else parent / root
        for part in [*reversed(path.parents), path]:
            if link(part.lstat()):
                raise OSError("Reparse point")
        yield path
        return
    flags = os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY
    fd = None
    try:
        # Pin every component to avoid following an ancestor replaced with a link.
        for part in Path(root).parts:
            child = os.open(part, flags, dir_fd=parent if fd is None else fd)
            if fd is not None:
                os.close(fd)
            fd = child
        yield fd
    finally:
        if fd is not None:
            os.close(fd)


def audit(home, platform, bases, days, *, max_entries=100_000, now=None):
    if any(not p.is_absolute() or ".." in p.parts for p in (home, *bases.values())):
        raise ValueError("Use absolute paths without parent traversal")
    cutoff = (time.time() if now is None else now) - 86400 * days
    seen = set()
    groups = {}
    skipped = Counter()
    remaining = max_entries

    def walk(parent, role, kind, depth):
        nonlocal remaining
        with os.scandir(parent) as entries:
            for entry in entries:
                if remaining <= 0 or depth > 32:
                    skipped["limit"] += 1
                    return
                remaining -= 1
                name = entry.name
                is_log = LOG.fullmatch(name)
                if kind == "logs-only" and not is_log:
                    continue
                try:
                    info = entry.stat(follow_symlinks=False)
                    if link(info):
                        skipped["link"] += 1
                    elif stat.S_ISDIR(info.st_mode):
                        if kind != "logs-only":
                            with directory(name, parent) as child:
                                walk(
                                    child, role, DIRECTORIES.get(name, kind), depth + 1
                                )
                    elif stat.S_ISREG(info.st_mode):
                        key = (info.st_dev, info.st_ino)
                        if info.st_ino and key in seen:
                            skipped["duplicate"] += 1
                            continue
                        if info.st_ino:
                            seen.add(key)
                        category = KNOWN.get(name, kind)
                        if is_log:
                            category = (
                                "log-exports" if name.endswith(".zip") else "logs"
                            )
                        group = groups.setdefault(
                            f"{role}/{category}",
                            {"files": 0, "bytes": 0, "older_bytes": 0},
                        )
                        group["files"] += 1
                        group["bytes"] += info.st_size
                        if info.st_mtime < cutoff:
                            group["older_bytes"] += info.st_size
                    else:
                        skipped["special"] += 1
                except OSError:
                    skipped["unavailable"] += 1

    for root, role, kind in locations(home, platform, bases):
        try:
            with directory(root) as parent:
                walk(parent, role, kind, 0)
        except FileNotFoundError:
            continue
        except OSError:
            skipped["unavailable"] += 1
    return {
        "platform": platform,
        "older_than_days": days,
        "groups": groups,
        "total_bytes": sum(g["bytes"] for g in groups.values()),
        "skipped": dict(skipped),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--home", required=True, type=Path, help="absolute home directory to inspect"
    )
    parser.add_argument(
        "--platform", required=True, choices=["linux", "macos", "windows"]
    )
    parser.add_argument("--older-than-days", type=int, default=30)
    for base in ("state", "config", "cache", "data", "roaming", "local"):
        parser.add_argument(f"--{base}-base", type=Path)
    args = parser.parse_args()
    bases = {
        k.removesuffix("_base"): v
        for k, v in vars(args).items()
        if k.endswith("_base") and v
    }
    if not 0 <= args.older_than_days <= 365000:
        parser.error("Choose an age from 0 to 365000 days")
    allowed = {
        "linux": {"state", "config", "cache", "data"},
        "windows": {"roaming", "local"},
        "macos": set(),
    }
    if not bases.keys() <= allowed[args.platform]:
        parser.error("Base directories do not apply to this platform")
    try:
        result = audit(args.home, args.platform, bases, args.older_than_days)
    except ValueError as exc:
        parser.error(str(exc))
    print(json.dumps(result, indent=2, sort_keys=True))
    return int(bool({"limit", "unavailable"} & result["skipped"].keys()))


if __name__ == "__main__":
    sys.exit(main())
