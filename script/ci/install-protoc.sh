#!/usr/bin/env bash
# Install a pinned protoc on a GitHub runner and put it on PATH for later steps.
# The prebuilt archive comes from the protobuf project's releases and is checked
# against the sums below, so no third-party action runs in the build.
set -euo pipefail

version="25.8"
os="$(uname -s)"
arch="$(uname -m)"

case "$os" in
  Darwin)
    asset="protoc-${version}-osx-universal_binary.zip"
    sha256="ca1a4ec682e3ee6d64c6d4b50e9dd24374f863cd4727fe0d36316b3f2580456c"
    ;;
  Linux)
    case "$arch" in
      x86_64 | amd64)
        asset="protoc-${version}-linux-x86_64.zip"
        sha256="f7873a2b57811575c661faffa847e0e9b1bb06a1aea5021eccb05e8c04b260d5"
        ;;
      aarch64 | arm64)
        asset="protoc-${version}-linux-aarch_64.zip"
        sha256="b5aac7934dcdc5e51a7b06d21b75078c53eb1bab13505140f43a9059ac31722f"
        ;;
      *)
        echo "unsupported Linux architecture: $arch" >&2
        exit 1
        ;;
    esac
    ;;
  MINGW* | MSYS* | CYGWIN*)
    asset="protoc-${version}-win64.zip"
    sha256="a04c32f7ad5dc6bc1d33b6e3092c367fe5b638a809d4c290ee59c6f5252fee74"
    ;;
  *)
    echo "unsupported runner: $os ($arch)" >&2
    exit 1
    ;;
esac

dest="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/protoc-${version}"
archive="${dest}.zip"
curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
  --retry 3 --max-time 120 \
  --output "$archive" \
  "https://github.com/protocolbuffers/protobuf/releases/download/v${version}/${asset}"

# Hashed from stdin: given a Windows path, sha256sum escapes the backslashes and puts one in
# front of the sum, which then never matches.
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum <"$archive" | awk '{print $1}')"
else
  actual="$(shasum -a 256 <"$archive" | awk '{print $1}')"
fi
if [[ "$actual" != "$sha256" ]]; then
  echo "checksum mismatch for $asset" >&2
  exit 1
fi

rm -rf "$dest"
mkdir -p "$dest"
# Newer windows-latest images no longer ship unzip in Git Bash.
if command -v unzip >/dev/null 2>&1; then
  unzip -q "$archive" -d "$dest"
elif command -v python3 >/dev/null 2>&1; then
  python3 -c 'import zipfile, sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' \
    "$archive" "$dest"
elif command -v python >/dev/null 2>&1; then
  python -c 'import zipfile, sys; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' \
    "$archive" "$dest"
else
  echo "need unzip or python to extract $asset" >&2
  exit 1
fi
rm -f "$archive"

if [[ -n "${GITHUB_PATH:-}" ]]; then
  bin_dir="$dest/bin"
  if command -v cygpath >/dev/null 2>&1; then
    bin_dir="$(cygpath -w "$bin_dir")"
  fi
  printf '%s\n' "$bin_dir" >>"$GITHUB_PATH"
fi
"$dest/bin/protoc" --version
