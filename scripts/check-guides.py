"""Check relative links and shell syntax in the OwnTerm guides without executing examples."""

import re
import subprocess
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
GUIDES = (
    "README.md",
    "TODO.md",
    "AGENTS.md",
    "CONTRIBUTING.md",
    "docs/getting-started.md",
    "docs/usage.md",
    "docs/ARCHITECTURE.md",
    "docs/MIGRATION.md",
    "docs/ROADMAP.md",
    "docs/HELP.md",
    "docs/TUI-SSH.md",
)


def headings(document):
    for heading in re.findall(r"^#{1,6} (.+)$", document, re.MULTILINE):
        yield re.sub(r"[^\w -]", "", heading.lower()).replace(" ", "-")


def main():
    errors = []
    links = examples = 0
    for name in GUIDES:
        path = ROOT / name
        contents = path.read_text(encoding="utf-8")
        for language, example in re.findall(
            r"^```(sh|bash)\n(.*?)^```", contents, re.MULTILINE | re.DOTALL
        ):
            examples += 1
            if subprocess.run(
                [language, "-n"], input=example, text=True, check=False
            ).returncode:
                errors.append(f"{name} has invalid {language} syntax")
        prose = re.sub(r"^```.*?^```", "", contents, flags=re.MULTILINE | re.DOTALL)
        for link in re.findall(r"\]\(([^ )]+)\)", prose):
            url = urlsplit(link)
            if url.scheme or url.netloc:
                continue
            links += 1
            target = path.parent / unquote(url.path) if url.path else path
            if not target.exists() or (
                url.fragment
                and target.suffix == ".md"
                and unquote(url.fragment)
                not in headings(target.read_text(encoding="utf-8"))
            ):
                errors.append(f"{name} has a broken link to {link}")
    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Checked {links} local links and syntax of {examples} shell examples.")


if __name__ == "__main__":
    main()
