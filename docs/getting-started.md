# Getting started with OwnTerm

[Install OwnTerm](usage.md#install-or-update), then choose the setup you need. The desktop app is `ownterm`. The console app is `ownterm-tui`. A Warp account is unnecessary in both.

- [Use the terminal without AI](#use-the-terminal-without-ai)
- [Chat with Ollama without a key](#chat-with-ollama-without-a-key)
- [Connect to a LAN server over HTTPS](#connect-to-a-lan-server-over-https)
- [Use your own API key](#use-your-own-api-key)
- [Work over SSH](#work-over-ssh)
- [Move from Warp without copying credentials](#move-from-warp-without-copying-credentials)
- [Diagnose a problem](#diagnose-a-problem)

The commands below use a POSIX shell with `ownterm-tui` on your PATH. Run each provider example in a fresh shell. The examples select separate files under `~/.ownterm`. **Configuring a provider replaces the selected profile.** Pick an unused filename if you already have one. A shell export affects processes launched from that shell. A desktop app opened from a launcher normally uses `~/.ownterm/provider.env`.

## Use the terminal without AI

Open OwnTerm and leave **Settings → Agent → Model provider** unset. With a fresh profile, **No AI provider** is expected. Run `pwd` in the desktop shell. You should see your working directory and a new prompt.

Use the command palette to find **Open Settings** or **Open Settings File**.

![OwnTerm on macOS with the command palette showing local settings](screenshots/ownterm-settings.png)

In an existing terminal, run `ownterm-tui`. At an empty input, press `!` and check for **Shell mode** before typing `pwd` and pressing Enter. Repeat `!` for the next command. Use Ctrl+D at an empty prompt to exit.

If this machine already has agent settings, check for a session pin and inherited model variables before assuming a fresh profile. [Local storage](local-storage.md) describes separate shell history, session databases and settings.

## Chat with Ollama without a key

Start Ollama on the same machine and load a model. OwnTerm leaves installation and model downloads to you. Run the first two commands, then replace the sample ID with one returned by your server, including its tag.

```sh
export OWNTERM_LOCAL_ONLY=1 OWNTERM_PROVIDER_FILE="$HOME/.ownterm/local.env"
ownterm-tui models --provider ollama --live
ownterm-tui configure-provider --provider ollama --model qwen2.5:0.5b
ownterm-tui
```

The preset uses `http://127.0.0.1:11434/v1`. The local-only setting restricts inference, retries and discovery to loopback. Shell commands and MCP servers have their own network access. See [first local chat](usage.md#first-local-chat) for the graphical setup.

### Check the first request

In agent input, enter the following line. The same check works for the two remote setups below.

```text
[[preview]] [[omit=tools,history,rules,paths,system,blocks,text,files,results]] Reply with the word ready.
```

Check the proposed destination, model and request body. Remove only `[[preview]]` and submit again when ready to send. Expect a text reply without a tool prompt. The request is rebuilt when you submit. [Context exclusions](usage.md#reviewing-agent-context) persist in the conversation. Start a new conversation when you want tools again.

## Connect to a LAN server over HTTPS

Ask the operator for the final HTTPS API base, a model ID and a certificate trusted on the client for that hostname. This example assumes OpenAI Chat compatibility. Replace the example hostname and model **before running**. If the server requires authentication, supply `WORK_MODEL_KEY` through your secret manager. Leave it unset for an unauthenticated service.

```sh
export OWNTERM_PROVIDER_FILE="$HOME/.ownterm/lan.env"
ownterm-tui configure-provider --provider compatible --model my-model \
  --base-url https://model.example.org/v1 --api-key-env WORK_MODEL_KEY
ownterm-tui models --provider compatible
```

The offline listing should show the intended `/v1/models` URL. If you have enabled local-only mode, keep it enabled until you intend to allow remote requests. In a shell where remote access is allowed, run `ownterm-tui models --provider compatible --live` and check for your model. If the server lacks a catalog, confirm the ID with its operator. Launch `ownterm-tui` and [preview the request](#check-the-first-request). The LAN server receives what you send. See [TLS and SSH tunnel examples](MIGRATION.md#lan-model-servers).

## Use your own API key

Create a key with your chosen provider. For the desktop, choose the matching preset under **Settings → Agent → Model provider**, enter the key, use **Test connection**, select a model and save. Check [credential storage](MIGRATION.md#credential-storage) for platform requirements.

For the console, have your secret manager supply `MY_OWNTERM_KEY` to the process. Use a model available to your account. The command records the variable name only.

```sh
export OWNTERM_PROVIDER_FILE="$HOME/.ownterm/api.env"
ownterm-tui configure-provider --provider openai --model gpt-4o-mini \
  --api-key-env MY_OWNTERM_KEY
ownterm-tui models --provider openai --live
ownterm-tui
```

[Check the first request](#check-the-first-request) before sending anything billable. A fixed model makes the destination easy to verify. See [provider presets](usage.md#provider) and [credential precedence](usage.md#choosing-credentials-and-profiles) for other accounts. Keep secrets out of command arguments, provider files and URLs.

## Work over SSH

Install the console binary on the remote host. Substitute your usual SSH destination and verify its host key.

```sh
ssh -t user@host 'ownterm-tui'
```

Press `!`, confirm **Shell mode**, then run `hostname`. Check the remote machine name before executing anything else. The remote account owns the configuration, history and tools. Loopback now refers to that host. Running SSH inside a local OwnTerm shell keeps the client on your machine. See [TUI over SSH](TUI-SSH.md) for tmux, reconnection and terminal recovery.

## Move from Warp without copying credentials

1. Keep Warp installed and its profile intact while testing. Record only nonsecret preferences such as font size, shell, shortcuts and theme. Before first launch, review shell startup files for exported tokens and automatic commands. Check global [MCP configuration](usage.md#mcp-server-configuration) for servers that can start automatically. For a clean trial, use a separate OS account with an empty home. Accounts using the same shell history may see old commands.
2. Launch OwnTerm from a clean working directory. Recreate preferences manually. Leave Warp databases, settings directories, keychain entries, login tokens, cookies, logs, transcripts and environment files in place. Do not symlink the two profiles or paste a Warp key into OwnTerm.
3. Rebuild selected workflows from reviewed commands. Check `ownterm-tui workflow list` for conflicting names first. Try the [Git status example](usage.md#local-workflows), then list again. Listing a workflow does not execute it. Check arguments against the [workflow format](workflow-format.md) before running it.
4. In each repository, run `ownterm-tui rules list`. Approve only the exact [project instructions](usage.md#project-instructions) you need. Review project servers separately in `/mcp`. A rule grant does not authorize a server or hook.
5. If you want AI, choose a setup above and provision a fresh credential if required. Test with a harmless prompt. To roll back, close OwnTerm and reopen Warp. Leave any new profile exports out of your next shell. Revoke a new credential at its issuer if you no longer need it.

This [captured console session](../script/capture-ownterm.sh) lists two example workflows. Your list reflects only the files on your machine.

![Output of ownterm-tui workflow list showing Checkout and Git status](screenshots/ownterm-tui-workflows.png)

## Diagnose a problem

| Symptom | First check |
| --- | --- |
| A shell command appears in agent input | Cancel the draft and press `!` at empty input. Confirm **Shell mode**. |
| A model appears offline but fails to load | Run the same `models` command with `--live`. Offline output may be cached or a built-in suggestion. Check the exact tag and available server memory. |
| Connection refused or wrong machine | Check the host running OwnTerm, server port and API prefix. Confirm which end of SSH owns loopback. |
| HTTPS, redirect or local-only error | Use the final HTTPS URL and verify the certificate name and trust chain. Remote requests require `OWNTERM_LOCAL_ONLY` to be unset or `0`. Keep the restriction if remote access is unintended. |
| Wrong account, model or endpoint | Check the [session pin](MIGRATION.md#model-pins-and-auto), `OWNTERM_SESSION_MODEL`, `OWNTERM_PROVIDER_FILE`, `OWNTERM_PROVIDER`, `OWNTERM_MODEL` and `OWNTERM_BASE_URL`. Compare the preview with [profile precedence](usage.md#choosing-credentials-and-profiles). |
| Authentication fails | Check that the selected variable is populated without printing it. Verify the key belongs to that endpoint and account. A changed URL can require a new credential. |
| A command, edit or server asks for permission | Check the host, directory and exact action. Press Escape to reject. See [reviewing tool requests](usage.md#reviewing-tool-requests). |

Before reporting a problem, [review diagnostic output for secrets](usage.md#before-sharing-a-conversation-or-diagnostics). [TODO.md](../TODO.md) is the single list of remaining work and verification.
