"""Generate a deterministic CycloneDX inventory of the locked Rust workspace."""

import argparse
import hashlib
import json
import re
import tomllib
from pathlib import Path
from urllib.parse import quote


def generate(lockfile, tag, repository, revision):
    if not re.fullmatch(r"v\d+\.\d+\.\d+", tag) or not re.fullmatch(
        r"[a-f0-9]{40}", revision
    ):
        raise ValueError("A release tag and source commit are required")
    packages = tomllib.loads(lockfile.decode())["package"]
    components = []
    references = {}
    root = f"https://github.com/{repository}/tree/{revision}"
    for package in packages:
        name, version = package["name"], package["version"]
        source = package.get("source", root)
        identity = f"{name} {version} ({source})"
        ref = hashlib.sha256(identity.encode()).hexdigest()
        component = {
            "type": "library",
            "name": name,
            "version": version,
            "bom-ref": ref,
            "properties": [{"name": "ownterm:cargo:source", "value": source}],
        }
        if source.startswith("registry+"):
            checksum = package["checksum"]
            if not re.fullmatch(r"[a-f0-9]{64}", checksum):
                raise ValueError(f"Invalid digest for {identity}")
            component["hashes"] = [{"alg": "SHA-256", "content": checksum}]
            component["purl"] = f"pkg:cargo/{quote(name)}@{quote(version)}"
        elif source.startswith("git+") and not re.search(r"#[a-f0-9]{40}$", source):
            raise ValueError(f"Unpinned dependency {identity}")
        components.append(component)
        # Cargo omits the resolved commit in disambiguated dependency edges.
        edge = f"{name} {version} ({source.partition('#')[0]})"
        for key in (name, f"{name} {version}", edge):
            references[key] = ref if key not in references else None
    dependencies = []
    for package, component in zip(packages, components, strict=True):
        targets = [references[key] for key in package.get("dependencies", [])]
        if None in targets:
            raise ValueError(f"Ambiguous dependencies for {package['name']}")
        dependencies.append(
            {"ref": component["bom-ref"], "dependsOn": sorted(set(targets))}
        )
    dependencies.append(
        {"ref": "ownterm", "dependsOn": [references["warp"], references["warp_tui"]]}
    )
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": "OwnTerm",
                "version": tag[1:],
                "bom-ref": "ownterm",
                "externalReferences": [{"type": "vcs", "url": root}],
            },
            "properties": [
                {
                    "name": "ownterm:scope",
                    "value": "Cargo.lock including development and target-specific dependencies",
                },
                {
                    "name": "ownterm:lockfile:sha256",
                    "value": hashlib.sha256(lockfile).hexdigest(),
                },
            ],
        },
        "components": components,
        "dependencies": dependencies,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag")
    parser.add_argument("repository")
    parser.add_argument("revision")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    bom = generate(
        Path("Cargo.lock").read_bytes(), args.tag, args.repository, args.revision
    )
    args.output.write_text(json.dumps(bom, sort_keys=True, indent=2) + "\n")
