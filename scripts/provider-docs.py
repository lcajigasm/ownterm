"""Synchronize the provider table from the static Rust presets without network access."""
import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
PROTOCOLS = {"OpenAiChatCompletions": "OpenAI Chat", "AnthropicMessages": "Anthropic Messages",
             "OpenAiResponses": "OpenAI Responses"}


def table():
    source = (ROOT / "crates/ownterm_provider/src/lib.rs").read_text()
    presets = source.split("const PRESETS:", 1)[1].split("\n];", 1)[0]
    entries = re.findall(r"ProviderPreset\s*\{([^{}]*)\}", presets)
    if not entries or len(entries) != presets.count("ProviderPreset {"):
        sys.exit("Unexpected Rust preset declaration. Update the documentation generator.")
    rows = ["| `provider` | Protocol | Default base URL | Key required | Standard environment variables |",
            "| :--- | :--- | :--- | :--- | :--- |"]
    for entry in entries:
        name = re.search(r'id:\s*"([^"]+)"', entry)[1]
        protocol = PROTOCOLS[re.search(r"protocol:\s*ApiProtocol::(\w+)", entry)[1]]
        required = re.search(r"requires_api_key:\s*(true|false)", entry)[1] == "true"
        default = re.search(r'default_base_url:\s*(?:None|Some\("([^"]+)"\))', entry)[1]
        variables = re.search(r"standard_env_vars:\s*&\[([^\]]*)\]", entry)[1]
        env = ", ".join(f"`{key}`" for key in re.findall(r'"([^"]+)"', variables))
        url = f"`{default}`" if default else "set `base_url`"
        rows.append(f"| `{name}` | {protocol} | {url} | {'yes' if required else 'no'} | {env or '—'} |")
    return "\n".join(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    path = ROOT / "docs/usage.md"
    original = path.read_text()
    start = original.index("| `provider` | Protocol |")
    end = original.index("\n\n", start)
    updated = original[:start] + table() + original[end:]
    if args.write:
        path.write_text(updated)
    elif original != updated:
        sys.exit("Regenerate the preset table with python3 scripts/provider-docs.py --write")


if __name__ == "__main__":
    main()
