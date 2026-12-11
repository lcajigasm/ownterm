# OwnTerm Flatpak build script
# This script generates a Flatpak manifest and can be used with flatpak-builder.
#
# Usage: script/package-flatpak.sh <version> [output-dir]

set -euo pipefail

VERSION="${1:?Usage: $0 <version> [output-dir]}"
OUTPUT_DIR="${2:-.}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

MANIFEST="$OUTPUT_DIR/dev.ownterm.OwnTerm.json"

echo "=== Generating Flatpak manifest for OwnTerm $VERSION ==="

cat > "$MANIFEST" <<EOF
{
  "name": "ownterm",
  "branch": "$VERSION",
  "runtime": "org.freedesktop.Platform",
  "runtime-version": "24.08",
  "sdk": "org.freedesktop.Sdk",
  "command": "ownterm",
  "separate-locales": false,
  "modules": [
    {
      "name": "ownterm",
      "buildsystem": "simple",
      "build-options": {
        "arch": {
          "aarch64": {
            "env": {
              "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER": "aarch64-linux-gnu-gcc"
            }
          }
        }
      },
      "build-commands": [
        "cargo fetch --verbose",
        "cargo build --release --offline --target-dir=./target",
        "install -Dm755 ./target/release/ownterm /app/bin/ownterm",
        "install -Dm755 ./target/release/ownterm-tui /app/bin/ownterm-tui",
        "install -Dm644 ../app/channels/oss/dev.ownterm.OwnTerm.desktop /app/share/applications/dev.ownterm.OwnTerm.desktop",
        "install -Dm644 ../packaging/appdata/dev.ownterm.OwnTerm.appdata.xml /app/share/metainfo/dev.ownterm.OwnTerm.appdata.xml",
        "install -Dm644 ../app/channels/oss/icon/no-padding/16x16.png /app/share/icons/hicolor/16x16/apps/dev.ownterm.OwnTerm.png",
        "install -Dm644 ../app/channels/oss/icon/no-padding/48x48.png /app/share/icons/hicolor/48x48/apps/dev.ownterm.OwnTerm.png",
        "install -Dm644 ../app/channels/oss/icon/no-padding/256x256.png /app/share/icons/hicolor/256x256/apps/dev.ownterm.OwnTerm.png",
        "install -Dm644 ../app/channels/oss/icon/no-padding/512x512.png /app/share/icons/hicolor/512x512/apps/dev.ownterm.OwnTerm.png",
        "install -Dm644 ../LICENSE-AGPL /app/share/doc/ownterm/LICENSE-AGPL",
        "install -Dm644 ../LICENSE-MIT /app/share/doc/ownterm/LICENSE-MIT",
        "install -Dm644 ../README.md /app/share/doc/ownterm/README.md",
        "install -Dm644 ../packaging/flatpak/dev.ownterm.OwnTerm.appdata.xml /app/share/metainfo/dev.ownterm.OwnTerm.appdata.xml"
      ],
      "sources": [
        {
          "type": "git",
          "url": "https://github.com/lcajigasm/ownterm.git",
          "tag": "v${VERSION}"
        },
        {
          "type": "file",
          "path": "../app/channels/oss/dev.ownterm.OwnTerm.desktop"
        },
        {
          "type": "file",
          "path": "../packaging/appdata/dev.ownterm.OwnTerm.appdata.xml"
        },
        {
          "type": "file",
          "path": "../app/channels/oss/icon/no-padding/16x16.png"
        },
        {
          "type": "file",
          "path": "../app/channels/oss/icon/no-padding/48x48.png"
        },
        {
          "type": "file",
          "path": "../app/channels/oss/icon/no-padding/256x256.png"
        },
        {
          "type": "file",
          "path": "../app/channels/oss/icon/no-padding/512x512.png"
        },
        {
          "type": "file",
          "path": "../LICENSE-AGPL"
        },
        {
          "type": "file",
          "path": "../LICENSE-MIT"
        },
        {
          "type": "file",
          "path": "../README.md"
        }
      ]
    }
  ]
}
EOF

echo "Flatpak manifest written to: $MANIFEST"
echo ""
echo "To build: flatpak-builder --force-clean build-dir $MANIFEST"
echo "To publish: flatpak build-export-store..."
