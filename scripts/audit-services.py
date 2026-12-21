"""Reviewable, offline inventory of network literals and commercial entry points."""
import argparse
import collections
import difflib
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
INVENTORY = ROOT / "docs/service-inventory.tsv"
SOURCES = {".rs", ".sh", ".ps1", ".swift", ".m", ".mm", ".cc", ".cpp", ".h",
           ".js", ".ts", ".html", ".json", ".toml", ".wxs", ".desktop", ".plist", ".nsi"}
HINTS = ("://", "warp.", "warpdotdev.", "sentry.", "segment.", "launchdarkly.",
         "posthog.", "amplitude.", "mixpanel.", "term_program", "warp_", "upgrade",
         "billing", "trial", "subscribe", "manageplan", "forcelogin", "transmit_telemetry",
         "sentry::init", "buy credits", "warp pro", "warp drive", "sign in to warp")
PATTERN = re.compile(
    r"""(?:https?|wss?|warp|ownterm)://[^\s"'<>`\\)\]]+"""
    r"|\b(?:[a-z0-9-]+\.)*(?:warp\.dev|warpdotdev\.com|sentry\.io|segment\.io|"
    r"segment\.com|launchdarkly\.com|posthog\.com|amplitude\.com|mixpanel\.com)\b"
    r"|\b(?-i:TERM_PROGRAM|WARP_[A-Z0-9_]+)\b"
    r'|(?:\b\w*(?:upgradeplan|openbilling|starttrial|subscribepro|manageplan|'
    r'forcelogin|transmit_telemetry|sentry::init|upgradebutton)\w*\b)'
    r'|"[^"\n]{0,80}\b(?:upgrade|billing|subscribe|start (?:a )?(?:free )?trial|'
    r'buy credits|warp pro|warp drive|sign in to warp)\b[^"\n]{0,80}"', re.I)
HEADER = "category\towner\tfile\tliteral\tcount\n"


def classify(path, line, literal):
    if any(part in {"tests", "test", "fixtures", "benches", "examples", "ref_tests"} or
           part.endswith("_tests.rs") for part in path.parts):
        return "fixture"
    if re.search(r"license|copyright|spdx|mozilla.org/MPL|apache.org/licenses", line, re.I):
        return "attribution"
    if line.lstrip().startswith(("//", "# ", "/*", "* ", "<!--")):
        return "comment"
    if literal.startswith(("https://docs.warp.dev/errors/", "WARP_", "TERM_PROGRAM", "warp://", "ownterm://")):
        return "protocol"
    if path.parts[0] in {"script", "scripts", "packaging"} or path.name in {"Cargo.toml", "build.rs"}:
        return "distribution"
    if literal.startswith('"') or ("://" not in literal and "." not in literal):
        return "commercial"
    if "docs.warp.dev" in literal or "open_url(" in line or "/blob/master/docs/" in literal:
        return "link"
    return "runtime-review"


def inventory(paths):
    rows = collections.Counter()
    for path in paths:
        owner = path.parts[1] if path.parts[0] == "crates" else path.parts[0]
        for line in (ROOT / path).read_text(errors="replace").splitlines():
            lower = line.lower()
            if not any(hint in lower for hint in HINTS):
                continue
            for match in PATTERN.finditer(line):
                literal = match.group().replace("\t", " ")
                rows[classify(path, line, literal), owner, path.as_posix(), literal] += 1
    return HEADER + "".join("\t".join(row) + f"\t{count}\n" for row, count in sorted(rows.items()))


def check_help_links(current):
    for name, anchor in set(re.findall(
            r"github\.com/lcajigasm/ownterm/blob/master/docs/([\w.-]+\.md)(?:#([\w-]+))?", current)):
        path = ROOT / "docs" / name
        if not path.is_file():
            sys.exit(f"Missing OwnTerm help file: {name}")
        headings = re.findall(r"^#+ (.+)$", path.read_text(), re.M)
        if anchor and anchor not in {h.lower().replace(" ", "-") for h in headings}:
            sys.exit(f"Missing OwnTerm help section: {name}#{anchor}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="regenerate for manual diff review")
    args = parser.parse_args()
    files = subprocess.check_output(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--",
         "app", "crates", "script", "scripts", "packaging", "install.sh", "install.ps1"],
        cwd=ROOT).decode().split("\0")
    paths = [Path(name) for name in files if name and
             (Path(name).suffix in SOURCES or not Path(name).suffix and name.startswith("script/"))
             and (ROOT / name).is_file() and not (ROOT / name).is_symlink()]
    current = inventory(paths)
    check_help_links(current)
    if args.write:
        INVENTORY.write_text(current)
        return
    previous = INVENTORY.read_text()
    if previous != current:
        sys.stderr.writelines(difflib.unified_diff(previous.splitlines(True), current.splitlines(True),
                                                   "reviewed", "working tree", n=0))
        sys.exit("Service inventory changed. Review docs/SERVICES.md before updating.")


if __name__ == "__main__":
    main()
