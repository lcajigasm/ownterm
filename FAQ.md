# OwnTerm FAQ

## Do I need a Warp account?

No. Open the desktop terminal with `ownterm`. Leave the model unconfigured if you only need a shell. OwnTerm does not provide Warp Drive, shared sessions, hosted agents, credits or a subscription. Files on a remote SSH host remain subject to that host's policies.

## Can I keep inference on this computer?

Select a loopback server and a model already installed there. Set `OWNTERM_LOCAL_ONLY=1` in the environment that starts OwnTerm. This restricts model destinations. It cannot stop a server from forwarding prompts, or prevent commands, MCP tools and links from using the network. See [provider setup](docs/usage.md#provider).

## Will Auto choose another provider?

Auto stays with your configured provider unless you explicitly permit others in `OWNTERM_AUTO_PROVIDERS`. See [model pins and Auto](docs/MIGRATION.md#model-pins-and-auto) before migrating a profile.

## Which interface should I use over SSH?

Run `ownterm-tui --help` on the machine that should hold the provider configuration. The [TUI](docs/usage.md#headless-tui) runs inside a terminal. Desktop panes, graphical settings and GPU rendering belong to the desktop app.

## Why do I see Warp names?

OwnTerm is an independent fork of the [Warp client](https://github.com/warpdotdev/Warp) by Warp Services, Inc. It retains the [AGPL v3](LICENSE-AGPL) client and [MIT](LICENSE-MIT) UI licenses. Internal crate names and [shell compatibility identifiers](docs/SERVICES.md#coexistence) remain. OwnTerm is unaffiliated with Warp.

For issues see the [contribution guide](CONTRIBUTING.md). The [roadmap](docs/ROADMAP.md) tracks feature differences.
