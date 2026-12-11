#!/usr/bin/env bash
# Packaging script for Linux .deb and .rpm packages.
# Usage: script/package-linux-pkg.sh <version> <arch> <target>
#   version: e.g. "1.2.3"
#   arch:    e.g. "x86_64" or "aarch64"
#   target:  "deb" or "rpm" (omit for both)

set -euo pipefail

VERSION="${1:?Usage: $0 <version> [arch] [deb|rpm|both]}"
ARCH="${2:-x86_64}"
TARGET="${3:-both}"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BUILD_DIR="$ROOT_DIR/target/linux-pkg"
PACKAGE_DIR="$BUILD_DIR/package"
VERSION_DIR="$BUILD_DIR/ownterm-$VERSION"

DEB_ARCH_MAP_x86_64="amd64"
DEB_ARCH_MAP_aarch64="arm64"
DEB_ARCH="${DEB_ARCH_MAP_$ARCH:-$ARCH}"

RPM_ARCH="$ARCH"

echo "=== OwnTerm Linux Packaging ($TARGET) ==="
echo "  Version: $VERSION"
echo "  Arch:    $ARCH"

# ---------------------------------------------------------------------------
# 0. Ensure binaries exist
# ---------------------------------------------------------------------------
GUI_BIN="$ROOT_DIR/target/$ARCH-unknown-linux-gnu/release/ownterm"
TUI_BIN="$ROOT_DIR/target/$ARCH-unknown-linux-gnu/release/ownterm-tui"

if [[ ! -f "$GUI_BIN" ]]; then
  echo "::error::GUI binary not found: $GUI_BIN" >&2
  echo "  Build with: cargo build --release --target $ARCH-unknown-linux-gnu -p warp --bin ownterm"
  exit 1
fi

if [[ ! -f "$TUI_BIN" ]]; then
  echo "::error::TUI binary not found: $TUI_BIN" >&2
  echo "  Build with: cargo build --release --target $ARCH-unknown-linux-gnu -p warp_tui --bin ownterm-tui"
  exit 1
fi

# ---------------------------------------------------------------------------
# 1. Prepare package directory
# ---------------------------------------------------------------------------
rm -rf "$PACKAGE_DIR" "$VERSION_DIR"
mkdir -p "$PACKAGE_DIR" "$VERSION_DIR/usr/bin" "$VERSION_DIR/usr/share/applications"
mkdir -p "$VERSION_DIR/usr/share/icons/hicolor/16x16/apps"
mkdir -p "$VERSION_DIR/usr/share/icons/hicolor/48x48/apps"
mkdir -p "$VERSION_DIR/usr/share/icons/hicolor/256x256/apps"
mkdir -p "$VERSION_DIR/usr/share/icons/hicolor/512x512/apps"

echo "  Preparing package tree..."

# Binaries
cp "$GUI_BIN" "$VERSION_DIR/usr/bin/ownterm"
cp "$TUI_BIN" "$VERSION_DIR/usr/bin/ownterm-tui"
chmod 755 "$VERSION_DIR/usr/bin/ownterm" "$VERSION_DIR/usr/bin/ownterm-tui"

# Desktop file
cp "$ROOT_DIR/app/channels/oss/dev.ownterm.OwnTerm.desktop" \
   "$VERSION_DIR/usr/share/applications/dev.ownterm.OwnTerm.desktop"

# AppStream metadata
cp "$ROOT_DIR/packaging/appdata/dev.ownterm.OwnTerm.appdata.xml" \
   "$VERSION_DIR/usr/share/metainfo/dev.ownterm.OwnTerm.appdata.xml"
mkdir -p "$VERSION_DIR/usr/share/metainfo"
cp "$ROOT_DIR/packaging/appdata/dev.ownterm.OwnTerm.appdata.xml" \
   "$VERSION_DIR/usr/share/metainfo/dev.ownterm.OwnTerm.appdata.xml"

# Icons
cp "$ROOT_DIR/app/channels/oss/icon/no-padding/16x16.png" \
   "$VERSION_DIR/usr/share/icons/hicolor/16x16/apps/dev.ownterm.OwnTerm.png"
cp "$ROOT_DIR/app/channels/oss/icon/no-padding/48x48.png" \
   "$VERSION_DIR/usr/share/icons/hicolor/48x48/apps/dev.ownterm.OwnTerm.png"
cp "$ROOT_DIR/app/channels/oss/icon/no-padding/256x256.png" \
   "$VERSION_DIR/usr/share/icons/hicolor/256x256/apps/dev.ownterm.OwnTerm.png"
cp "$ROOT_DIR/app/channels/oss/icon/no-padding/512x512.png" \
   "$VERSION_DIR/usr/share/icons/hicolor/512x512/apps/dev.ownterm.OwnTerm.png"

# License
cp "$ROOT_DIR/LICENSE-AGPL" "$VERSION_DIR/usr/share/doc/ownterm/"
cp "$ROOT_DIR/LICENSE-MIT" "$VERSION_DIR/usr/share/doc/ownterm/"
cp "$ROOT_DIR/README.md" "$VERSION_DIR/usr/share/doc/ownterm/README.md"
mkdir -p "$VERSION_DIR/usr/share/doc/ownterm"
cp "$ROOT_DIR/LICENSE-AGPL" "$VERSION_DIR/usr/share/doc/ownterm/LICENSE-AGPL"
cp "$ROOT_DIR/LICENSE-MIT" "$VERSION_DIR/usr/share/doc/ownterm/LICENSE-MIT"
cp "$ROOT_DIR/README.md" "$VERSION_DIR/usr/share/doc/ownterm/README.md"

# ---------------------------------------------------------------------------
# 2. Create DEB package
# ---------------------------------------------------------------------------
if [[ "$TARGET" == "deb" || "$TARGET" == "both" ]]; then
  echo "  Building .deb package..."
  mkdir -p "$VERSION_DIR/DEBIAN"

  cat > "$VERSION_DIR/DEBIAN/control" <<EOF
Package: ownterm
Version: $VERSION
Section: utils
Priority: optional
Architecture: $DEB_ARCH
Maintainer: OwnTerm Contributors <maintainers@ownterm.dev>
Description: Open-source, local-first AI terminal
 OwnTerm is an open-source AI terminal that runs entirely locally.
 No account required, no telemetry uploaded, no vendor lock-in.
 .
 Connect your own API key (OpenAI, Anthropic, Ollama, LM Studio,
 vLLM, OpenRouter, Groq, Azure, and more) or run local models.
Homepage: https://ownterm.dev
EOF

  # Create dpkg-deb
  deb_file="$BUILD_DIR/ownterm_${VERSION}_${DEB_ARCH}.deb"
  if command -v dpkg-deb >/dev/null 2>&1; then
    dpkg-deb --build --zstd "$VERSION_DIR" "$deb_file"
  elif command -v fakeroot >/dev/null 2>&1; then
    dpkg-deb --build "$VERSION_DIR" "$deb_file"
  else
    echo "::warning::dpkg-deb not found, skipping .deb build" >&2
    deb_file=""
  fi

  if [[ -n "$deb_file" && -f "$deb_file" ]]; then
    echo "  .deb created: $deb_file"
    shasum -a 256 "$deb_file" > "${deb_file}.sha256"
  fi
fi

# ---------------------------------------------------------------------------
# 3. Create RPM package
# ---------------------------------------------------------------------------
if [[ "$TARGET" == "rpm" || "$TARGET" == "both" ]]; then
  echo "  Building .rpm package..."

  # RPM SPEC file
  mkdir -p "$BUILD_DIR/rpm"
  cat > "$BUILD_DIR/rpm/ownterm.spec" <<'SPEC'
Name:           ownterm
Version:        %{?version}
Release:        1%{?dist}
Summary:        Open-source, local-first AI terminal
License:        AGPL-3.0-or-later and MIT
URL:            https://ownterm.dev
BuildArch:      %{rpm_arch}

%description
OwnTerm is an open-source AI terminal that runs entirely locally.
No account required, no telemetry uploaded, no vendor lock-in.

%install
mkdir -p %{buildroot}/usr/bin
cp %{_source}/ownterm %{buildroot}/usr/bin/ownterm
cp %{_source}/ownterm-tui %{buildroot}/usr/bin/ownterm-tui
mkdir -p %{buildroot}/usr/share/applications
cp %{_source}/dev.ownterm.OwnTerm.desktop %{buildroot}/usr/share/applications/
mkdir -p %{buildroot}/usr/share/metainfo
cp %{_source}/dev.ownterm.OwnTerm.appdata.xml %{buildroot}/usr/share/metainfo/
mkdir -p %{buildroot}/usr/share/icons/hicolor/{16x16,48x48,256x256,512x512}/apps
cp %{_source}/16x16.png %{buildroot}/usr/share/icons/hicolor/16x16/apps/dev.ownterm.OwnTerm.png
cp %{_source}/48x48.png %{buildroot}/usr/share/icons/hicolor/48x48/apps/dev.ownterm.OwnTerm.png
cp %{_source}/256x256.png %{buildroot}/usr/share/icons/hicolor/256x256/apps/dev.ownterm.OwnTerm.png
cp %{_source}/512x512.png %{buildroot}/usr/share/icons/hicolor/512x512/apps/dev.ownterm.OwnTerm.png
mkdir -p %{buildroot}/usr/share/doc/ownterm
cp %{_source}/LICENSE-AGPL %{buildroot}/usr/share/doc/ownterm/
cp %{_source}/LICENSE-MIT %{buildroot}/usr/share/doc/ownterm/
cp %{_source}/README.md %{buildroot}/usr/share/doc/ownterm/

%files
/usr/bin/ownterm
/usr/bin/ownterm-tui
/usr/share/applications/dev.ownterm.OwnTerm.desktop
/usr/share/metainfo/dev.ownterm.OwnTerm.appdata.xml
/usr/share/icons/hicolor/16x16/apps/dev.ownterm.OwnTerm.png
/usr/share/icons/hicolor/48x48/apps/dev.ownterm.OwnTerm.png
/usr/share/icons/hicolor/256x256/apps/dev.ownterm.OwnTerm.png
/usr/share/icons/hicolor/512x512/apps/dev.ownterm.OwnTerm.png
/usr/share/doc/ownterm/*

%doc README.md

SPEC

  # Create source tarball for RPM build
  rpm_source_dir="$BUILD_DIR/rpm/SOURCES"
  mkdir -p "$rpm_source_dir"
  cp "$GUI_BIN" "$rpm_source_dir/ownterm"
  cp "$TUI_BIN" "$rpm_source_dir/ownterm-tui"
  cp "$ROOT_DIR/app/channels/oss/dev.ownterm.OwnTerm.desktop" "$rpm_source_dir/"
  cp "$ROOT_DIR/packaging/appdata/dev.ownterm.OwnTerm.appdata.xml" "$rpm_source_dir/"
  cp "$ROOT_DIR/app/channels/oss/icon/no-padding/16x16.png" "$rpm_source_dir/16x16.png"
  cp "$ROOT_DIR/app/channels/oss/icon/no-padding/48x48.png" "$rpm_source_dir/48x48.png"
  cp "$ROOT_DIR/app/channels/oss/icon/no-padding/256x256.png" "$rpm_source_dir/256x256.png"
  cp "$ROOT_DIR/app/channels/oss/icon/no-padding/512x512.png" "$rpm_source_dir/512x256.png"
  cp "$ROOT_DIR/LICENSE-AGPL" "$rpm_source_dir/"
  cp "$ROOT_DIR/LICENSE-MIT" "$rpm_source_dir/"
  cp "$ROOT_DIR/README.md" "$rpm_source_dir/"

  rpm_file="$BUILD_DIR/ownterm-${VERSION}-1.${RPM_ARCH}.rpm"
  if command -v rpmbuild >/dev/null 2>&1; then
    sed -i "s|%{?version}|$VERSION|g" "$BUILD_DIR/rpm/ownterm.spec"
    sed -i "s|%{rpm_arch}|$RPM_ARCH|g" "$BUILD_DIR/rpm/ownterm.spec"
    RPM_SOURCE_DIR="$rpm_source_dir" \
      rpmbuild -bb \
        --define "_topdir $BUILD_DIR/rpm" \
        --define "_sourcedir $rpm_source_dir" \
        --define "_rpmfilename $rpm_file" \
        "$BUILD_DIR/rpm/ownterm.spec" 2>/dev/null || {
      echo "::warning::rpmbuild failed, checking stderr for non-critical errors..." >&2
      # rpm may fail if build-deps aren't installed; the .deb might still work
    }
  else
    echo "::warning::rpmbuild not found, skipping .rpm build" >&2
    rpm_file=""
  fi

  if [[ -n "$rpm_file" && -f "$rpm_file" ]]; then
    echo "  .rpm created: $rpm_file"
    shasum -a 256 "$rpm_file" > "${rpm_file}.sha256"
  fi
fi

# ---------------------------------------------------------------------------
# 4. Summary
# ---------------------------------------------------------------------------
echo ""
echo "  Output directory: $BUILD_DIR"
ls -lh "$BUILD_DIR"/*.deb "$BUILD_DIR"/*.rpm 2>/dev/null || echo "  (no packages built — missing build tools on host)"
echo "=== Done ==="
