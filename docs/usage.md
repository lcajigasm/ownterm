# Using OwnTerm

OwnTerm is a local terminal. The shell works without an account. Agent requests go only to the external or local model provider you configure (Anthropic Messages, OpenAI Chat Completions, or OpenAI Responses). Nothing in this guide signs you into Warp or sends a usage report.

## Install or update

From a checkout of this repository:

```bash
bash script/install-ownterm.sh
```

That downloads the archive for this machine from GitHub Releases, checks it against `SHA256SUMS`, and copies `ownterm` and `ownterm-tui` to `~/.local/bin`. Run the same command later to replace those binaries with the latest release. Pin a version with `--tag v0.2.0` (use the tag you want).

Add `~/.local/bin` to `PATH` if it is not already there, then run `ownterm` or `ownterm-tui`.

The `.tar.gz` / `.zip` archives are not code-signed. Prefer the macOS disk image or `brew install --cask lcajigasm/tap/ownterm` for a Gatekeeper-ready `OwnTerm.app`. Check `SHA256SUMS` on the release before you trust an archive.

To verify by hand:

```bash
curl -fsSL -o SHA256SUMS https://github.com/lcajigasm/ownterm/releases/latest/download/SHA256SUMS
curl -fsSL -o ownterm-macos-arm64.tar.gz https://github.com/lcajigasm/ownterm/releases/latest/download/ownterm-macos-arm64.tar.gz
shasum -a 256 -c SHA256SUMS --ignore-missing
```

Use the asset name for your machine: `ownterm-macos-arm64.tar.gz` (Apple Silicon), `ownterm-macos-x86_64.tar.gz` (Intel Mac), `ownterm-linux-x86_64.tar.gz`, `ownterm-linux-arm64.tar.gz`, or `ownterm-windows-x86_64.zip` / `ownterm-windows-x86_64.tar.gz`.

You can also open `ownterm-macos-universal.dmg` and drag `OwnTerm.app` to Applications. That app is the `ownterm` binary for both Apple Silicon and Intel. Releases sign, notarize, and staple the notary ticket on `OwnTerm.app` before packaging the DMG (and staple the DMG too), so Gatekeeper accepts the app after a Finder or brew copy. The Homebrew tap rejects a cask bump when that `.app` ticket is missing. If the two builds cannot be combined, the release has `ownterm-macos-arm64.dmg` and `ownterm-macos-x86_64.dmg` instead. The `.tar.gz` archives stay on the release for this installer.

## First launch

Start `ownterm`. There is no signup step. With no model configured, the prompt shows **No AI provider**. Settings opens on the agent page and leaves out billing, teams, and Warp Drive. The shell still runs.

You can leave the model unset and use OwnTerm as a terminal. Set a provider when you want the agent.

## Provider

`OWNTERM_MODEL` is required for agent requests. `auto` chooses the cheapest available catalog model for the prompt. A simple prompt stays there. Tools or a long context step up. A missing provider falls back, and the choice is logged. See the README section "Auto mode". Environment variables override `~/.ownterm/provider.env`. The file accepts `provider`, `model`, `base_url`, and optionally `api_key_env`. It is rejected if it contains `api_key`, `token`, or `secret`. Put a cloud key in the environment variable named by `api_key_env` (default `OWNTERM_API_KEY`).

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

Settings does the same write. Open Settings, stay on **Agent**, and use **Model provider**. Click **Fetch models** to query the endpoint's live `/models` catalog, **Test connection** to verify credentials, or pick from the static list. Base URL can stay on the preset default. You can optionally paste an API key or Claude OAuth / setup token (`sk-ant-api...` or `sk-ant-oat...`) to store it in the macOS Keychain (useful when launching `OwnTerm.app` from Finder or the Dock without shell environment variables); credentials are never written to `provider.env`. The environment variable field (`OWNTERM_API_KEY` unless you set another, saved as `api_key_env`) and standard provider variables (`ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, etc.) override Keychain when set. Validation errors stay on that form.

`ownterm-tui models --provider ollama` prints suggested model ids and the catalog URL for that endpoint (`/models`) without touching the network. Pass `--live` to fetch `/models` from the endpoint, and `--base-url` when the preset needs one or to point at your own server.

| `provider` | Protocol | Default base URL | Key / Token |
| :--- | :--- | :--- | :--- |
| `anthropic` (`claude`) | Anthropic Messages | `https://api.anthropic.com/v1` | `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `OWNTERM_API_KEY`, or Keychain |
| `openai` | OpenAI Chat | `https://api.openai.com/v1` | `OPENAI_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `gemini` (`google`) | OpenAI Chat | `https://generativelanguage.googleapis.com/v1beta/openai` | `GEMINI_API_KEY`, `GOOGLE_API_KEY`, or Keychain |
| `openrouter` | OpenAI Chat | `https://openrouter.ai/api/v1` | `OPENROUTER_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `xai` | OpenAI Chat | `https://api.x.ai/v1` | `XAI_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `groq` | OpenAI Chat | `https://api.groq.com/openai/v1` | `GROQ_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `deepseek` | OpenAI Chat | `https://api.deepseek.com/v1` | `DEEPSEEK_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `mistral` | OpenAI Chat | `https://api.mistral.ai/v1` | `MISTRAL_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `together` | OpenAI Chat | `https://api.together.xyz/v1` | `TOGETHER_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `fireworks` | OpenAI Chat | `https://api.fireworks.ai/inference/v1` | `FIREWORKS_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `perplexity` | OpenAI Chat | `https://api.perplexity.ai` | `PERPLEXITY_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `azure` | OpenAI Chat | set `base_url` | `AZURE_OPENAI_API_KEY`, `OWNTERM_API_KEY`, or Keychain |
| `ollama` | OpenAI Chat | `http://127.0.0.1:11434/v1` | no |
| `lmstudio` | OpenAI Chat | `http://127.0.0.1:1234/v1` | no |
| `llamacpp` | OpenAI Chat | `http://127.0.0.1:8080/v1` | no |
| `vllm` | OpenAI Chat | `http://127.0.0.1:8000/v1` | no |
| `mlx` | OpenAI Chat | `http://127.0.0.1:8080/v1` | no |
| `localai` | OpenAI Chat | `http://127.0.0.1:8080/v1` | no |
| `jan` | OpenAI Chat | `http://127.0.0.1:1337/v1` | no |
| `compatible` | OpenAI Chat | set `base_url` | optional |
| `anthropic-compatible` | Anthropic Messages | set `base_url` | optional |
| `openai-responses` | OpenAI Responses | set `base_url` | optional |

HTTP is accepted for localhost, loopback, and private LAN hosts (such as `192.168.x.x` or `*.local`). Public remote endpoints must use HTTPS.

## Agent tools

With a model configured, the assistant can run a shell command, read files, grep, glob, and apply a search-and-replace diff. Each result goes back to the model, which continues until it has an answer. Those calls stay on this machine. Grep is not Warp's cloud code index. A diff still waits for the confirmation the terminal already shows.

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

`ownterm-tui` is the same terminal without a GPU window. Use it over SSH. It reads the same provider file and the same `~/.ownterm/workflows` directory.

## What stays on this machine

- The installer talks only to GitHub Releases and checks `SHA256SUMS` before it writes the binaries.
- The shipped app does not enable the built-in updater, so it does not download builds on its own.
- Analytics events are not constructed or uploaded.
- Agent traffic goes to the endpoint in your provider file or environment, and nowhere else for inference.
