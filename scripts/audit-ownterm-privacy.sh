#!/usr/bin/env bash
# Fails when OwnTerm regains a network path for Warp telemetry, crash upload,
# or a mandatory login flag on a shipped channel binary.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

fail() {
  echo "privacy audit: $*" >&2
  exit 1
}

require() {
  local path="$1"
  local needle="$2"
  if ! grep -F -q -- "$needle" "$path"; then
    fail "$path is missing '$needle'"
  fi
}

require app/src/bin/oss.rs "telemetry_config: None"
require app/src/bin/oss.rs "crash_reporting_config: None"
require app/src/bin/oss.rs "autoupdate_config: None"
require app/src/bin/oss.rs "WarpServerConfig::disabled()"
require crates/warp_tui/src/bin/oss.rs "telemetry_config: None"
require crates/warp_tui/src/bin/oss.rs "autoupdate_config: None"
require crates/warp_tui/src/bin/oss.rs "WarpServerConfig::disabled()"

for bin in stable dev local preview; do
  require "app/src/bin/${bin}.rs" "without_warp_services()"
  require "crates/warp_tui/src/bin/${bin}.rs" "without_warp_services()"
done

if grep -R -n --include='*.rs' -F "FeatureFlag::ForceLogin" app/src/bin crates/warp_tui/src/bin; then
  fail "channel binaries must not force a Warp login"
fi

if grep -R -n --include='*.rs' -E 'AppFocusInfo|DailyAppFocusDuration|Daily App Focus Duration|record_app_(focus|blur)\(' crates/warpui_core/src app/src; then
  fail "application focus must not collect usage duration or account identifiers"
fi

require app/src/server/telemetry/mod.rs "may_transmit_telemetry()"
require app/src/server/telemetry/collector.rs "may_transmit_telemetry()"
require app/src/crash_reporting/mod.rs "is_crash_reporting_available()"
if grep -nE 'sentry(::|_log)|sentry-log' app/src/profiling.rs app/src/persistence/sqlite.rs app/src/system/info.rs; then
  fail "resource samples and SQLite errors must stay local"
fi
require app/Cargo.toml 'heap_usage_tracking = ["jemalloc_pprof"]'

require app/src/settings/ai.rs "Channel::Oss"
require crates/warp_core/src/channel/state.rs "fn may_transmit_telemetry()"
require crates/warp_core/src/telemetry.rs "may_transmit_telemetry()"
require crates/warpui_core/src/telemetry/mod.rs "fn analytics_event_construction_enabled()"
require crates/warpui_core/src/telemetry/mod.rs "AtomicBool::new(false)"
require crates/warpui_core/src/telemetry/mod.rs "if !analytics_event_construction_enabled()"
require app/src/server/telemetry/macros.rs "may_transmit_telemetry()"
require app/src/lib.rs "may_transmit_telemetry()"
require app/src/auth/auth_manager.rs "may_transmit_telemetry()"
require app/src/autoupdate/mod.rs "may_transmit_telemetry()"
require app/src/terminal/view.rs "may_transmit_telemetry()"

python3 - <<'PY'
from pathlib import Path
import sys

def fail(message):
    print(f"privacy audit: {message}", file=sys.stderr)
    sys.exit(1)

for path in (
    "crates/warp_core/src/telemetry.rs",
    "app/src/server/telemetry/macros.rs",
):
    text = Path(path).read_text()
    guard = text.find("may_transmit_telemetry()")
    bind = text.find("let event = $event")
    if guard < 0 or bind < 0 or bind < guard:
        fail(f"{path} constructs a telemetry event before the transmit guard")

root_view = Path("app/src/root_view.rs").read_text()
init = root_view.split("pub fn init(app: &mut AppContext) {", 1)[1].split("\n}", 1)[0]
hosted = root_view.split("fn register_hosted_actions(app: &mut AppContext) {", 1)[1].split("\n}", 1)[0]
if "if ChannelState::channel() != crate::channel::Channel::Oss { register_hosted_actions(app); }" not in " ".join(init.split()):
    fail("hosted root actions must be registered only outside OSS")
for name in ("log_out", "handle_incoming_auth_url", "handle_team", "open_team",
             "open_drive", "open_cloud", "open_conversation_viewer", "join_shared",
             "create_environment", "open_codex", "open_linear"):
    action = f'"root_view:{name}'
    if action in init or action not in hosted:
        fail(f"check the hosted action boundary for {name}")
for name in ("send_feedback", "open_new", "open_settings_in_new_window", "open_mcp_settings_in_new_window", "add_file_pane"):
    if f'"root_view:{name}"' not in init:
        fail(f"local action {name} must remain available")

hits = []
root = Path(".")
for path in root.rglob("*.rs"):
    if any(part in {".git", "target"} for part in path.parts):
        continue
    text = path.read_text(errors="ignore")
    if "set_analytics_event_construction_enabled_for_test" not in text:
        continue
    allowed = {
        Path("crates/warpui_core/src/telemetry/mod.rs"),
        Path("app/src/server/telemetry/mod_tests.rs"),
    }
    if path not in allowed:
        hits.append(str(path))
if hits:
    fail("analytics event construction is enabled outside the persist test: " + ", ".join(hits))
PY

if grep -R -n --include='*.rs' -F "AIzaSyBdy3O3S9hrdayLJxJ7mriBR4qgUaUygAs" .; then
  fail "the Warp Firebase client key is embedded in Rust source"
fi

if grep -Eq -- "git push origin.*--force|git push .*--force.*origin" .github/workflows/ci.yml; then
  fail "CI must not force-push tags"
fi

require script/install-ownterm.sh "SHA256SUMS"
require script/install-ownterm.sh "ownterm_assert_download_host"
require docs/usage.md "provider.env"
require docs/usage.md "SHA256SUMS"
# shellcheck disable=SC2088 # The documentation uses a literal home-directory abbreviation.
require docs/usage.md "~/.ownterm/workflows"
require docs/usage.md "configure-provider"
require docs/usage.md "api_key_env"
require crates/ownterm_provider/src/form.rs "fn save_provider_form"
require app/src/settings_view/ownterm_provider_form.rs "OwnTermProviderFormView"
require app/src/settings_view/warp_agent_page.rs "OwnTermProviderFormWidget"
require crates/ownterm_provider/src/lib.rs "fn write_provider_file"
require crates/ownterm_provider/src/lib.rs "fn parse_model_ids"
require crates/ownterm_provider/src/lib.rs "fn suggested_models"
require crates/warp_tui/src/session.rs "ConfigureProvider"
require crates/warp_tui/src/session.rs "ListModels"
require app/src/settings_view/mod.rs "fn local_settings_nav"
require .github/workflows/ci.yml "cargo check -p warp --bin ownterm"
require .github/workflows/ci.yml "cargo check -p warp_tui --bin ownterm-tui"
require .github/workflows/ci.yml "bash script/test_install_ownterm.sh"
require .github/workflows/ci.yml "bash script/test_package_macos_dmg.sh"
require .github/workflows/release.yml "ownterm-macos-universal.dmg"
require .github/workflows/release.yml "script/package-macos-dmg.sh"
require .github/workflows/release.yml "ownterm-macos-arm64"
require .github/workflows/release.yml "ownterm-macos-x86_64"
require .github/workflows/release.yml "ownterm-linux-x86_64"
require .github/workflows/release.yml "ownterm-linux-arm64"
require .github/workflows/release.yml "ownterm-windows-x86_64"
require docs/usage.md "ownterm-macos-universal.dmg"
require docs/usage.md "OwnTerm.app"
require script/package-macos-dmg.sh "OwnTerm.app"

if grep -n -E 'releases\.warp\.dev|rudderstack|sentry\.io|segment\.(com|io)|warp\.dev' \
  script/install-ownterm.sh docs/usage.md; then
  fail "the installer or the usage guide names a Warp or telemetry host"
fi

for flag in Autoupdate Changelog CrashReporting SshRemoteServer CustomModelRouters \
  CreatingSharedSessions RemoteCodebaseIndexing SuperGrok ChatGPTSubscription \
  AgentModeComputerUse VideoRecordingEndCard CreditEquivalentBillingUsage \
  FactorySkillReferences FactoryDeferredRepositories ManagedMcpCredentialRefresh \
  CwdScopedCloudSkills SessionAgentMessages RestoreLocalSubtree; do
  require app/src/features.rs "FeatureFlag::${flag},"
done
require app/src/settings/ai.rs "fn is_server_backed_ai_available"
require app/src/tui/mod.rs "matches!(channel, Channel::Oss)"
adapter=app/src/ai/agent/api/ownterm_openai
require "$adapter/history.rs" "fn plan_turn"
require "$adapter/history.rs" "client_action::Action::CreateTask"
require "$adapter/transport.rs" "fn guard_turn"
require "$adapter/selection.rs" "fn live_attempts"
require "$adapter.rs" "fn local_tool_call_with_mcp"
require .github/workflows/ci.yml "bash script/ci/critical_tests.sh"
require script/ci/critical_tests.sh "ai::agent::api::ownterm_openai"
require .github/workflows/ci.yml 'OWNTERM_REQUIRE_NETWORK_ISOLATION: "1"'
require .github/workflows/ci.yml "bash script/test_network_denied.sh target/debug/ownterm-tui target/debug/ownterm"
require .github/workflows/ci.yml 'OWNTERM_CHECK_ABORT_RESTART: "1"'
require .github/workflows/release.yml 'needs: [source, build, packages, verify-clients]'
require .github/workflows/release.yml 'OWNTERM_CHECK_ABORT_RESTART=1'
require .github/workflows/release.yml 'scripts/macos_oss_audit.py --gui candidate/ownterm'
require .github/workflows/release.yml 'windows_network.py windows_gui.py candidate/ownterm.exe'
require .github/workflows/release.yml 'windows_network.py windows_tui.py conpty_bridge.exe candidate/ownterm-tui.exe'
# shellcheck disable=SC2016 # Match literal workflow variables.
require .github/workflows/release.yml 'release_clients.py "$stage" "$artifact" "$REVISION" --check'
require script/linux/bundle "are not supported for OwnTerm yet"

if grep -n -F 'format!("{name} {arguments_json}")' "$adapter.rs" "$adapter"/*.rs; then
  fail "an unknown tool call must never be run as a shell command"
fi

if grep -n -E 'warp\.dev|warpdotdev' app/src/util/links.rs; then
  fail "help and feedback links must not point at Warp-owned sites"
fi

bash script/test_install_ownterm.sh

echo "privacy audit: ok"
