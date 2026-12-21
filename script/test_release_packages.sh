#!/usr/bin/env bash
# Verify candidate packages offline against the original binaries.
set -euo pipefail

version=${1:?expected X.Y.Z}
arch=${2:?expected x86_64 or arm64}
bin=${3:?expected binary directory}
dist=${4:?expected package directory}
notices=${5:?expected notices}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
id=dev.ownterm.OwnTerm
case "$arch" in
  x86_64) deb_arch=amd64; rpm_arch=x86_64 ;;
  arm64) deb_arch=arm64; rpm_arch=aarch64 ;;
  *) exit 1 ;;
esac
deb="$dist/ownterm_${version}_$deb_arch.deb"
rpm="$dist/ownterm-$version-1.$rpm_arch.rpm"
[[ "$(dpkg-deb -f "$deb" Architecture)" == "$deb_arch" ]]
[[ "$(dpkg-deb -f "$deb" Version)" == "$version" ]]
[[ "$(rpm -qp --qf '%{VERSION}-%{RELEASE}.%{ARCH}' "$rpm")" == "$version-1.$rpm_arch" ]]
dpkg-deb -x "$deb" "$work/deb"
mkdir "$work/rpm"
rpm2cpio "$rpm" | (cd "$work/rpm" && cpio -idm --quiet)
for pkg in deb rpm; do
  stage="$work/$pkg/usr"
  for exe in ownterm ownterm-tui; do
    test -x "$stage/bin/$exe"
    cmp "$bin/$exe" "$stage/bin/$exe"
  done
  for doc in LICENSE-AGPL LICENSE-MIT README.md; do
    test -s "$stage/share/doc/ownterm/$doc"
  done
  cmp "$notices" "$stage/share/doc/ownterm/THIRD_PARTY_LICENSES.txt"
  desktop-file-validate "$stage/share/applications/$id.desktop"
  for size in 16 48 256 512; do
    test -s "$stage/share/icons/hicolor/${size}x${size}/apps/$id.png"
  done
  python3 - "$stage/share/metainfo/$id.appdata.xml" "$id" <<'PY'
import sys
import xml.etree.ElementTree as ET
component = ET.parse(sys.argv[1]).getroot()
assert component.findtext("id") == sys.argv[2]
assert component.findtext("launchable") == sys.argv[2] + ".desktop"
assert "PLACEHOLDER" not in ET.tostring(component, encoding="unicode")
PY
done
echo "Verified both $arch packages"
