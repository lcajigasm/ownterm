#!/usr/bin/env bash
# Install or replace OwnTerm from a GitHub Release after checking SHA256SUMS.
# Downloads stay on GitHub hosts. The app's own updater stays empty, so this
# script is the update path and it never contacts Warp.
set -euo pipefail

OWNTERM_RELEASE_REPO="${OWNTERM_RELEASE_REPO:-lcajigasm/ownterm}"

ownterm_asset_name() {
  local os="$1"
  local arch="$2"
  case "$os" in
    Darwin)
      case "$arch" in
        arm64) printf '%s\n' ownterm-macos-arm64.tar.gz ;;
        x86_64) printf '%s\n' ownterm-macos-x86_64.tar.gz ;;
        *)
          echo "unsupported architecture: $arch" >&2
          return 1
          ;;
      esac
      ;;
    Linux)
      case "$arch" in
        x86_64 | amd64) printf '%s\n' ownterm-linux-x86_64.tar.gz ;;
        aarch64 | arm64) printf '%s\n' ownterm-linux-arm64.tar.gz ;;
        *)
          echo "unsupported architecture: $arch" >&2
          return 1
          ;;
      esac
      ;;
    MINGW* | MSYS* | CYGWIN*)
      case "$arch" in
        x86_64 | amd64) printf '%s\n' ownterm-windows-x86_64.tar.gz ;;
        *)
          echo "unsupported architecture: $arch" >&2
          return 1
          ;;
      esac
      ;;
    *)
      echo "unsupported OS: $os" >&2
      return 1
      ;;
  esac
}

ownterm_release_url() {
  local repo="$1"
  local tag="$2"
  local asset="$3"
  if [[ ! "$repo" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]]; then
    echo "refusing repository name: $repo" >&2
    return 1
  fi
  case "$asset" in
    SHA256SUMS | SHA256SUMS.sigstore.json | ownterm-macos-arm64.tar.gz | ownterm-macos-x86_64.tar.gz | ownterm-linux-x86_64.tar.gz | ownterm-linux-arm64.tar.gz | ownterm-windows-x86_64.tar.gz) ;;
    *)
      echo "refusing release asset: $asset" >&2
      return 1
      ;;
  esac
  if [[ -z "$tag" || "$tag" == "latest" ]]; then
    printf 'https://github.com/%s/releases/latest/download/%s\n' "$repo" "$asset"
    return 0
  fi
  if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "refusing tag: $tag" >&2
    return 1
  fi
  printf 'https://github.com/%s/releases/download/%s/%s\n' "$repo" "$tag" "$asset"
}

ownterm_assert_download_host() {
  local url="$1"
  local host
  host="$(printf '%s' "$url" | sed -E 's#^[a-zA-Z][a-zA-Z0-9+.-]*://([^/@]+@)?([^/:]+).*#\2#')"
  case "$host" in
    github.com | release-assets.githubusercontent.com | objects.githubusercontent.com | github-releases.githubusercontent.com)
      return 0
      ;;
    *)
      echo "refusing download host: $host" >&2
      return 1
      ;;
  esac
}

ownterm_fetch() {
  local url="$1"
  local dest="$2"
  local effective
  ownterm_assert_download_host "$url" || return 1
  effective="$(
    curl -q --proto '=https' --proto-redir '=https' --tlsv1.2 --fail --silent --show-error --location \
      --output "$dest" --write-out '%{url_effective}' "$url"
  )" || return 1
  if ! ownterm_assert_download_host "$effective"; then
    rm -f "$dest"
    return 1
  fi
}

ownterm_file_sha256() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print tolower($1)}'
  else
    shasum -a 256 "$file" | awk '{print tolower($1)}'
  fi
}

ownterm_expected_sha256() {
  local sums="$1"
  local asset="$2"
  awk -v asset="$asset" '
    {
      hash = tolower($1)
      name = $2
      sub(/^\*/, "", name)
      if (name == asset) {
        if (NF != 2 || ++matches > 1 || length(hash) != 64 || hash !~ /^[0-9a-f]+$/) exit 1
        found = hash
      }
    }
    END { if (matches == 1) print found; else exit 1 }
  ' "$sums"
}

ownterm_verify_checksum() {
  local sums="$1"
  local asset="$2"
  local file="$3"
  local expected actual
  expected="$(ownterm_expected_sha256 "$sums" "$asset")" || return 1
  if [[ -z "$expected" ]]; then
    echo "SHA256SUMS has no entry for $asset" >&2
    return 1
  fi
  actual="$(ownterm_file_sha256 "$file")"
  if [[ "$expected" != "$actual" ]]; then
    echo "checksum mismatch for $asset" >&2
    return 1
  fi
}

ownterm_verify_signature() {
  local repo="$1" tag="$2" work="$3"
  if ! command -v gh >/dev/null 2>&1; then
    echo "Install GitHub CLI with attestation support. See docs/usage.md for legacy versions." >&2
    return 1
  fi
  gh attestation verify "$work/SHA256SUMS" --bundle "$work/SHA256SUMS.sigstore.json" \
    --repo "$repo" --signer-workflow "$repo/.github/workflows/release.yml" \
    --deny-self-hosted-runners || return 1
  if [[ -n "$tag" && "$tag" != latest ]]; then
    ownterm_expected_sha256 "$work/SHA256SUMS" "ownterm-$tag.cdx.json" >/dev/null || {
      echo "Signed checksums do not match requested version $tag" >&2
      return 1
    }
  fi
}

ownterm_install_archive() {
  python3 -I - "$1" "$2" <<'PYTHON'
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

archive, bindir = map(Path, sys.argv[1:])
suffix = ".exe" if archive.name.startswith("ownterm-windows-") else ""
binaries = ["ownterm" + suffix, "ownterm-tui" + suffix]
allowed = set(binaries + ["README.md", "LICENSE-AGPL", "LICENSE-MIT", "THIRD_PARTY_LICENSES.txt"])
if bindir.is_symlink():
    sys.exit("Refusing linked bin directory")
bindir.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(dir=bindir, prefix=".ownterm-install-") as work:
    stage = Path(work)
    seen = set()
    with tarfile.open(archive, "r:gz") as source:
        for member in source:
            if member.isdir() and member.name in (".", "./"):
                continue
            name = member.name[2:] if member.name.startswith("./") else member.name
            if member.isfile() and name.startswith("._") and name[2:] in (allowed | {"."}):
                continue
            if (name not in allowed or name in seen or not member.isfile()
                    or member.size <= 0 or member.size > 2**31):
                sys.exit(f"Refusing unexpected archive entry {member.name!r}")
            seen.add(name)
            if name in binaries:
                with source.extractfile(member) as src, (stage / name).open("xb") as dst:
                    shutil.copyfileobj(src, dst)
                    dst.flush()
                    os.fsync(dst.fileno())
                (stage / name).chmod(0o755)
    if not set(binaries) <= seen:
        sys.exit("Release is missing a required binary")
    if archive.name.startswith("ownterm-linux-"):
        # Check both staged clients with the host loader before replacing either executable.
        loaders = {
            "ownterm-linux-arm64.tar.gz": "/lib/ld-linux-aarch64.so.1",
            "ownterm-linux-x86_64.tar.gz": "/lib64/ld-linux-x86-64.so.2",
        }
        loader = loaders.get(archive.name)
        if not loader or not Path(loader).is_file():
            sys.exit("No compatible glibc loader found. Check your Linux architecture and libc.")
        for name in binaries:
            result = subprocess.run(
                [loader, "--list", str((stage / name).absolute())],
                env={"LC_ALL": "C"}, stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30, check=False,
            )
            # glibc can report version mismatches on stderr while --list returns zero.
            missing = [line for line in result.stdout.splitlines() if b"=> not found" in line]
            if result.returncode or result.stderr.strip() or missing:
                detail = b"\n".join([result.stderr, *missing]).decode(errors="replace").strip()[:1024]
                sys.exit(f"Cannot load {name} on this system. Existing installation unchanged. {detail}")
    for name in binaries:
        path = bindir / name
        if path.is_symlink() or (path.exists() and not path.is_file()):
            sys.exit(f"Refusing unsafe install destination {path!r}")
        if path.exists():
            shutil.copy2(path, stage / (name + ".old"))
    installed = []
    try:
        for name in binaries:
            os.replace(stage / name, bindir / name)
            installed.append(name)
    except BaseException:
        for name in reversed(installed):
            previous = stage / (name + ".old")
            if previous.exists():
                os.replace(previous, bindir / name)
            else:
                (bindir / name).unlink()
        raise
PYTHON
}

ownterm_reject_provider_value() {
  local key="$1"
  local value="$2"
  local lower
  if [[ "$value" == *"="* || "$value" =~ [[:space:][:cntrl:]] ]]; then
    echo "$key must be a single token" >&2
    return 1
  fi
  lower="$(printf '%s' "$value" | tr '[:upper:]' '[:lower:]')"
  case "$lower" in
    *api_key* | *apikey* | *token* | *secret* | sk-* | sk_* | xai-* | gsk_*)
      echo "$key must not carry a secret; set OWNTERM_API_KEY in the environment" >&2
      return 1
      ;;
  esac
}

ownterm_write_provider() {
  local dest="$1"
  local provider="$2"
  local model="$3"
  local base_url="${4:-}"
  case "$provider" in
    ollama | lmstudio | vllm | localai | openai | xai | openrouter | groq | compatible) ;;
    *)
      echo "unknown provider: $provider" >&2
      return 1
      ;;
  esac
  ownterm_reject_provider_value model "$model" || return 1
  if [[ "$provider" == "compatible" && -z "$base_url" ]]; then
    echo "compatible provider requires --base-url" >&2
    return 1
  fi
  if [[ -n "$base_url" ]]; then
    ownterm_reject_provider_value base_url "$base_url" || return 1
    if ! grep -Eq '^(https://[^/@]+(/.*)?|http://(localhost|127\.0\.0\.1|\[::1\])(:[0-9]+)?(/.*)?)$' <<<"$base_url"; then
      echo "base_url must use HTTPS, or HTTP on localhost" >&2
      return 1
    fi
  fi
  mkdir -p "$(dirname "$dest")"
  (
    umask 077
    [[ ! -L "$dest" && ! -d "$dest" ]] || return 1
    local staging
    staging=$(mktemp "$dest.XXXXXX")
    trap 'rm -f "$staging"' EXIT
    {
      printf 'provider=%s\n' "$provider"
      printf 'model=%s\n' "$model"
      if [[ -n "$base_url" ]]; then
        printf 'base_url=%s\n' "$base_url"
      fi
    } >"$staging"
    mv -f "$staging" "$dest"
  )
}

ownterm_install_main() (
  local tag="" prefix="${OWNTERM_INSTALL_PREFIX:-$HOME/.local}" from_dir="" provider="" model="" base_url=""
  local provider_file="${HOME}/.ownterm/provider.env" repo="$OWNTERM_RELEASE_REPO"
  local asset work sums_url asset_url legacy=0
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --allow-legacy-checksum)
        legacy=1
        shift
        ;;
      --tag)
        tag="$2"
        shift 2
        ;;
      --prefix)
        prefix="$2"
        shift 2
        ;;
      --from-dir)
        from_dir="$2"
        shift 2
        ;;
      --provider)
        provider="$2"
        shift 2
        ;;
      --model)
        model="$2"
        shift 2
        ;;
      --base-url)
        base_url="$2"
        shift 2
        ;;
      --provider-file)
        provider_file="$2"
        shift 2
        ;;
      --repo)
        repo="$2"
        shift 2
        ;;
      *)
        echo "unknown argument: $1" >&2
        return 1
        ;;
    esac
  done
  if [[ -n "$provider" && -z "$model" ]]; then
    echo "--provider requires --model" >&2
    return 1
  fi
  asset="$(ownterm_asset_name "$(uname -s)" "$(uname -m)")"
  ownterm_release_url "$repo" "$tag" "$asset" >/dev/null || return 1
  if [[ "$legacy" == 1 ]]; then
    if [[ ! "$tag" =~ ^v0\.([0-9]|1[012])\.[0-9]+$ && ! "$tag" =~ ^v0\.13\.[0-5]$ ]]; then
      echo "Checksum-only installation requires a pinned legacy tag through v0.13.5" >&2
      return 1
    fi
    echo "Legacy release: verifying checksum only. No signed provenance." >&2
  fi
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  if [[ -n "$from_dir" ]]; then
    cp "$from_dir/SHA256SUMS" "$work/SHA256SUMS" || return 1
  else
    sums_url="$(ownterm_release_url "$repo" "$tag" SHA256SUMS)"
    asset_url="$(ownterm_release_url "$repo" "$tag" "$asset")"
    ownterm_fetch "$sums_url" "$work/SHA256SUMS" || return 1
  fi
  if [[ "$legacy" != 1 ]]; then
    if [[ -n "$from_dir" ]]; then
      cp "$from_dir/SHA256SUMS.sigstore.json" "$work/" || return 1
    else
      ownterm_fetch "$(ownterm_release_url "$repo" "$tag" SHA256SUMS.sigstore.json)" "$work/SHA256SUMS.sigstore.json" || {
        echo "No verified release bundle. See docs/usage.md for legacy tags." >&2
        return 1
      }
    fi
    ownterm_verify_signature "$repo" "$tag" "$work" || return 1
  fi
  if [[ -n "$from_dir" ]]; then
    cp "$from_dir/$asset" "$work/$asset" || return 1
  else
    ownterm_fetch "$asset_url" "$work/$asset" || return 1
  fi
  ownterm_verify_checksum "$work/SHA256SUMS" "$asset" "$work/$asset" || return 1
  ownterm_install_archive "$work/$asset" "$prefix/bin" || return 1
  if [[ -n "$provider" ]]; then
    ownterm_write_provider "$provider_file" "$provider" "$model" "$base_url" || return 1
  fi
  printf 'Installed %s into %s\n' "$asset" "$prefix/bin"
  case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *)
      printf 'Add %s to PATH to run ownterm and ownterm-tui\n' "$prefix/bin"
      ;;
  esac
)

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  ownterm_install_main "$@"
fi
