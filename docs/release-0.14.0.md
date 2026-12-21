# OwnTerm 0.14.0

This development release focuses on independent local sessions and direct model access. The [verification plan](../TODO.md) tracks outstanding platform checks.

## Changes

- The desktop and text clients keep the shell usable without a Warp account. Hosted actions and disabled slash commands are blocked before submission, including queued agent prompts.
- Provider profiles separate endpoints and credentials. Use the model picker or `ownterm-tui profile` to inspect configuration, query a catalog or explicitly test inference. See the [provider guide](usage.md).
- Local-only routing, context previews, exclusions, permission review and estimated session budgets give users more control over agent requests. A budget estimate is not a provider billing guarantee.
- Terminal input and rendering have bounded queues. The clients handle terminal recovery, cancellation, large pastes and shell startup failures more consistently.
- The [distribution checks](release-verification.md) cover archive contents, checksums, third-party notices and isolated startup tests.

## Upgrading

Re-enter saved keys for custom endpoints if prompted. Their lookup now includes both the inference URL and catalog URL. Standard environment variables and keys for canonical presets are unaffected. Reauthorize file-configured MCP servers, including global entries, because the new credential identifiers distinguish configuration scopes.

Back up your OwnTerm configuration before upgrading. Keep Warp and OwnTerm storage separate. For a first local chat, start your chosen model server yourself and use the exact model ID it reports.

## Validation scope

Local builds and simulated provider responses do not establish native Windows or Linux behavior, live provider compatibility, signing or notarization. See the [provider evidence](provider-contracts.md) and [SSH guide](TUI-SSH.md) for reproduction steps and limits.
