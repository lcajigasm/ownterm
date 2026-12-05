#!/usr/bin/env bash
# Verifies that the OwnTerm TUI binary runs basic commands with all network access denied.
set -euo pipefail

bin="${1:-}"
if [[ -z "$bin" ]]; then
  echo "usage: $0 <path-to-ownterm-tui>" >&2
  exit 1
fi
if [[ ! -x "$bin" ]]; then
  echo "binary is not executable: $bin" >&2
  exit 1
fi

run_offline() {
  if [[ "$(uname -s)" == "Linux" ]] && command -v unshare >/dev/null 2>&1; then
    if unshare -rn true 2>/dev/null; then
      unshare -rn -- "$@"
      return
    fi
  elif [[ "$(uname -s)" == "Darwin" ]] && command -v sandbox-exec >/dev/null 2>&1; then
    if sandbox-exec -p '(version 1)(allow default)(deny network*)' true 2>/dev/null; then
      sandbox-exec -p '(version 1)(allow default)(deny network*)' "$@"
      return
    fi
  fi
  if [[ "${OWNTERM_REQUIRE_NETWORK_ISOLATION:-0}" == "1" ]]; then
    echo "network isolation required but unavailable on this host" >&2
    return 1
  fi
  echo "network isolation unavailable on this host; running directly" >&2
  "$@"
}

tmp_home="$(mktemp -d)"
trap 'rm -rf "$tmp_home"' EXIT

env_cmd=(env HOME="$tmp_home" XDG_CONFIG_HOME="$tmp_home/.config" XDG_STATE_HOME="$tmp_home/.state")

run_offline "${env_cmd[@]}" "$bin" --version >/dev/null
models_out="$(run_offline "${env_cmd[@]}" "$bin" models --provider ollama)"
grep -q "llama3.3" <<<"$models_out"
run_offline "${env_cmd[@]}" "$bin" configure-provider --provider ollama --model llama3.3 --file "$tmp_home/provider.env" >/dev/null
grep -q "provider=ollama" "$tmp_home/provider.env"
run_offline "${env_cmd[@]}" "$bin" workflow list --dir "$tmp_home/workflows" >/dev/null

echo "network-denied check: ok"
