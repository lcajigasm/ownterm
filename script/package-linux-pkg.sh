#!/usr/bin/env bash
# Usage: package-linux-pkg.sh VERSION ARCH [deb|rpm|both] [BIN_DIR] [OUT_DIR] [NOTICES]
set -euo pipefail

version=${1:?expected X.Y.Z}
arch=${2:?expected x86_64 or arm64}
target=${3:-both}
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version" >&2; exit 1; }
case "$arch" in
  x86_64) deb_arch=amd64; rpm_arch=x86_64; machine=62 ;;
  arm64|aarch64) deb_arch=arm64; rpm_arch=aarch64; machine=183 ;;
  *) echo "Unsupported architecture" >&2; exit 1 ;;
esac
case "$target" in
  deb|rpm|both) ;;
  *) echo "Expected deb, rpm or both" >&2; exit 1 ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
bin=${4:-"$root/target/$rpm_arch-unknown-linux-gnu/release"}
out=${5:-"$root/target/linux-pkg"}
notices=${6:-"$root/THIRD_PARTY_LICENSES.txt"}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
stage="$work/tree"
id=dev.ownterm.OwnTerm
mkdir -p "$out" "$stage/usr/bin" "$stage/usr/share/"{applications,metainfo,doc/ownterm}
for exe in ownterm ownterm-tui; do
  python3 - "$bin/$exe" "$machine" <<'PY'
import sys
with open(sys.argv[1], "rb") as binary:
    header = binary.read(20)
if (header[:6] != b"\x7fELF\x02\x01" or int.from_bytes(header[16:18], "little") not in (2, 3)
        or int.from_bytes(header[18:20], "little") != int(sys.argv[2])):
    sys.exit(f"Wrong ELF type or architecture: {sys.argv[1]}")
PY
  install -m755 "$bin/$exe" "$stage/usr/bin/$exe"
done
test -s "$notices"
install -m644 "$notices" "$stage/usr/share/doc/ownterm/THIRD_PARTY_LICENSES.txt"
install -m644 "$root"/{README.md,LICENSE-AGPL,LICENSE-MIT} "$stage/usr/share/doc/ownterm/"
install -m644 "$root/app/channels/oss/$id.desktop" "$stage/usr/share/applications/"
install -m644 "$root/packaging/appdata/$id.appdata.xml" "$stage/usr/share/metainfo/"
for size in 16 48 256 512; do
  install -Dm644 "$root/app/channels/oss/icon/no-padding/${size}x${size}.png" \
    "$stage/usr/share/icons/hicolor/${size}x${size}/apps/$id.png"
done

if [[ "$target" != rpm ]]; then
  mkdir -p "$stage/DEBIAN" "$work/debian"
  cat > "$work/debian/control" <<CONTROL
Source: ownterm
Section: utils
Priority: optional
Maintainer: OwnTerm Contributors <lcajigasm@users.noreply.github.com>
Homepage: https://github.com/lcajigasm/ownterm

Package: ownterm
Architecture: $deb_arch
Description: Local-first terminal with optional AI
 Run a shell offline or connect a local model or a provider of your choice.
CONTROL
  {
    echo "Version: $version"
    sed '/^Source:/d; /^$/d' "$work/debian/control"
    readelf -d "$stage/usr/bin/"* > "$work/elf.txt"
    if grep -q NEEDED "$work/elf.txt"; then
      deps=$(cd "$work" && dpkg-shlibdeps -O tree/usr/bin/ownterm tree/usr/bin/ownterm-tui)
      [[ "$deps" == shlibs:Depends=?* ]]
      echo "Depends: ${deps#shlibs:Depends=}"
    fi
  } > "$stage/DEBIAN/control"
  dpkg-deb --root-owner-group -Zxz --build "$stage" "$out/ownterm_${version}_${deb_arch}.deb"
fi

if [[ "$target" != deb ]]; then
  mkdir -p "$work/rpm"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
  cat > "$work/rpm/SPECS/ownterm.spec" <<SPEC
%global __os_install_post %{nil}
%global _build_id_links none
Name: ownterm
Version: $version
Release: 1
Summary: Local-first terminal with optional AI
License: AGPL-3.0-only AND MIT
URL: https://github.com/lcajigasm/ownterm

%description
Run a shell offline or connect a local model or a provider of your choice.

%install
mkdir -p "%{buildroot}"
cp -a "$stage/usr" "%{buildroot}/"

%files
%defattr(-,root,root,-)
/usr/bin/ownterm
/usr/bin/ownterm-tui
/usr/share/applications/$id.desktop
/usr/share/metainfo/$id.appdata.xml
/usr/share/icons/hicolor/*/apps/$id.png
/usr/share/doc/ownterm
SPEC
  rpmbuild -bb --target "$rpm_arch" --define "_topdir $work/rpm" "$work/rpm/SPECS/ownterm.spec"
  cp "$work/rpm/RPMS/$rpm_arch/ownterm-$version-1.$rpm_arch.rpm" "$out/"
fi
