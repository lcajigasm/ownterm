# Using OwnTerm

OwnTerm is a local terminal. The shell works without an account. Agent requests go only to the external or local model provider you configure (Anthropic Messages, OpenAI Chat Completions, or OpenAI Responses). Nothing in this guide signs you into Warp or sends a usage report.

## Install or update

On Linux the installer checks both programs with the system glibc loader before
replacing either installed file. If it reports a missing library or version, keep
your existing installation and use a build compatible with your distribution.
For example, the published v0.13.5 Linux ARM64 archive requires glibc 2.39.
It runs on Ubuntu 24.04 ARM64. Ubuntu 22.04 ARM64 ships an older glibc.

From a checkout of this repository:

```bash
bash script/install-ownterm.sh
```

Use Python 3 and a current GitHub CLI with `gh attestation verify`. The installer checks the GitHub-hosted release workflow signature on `SHA256SUMS`, verifies the archive digest, then replaces `ownterm` and `ownterm-tui` in `~/.local/bin`. GitHub CLI may require authentication or network access for trust data, including with `--from-dir`. This is separate from using the terminal, which requires no account. Add `~/.local/bin` to `PATH` and repeat the command to update. To pin a signed release, use `--tag vX.Y.Z` with its exact tag. The authenticated manifest must include that version's CycloneDX inventory.

For releases through v0.13.5 that predate signature bundles, the installer requires an explicit opt-in and a pinned tag. This checks only file integrity. A compromised source could replace both the archive and its checksum. Prefer a signed release or the notarized macOS disk image when available.

```bash
bash script/install-ownterm.sh --allow-legacy-checksum --tag v0.13.5
```

To verify a signed release manually, run these commands in a new directory and stop if any step fails.

```bash
set -e
base=https://github.com/lcajigasm/ownterm/releases/latest/download
asset=ownterm-macos-arm64.tar.gz
for file in SHA256SUMS SHA256SUMS.sigstore.json "$asset"; do
  curl -fsSL -o "$file" "$base/$file"
done
gh attestation verify SHA256SUMS --bundle SHA256SUMS.sigstore.json \
  --repo lcajigasm/ownterm --signer-workflow lcajigasm/ownterm/.github/workflows/release.yml \
  --deny-self-hosted-runners
awk -v file="$asset" '$2 == file { print }' SHA256SUMS | shasum -a 256 -c -
```

The versioned CycloneDX inventory describes all Cargo.lock packages, including development and platform-specific dependencies. The release includes a separate `SBOM.sigstore.json` attestation for the packaged payloads. Windows executable signing additionally requires the publisher to configure both `WINDOWS_CERT_PFX_BASE64` and `WINDOWS_CERT_PASSWORD`. Partial configuration or an invalid signature stops publication.

Use the asset name for your machine: `ownterm-macos-arm64.tar.gz` (Apple Silicon), `ownterm-macos-x86_64.tar.gz` (Intel Mac), `ownterm-linux-x86_64.tar.gz`, `ownterm-linux-arm64.tar.gz`, or `ownterm-windows-x86_64.zip` / `ownterm-windows-x86_64.tar.gz`.

You can also open `ownterm-macos-universal.dmg` and drag `OwnTerm.app` to Applications. That app is the `ownterm` binary for both Apple Silicon and Intel. Releases sign, notarize, and staple the notary ticket on `OwnTerm.app` before packaging the DMG (and staple the DMG too), so Gatekeeper accepts the app after a Finder or brew copy. The Homebrew tap rejects a cask bump when that `.app` ticket is missing. If the two builds cannot be combined, the release has `ownterm-macos-arm64.dmg` and `ownterm-macos-x86_64.dmg` instead. The `.tar.gz` archives stay on the release for this installer.

## First launch

Start `ownterm`. There is no signup step. With no model configured, the prompt shows **No AI provider**. Settings opens on the agent page and leaves out billing, teams, and Warp Drive. The shell still runs.

You can leave the model unset and use OwnTerm as a terminal. Set a provider when you want the agent.

Each bounded scrollback grid enforces both a 32 MiB text limit and the configured
row limit. The older rows are discarded first, including entire multibyte characters.
Styles, visible cells and saved sessions use separate storage.

## Images in terminal output

The desktop renderer handles inline iTerm images and Kitty placements when enabled.
Inline SVG is rejected. Sixel output is skipped through its terminator. For a text-only session, including
the headless TUI, choose plain output in the producing command. An SSH connection
does not add image support to the terminal displaying it.

The decoder limits bitmaps to 16,384 pixels per axis and 16,777,216 pixels across
all frames, with up to 512 frames. The terminal checks the requested raster size
again at display scale. A grid tracks up to 4,096 placements. Each terminal has
its own image identifiers and retains up to 4,096 metadata records. Raw assets
share a 320 MB cache with up to 4,096 entries. Resized terminal images share a
separate 128 MiB cache. Older images may disappear from scrollback as the caches
fill. These limits apply to cached data, not total process memory.

## Provider

Choose a model in Settings, in the provider file, through a session pin or with `OWNTERM_MODEL`. A key by itself never enables inference. `auto` ranks eligible catalog models by price within the selected provider. Set `OWNTERM_AUTO_PROVIDERS` to explicitly allow a list of providers. Set `OWNTERM_LOCAL_ONLY=1` to restrict model requests to loopback servers. This restriction applies to retries and tool continuations too. Auto can fall back within the authorized set, and the choice is logged. See the README section "Auto mode". Environment variables override `~/.ownterm/provider.env`. The file accepts `provider`, `model`, `base_url`, and optionally `api_key_env`. It is rejected if it contains `api_key`, `token`, or `secret`. Put a cloud key in the environment variable named by `api_key_env` (default `OWNTERM_API_KEY`).

The installer can write the non-secret fields:

```bash
bash script/install-ownterm.sh --provider ollama --model llama3.3
```

Or edit the file yourself:

```
provider=ollama
model=llama3.3
```

`ownterm-tui configure-provider` writes that file. It does not store an API key.

```bash
ownterm-tui configure-provider --provider ollama --model llama3.3
```

Settings does the same write. Open Settings, stay on **Agent**, and use **Model provider**. Click **Fetch models** to query the endpoint's live `/models` catalog, **Test connection** to check catalog access, or pick from the static list. Use **Test inference** to check a model after reviewing the possible cost. Base URL can stay on the preset default. You can optionally paste an API key or Claude OAuth / setup token (`sk-ant-api...` or `sk-ant-oat...`) to store it using macOS Keychain, Windows DPAPI or Secret Service on Linux and FreeBSD; credentials are never written to `provider.env`. The environment variable field (`OWNTERM_API_KEY` unless you set another, saved as `api_key_env`) and standard provider variables (`ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, etc.) override stored credentials when set. Validation errors stay on that form.

`ownterm-tui models --provider ollama` prints the last observed model IDs and cache age, or built-in suggestions if never queried. A cached model may no longer be loaded. An empty successful catalog clears old IDs. You can always type a custom ID. Offline listing makes no network requests. Pass `--live` to fetch `/models` from the endpoint, and `--base-url` when the preset needs one or to point at your own server.

| `provider` | Protocol | Default base URL | Key required | Standard environment variables |
| :--- | :--- | :--- | :--- | :--- |
| `anthropic` | Anthropic Messages | `https://api.anthropic.com/v1` | yes | `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_AUTH_TOKEN` |
| `openai` | OpenAI Chat | `https://api.openai.com/v1` | yes | `OPENAI_API_KEY` |
| `gemini` | OpenAI Chat | `https://generativelanguage.googleapis.com/v1beta/openai` | yes | `GEMINI_API_KEY`, `GOOGLE_API_KEY` |
| `openrouter` | OpenAI Chat | `https://openrouter.ai/api/v1` | yes | `OPENROUTER_API_KEY` |
| `xai` | OpenAI Chat | `https://api.x.ai/v1` | yes | `XAI_API_KEY` |
| `groq` | OpenAI Chat | `https://api.groq.com/openai/v1` | yes | `GROQ_API_KEY` |
| `deepseek` | OpenAI Chat | `https://api.deepseek.com/v1` | yes | `DEEPSEEK_API_KEY` |
| `mistral` | OpenAI Chat | `https://api.mistral.ai/v1` | yes | `MISTRAL_API_KEY` |
| `together` | OpenAI Chat | `https://api.together.xyz/v1` | yes | `TOGETHER_API_KEY` |
| `fireworks` | OpenAI Chat | `https://api.fireworks.ai/inference/v1` | yes | `FIREWORKS_API_KEY` |
| `perplexity` | OpenAI Chat | `https://api.perplexity.ai` | yes | `PERPLEXITY_API_KEY` |
| `azure` | OpenAI Chat | set `base_url` | yes | `AZURE_OPENAI_API_KEY` |
| `ollama` | OpenAI Chat | `http://127.0.0.1:11434/v1` | no | — |
| `lmstudio` | OpenAI Chat | `http://127.0.0.1:1234/v1` | no | — |
| `llamacpp` | OpenAI Chat | `http://127.0.0.1:8080/v1` | no | — |
| `vllm` | OpenAI Chat | `http://127.0.0.1:8000/v1` | no | — |
| `mlx` | OpenAI Chat | `http://127.0.0.1:8080/v1` | no | — |
| `localai` | OpenAI Chat | `http://127.0.0.1:8080/v1` | no | — |
| `jan` | OpenAI Chat | `http://127.0.0.1:1337/v1` | no | — |
| `compatible` | OpenAI Chat | set `base_url` | no | — |
| `anthropic-compatible` | Anthropic Messages | set `base_url` | no | `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` |
| `openai-responses` | OpenAI Responses | set `base_url` | no | `OPENAI_API_KEY` |

### First local chat

Choose Ollama or LM Studio and start its server yourself. Load a model that fits your machine. OwnTerm never starts a model service or downloads weights during setup. In a shell on the same host as the client, run the matching catalog command.

```sh
export OWNTERM_LOCAL_ONLY=1
ownterm-tui models --provider ollama --live
# Alternatively, for LM Studio
ownterm-tui models --provider lmstudio --live
```

Copy the exact identifier returned by the server, including any tag. Replace the example ID and provider below. The configuration command updates the active provider file. The last line limits this invocation to chat.

```sh
ownterm-tui configure-provider --provider ollama --model qwen2.5:0.5b
OWNTERM_EXCLUDE_CONTEXT=tools ownterm-tui
```

For a GUI launched outside that shell, use **Settings → Agent → Model provider**, select the same preset, fetch models and save your selection. Environment variables exported in a shell only affect processes that inherit them. Start the first message with `[[preview]] [[omit=tools]]` to check the destination before sending.

| Symptom | What to check |
| --- | --- |
| Connection refused | Check the server process, port and host. Over SSH, loopback belongs to the machine running OwnTerm. |
| Empty live list or unknown model | Load the model in the server and refresh. A cached identifier may have been removed. |
| Catalog route unavailable | Confirm that the URL points to the API base. Enter the ID manually if the server only supports inference. |
| Model fails to load | Check server logs for memory pressure. Try a smaller model or smaller context window if memory is exhausted. |
| Context limit reached | Start a new conversation or exclude history and attachments. |
| Tools rejected | Start a chat with `[[omit=tools]]` or choose a model with tool support. |

### Private configuration files

Use an absolute home directory. OwnTerm checks the managed `~/.ownterm` directory and the subdirectories for profiles, session models, local workflows and trusted rules before use. Keep them as ordinary directories. Symbolic links and Windows junctions in these positions are rejected. An explicit `OWNTERM_PROVIDER_FILE` can select an existing regular file in another directory.

Provider files and session model selections have a 16 KiB limit. The model catalog cache has a 16 MiB limit. If a save fails, the previous file remains in place until the atomic rename succeeds. Check disk space, ownership and file size before retrying. Back up a damaged file before replacing it. An abrupt exit can leave a private temporary file. The next launch reads the named configuration file.

### Named provider profiles

![Local profiles expanded in Settings on macOS](screenshots/ownterm-profiles.png)

In **Settings → Agent → Model provider → Local profiles**, create a template from
the current draft or import a provider file by absolute path. **Load draft** clears
the key field and lets you review the URL, model and environment variable before
saving. **Validate offline** checks the draft locally. Catalog requests contact the
server. A successful catalog request does not prove that inference works.

```sh
ownterm-tui profile create lab --provider ollama --model llama3.2
ownterm-tui profile duplicate lab experiment
ownterm-tui profile list
ownterm-tui profile show lab
profile=$(ownterm-tui profile path lab) && OWNTERM_PROVIDER_FILE="$profile" ownterm-tui profile diagnose
profile=$(ownterm-tui profile path lab) && OWNTERM_PROVIDER_FILE="$profile" ownterm-tui
ownterm-tui profile delete experiment --yes
```

`profile show lab` describes the saved template. Use `profile diagnose` in the
shell that launches OwnTerm to inspect what this process would use, including
environment overrides and the credential source. Both checks work offline.
A pin set inside another terminal is private to that terminal. With Auto, the
final target can change when a request is routed.

With a pre-existing configuration, run `ownterm-tui profile import personal` to
copy the current provider file, or supply a path as the last argument. The original
is left in place. Names are case-insensitively unique, start with a letter or digit,
and use up to 64 ASCII letters, digits, underscores or hyphens. Reserved device
names are excluded. Imports and copies preserve `api_key_env` and never copy
keychain records. Check the destination host and the chosen variable before
using a template from someone else. Deleting a template leaves credentials intact.

`profile show` reports the template and preset defaults without querying the server.
It omits URL paths and query strings. Capabilities come from the bundled catalog
and may differ on custom servers. Session pins and environment overrides can
change what the running application uses.

### Test a profile without activating it

Use `ownterm-tui profile test lab --catalog` for one model-list request.
The result tells you whether the configured model was listed. Some servers
allow model discovery even when inference is unavailable.

For a real generation, select a specific model and use
`ownterm-tui profile test lab --inference --confirm-cost`. **This may incur
a charge.** The desktop equivalent is **Test inference** followed by
**Send test** after reviewing the destination and model. The desktop tests
the current draft. The CLI uses the named file, including its credential
reference, and ignores the active profile's generic `OWNTERM_API_KEY`.

The test sends one non-streaming request with the fixed text “Reply with OK.”
and an output limit of 64 tokens. It sends no project files, tools, terminal
output or chat history. It checks for a nonempty text response and discards
the answer. It does not activate the profile or retry another model. A timeout
can occur after the provider has processed the request. Check usage before
trying again. Streaming and tool support require separate checks.

### Choosing credentials and profiles

| Field | Order of preference |
| --- | --- |
| Provider and model | Explicit picker selection or CLI command for its own operation, session pin for routing, environment, provider file |
| Server | Explicit URL in the form or CLI, matching provider's environment override, matching profile file, preset |
| Credential at a preset URL | Named `api_key_env` if configured. Otherwise provider-specific OwnTerm variable, standard provider variables, then `OWNTERM_API_KEY` for the active cloud preset only. In Settings, a newly entered key takes precedence over the stored credential after environment lookup. Saving the form makes that key available to chat |
| Credential at another URL | Set a dedicated `api_key_env` or save a key for that exact profile. Existing preset keys are never transferred |

Use one file and variable per account. The absolute profile path, provider, protocol, catalog URL, inference URL and variable name separate cached records. Relative values of `OWNTERM_PROVIDER_FILE` resolve from the client working directory. Use an absolute path for the same account in the GUI and TUI. A credential from a custom endpoint in the model picker is used only for that exact selection. Duplicate custom model identifiers must be resolved before inference can start. Editing the URL clears the key field and resets the variable name. Choose a dedicated variable or enter a key for the new URL. Switching providers also resets the address to the new preset. A changed URL does not reuse credentials saved for a different URL.

**Upgrading from catalog-only credential matching.** Two inference routes can share a catalog, so OwnTerm ignores old profile-specific keys and cached catalogs without deleting those entries. Keep your provider files and environment variables. Standard preset keys in the default configuration still work. For a custom endpoint or a separate profile file, verify the server address and re-enter any previously stored key in Settings. If you use a named environment variable, keep using it. Select **Fetch models** to refresh the catalog when ready to contact the server.

```bash
export OWNTERM_PROVIDER_FILE="$HOME/.ownterm/work.env"
ownterm-tui configure-provider --provider compatible --model my-model \
  --base-url https://model.example.org/v1 --api-key-env WORK_MODEL_KEY
ownterm-tui models --provider compatible --live
```

HTTP is accepted only for localhost and loopback. Use [HTTPS for LAN servers](MIGRATION.md#lan-model-servers).

### Session budget and Auto

Set `OWNTERM_SESSION_BUDGET_USD` before launching the client to limit estimated
chat and agent costs per terminal session. For example, start the TUI with
`OWNTERM_SESSION_BUDGET_USD=0.50 ownterm-tui`. Use a nonnegative decimal with
up to six fractional digits. Unset the variable to disable the limit. In the GUI
the application process must inherit the variable. Changing it inside a running
shell only affects clients launched from that shell.

The limit uses the dated [bundled catalog](../crates/ownterm_provider/catalog.json).
Actual provider rates, taxes and billing rules can differ. Set a provider-side
limit for a billing guarantee. The counter belongs to one terminal in one process
and resets on restart. Separate terminals have separate budgets. External programs,
MCP services and separately confirmed profile tests are outside this counter.

- Auto classifies the latest prompt. It also estimates input at three serialized
  bytes per token, including history and tool definitions. When possible it selects
  a model with room for that input and a reply. Otherwise the history fitting
  rules still apply. Unknown prices rank behind known prices.
- With a limit, custom routes, unknown or approximate prices, and missing session
  IDs block inference. Zero permits catalogued free models at their standard local
  endpoints. A local catalog lookup can still occur. Preview sends no inference.
- Before each attempt the client reserves the full catalog context as input plus
  up to 8192 output tokens. A short prompt can therefore be refused even if its
  expected cost is small. Retries and fallbacks draw on the same balance.
- The response compares estimated input with reported tokens when available.
  Charges are rounded up to a millionth of a dollar. An incomplete usage report,
  disconnect or cancellation leaves the full reservation in place. If reported
  usage exceeds the session limit, further requests are blocked.

### Reviewing agent context

In an agent prompt, start with `[[preview]]` to see the proposed request locally before sending. For example, try `[[preview]] [[omit=paths,blocks,history]] Explain this error`. Review the destination, model, size and JSON for each candidate. Long previews show only the beginning and end. The preview is part of the local conversation and is excluded from subsequent inference. Remove only `[[preview]]` and submit again to send. This creates a fresh request, so attachments, provider availability and project state can change between the two actions.

Use `[[omit=...]]` to exclude selected text (`text`), terminal blocks (`blocks`), file attachments (`files`), directory and filename metadata (`paths`), project and user instructions (`rules`), tool output (`results`), all model tools (`tools`), earlier turns (`history`) or shell and OS metadata (`system`). Exclusions accumulate in the conversation, including after a tool call. Start a new conversation to reset them. Set `OWNTERM_EXCLUDE_CONTEXT` to a comma-separated list for a minimum policy across conversations. Exclusions operate on fields. Literal text in your prompt, tool arguments or a file can still contain a path or a secret. Review those separately.

To use plain chat, launch with `OWNTERM_EXCLUDE_CONTEXT=tools` or start your prompt with `[[omit=tools]]`. The client omits the tool definitions and rejects unsolicited calls. Existing history is separate. Use `[[omit=tools,history]]` to leave previous turns out as well.

## Agent tools

In the agent editor, entering a disabled Warp command such as `/handoff`,
`/upgrade` or `/remote-control` keeps the draft for editing. OwnTerm displays
a local notice instead of sending that text to your provider. This applies
to the exact command name, including after `/queue`. If a disabled command is
already at the front of the desktop queue, edit or remove that row to let
later prompts run in order. A path such as `/host/project/file` is ordinary
prompt text. To ask about a disabled command, start with a question such as
“Explain what /handoff does”. Shell mode keeps its usual path handling.

The five built-in tools run commands, read files, search text, match file paths
and apply search-and-replace edits. Check the command or diff, working directory
and host before approving. The tool runs where the session lives. Its result can
be sent to the selected model, including a remote provider. Use the context
controls above to exclude tools or results.

OwnTerm stops a model response after 8 MiB, five minutes without stream events
or 15 minutes for the request. The 15 minutes include catalog checks, retries,
switching providers and reading error responses. Stopping a request cancels
pending transport work and discards undelivered tool calls. The provider may
already have received the request. The adapter checks for duplicate tool IDs and
allows up to 64 calls and three identical calls in the history since your last
instruction. A tool result is shortened to 30,000 characters for model context.
These limits do not impose a time limit on an independent shell process.

In the GUI and TUI, Ctrl+C interrupts a running agent command. For a local
Unix shell, OwnTerm waits one second, then sends SIGTERM only if the agent
still controls the same command in the same foreground group and shell session.
On macOS and Linux, OwnTerm also checks that the group leader is still a live
direct child of the shell with the same process start time. If the group
survives SIGTERM for another second, OwnTerm repeats those checks before
sending SIGKILL. This final signal prevents applications from saving changes
or cleaning up temporary files.

Processes that leave the group or outlive its leader can keep running.
OwnTerm skips escalation when it cannot verify ownership. Check what is
still running before retrying a command with side effects. Stopping the
agent does not undo changes already made.

With SSH, the local client can exit before the remote shell receives Ctrl+C.
If the connection drops, reconnect to the same host and inspect the job and
its output before retrying. A new prompt or a reply from another model only
confirms local recovery. Closing the SSH client cannot confirm remote exit.

## Local workflows

Workflows in `~/.ownterm/workflows` show up in command search and in the `/` menu. They are files on this machine. Warp Drive is not involved. `ownterm-tui workflow add` writes that YAML. `{{name}}` in the command becomes a prompted argument. Command search and the `/` menu load the file without a restart.

```bash
ownterm-tui workflow add --name "Git status" --command "git status --short" --description "Show the working tree status"
ownterm-tui workflow list
```

`~/.ownterm/workflows/git-status.yaml`:

```yaml
---
name: "Git status"
command: "git status --short"
description: "Show the working tree status"
arguments: []
---
```

Several workflows may share one YAML file, separated by `---`. Restart is not required after you save the file; the directory is watched.

## Headless TUI

See [TUI over SSH](TUI-SSH.md) for tmux, reconnection, signals and the location of tools and model servers.

Run `ownterm-tui --help` for the available commands. The interactive console runs inside an existing terminal, including over SSH. It shares the provider file and `~/.ownterm/workflows` directory with the GUI on the same host and account. On a remote host configure them there. Desktop windows, panes and the graphical Settings form are GUI features.

## What stays on this machine

- The installer downloads from GitHub Releases. GitHub CLI verifies provenance and may fetch trust data. The installer checks the archive digest before writing the binaries.
- The shipped app does not enable the built-in updater, so it does not download builds on its own.
- Analytics events are not constructed or uploaded.
- Agent traffic goes to the endpoint in your provider file or environment, and nowhere else for inference.


### Before sharing a conversation or diagnostics

OwnTerm filters known provider tokens from agent copies, conversation exports and
diagnostic log bundles. The filter looks for the exact token and its JSON-escaped
form. It cannot recognize every secret, including credentials that have been
removed or rotated since a log was written. Review the output before sharing it.
This filter does not erase the original logs, shell history or conversation data.
The terminal's secret display settings are separate. Check that the selected
mode has active patterns before sharing your screen.

Conversation exports use a private temporary file and an atomic replacement in
an existing directory. On Unix the exported file has mode 0600. A log bundle
includes rotated logs and refuses a symbolic link or an individual log larger
than 64 MiB. The bundle stays on your machine.

## Project instructions

In the desktop app, open **Settings → Agent → Project trust**, choose the local folder and read all pages before approving a rule. The same panel can inspect a project’s `.cursor/hooks.json` without enabling it. For the equivalent read-only inspection from a shell, run `ownterm-tui rules list --file .cursor/hooks.json`.

Review rules on the machine running OwnTerm, from the agent's working directory. Opening a repository does not grant its rules permission to enter model requests. Run `ownterm-tui rules list` for standard files or select a specific file. The preview quotes lines so terminal control characters remain visible.

```bash
ownterm-tui rules list --file .ownterm/rules.md
ownterm-tui rules trust --file .ownterm/rules.md --sha256 "<reviewed-digest>"
ownterm-tui rules revoke --file .ownterm/rules.md
```

Replace `<reviewed-digest>` with the printed SHA-256. Approval requires interactive confirmation. It is scoped to the local directory, file path and exact content. Use `--root /absolute/project/path` to select an alternate working directory. Links, paths outside the directory, and files over 256 KiB are rejected. Recheck after edits. Revoking removes the grant for future requests and cannot recall information already shared. Approving a rule does not activate hooks or MCP servers. An SSH terminal session on another host cannot use local rule grants.

## Reviewing tool requests

The default interactive OSS profile asks before a command, file read, search, glob, patch
or MCP tool call. Review the session host and working directory, including when using the
TUI over SSH. A command runs with the permissions of that shell. An MCP server can act on
another machine. Inspect the server identity and arguments before deciding.

A one-time request expires after five minutes. OwnTerm checks the session and directory again
before dispatch and compares the identity of local file targets. A changed target cancels
the pending request. This check covers the selected path, not every descendant of a search
directory. A process can still change files while a command runs.

In the TUI, Escape rejects the request. A fresh instruction can request tools again. File edit
prompts quote the lines to remove and insert, including newline and control characters.
An approved read can send file text to your provider. Binary contents are omitted from text
responses. Use `[[omit=tools]]` in your prompt to prevent tool use in that conversation.

## MCP server configuration

If an MCP configuration becomes unreadable, malformed or depends on a missing environment variable, OwnTerm removes that source and reports the error. Correct the file before relying on its tools again.

OwnTerm reads a repository’s `.mcp.json` separately from the home-level `~/.claude.json`. A Git repository rooted at your home directory uses the home configuration only. A repository server requires explicit activation. In desktop MCP settings, review the project and source files in the confirmation dialog. In the TUI, open `/mcp`, select the project server, then type `start` and press Enter to confirm. If the definition changes, review it again. The preview shows the executable or HTTP origin. Arguments, environment values, request paths and header values stay hidden. Review its command, arguments, working directory and environment before starting it. Global definitions have their own startup policy. Identical definitions in two repositories have separate installation identities and OAuth credentials. A global copy starts from the home directory and cannot grant permission to a project copy.

After upgrading, authorize file-based OAuth servers again, including global ones. Earlier credential identifiers did not record the repository, so OwnTerm cannot safely assign them to a project. Removing a local definition does not revoke a token at the provider.

Use unique server names and JSON keys. Put environment references such as `${TOKEN}` inside JSON strings. OwnTerm inserts their values as literal text in a single pass. If a file becomes invalid, check other configuration sources for copies of the same definition.

Treat tool descriptions, results and error messages as untrusted. A server cannot grant permission by claiming the user approved an action. OwnTerm labels MCP content sent to a model and omits the content if there is too little space to keep that warning. Review actual permission prompts before approving commands.
