#!/usr/bin/env bash
# Offline checks for the GitHub-release installer. No network.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=script/install-ownterm.sh
source "$root/script/install-ownterm.sh"

fail() {
  echo "install test: $*" >&2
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

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

assert_eq \
  "$(ownterm_asset_name Darwin arm64)" \
  "ownterm-macos-arm64.tar.gz" \
  "macos arm64 asset"
assert_eq \
  "$(ownterm_asset_name Darwin x86_64)" \
  "ownterm-macos-x86_64.tar.gz" \
  "macos x86_64 asset"
assert_eq \
  "$(ownterm_asset_name Linux x86_64)" \
  "ownterm-linux-x86_64.tar.gz" \
  "linux x86_64 asset"
assert_eq \
  "$(ownterm_asset_name Linux aarch64)" \
  "ownterm-linux-arm64.tar.gz" \
  "linux arm64 asset"
assert_eq \
  "$(ownterm_asset_name MINGW64_NT-10.0 x86_64)" \
  "ownterm-windows-x86_64.tar.gz" \
  "windows x86_64 asset"
if ownterm_asset_name FreeBSD x86_64 >/dev/null 2>&1; then
  fail "an unsupported OS asset was offered"
fi
if ownterm_release_url lcajigasm/ownterm latest ownterm-freebsd-x86_64.tar.gz >/dev/null 2>&1; then
  fail "an unknown asset URL was accepted"
fi
assert_eq \
  "$(ownterm_release_url lcajigasm/ownterm v0.2.0 ownterm-linux-x86_64.tar.gz)" \
  "https://github.com/lcajigasm/ownterm/releases/download/v0.2.0/ownterm-linux-x86_64.tar.gz" \
  "tagged linux release url"
assert_eq \
  "$(ownterm_release_url lcajigasm/ownterm v0.2.0 ownterm-macos-x86_64.tar.gz)" \
  "https://github.com/lcajigasm/ownterm/releases/download/v0.2.0/ownterm-macos-x86_64.tar.gz" \
  "tagged macos release url"
assert_eq \
  "$(ownterm_release_url lcajigasm/ownterm latest SHA256SUMS)" \
  "https://github.com/lcajigasm/ownterm/releases/latest/download/SHA256SUMS" \
  "latest sums url"

if ownterm_release_url lcajigasm/ownterm v0.2 ownterm-macos-arm64.tar.gz >/dev/null 2>&1; then
  fail "a non-semver tag was accepted"
fi
if ownterm_release_url 'https://releases.example/ownterm' latest SHA256SUMS >/dev/null 2>&1; then
  fail "a URL was accepted as a repository name"
fi
if ownterm_assert_download_host "https://releases.warp.dev/stable/ownterm.tar.gz" >/dev/null 2>&1; then
  fail "a Warp download host was accepted"
fi
ownterm_assert_download_host "https://github.com/lcajigasm/ownterm/releases/latest/download/SHA256SUMS"
ownterm_assert_download_host "https://release-assets.githubusercontent.com/example"

asset="ownterm-macos-arm64.tar.gz"
stage="$tmp/stage"
mkdir -p "$stage"
printf '#!/bin/sh\necho ownterm\n' >"$stage/ownterm"
printf '#!/bin/sh\necho ownterm-tui\n' >"$stage/ownterm-tui"
chmod 755 "$stage/ownterm" "$stage/ownterm-tui"
release="$tmp/release"
mkdir -p "$release"
tar -C "$stage" -czf "$release/$asset" ownterm ownterm-tui
hash="$(ownterm_file_sha256 "$release/$asset")"
printf '%s  %s\n' "$hash" "$asset" >"$release/SHA256SUMS"

prefix="$tmp/prefix"
provider_file="$tmp/provider.env"
# Keep the fixture independent of the host platform.
fake_bin="$tmp/fake-bin"
mkdir -p "$fake_bin"
cat >"$fake_bin/uname" <<'SH'
#!/bin/sh
case "$1" in
  -s) echo Darwin ;;
  -m) echo arm64 ;;
esac
SH
chmod 755 "$fake_bin/uname"

# Exercise the exact verifier arguments with an ephemeral test key. Production uses GitHub
# provenance bundles, which are only available from a GitHub-hosted release job.
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$tmp/test.pem" 2>/dev/null
openssl pkey -in "$tmp/test.pem" -pubout -out "$tmp/public.pem"
openssl dgst -sha256 -sign "$tmp/test.pem" -out "$release/SHA256SUMS.sigstore.json" "$release/SHA256SUMS"
cat > "$fake_bin/gh" <<'SH'
#!/usr/bin/env bash
set -eu
[[ "$1 $2" == 'attestation verify' && "$4" == --bundle && "$6" == --repo && "$7" == lcajigasm/ownterm ]]
[[ "$8" == --signer-workflow && "$9" == lcajigasm/ownterm/.github/workflows/release.yml ]]
[[ "${10}" == --deny-self-hosted-runners ]]
openssl dgst -sha256 -verify "$TEST_PUBKEY" -signature "$5" "$3" >/dev/null 2>&1
SH
chmod 755 "$fake_bin/gh"
export TEST_PUBKEY="$tmp/public.pem"

install_from_dir() {
  PATH="$fake_bin:$PATH" bash "$root/script/install-ownterm.sh" "$@"
}

install_from_dir \
  --from-dir "$release" \
  --prefix "$prefix" \
  --provider ollama \
  --model llama3.3 \
  --provider-file "$provider_file"
[[ -x "$prefix/bin/ownterm" && -x "$prefix/bin/ownterm-tui" ]] || fail "binaries were not installed"
grep -F -q 'provider=ollama' "$provider_file" || fail "provider was not written"
grep -F -q 'model=llama3.3' "$provider_file" || fail "model was not written"
if grep -E -q 'api_key|token|secret' "$provider_file"; then
  fail "provider file contains a secret field"
fi

bad="$tmp/bad-release"
mkdir -p "$bad"
cp "$release/$asset" "$bad/$asset"
printf '0000000000000000000000000000000000000000000000000000000000000000  %s\n' "$asset" >"$bad/SHA256SUMS"
cp "$release/SHA256SUMS.sigstore.json" "$bad/"
if install_from_dir --from-dir "$bad" --prefix "$tmp/untrusted"; then
  fail "a forged checksum file was trusted"
fi
openssl dgst -sha256 -sign "$tmp/test.pem" -out "$bad/SHA256SUMS.sigstore.json" "$bad/SHA256SUMS"
if install_from_dir --from-dir "$bad" --prefix "$tmp/not-installed"; then
  fail "a bad checksum was installed"
fi
[[ ! -e "$tmp/not-installed/bin/ownterm" ]] || fail "a bad checksum left a binary behind"

if ownterm_write_provider "$tmp/secret.env" ollama $'llama\napi_key=sk' "" >/dev/null 2>&1; then
  fail "a multiline model was accepted"
fi
if ownterm_write_provider "$tmp/http.env" ollama llama3.3 "http://example.com/v1" >/dev/null 2>&1; then
  fail "a public HTTP endpoint was accepted"
fi
if ownterm_write_provider "$tmp/http-spoof.env" ollama llama3.3 "http://localhost.evil.com/v1" >/dev/null 2>&1; then
  fail "a spoofed localhost HTTP endpoint was accepted"
fi
if ownterm_write_provider "$tmp/sk.env" openai "sk-live-secret" "" >/dev/null 2>&1; then
  fail "an sk- prefixed secret was accepted as a model"
fi
if ownterm_write_provider "$tmp/compat.env" compatible llama3.3 "" >/dev/null 2>&1; then
  fail "compatible provider without base_url was accepted"
fi

command python3 - "$tmp/slip.tar.gz" <<'PY'
import io
import sys
import tarfile

path, = sys.argv[1:]
payload = b"x\n"
with tarfile.open(path, "w:gz") as archive:
    info = tarfile.TarInfo("nested/../../ownterm")
    info.size = len(payload)
    archive.addfile(info, io.BytesIO(payload))
PY
if ownterm_install_archive "$tmp/slip.tar.gz" "$tmp/slip-bin"; then
  fail "an archive path with .. was extracted"
fi
[[ ! -e "$tmp/slip-bin/ownterm" && ! -e "$tmp/ownterm" ]] || fail "a slipped path was written"

if install_from_dir --from-dir "$release" --tag v1.2.3 --prefix "$tmp/wrong-tag"; then
  fail "a signed digest for another version was accepted"
fi
printf '%s  ownterm-v1.2.3.cdx.json\n' "$hash" >> "$release/SHA256SUMS"
openssl dgst -sha256 -sign "$tmp/test.pem" -out "$release/SHA256SUMS.sigstore.json" "$release/SHA256SUMS"
install_from_dir --from-dir "$release" --tag v1.2.3 --prefix "$tmp/pinned"
for tag in latest v0.13.6 v1.0.0; do
  if install_from_dir --from-dir "$release" --tag "$tag" --allow-legacy-checksum --prefix "$tmp/legacy"; then
    fail "legacy mode accepted $tag"
  fi
done
install_from_dir --from-dir "$release" --tag v0.13.5 --allow-legacy-checksum --prefix "$tmp/legacy"
printf '%s  %s\n' "$hash" "$asset" >> "$release/SHA256SUMS"
if ownterm_verify_checksum "$release/SHA256SUMS" "$asset" "$release/$asset"; then
  fail "duplicate hash accepted"
fi

command python3 - "$tmp" <<'PYTHON'
import io
import sys
import tarfile
from pathlib import Path

root = Path(sys.argv[1])
for kind in ("missing", "symlink", "hardlink", "valid"):
    with tarfile.open(root / (kind + ".tar.gz"), "w:gz") as archive:
        for name in ("ownterm", "ownterm-tui"):
            if name == "ownterm-tui" and kind == "missing":
                continue
            member = tarfile.TarInfo(name)
            content = b"updated fixture"
            if name == "ownterm-tui" and kind in ("symlink", "hardlink"):
                member.type = tarfile.SYMTYPE if kind == "symlink" else tarfile.LNKTYPE
                member.linkname = "../outside"
            else:
                member.size = len(content)
            archive.addfile(member, io.BytesIO(content))
PYTHON
for kind in missing symlink hardlink; do
  if ownterm_install_archive "$tmp/$kind.tar.gz" "$prefix/bin"; then
    fail "accepted $kind"
  fi
done
mkdir "$tmp/linked"
ln -s "$tmp/outside" "$tmp/linked/ownterm-tui"
if ownterm_install_archive "$tmp/valid.tar.gz" "$tmp/linked"; then
  fail "accepted a symlink destination"
fi
[[ ! -e "$tmp/outside" ]] || fail "wrote outside destination"

cat > "$tmp/inject-failure.py" <<'PYTHON'
import os
from pathlib import Path

real_replace = os.replace
def fail_second_install(source, target):
    if Path(target).name == "ownterm-tui":
        raise OSError("simulated failure on second executable")
    real_replace(source, target)
os.replace = fail_second_install
PYTHON
python3() {
  [[ "$1" == -I ]] || fail "installer Python is not isolated"
  cat "$tmp/inject-failure.py" - | command python3 "$@"
}
if ownterm_install_archive "$tmp/valid.tar.gz" "$prefix/bin" 2>"$tmp/failure"; then
  fail "simulated partial upgrade unexpectedly succeeded"
fi
unset -f python3
grep -q 'simulated failure' "$tmp/failure" || fail "second install was not exercised"
for binary in ownterm ownterm-tui; do
  cmp "$prefix/bin/$binary" "$stage/$binary" || fail "failed upgrade changed $binary"
done
# Exercise the loader on both executables without depending on the host's glibc.
cat > "$tmp/inject-loader.py" <<'PYTHON'
import os
import subprocess
from pathlib import Path

original_file = Path.is_file
Path.is_file = lambda path: str(path) == "/lib/ld-linux-aarch64.so.1" or original_file(path)
def loader(argv, **kwargs):
    assert argv[:2] == ["/lib/ld-linux-aarch64.so.1", "--list"]
    assert kwargs["env"] == {"LC_ALL": "C"}
    name = Path(argv[-1]).name
    with open(os.environ["CHECKED_BINARIES"], "a") as out:
        print(name, file=out)
    if name == "ownterm-tui":
        return subprocess.CompletedProcess(argv, 0, b"", b"version GLIBC_2.39 not found")
    return subprocess.CompletedProcess(argv, 0, b"libc.so.6 => /lib/libc.so.6", b"")
subprocess.run = loader
PYTHON
python3() {
  cat "$tmp/inject-loader.py" - | command python3 "$@"
}
cp "$tmp/valid.tar.gz" "$tmp/ownterm-linux-arm64.tar.gz"
if CHECKED_BINARIES="$tmp/checked" ownterm_install_archive "$tmp/ownterm-linux-arm64.tar.gz" "$prefix/bin" 2>"$tmp/loader-error"; then
  fail "a zero-exit loader diagnostic replaced the installation"
fi
unset -f python3
grep -Fq 'GLIBC_2.39' "$tmp/loader-error" || fail "missing loader diagnostic"
printf '%s\n' ownterm ownterm-tui | cmp - "$tmp/checked" || fail "did not validate both clients"
for binary in ownterm ownterm-tui; do
  cmp "$prefix/bin/$binary" "$stage/$binary" || fail "the failed loader check changed $binary"
done
echo "install test: ok"
