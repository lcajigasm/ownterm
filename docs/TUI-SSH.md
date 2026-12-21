# OwnTerm TUI over SSH

## Choose where the session runs

Run `ownterm-tui` inside a terminal that supports a UTF-8 locale, cursor positioning and an alternate screen. The interactive client needs a PTY. It does not need a graphical desktop or a GPU for rendering. Try `ownterm-tui --help` for one-shot commands. Use the GUI for desktop windows, graphical settings and GPU-rendered panes.

When the executable runs on a remote host, **localhost belongs to that host**. For example, `http://127.0.0.1:11434/v1` addresses a server on the remote host. The remote account owns the provider file, credentials, command history, rules, workflows, MCP configuration and tool processes. A model server running on your laptop is a different endpoint. Neither this command nor tmux configures tunnels or transfers provider credentials.

When you run a local TUI and then start `ssh` inside its shell, the TUI and provider configuration stay local. Opening a remote shell does not install or launch a remote TUI. Keep agent sessions separate from shell prompts and check the active host before running commands.

## One connection

Install OwnTerm on the target host, then use the SSH client and host verification policy you normally use.

```sh
ssh -t user@host 'ownterm-tui'
```

If the login shell does not include your installation directory in PATH, use the absolute path. Check `TERM`, locale and remote terminfo if the interface draws incorrectly. The TUI uses the terminal's available cells. Narrow panes can truncate the footer. Make the pane wider to read the complete hints.

- Type `!` at an empty input and verify **Shell mode** before submitting a shell command.
- Ctrl+C during a shell command interrupts that command. At an idle prompt Ctrl+C can clear a draft. Pressing Ctrl+C twice at empty input requests exit. Ctrl+D exits from an empty focused prompt.
- A disconnect can end a direct process. Use a multiplexer when work must survive it. No session survives a host restart merely because the client has a history file.
- A configured remote model or MCP server may use the network independently of SSH. Set `OWNTERM_LOCAL_ONLY=1` on the host running OwnTerm to restrict model destinations to loopback. This does not isolate shell commands or external tools.

## Keep a live session with tmux

Connect to the remote host and run the following there. This uses a separate tmux server under the current user. Pick a socket name unique to this project, and avoid shared accounts or sockets.

```sh
tmux -L ownterm-work new-session -s work ownterm-tui
```

Detach with Ctrl+B then D. Reconnect to the same host and account and inspect the server before attaching.

```sh
tmux -L ownterm-work list-sessions
tmux -L ownterm-work attach-session -t work
```

A successful attachment continues the existing process, including its working memory, environment, PTY and unsent draft. Other clients with access to the same server can see and control the pane. A failed attachment does not create another process. Check the host, user and socket name before considering a new launch. A newly started process opening saved history is a **restored conversation**. It cannot bring back running commands, unsaved input or a killed PTY.

To finish, return to the session, complete or cancel work and exit OwnTerm normally. Confirm the named session is gone. For a stale session you own, inspect its panes before explicitly ending it. Removing a live session terminates programs in those panes. Avoid global server teardown, which could disrupt unrelated sessions.

## Terminal recovery

Normal shutdown should restore canonical input, echo, cursor visibility, mouse reporting and the original screen. SIGKILL cannot run cleanup code. If an abnormal exit leaves the current shell unusable, type `stty sane`, press Ctrl+J, then run `reset` in the affected terminal. Reset may clear the visible screen. If the SSH connection itself was lost, open a fresh terminal to reconnect.

## Reproduce the local PTY checks

Use a native Unix build, Python 3 and tmux. The test creates a short private directory in /tmp, starts a tmux server with an explicit socket and empty configuration, and supplies a temporary HOME without credentials, display variables or a provider profile. It does not target the default server. Each scenario destroys only that disposable server and removes its directory.

```sh
python3 -B scripts/test-tui-tmux.py target/debug/ownterm-tui --mode all
python3 -B scripts/test-tui-tmux.py target/debug/ownterm-tui --mode reconnect --verbose
```

| Mode | Evidence required |
| --- | --- |
| reconnect | Attach a real PTY client, resize to 32×12, type a draft without sending, kill the client, verify zero attached clients, reattach and resize to 120×36. The original process, session, pane, PTY and draft remain. Clear the draft, type again and exit via Ctrl+D. |
| shell | Confirm shell mode, run a temporary marker and sleep, interrupt with Ctrl+C, then require a second marker within five seconds. |
| interrupt | Double Ctrl+C at empty input exits successfully. |
| error | Invalid CLI option exits unsuccessfully before opening the UI. |
| terminate, hangup, sigint | Send SIGTERM, SIGHUP or SIGINT to the test's own TUI child with a running foreground job. Verify that the operating system releases its file lock within four seconds of client exit. |

The probe compares terminal attributes before and after the child, excluding the transient kernel PENDIN input-state flag. It inspects cursor, mouse and alternate-screen flags in the same tmux pane before teardown. Verbose mode prints synthetic pane contents. No model request is submitted.

Local PTY checks cannot prove remote SSH interoperability, network failure recovery, a physical GPU-free machine, cancellation during active inference, or recovery after a machine reboot. Test SSH separately on a disposable account, including disconnects on mobile networks, remote logout policies and host-key verification. Keep results for those cases separate from the local tmux checks.

## Local evidence · 2026-12-18

Darwin 27.3.0 arm64, tmux 3.8a, Python 3.15.3, isolated Bash profile. All seven probe modes passed against the debug TUI with SHA-256 `dfea855a7ac18e185bcd580a2c1e98c2742fc5a6816709198473a4e1a2b2359e`. The invalid option returned 1 and the other six modes returned 0. Terminal settings matched the initial configuration in every mode, the cursor was visible, mouse reporting was disabled and the original screen was active.

Before the signal handling change, the terminate probe returned −15 with raw input, mouse reporting and the alternate screen still active. The new Unix signal watch sends termination through the interactive application's normal teardown. No remote host or model participated in either run.

## OpenSSH reconnection on macOS

With tmux, Paramiko 4.0.0 and the debug client installed, run
`python3 -B script/ci/tui_oss_ssh.py target/debug/ownterm-tui`.
The probe runs the system SSH client against a temporary server over a private Unix
socket with a pinned host key. It uses separate tmux servers for the two ends.
It does not need your SSH configuration, a running sshd or an external account.

On macOS ARM64, OpenSSH 10.6p1 and tmux 3.8a, the debug client with SHA-256
`54c9054a16693902cefacf86c3a91138e2547d76961aef181a7e167f5527fc48`
kept its original process, pane, PTY, command output and draft across a disconnect at
32×12 and reconnect at 120×36. Ctrl+C cleared the draft, a new shell command returned
the expected marker and Ctrl+D exited successfully with terminal attributes, cursor,
mouse and screen restored. This exercises the SSH protocol on one Mac. Logout policy
on another host, network disruption and operation on hardware without a GPU remain
separate checks.
