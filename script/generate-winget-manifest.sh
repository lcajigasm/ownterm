#!/usr/bin/env bash
# Generate a winget manifest for OwnTerm.
# Usage: script/generate-winget-manifest.sh <version> <sha256>
set -euo pipefail

VERSION="${1:?Usage: $0 <version> [sha256]}"
SHA256="${2:-}"

if [[ -z "$SHA256" ]]; then
  SHA256=$(curl -sL "https://github.com/lcajigasm/ownterm/releases/download/v${VERSION}/ownterm-windows-x86_64.zip" \
    --output /dev/null --write-out "%{http_code}" || echo "placeholder")
  if [[ "$SHA256" == "000" ]]; then
    echo "::warning::Could not reach GitHub releases for SHA256. Using placeholder." >&2
    SHA256="PLACEHOLDER_SHA256"
  fi
fi

OUT_DIR="${3:-winget-manifest}"
mkdir -p "$OUT_DIR"

cat > "$OUT_DIR/ownterm.yaml" <<EOF
# yaml-language-server: \$schema=https://aka.ms/winget-manifest.version.schema.json
PackageIdentifier: OwnTerm.OwnTerm
PackageVersion: $VERSION
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.0.0

InstallerList:
  - Architecture: x64
    InstallerType: zip
    InstallerUrl: https://github.com/lcajigasm/ownterm/releases/download/v$VERSION/ownterm-windows-x86_64.zip
    InstallerSha256: $SHA256
    InstallerLocale: en-US

Locale: en-US
PackageName: OwnTerm - Open-source AI terminal
ShortDescription: Open-source, local-first AI terminal. No account required, no telemetry.
Moniker: ownterm
Tags:
  - terminal
  - shell
  - ai
  - agent
  - private
  - local-first
EOF

echo "winget manifest written to $OUT_DIR/ownterm.yaml"
