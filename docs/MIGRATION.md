# Migration plan

## Credential storage

On Linux and FreeBSD, start and unlock a Secret Service collection before
saving a key in Settings. OSS no longer reads or writes the encrypted file
fallback when Secret Service is unavailable. Re-enter the key in Settings or
use the configured environment variable. Verify the selected account with
**Test connection** before revoking any old token. Local servers without
authentication need no key. On macOS, unlock Keychain and allow access if
prompted. On Windows, use the same Windows account that saved the key.

## LAN model servers

HTTP is limited to localhost, 127.0.0.0/8 and ::1. Before upgrading a LAN profile,
configure TLS on the model server or a reverse proxy with a certificate trusted
by the client and valid for the server name. Use the final HTTPS URL, including
the API prefix, in Settings and update any overriding `OWNTERM_BASE_URL`.
Remove fragments and query parameters except `api-version`. Store credentials separately.
For example, replace `http://studio.local:11434/v1` with `https://studio.local/v1`
if the proxy listens on port 443 and keeps the same path. Test the connection
and refresh the catalog before sending a prompt. Model requests bypass system
proxies and reject redirects, including redirects to HTTPS.

Alternatively, run `ssh -N -L 127.0.0.1:11435:127.0.0.1:11434 studio.local`
after verifying the host key and use `http://127.0.0.1:11435/v1` while the tunnel
is active. The remote model still receives the prompt.

## Fork maintenance

This is a staged removal plan, not a blind text replacement. Deleting account
types before their dependencies are understood is likely to break terminal
startup and preferences.

## Phase 0 — reproducible baseline

- Check out the public fork into `upstream/`.
- Read the repository `AGENTS.md` before editing.
- Build the OSS binary unchanged with the documented scripts.
- Record platform, toolchain, commit, build command, and startup behavior.
- Add a CI job that builds the unmodified baseline.

Exit criterion: a clean build and a smoke-tested shell session.

## Phase 1 — inventory and denylist

Run `python3 scripts/audit-services.py` and follow the [review checklist](SERVICES.md).
Use `bash scripts/audit-warp-services.sh` for a broader upstream search.

Initial areas to inspect include:

- authentication, account, team, workspace, entitlements, billing, credits;
- Warp Drive and cloud object sync;
- Oz/cloud-agent orchestration and hosted inference;
- analytics, experiments, remote feature flags, Sentry/crash upload;
- update/release services, referral, marketing, admin, and enterprise policy;
- settings views for plans, usage, organizations, and hosted API keys.

Exit criterion: every outbound endpoint and business-facing module has an owner
and disposition.

## Phase 2 — offline terminal shell

- Make authentication optional, then remove it from the startup state machine.
- Replace remote feature gates with compile-time/local defaults.
- Disable cloud initialization and network retries.
- Keep terminal, PTY, renderer, input, tabs/panes, blocks, themes, search,
  completions, keybindings, command palette, and local settings.
- Remove business navigation and unreachable assets.

Exit criterion: a new profile can launch and use a shell with networking denied.

## Phase 3 — direct BYOK inference

- Extract the provider-neutral request and event types.
- Implement an OpenAI-compatible adapter, including SSE streaming and tools.
- Anthropic Messages and OpenAI Responses have native adapters. Gemini uses the
  OpenAI-compatible endpoint. Native Google streaming remains future work.
- Add secure credential storage and a provider settings screen.
- Ensure custom base URLs and model selections persist locally.
- Remove the client-to-Warp GraphQL inference path.

Exit criterion: the agent works against a selected provider while Warp domains
are blocked, and logs contain no credentials.

## Phase 4 — debranding and packaging

- Rename bundle/application IDs, binaries, channels, config paths, protocol
  handlers, desktop files, icons, and user-facing copy.
- Replace product links and support contacts.
- Keep copyright, AGPL, MIT, third-party notices, and fork attribution.
- Add a migration note for users with existing Warp configuration; never read
  or upload it silently.

Exit criterion: no product identity suggests endorsement by Warp.

## Phase 5 — hardening and release

- Add provider contract tests with recorded, secret-free fixtures.
- Test cancellation, retry boundaries, proxy settings, invalid certificates,
  oversized context, malformed SSE, and tool-call validation.
- Run secret scanning and dependency/license checks.
- Publish source and reproducible build instructions with every binary release.

Exit criterion: signed artifacts correspond to a public tagged source commit.

## Model pins and Auto

The old shared `~/.ownterm/session-model` file is ignored. Its contents stay on disk for
reference and cannot automatically activate a cloud provider. To keep a model across launches,
set it as the default in Settings or `provider.env`. To override Auto in just one shell, run
`ownterm-tui pin-model --session "$WARP_SESSION_ID" ollama/llama3.3` in that shell. Substitute
`auto` for the last argument to clear the override. Each new bootstrapped shell has a new
numeric ID. In Settings the pin applies to the terminal ID shown when the form opened.
An explicitly exported `OWNTERM_SESSION_MODEL` supplies a process-wide default pin.

Auto now stays within the configured provider unless you explicitly list permitted providers
in `OWNTERM_AUTO_PROVIDERS`. For example, `ollama,lmstudio` permits both presets. To prohibit
all remote model connections even for manually selected profiles, set `OWNTERM_LOCAL_ONLY=1`.


## Profile-specific credentials

Prefer an absolute `OWNTERM_PROVIDER_FILE` when starting OwnTerm from multiple directories. Credentials and cached catalogs tied to an older relative profile path require a fresh selection or refresh. OwnTerm leaves the old records untouched. This prevents a second directory with the same relative filename from inheriting the first account.

For an endpoint configured in the custom model picker, use its unique model identifier to select it. If two endpoints share an identifier, give them distinct identifiers before trying again. To use the same service through an OwnTerm preset or Auto, configure that profile separately. Selecting a matching host alone does not transfer a key from the custom endpoint list.
