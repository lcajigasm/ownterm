#!/usr/bin/env bash
# Layout checks for the macOS disk image packager. No network and no hdiutil.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=script/package-macos-dmg.sh
source "$root/script/package-macos-dmg.sh"

fail() {
  echo "dmg package test: $*" >&2
  exit 1
}

assert_eq() {
  local actual="$1"
  local expected="$2"
  local label="$3"
  if [[ "$actual" != "$expected" ]]; then
    fail "$label: got '$actual' expected '$expected'"
  fi
}

assert_eq "$(app_bundle_name)" "OwnTerm.app" "app name"
assert_eq "$(dmg_filename universal)" "ownterm-macos-universal.dmg" "universal dmg"
assert_eq "$(dmg_filename arm64)" "ownterm-macos-arm64.dmg" "arm64 dmg"
assert_eq "$(dmg_filename x86_64)" "ownterm-macos-x86_64.dmg" "x86_64 dmg"
assert_eq "$(package_mode 1 1 1)" "universal" "lipo success"
assert_eq "$(package_mode 1 1 0)" "split" "lipo unavailable"
assert_eq "$(package_mode 1 0 0)" "arm64" "arm64 only"
assert_eq "$(package_mode 0 1 0)" "x86_64" "x86_64 only"

if package_mode 0 0 0 >/dev/null 2>&1; then
  fail "package_mode accepted no binaries"
fi
if validate_version "not-a-version" >/dev/null 2>&1; then
  fail "validate_version accepted junk"
fi
validate_version "0.5.1"

# Signing needs MACOS_SIGN_IDENTITY. Without it these steps do nothing, so a local build never
# looks for a certificate.
(
  unset MACOS_SIGN_IDENTITY
  codesign() { fail "sign_app signed without MACOS_SIGN_IDENTITY"; }
  ditto() { fail "notarize_app archived without MACOS_SIGN_IDENTITY"; }
  xcrun() { fail "notarize ran without MACOS_SIGN_IDENTITY"; }
  spctl() { fail "spctl ran without MACOS_SIGN_IDENTITY"; }
  syspolicy_check() { fail "syspolicy_check ran without MACOS_SIGN_IDENTITY"; }
  sign_app /nonexistent.app
  notarize_app /nonexistent.app
  notarize_dmg /nonexistent.dmg
)

# A signed release must staple the notary ticket onto OwnTerm.app before the DMG is built.
# The Homebrew tap rejects bumps when that ticket is missing from the .app.
(
  MACOS_SIGN_IDENTITY="Developer ID Application: Test"
  APPLE_API_KEY_PATH=/tmp/unused.p8
  APPLE_API_KEY_ID=KEYID
  APPLE_API_ISSUER_ID=ISSUER
  export MACOS_SIGN_IDENTITY APPLE_API_KEY_PATH APPLE_API_KEY_ID APPLE_API_ISSUER_ID
  steps=()
  codesign() { steps+=("codesign"); }
  ditto() { steps+=("ditto"); }
  xcrun() {
    case "${1:-} ${2:-}" in
      "notarytool submit") steps+=("notarytool") ;;
      "stapler staple") steps+=("stapler-staple") ;;
      "stapler validate") steps+=("stapler-validate") ;;
      *) fail "unexpected xcrun $*" ;;
    esac
  }
  spctl() { steps+=("spctl"); }
  syspolicy_check() { steps+=("syspolicy_check"); }
  command() {
    if [[ "${1:-}" == "-v" && "${2:-}" == "syspolicy_check" ]]; then
      return 0
    fi
    builtin command "$@"
  }
  notarize_app /nonexistent.app
  assert_eq "${steps[*]}" "ditto notarytool stapler-staple stapler-validate spctl syspolicy_check" \
    "notarize_app staple sequence"
)

(
  order=()
  sign_app() { order+=("sign_app"); }
  notarize_app() { order+=("notarize_app"); }
  create_dmg() { order+=("create_dmg"); printf 'dmg' >"$2"; }
  notarize_dmg() { order+=("notarize_dmg"); }
  write_sha256() { :; }
  dmg_filename() { printf '%s\n' fake.dmg; }
  tmp_emit="$(mktemp -d)"
  emit_dmg /nonexistent.app universal "$tmp_emit"
  rm -rf "$tmp_emit"
  assert_eq "${order[*]}" "sign_app notarize_app create_dmg notarize_dmg" "emit_dmg order"
)

for needle in \
  "stapler staple" \
  "notarize_app" \
  "syspolicy_check distribution" \
  "stapled onto OwnTerm.app"; do
  if ! grep -F -q -- "$needle" "$root/script/package-macos-dmg.sh"; then
    fail "package-macos-dmg.sh is missing $needle"
  fi
done

release_yml="$root/.github/workflows/release.yml"
if grep -F -q -- "WARP_LOCAL_SKIP_METAL" "$release_yml"; then
  fail "release.yml must never set WARP_LOCAL_SKIP_METAL (causes macOS startup panic)"
fi
for needle in \
  "ownterm-macos-arm64" \
  "ownterm-macos-x86_64" \
  "ownterm-linux-x86_64" \
  "ownterm-linux-arm64" \
  "ownterm-windows-x86_64" \
  "script/package-macos-dmg.sh" \
  "ownterm-macos-universal.dmg" \
  "-p warp --bin ownterm" \
  "-p warp_tui --bin ownterm-tui" \
  "SHA256SUMS"; do
  if ! grep -F -q -- "$needle" "$release_yml"; then
    fail "release.yml is missing $needle"
  fi
done

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

binary="$tmp/ownterm-bin"
printf 'ownterm-binary' >"$binary"

bash "$root/script/package-macos-dmg.sh" \
  --layout-only \
  --x86_64 "$binary" \
  --version 0.5.1 \
  --icon "$root/app/channels/oss/icon/no-padding/512x512.png" \
  --out-dir "$tmp/plain"
app="$tmp/plain/OwnTerm.app"
if [[ ! -x "$app/Contents/MacOS/ownterm" ]]; then
  fail "layout did not install the ownterm executable"
fi
if ! cmp -s "$binary" "$app/Contents/MacOS/ownterm"; then
  fail "bundled executable does not match the input binary"
fi
plist="$app/Contents/Info.plist"
for needle in \
  "dev.ownterm.OwnTerm" \
  "<string>ownterm</string>" \
  "<string>OwnTerm</string>" \
  "<string>0.5.1</string>" \
  "LSMinimumSystemVersion" \
  "NSAppleEventsUsageDescription" \
  "NSMicrophoneUsageDescription" \
  "APPL"; do
  if ! grep -F -q -- "$needle" "$plist"; then
    fail "Info.plist is missing $needle"
  fi
done
if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  if [[ ! -f "$app/Contents/Resources/AppIcon.icns" ]]; then
    fail "icon tools were present but AppIcon.icns was not written"
  fi
  if ! grep -F -q "CFBundleIconFile" "$plist"; then
    fail "Info.plist does not name the icon"
  fi
else
  if grep -F -q "CFBundleIconFile" "$plist"; then
    fail "Info.plist names an icon that was not written"
  fi
  if [[ -e "$app/Contents/Resources/AppIcon.icns" ]]; then
    fail "an icns was written without icon tools"
  fi
fi

tools="$tmp/fake-tools"
mkdir -p "$tools"
cat >"$tools/sips" <<'EOF'
#!/usr/bin/env bash
prev=""
for arg in "$@"; do
  if [[ "$prev" == "--out" ]]; then
    mkdir -p "$(dirname "$arg")"
    printf 'png' >"$arg"
  fi
  prev="$arg"
done
EOF
cat >"$tools/iconutil" <<'EOF'
#!/usr/bin/env bash
while [[ $# -gt 0 ]]; do
  if [[ "$1" == "-o" ]]; then
    mkdir -p "$(dirname "$2")"
    printf 'icns' >"$2"
    exit 0
  fi
  shift
done
exit 1
EOF
chmod +x "$tools/sips" "$tools/iconutil"
licenses_sample="$tmp/THIRD_PARTY_LICENSES.txt"
printf 'third-party-licenses' >"$licenses_sample"
PATH="$tools:$PATH" bash "$root/script/package-macos-dmg.sh" \
  --layout-only \
  --arm64 "$binary" \
  --version 0.5.1 \
  --icon "$root/app/channels/oss/icon/no-padding/512x512.png" \
  --licenses "$licenses_sample" \
  --out-dir "$tmp/icon"
icon_app="$tmp/icon/OwnTerm.app"
if [[ ! -f "$icon_app/Contents/Resources/AppIcon.icns" ]]; then
  fail "fake icon tools did not produce AppIcon.icns"
fi
if [[ ! -f "$icon_app/Contents/Resources/THIRD_PARTY_LICENSES.txt" ]]; then
  fail "OwnTerm.app is missing THIRD_PARTY_LICENSES.txt"
fi
for license in LICENSE-AGPL LICENSE-MIT; do
  if [[ ! -f "$icon_app/Contents/Resources/$license" ]]; then
    fail "OwnTerm.app is missing $license"
  fi
done
if ! grep -F -q "<string>AppIcon</string>" "$icon_app/Contents/Info.plist"; then
  fail "Info.plist does not reference AppIcon"
fi

sample="$tmp/sample.bin"
printf 'checksum-me' >"$sample"
write_sha256 "$sample" "$tmp/sample.sha256"
read -r sum name <"$tmp/sample.sha256"
if [[ ! "$sum" =~ ^[0-9a-f]{64}$ ]]; then
  fail "checksum is not 64 hex chars: $sum"
fi
assert_eq "$name" "sample.bin" "checksum filename"
if [[ "$(wc -l <"$tmp/sample.sha256" | tr -d ' ')" != 1 ]]; then
  fail "checksum file should be one line"
fi

echo "dmg package test: ok"
