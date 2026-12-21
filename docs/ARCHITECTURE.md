# OwnTerm architecture

OwnTerm is the Warp client built on the `Channel::Oss` channel with every hosted service switched off. This note says where the fork's behavior lives. The gap list is [ROADMAP.md](ROADMAP.md).

## What is switched off, and where

| Concern | Mechanism |
| :--- | :--- |
| Warp servers | `WarpServerConfig::disabled()` and `OzConfig::disabled()` in `crates/warp_core/src/channel/config.rs` use the non-network scheme `ownterm-disabled`. Authenticated requests and GraphQL reject disabled services before transport. The OSS binaries (`app/src/bin/oss.rs`, `crates/warp_tui/src/bin/oss.rs`) use them. |
| Telemetry, crash upload, updater | `telemetry_config`, `crash_reporting_config`, and `autoupdate_config` are `None`. `ChannelState::may_transmit_telemetry()` guards event construction. |
| Cloud features | `OWNTERM_OSS_DISABLED_FEATURES` in `app/src/features.rs` removes cloud, billing, account, updater, and server-backed AI flags after the normal flag set is computed. |
| Sign-in | Startup authentication is skipped for the OSS channel in `app/src/lib.rs`, `app/src/root_view.rs`, and `app/src/tui/mod.rs`. |

`scripts/audit-ownterm-privacy.sh` fails CI when one of these anchors disappears.

## Local agent

Upstream, the client sends a request to Warp's agent service and applies the stream of client actions it gets back. On the OSS channel, `generate_multi_agent_output` (`app/src/ai/agent/api/impl.rs`) calls `ownterm_openai::generate` instead, which plays the service's part on this machine:

```text
input (query or tool results)
        |
   plan_turn ── creates the root task on the first turn and records the input
        |       as task messages, because no server echoes it back
        |
 build_chat_messages ── system prompt + task history -> protocol request
        |
   stream_turn ── POST to the configured endpoint, SSE or JSON in, client actions out
        |
 client runs the tool calls and sends their results as the next request
```

The task's messages are the only conversation state. Each request rebuilds the chat history from them, so a tool result reaches the model on the following request without any state in the adapter.

The [adapter](../app/src/ai/agent/api/ownterm_openai.rs) translates between local tasks and the provider. Its [selection module](../app/src/ai/agent/api/ownterm_openai/selection.rs) resolves explicit choices before Auto. The [history builder](../app/src/ai/agent/api/ownterm_openai/history.rs) assembles the approved context. The [transport](../app/src/ai/agent/api/ownterm_openai/transport.rs) owns the request deadline, cancellation, retries and response limits.

The private [Chat](../app/src/ai/agent/api/ownterm_openai/chat_completions.rs), [Responses](../app/src/ai/agent/api/ownterm_openai/responses.rs) and [Messages](../app/src/ai/agent/api/ownterm_openai/anthropic.rs) modules encode requests and parse streaming events. Some compatible servers return [complete JSON](../app/src/ai/agent/api/ownterm_openai/complete.rs) despite a streaming request. Tool calls require a terminal success marker in either case. [Token counts](../app/src/ai/agent/api/ownterm_openai/usage.rs) come from the provider when supplied. OwnTerm does not infer a price from them.

The following rules apply across protocols.

- A tool call runs only when its name is one of OwnTerm's built-in tools or an advertised local MCP tool and its arguments parse. Unknown names, malformed arguments, and calls cut off by the output limit become a notice in the transcript.
- The tool calls of one reply share one assistant message, and every call is answered by a tool message, including calls the user cancelled.
- The system message carries the session's working directory, operating system, shell, and project rule files. Attached blocks, selections, and files travel with the user message.
- Large tool results, attachments, and old turns are trimmed before the request is sent (`MAX_TOOL_OUTPUT_CHARS`, `MAX_ATTACHMENT_CHARS`, `OWNTERM_MAX_HISTORY_CHARS`).
- An explicit rejection of tool support can trigger one retry without tools before any output is committed. A partial response prevents that retry.

## Provider configuration

`crates/ownterm_provider` owns everything about which endpoint and model to call:

- `lib.rs`: provider presets, `ApiProtocol` (`OpenAiChatCompletions`, `OpenAiResponses`, `AnthropicMessages`), `~/.ownterm/provider.env`, URL rules (HTTPS except for loopback and localhost, including HTTPS for all LAN servers).
- `models_cache.rs`: persisted live `/models` catalogs (`~/.ownterm/models-cache.json`) for the Settings picker and agent selector.
- `auto.rs`: the `auto` model, which ranks `catalog.json` by price within the selected provider or explicit `OWNTERM_AUTO_PROVIDERS` list, subject to `OWNTERM_LOCAL_ONLY` (includes free local open-weight entries for Ollama / LM Studio / vLLM / MLX / llama.cpp).
- `agent_tools.rs`: the tool schemas sent to the model and the parser for its tool calls.
- `form.rs`, `workflows.rs`: the Settings form and local workflow files.

API keys are read from an environment variable (`api_key_env`, `OWNTERM_<PROVIDER>_API_KEY`, `ANTHROPIC_API_KEY` / Claude OAuth setup tokens, or `OWNTERM_API_KEY`) or the platform credential store via `OwnTermProviderFormView` / `ApiKeyManager`, and are never written to `provider.env`. Local loopback/LAN endpoints may run without a key. There is still no native Google Gemini adapter (`streamGenerateContent`); Gemini works today via the OpenAI-compatible preset.

## Packaging

`.github/workflows/release.yml` builds `ownterm` and `ownterm-tui` for macOS (`arm64` and `x86_64`), Linux (`x86_64` and `arm64`), and Windows (`x86_64`) on a version tag and publishes all archives (`.tar.gz`, Windows `.zip`), the macOS universal disk image, third-party licenses, and `SHA256SUMS`. On macOS, `script/package-macos-dmg.sh` Developer ID–signs `OwnTerm.app`, notarizes and staples the ticket onto the `.app`, then builds, notarizes, and staples the DMG. The Homebrew tap follows that release and refuses a cask bump unless the released `.app` has a stapled notary ticket. The macOS archives contain signed executables. Windows signing depends on the configured certificate. Verify archive checksums and provenance separately. `script/bump-version.sh` keeps `app/Cargo.toml`, `crates/warp_tui/Cargo.toml`, `Cargo.lock`, Windows installer manifests, and the bundle metadata on the same version.
