"""Validate the portable installer against the final ZIP and Microsoft's singleton schema."""

import hashlib
import json
import sys
from pathlib import Path

import jsonschema
import yaml

archive, manifest, schema = map(Path, sys.argv[1:4])
repo, version = sys.argv[4:]
document = yaml.safe_load(manifest.read_text())
jsonschema.validate(document, json.loads(schema.read_bytes()))
assert document["PackageIdentifier"] == "OwnTerm.OwnTerm"
assert document["PackageVersion"] == version
installer, = document["Installers"]
assert installer["Architecture"] == "x64"
assert installer["InstallerType"] == "zip"
assert installer["NestedInstallerType"] == "portable"
assert installer["InstallerUrl"] == f"https://github.com/{repo}/releases/download/v{version}/{archive.name}"
with archive.open("rb") as stream:
    digest = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
assert installer["InstallerSha256"] == digest.hexdigest().upper()
assert installer["NestedInstallerFiles"] == [
    {"RelativeFilePath": f"{binary}.exe", "PortableCommandAlias": binary}
    for binary in ("ownterm", "ownterm-tui")
]
print("Verified portable x64 WinGet manifest and ZIP digest")
