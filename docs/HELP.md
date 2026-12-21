# OwnTerm desktop help

Start with the [usage guide](usage.md) for installation, provider configuration, workflows and the console. This page covers the desktop client. An inherited menu item may be unavailable in the OSS build.

## Shells and SSH

If a shell exits immediately, run the configured executable in another terminal. Check that the executable exists, that the starting directory is readable and that startup files work in an interactive shell. Test without plugins using `bash --noprofile --norc` or `zsh -f` in a working shell. Restore customizations one at a time.

Use `ssh user@host` for a remote shell. If command boundaries or the prompt disappear in a subshell or SSH session, check startup output, prompt hooks and terminal multiplexers. Exit nested shells and test a direct session. For an agent running on the remote machine, install and configure [the console](usage.md#headless-tui) there.

## Input and blocks

Check the input mode before submitting text. Use shell input for a command and agent input for a model request. Search the command palette by action name or inspect keyboard shortcuts in Settings for your current bindings. A block groups a command and its output. Use its context menu to copy the command or output independently. To copy part of the output select only those lines. Review copied text for secrets before attaching it to a model request.

In full-screen applications, the running program can capture mouse and scroll events. Check its mouse mode and the terminal's full-screen settings. Exit the program before comparing selection or scrolling with normal blocks.

## Appearance and notifications

Use Settings to find the theme, prompt, opacity, font and padding controls. Test a bundled theme before debugging a custom theme. If a custom prompt renders twice, check which prompt source is selected and disable conflicting shell hooks. For missing notifications, verify the in-app setting, OS permission and focus mode, then test a completed command with the window in the background.

## Sessions

Use the launch configuration palette to open a saved layout. Start from a configuration created in the app and edit its YAML. Replace the directory below with an existing absolute path. Review any startup commands before opening a file from someone else.

```yaml
name: Project
windows:
  - tabs:
      - layout:
          cwd: /absolute/path/to/project
```

Session restoration and launch configurations serve different purposes. Check startup settings for restoration behavior. Save important work to disk before closing a shell. Restoring a layout cannot recover an exited process.

## Agent context and permissions

Configure [a provider](usage.md#provider) first. Review each file, block, image or URL before adding context. A remote model can receive selected content and tool results. Check the chosen model supports the requested input. Start a new conversation if you want to exclude prior messages. Review [project instructions](usage.md#project-instructions) independently of attachments.

Review requested commands, file paths and diffs before granting permissions. Prefer one action at a time in unfamiliar repositories. Treat MCP servers as programs with access to the machine where they run. Check the executable, arguments, inherited environment and destination before enabling one. Remove unused servers from MCP settings. Local inference does not sandbox tools. See [agent tools](usage.md#agent-tools).

## Files and review

Open a local text file to inspect it. Check the source of a Markdown document before following links. Review edits with `git diff` and staged changes with `git diff --cached` before committing. Keep a backup of untracked files.

## Troubleshooting

If the desktop cannot initialize graphics, record the GPU, driver, OS and display server. On Linux compare available Wayland and X11 sessions. Check the console independently with `ownterm-tui --help`. For updates use the [installation instructions](usage.md#install-or-update). Report reproducible failures using the [contribution guide](../CONTRIBUTING.md).

## Unavailable services

OwnTerm has no Warp login, billing, credits, referrals, cloud agents, hosted integrations, settings sync, Drive or shared sessions. Use [local workflows](usage.md#local-workflows), version-controlled project files and your own [provider credentials](usage.md#choosing-credentials-and-profiles). See the [feature roadmap](ROADMAP.md) for differences and the [privacy checklist](SERVICES.md) for verification.
