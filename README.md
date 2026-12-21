# OwnTerm

<p align="center">
  <img src="docs/icon.svg" alt="OwnTerm icon" width="96" height="96">
</p>

<p align="center">
  <strong>A local terminal you can point at your own model.</strong><br>
  No Warp account, no telemetry upload, no subscription check.
</p>

<p align="center">
  <a href="https://github.com/lcajigasm/ownterm/releases/latest"><img src="https://img.shields.io/github/v/release/lcajigasm/ownterm?color=00ff9d&label=Release" alt="Release"></a>
  <a href="https://lcajigasm.github.io/ownterm/"><img src="https://img.shields.io/badge/Website-lcajigasm.github.io%2Fownterm-00d2ff" alt="Website"></a>
  <a href="https://github.com/lcajigasm/ownterm/actions/workflows/ci.yml"><img src="https://github.com/lcajigasm/ownterm/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/lcajigasm/ownterm/actions/workflows/pages.yml"><img src="https://github.com/lcajigasm/ownterm/actions/workflows/pages.yml/badge.svg" alt="GitHub Pages"></a>
  <a href="LICENSE-AGPL"><img src="https://img.shields.io/badge/License-AGPL%203.0-blue.svg" alt="License: AGPL-3.0"></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/UI%20Core-MIT-green.svg" alt="License: MIT"></a>
  <a href="https://github.com/lcajigasm/ownterm/actions/workflows/audit-services.yml"><img src="https://github.com/lcajigasm/ownterm/actions/workflows/audit-services.yml/badge.svg" alt="Privacy audit"></a>
</p>

OwnTerm is a fork of the Warp terminal client. The shell, blocks, and editor stay on this machine. Agent requests go only to the model endpoints you configure: Ollama, LM Studio, vLLM, LocalAI, or a cloud API you choose. The `ownterm` binary does not sign you in, does not upload telemetry or crash reports, and does not talk to Warp's servers.

The desktop app is `ownterm`. `ownterm-tui` is the same terminal without a GPU window, for SSH. [Get started](docs/getting-started.md) with a local shell, your own API key or a model on your machine. See the [usage guide](docs/usage.md) for daily commands. Track implementation and verification in [TODO.md](TODO.md). See [docs/ROADMAP.md](docs/ROADMAP.md) for the comparison with Warp. What we took from upstream after the fork, and what we left, is [docs/upstream-review.md](docs/upstream-review.md).

Read the [0.14.0 release notes](docs/release-0.14.0.md) before upgrading custom provider or MCP credentials.

## How this differs from Warp

| | OwnTerm | Warp's product client |
| :--- | :--- | :--- |
| Account | Not required. The shell starts immediately. | A Warp account is part of the product. |
| Telemetry and crash upload | Not sent. Events are not constructed on the OSS channel. | The product client reports usage and crashes. |
| Subscription and credits | Not checked. With no model, the prompt says to configure a provider. | Agent use is tied to Warp billing. |
| Model | Chat Completions, Responses and Anthropic Messages, including compatible local servers. | Warp's hosted models and gateway. |
| Warp Drive, teams, billing | Hidden in OSS Settings. | Core product surfaces. |
| Updates | You install a GitHub Release, or Homebrew. The app does not download builds. | Warp's updater. |

OwnTerm is not affiliated with Warp Services, Inc. "Warp" remains their trademark. Copyright and license notices from the upstream tree stay in place.

## Screenshots

These frames are `ownterm-tui` running under Xvfb, taken by [`script/capture-ownterm.sh`](script/capture-ownterm.sh). They are not drawings of the window.

![ownterm-tui models for Ollama](docs/screenshots/ownterm-tui-models.png)

![ownterm-tui --help](docs/screenshots/ownterm-tui-help.png)

![ownterm-tui workflow list](docs/screenshots/ownterm-tui-workflows.png)

The macOS disk image opens the desktop app, `OwnTerm.app`, with the same terminal model.

## Install

OwnTerm publishes prebuilt releases for macOS (Apple Silicon and Intel), Linux (x86_64 and arm64), and Windows (x86_64).

### Homebrew

The tap [`lcajigasm/homebrew-tap`](https://github.com/lcajigasm/homebrew-tap) installs the macOS disk image. The cask checksums `ownterm-macos-universal.dmg` and rejects a bump unless `OwnTerm.app` inside it has a stapled Apple notary ticket.

```bash
brew install lcajigasm/tap/ownterm
```

### macOS disk image

Download [ownterm-macos-universal.dmg](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-macos-universal.dmg) from the latest release. Open it and move **OwnTerm.app** to Applications. The app is a universal binary (Apple Silicon and Intel) and uses the OwnTerm icon. Releases are Developer ID signed, notarized, and stapled on both `OwnTerm.app` and the DMG, so Gatekeeper accepts them after brew or a Finder copy. The Homebrew tap refuses a cask bump unless the released `.app` has that stapled ticket.

If a release cannot combine the two Mac builds, it publishes `ownterm-macos-arm64.dmg` and `ownterm-macos-x86_64.dmg` instead. The `.tar.gz` archives stay on every release for Homebrew and for the installer script.

### Archives

| Platform | Package |
| :--- | :--- |
| macOS, both architectures | [ownterm-macos-universal.dmg](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-macos-universal.dmg) |
| macOS Apple Silicon | [ownterm-macos-arm64.tar.gz](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-macos-arm64.tar.gz) |
| macOS Intel | [ownterm-macos-x86_64.tar.gz](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-macos-x86_64.tar.gz) |
| Linux x86_64 | [ownterm-linux-x86_64.tar.gz](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-linux-x86_64.tar.gz) |
| Linux ARM64 | [ownterm-linux-arm64.tar.gz](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-linux-arm64.tar.gz) |
| Windows x86_64 (zip) | [ownterm-windows-x86_64.zip](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-windows-x86_64.zip) |
| Windows x86_64 (tar.gz) | [ownterm-windows-x86_64.tar.gz](https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-windows-x86_64.tar.gz) |

From a checkout, `bash script/install-ownterm.sh` uses Python 3 and GitHub CLI to verify the signed release checksums and install `ownterm` and `ownterm-tui` in `~/.local/bin`. See [installation and verification](docs/usage.md#install-or-update) for manual checks and the explicit opt-in required for older releases through v0.13.5.

## Providers

A model id is required before an agent request. `auto` asks OwnTerm to choose. Environment variables override `~/.ownterm/provider.env`. The file may contain `provider`, `model`, `base_url`, and optionally `api_key_env`. It is rejected if it contains `api_key`, `token`, or `secret`. Put a cloud key in the environment variable named by `api_key_env` (default `OWNTERM_API_KEY`). The key is never written to the file.

```bash
ownterm-tui configure-provider --provider ollama --model llama3.3
ownterm-tui models --provider ollama
```

In the desktop app, open **Settings → Agent → Model provider**. Click **Fetch models** to load the endpoint's live `/models` catalog, or pick from the static list (`ownterm-tui models --provider ollama --live` does the same from the CLI). The form can save a key through macOS Keychain, Windows DPAPI or Secret Service on Linux and FreeBSD. Only the variable name goes in `provider.env`. See [credential storage](docs/MIGRATION.md#credential-storage) if the store is locked or unavailable.

Use **Local profiles** to save and switch configurations. **Validate offline** checks the draft locally. **Test inference** asks for confirmation before sending a single fixed prompt to your selected model. It can incur a provider charge. No files, shell output or conversation history are included. See [testing a profile from the GUI or CLI](docs/usage.md#test-a-profile-without-activating-it).

| `provider` | Default base URL | Key |
| :--- | :--- | :--- |
| `ollama` | `http://127.0.0.1:11434/v1` | no |
| `lmstudio` | `http://127.0.0.1:1234/v1` | no |
| `vllm` | `http://127.0.0.1:8000/v1` | no |
| `localai` | `http://127.0.0.1:8080/v1` | no |
| `openai` | `https://api.openai.com/v1` | `OWNTERM_API_KEY` |
| `xai` | `https://api.x.ai/v1` | `OWNTERM_API_KEY` |
| `openrouter` | `https://openrouter.ai/api/v1` | `OWNTERM_API_KEY` |
| `groq` | `https://api.groq.com/openai/v1` | `OWNTERM_API_KEY` |
| `compatible` | set `base_url` | optional |

HTTP is accepted only for localhost and loopback. Other endpoints must be HTTPS.

```bash
export OWNTERM_PROVIDER=ollama
export OWNTERM_MODEL=llama3.3
ownterm
```

For a cloud provider, export `OWNTERM_API_KEY` in the environment. Do not put the key in the command line of a shared note. Workflows in `~/.ownterm/workflows` show up in command search and the `/` menu. They are files on this machine. Save one with `ownterm-tui workflow add --name "Git status" --command "git status --short"`. A `{{name}}` in the command is an argument the palette prompts for. The longer guide is [docs/usage.md](docs/usage.md).

## Auto mode

For local inference only, set `OWNTERM_LOCAL_ONLY=1` before starting OwnTerm. This restricts model requests and discovery to loopback, including retries. It does not sandbox commands or MCP servers. Unset the variable or set it to `0` to allow remote providers again.

Set the model to `auto` (Settings, or `model=auto` in `provider.env`). Auto stays with the configured provider unless you explicitly set a list such as `OWNTERM_AUTO_PROVIDERS=ollama,lmstudio`. The list replaces the default. Including a cloud provider allows it to receive the prompt, attachments and tool results and may incur charges. A stored key alone never adds a provider to that list. OwnTerm classifies the prompt on this machine, then picks the cheapest catalog model that is actually available and meets that task. Warp's custom model routers are a different feature: they send a YAML map to Warp's servers. Auto does not.

Availability is local and free of paid API calls. A cloud provider counts when the active profile resolves a key from the environment or secure storage. The provider named in `provider.env` also accepts `OWNTERM_API_KEY` or the file's `api_key_env`. Other clouds use `OWNTERM_OPENAI_API_KEY`, `OWNTERM_XAI_API_KEY`, `OWNTERM_OPENROUTER_API_KEY`, or `OWNTERM_GROQ_API_KEY`. The offline ranking checks local ports. Before sending a prompt to a local Auto candidate, OwnTerm also verifies that its unauthenticated model catalog lists that model. For servers without a public catalog, explicitly select a model. Keys are never written to `provider.env`.

The rules are fixed. A one-line command or a short chat stays on the cheapest model that clears a low quality and context bar. A task that needs tools, or a long context (a long paste, a large code fence, a diff, or a prompt that does not fit the cheaper window), steps up to the next model that has that capability. Agent wording is implement, refactor, numbered steps, and similar. Prices, context, and capabilities live in `crates/ownterm_provider/catalog.json`, dated `priced_on`. Local models cost $0. Rows marked approximate are not a vendor's current price table.

If a cheaper model fits but its server is down or its key is unset, Auto skips it and the choice line says it fell back. That line is written with `log::info` and to `~/.ownterm/last-auto.txt`. If the call then fails with an error, a rate limit, or a timeout before any output, Auto tries the next candidate. The transcript starts with the same line. Settings shows it for a short chat, plus any session pin.

A session pin overrides Auto. In Settings, the session field takes `provider/model` (`openrouter/openai/gpt-4o-mini` for the OpenRouter row). `auto` or an empty field clears it. The same pin is `ownterm-tui pin-model --session "$WARP_SESSION_ID" openai/gpt-4o-mini`, and `ownterm-tui auto --prompt "git status"` prints the ranking without calling a model.

```bash
ownterm-tui configure-provider --provider ollama --model auto
ownterm-tui auto --prompt "refactor the parser and then run the tests"
```

## Agent tools and hooks

For plain chat, run `OWNTERM_EXCLUDE_CONTEXT=tools ownterm-tui` or start a prompt with `[[omit=tools]]`. To inspect the proposed model request first, type `[[preview]] [[omit=tools,paths,history]] Explain this error` in agent mode. The [context guide](docs/usage.md#reviewing-agent-context) describes what each field removes and how to reset it.

A configured model can call five built-in local tools (`run_shell_command`, `read_files`, `grep`, `file_glob`, `apply_file_diffs`) plus tools from any local MCP servers you configure, and the terminal runs them on this machine. The default interactive profile [asks for permission](docs/usage.md#reviewing-tool-requests) before a tool runs, including file reads and searches. There is no Warp-hosted code index: grep and glob do not call out.

The local hook engine supports the Cursor `hooks.json` format. In OwnTerm, **Settings → Agent → Project trust** and `ownterm-tui rules list --file .cursor/hooks.json` let you inspect project hooks without enabling them. [Starting a project MCP server](docs/usage.md#mcp-server-configuration) requires separate approval. Hooks are programs with your user permissions and can make their own network requests.

The model sees those names on the chat request. When a tool finishes, its result (command output, matching lines, paths, or whether the diff applied) goes back to the model on the next request, and the model keeps going until it stops asking for tools. A call with an unknown tool name or arguments that do not parse is not run; the transcript says so instead.

The request can include the working directory, operating system, shell, attachments and tool output. Project rules require local approval for their current contents. Run `ownterm-tui rules list` to review them and see [the rules guide](docs/usage.md). Set `OWNTERM_EXCLUDE_CONTEXT=paths,system,blocks,text,files,rules,results,history,tools` to exclude these fields and disable tools. These settings filter structured context. Review your own prompt and any included file or tool output for sensitive text. Long tool output and old turns are trimmed to fit; `OWNTERM_MAX_HISTORY_CHARS` changes the history budget (240000 characters by default).

## Shortcuts

Desktop app, from the fixed bindings in the client:

| Action | Key |
| :--- | :--- |
| Agent input mode | ⌘I |
| Send the prompt to the local agent | ⌘Enter |
| Leave agent input | Esc |

`ownterm-tui` prints its own list with `?`:

| Key | Action |
| :--- | :--- |
| `?` | Shortcut list |
| `/` | Commands, including local workflows |
| `!` | Shell mode |
| Esc | Back to agent mode from the shell composer |
| ↑ | Input history |
| Ctrl+C | Interrupt the running command |

## Roadmap

[docs/ROADMAP.md](docs/ROADMAP.md) is the gap list against the upstream client. Stored API keys, live `/models` discovery, local MCP tool calling, agent hooks, Mermaid diagram scroll & zoom, and Developer ID signing/notarization (ticket stapled on `OwnTerm.app` and the DMG) are in place. Native Anthropic Messages and OpenAI Responses are also available. Gemini currently uses its OpenAI-compatible endpoint. The icon in this repository is OwnTerm's, not Warp's.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Pictures of the app in the README, on Pages, or on a release have to be captures from `script/capture-ownterm.sh`, not mockups. Bug fixes can come as a pull request. Open it against `master`.

```bash
git clone https://github.com/lcajigasm/ownterm.git
cd ownterm
./script/run          # desktop app
./script/run-tui      # headless TUI
```

Rust 1.94 and protobuf are required. `./script/bootstrap` installs them on a Mac.

## License and credits

OwnTerm is a fork of the Warp client published by Warp Services, Inc. The terminal client in this repository is under the [GNU Affero General Public License v3.0](LICENSE-AGPL). The shared UI crates (`warpui`, `warpui_core`) stay under the [MIT license](LICENSE-MIT). Upstream copyright notices remain in the files that carry them.

OwnTerm does not claim the upstream work. Warp Services, Inc. holds the Warp trademark. This project is not sponsored by or endorsed by them.
