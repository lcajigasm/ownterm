#!/usr/bin/env bash
# Usage: generate-winget-manifest.sh VERSION RELEASE_ZIP [OUT_DIR] [OWNER/REPOSITORY]
set -euo pipefail
version=${1:?expected X.Y.Z}
archive=${2:?expected the final release zip}
out=${3:-winget-manifest}
repo=${4:-lcajigasm/ownterm}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version" >&2; exit 1; }
[[ "$repo" =~ ^[A-Za-z0-9_-]+/[A-Za-z0-9_.-]+$ && "$repo" != */. && "$repo" != */.. ]] || exit 1
[[ "$(basename "$archive")" == ownterm-windows-x86_64.zip ]] || exit 1
python3 -B "$(dirname "$0")/ci/windows_payload.py" check "$archive"
sha=$(shasum -a 256 "$archive" | awk '{print toupper($1)}')
[[ "$sha" =~ ^[0-9A-F]{64}$ ]]
mkdir -p "$out"
cat > "$out/OwnTerm.OwnTerm.yaml" <<MANIFEST
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.singleton.1.9.0.schema.json
PackageIdentifier: OwnTerm.OwnTerm
PackageVersion: "$version"
PackageLocale: en-US
Publisher: OwnTerm Contributors
PackageName: OwnTerm
PackageUrl: https://github.com/$repo
License: AGPL-3.0-only AND MIT
ShortDescription: Local-first terminal with optional AI and support for your own models.
Moniker: ownterm
Installers:
  - Architecture: x64
    InstallerType: zip
    NestedInstallerType: portable
    NestedInstallerFiles:
      - RelativeFilePath: ownterm.exe
        PortableCommandAlias: ownterm
      - RelativeFilePath: ownterm-tui.exe
        PortableCommandAlias: ownterm-tui
    InstallerUrl: https://github.com/$repo/releases/download/v$version/ownterm-windows-x86_64.zip
    InstallerSha256: "$sha"
ManifestType: singleton
ManifestVersion: 1.9.0
MANIFEST
