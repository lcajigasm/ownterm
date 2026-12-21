# Contributing to OwnTerm

OwnTerm is an independent fork of the Warp client by Warp Services, Inc. Preserve existing license headers, [AGPL v3](LICENSE-AGPL), [MIT](LICENSE-MIT) and upstream attributions. Keep the shell usable without an account, provider, or network access.

## Report a problem

Use the [OwnTerm issue tracker](https://github.com/lcajigasm/ownterm/issues) for reproducible public bugs. Include the version, OS, architecture, shell, GUI or TUI, steps and expected result. Remove credentials, private prompts, terminal history and identifying paths. Keep unreported vulnerabilities out of public issues and pull requests.

## Make a change

Read [AGENTS.md](AGENTS.md) for platform prerequisites, code conventions and validation order. Build the OSS binaries with `cargo build -p warp --bin ownterm` and `cargo build -p warp_tui --bin ownterm-tui`. Check [architecture](docs/ARCHITECTURE.md) and [migration](docs/MIGRATION.md) before changing a shared service. Upstream product channels and hosted infrastructure are outside the OwnTerm release path.

Add targeted regression coverage. For example, use `cargo test --locked -p ownterm_provider --lib` for preset changes. Compare the table with `python3 scripts/provider-docs.py` and regenerate it with `--write` after reviewing the presets. Follow the [service inventory review](docs/SERVICES.md) when adding destinations or syncing upstream.

In the pull request describe behavior, tests run and remaining platform checks. For UI changes include redacted screenshots or a terminal transcript. Link the affected [roadmap](docs/ROADMAP.md) item when relevant.
