#!/usr/bin/env bash
# Require real network isolation and trace attempted connections on Linux.
set -euo pipefail

bin="${1:-}"
if [[ -z "$bin" ]]; then
  echo "usage: $0 <path-to-ownterm-tui> [path-to-ownterm]" >&2
  exit 1
fi
if [[ ! -x "$bin" ]]; then
  echo "binary is not executable: $bin" >&2
  exit 1
fi

guard="$(dirname "$0")/ci/network_guard.py"
if [[ "$(uname -s)" == Linux ]]; then
  if [[ "${OWNTERM_REQUIRE_NETWORK_ISOLATION:-0}" == 1 ]]; then
    [[ -x "${2:-}" ]] || { echo "GUI binary required" >&2; exit 1; }
  fi
  if [[ "${OWNTERM_NETNS_READY:-0}" != 1 ]]; then
    exec unshare -rn -- bash -ec '
      ip link set lo up
      export OWNTERM_NETNS_READY=1
      if [[ $# -ge 3 ]]; then
        exec xvfb-run -a bash "$@"
      fi
      exec bash "$@"
    ' ownterm-netns "$0" "$@"
  fi
  python3 "$guard" control
  run_offline() { python3 "$guard" deny "$@"; }
elif [[ "$(uname -s)" == Darwin ]]; then
  run_offline() { sandbox-exec -p '(version 1)(allow default)(deny network*)' "$@"; }
  run_offline python3 -c '
import socket
try:
    socket.socket().connect(("127.0.0.1", 9))
except PermissionError:
    pass
else:
    raise SystemExit("network sandbox ineffective")
'
else
  echo "network isolation unavailable" >&2
  exit 1
fi

tmp_home="$(mktemp -d)"
trap 'rm -rf "$tmp_home"' EXIT

env_cmd=(env -i PATH="$PATH" TERM=xterm-256color SHELL=/bin/bash LANG=C.UTF-8
  DISPLAY="${DISPLAY:-}" XAUTHORITY="${XAUTHORITY:-}" LIBGL_ALWAYS_SOFTWARE=1 XDG_RUNTIME_DIR="$tmp_home" HOME="$tmp_home" XDG_CONFIG_HOME="$tmp_home/.config" XDG_STATE_HOME="$tmp_home/.state")

run_offline "${env_cmd[@]}" python3 "$(dirname "$guard")/offline_cli.py" "$@"
run_offline "${env_cmd[@]}" "$bin" --version >/dev/null
models_out="$(run_offline "${env_cmd[@]}" "$bin" models --provider ollama)"
grep -q "llama3.3" <<<"$models_out"
run_offline "${env_cmd[@]}" "$bin" configure-provider --provider ollama --model llama3.3 --file "$tmp_home/provider.env" >/dev/null
grep -q "provider=ollama" "$tmp_home/provider.env"
run_offline "${env_cmd[@]}" "$bin" workflow list --dir "$tmp_home/workflows" >/dev/null

if [[ "$(uname -s)" == Linux ]]; then
  python3 "$(dirname "$guard")/model_tls.py" "$bin"
  python3 "$guard" catalog "${env_cmd[@]}" "$bin"
  if [[ -n "${2:-}" ]]; then
    python3 "$(dirname "$guard")/tui_loopback.py" "$bin"
    python3 "$(dirname "$guard")/profile_cycle.py" "$bin"
    python3 "$(dirname "$guard")/profile_probe.py" "$bin"
    python3 "$(dirname "$guard")/tui_auto.py" "$bin"
    python3 "$(dirname "$guard")/tui_cancel_tool.py" "$bin"
    python3 "$(dirname "$guard")/tui_cancel_tool.py" "$bin" --late
    python3 "$guard" sessions "${env_cmd[@]}" python3 "$(dirname "$guard")/offline_sessions.py" "$bin" "$2"
    for startup in empty legacy inherited expired unreachable; do
      python3 "$guard" sessions "${env_cmd[@]}" python3 "$(dirname "$guard")/offline_sessions.py" --startup-case "$startup" \
        "$(realpath -- "$bin")" "$(realpath -- "$2")"
    done
    if [[ "${OWNTERM_CHECK_ABORT_RESTART:-0}" == 1 ]]; then
      python3 "$guard" sessions "${env_cmd[@]}" python3 "$(dirname "$guard")/offline_sessions.py" --abort-restart \
        "$(realpath -- "$bin")" "$(realpath -- "$2")"
    fi
  fi
fi

echo "network-denied check: ok"
