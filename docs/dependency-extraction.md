# Removing hosted dependencies

## Baseline

The release builds the GUI with `-p warp --bin ownterm` and the TUI with `-p warp_tui --bin ownterm-tui`. Resolving both together can unify features and obscure differences. Run each resolution separately. From a checkout with the locked dependencies already fetched, Python 3.11+ and Cargo installed, run

```bash
python3 scripts/ownterm_dependencies.py > /tmp/ownterm-before.json
python3 scripts/test_ownterm_dependencies.py
```

The report contains all edges, enabled features, immediate reverse dependencies and a shortest path to each package under review. It uses `cargo tree --frozen --edges normal,no-proc-macro` for the release target triples with each package's default features. Counts include the root and distinguish package versions and sources. They exclude build scripts' dependencies, procedural macros and dev-only edges. This is a package-level graph. Cargo can resolve code that conditional compilation or the linker discards. See [release verification](release-verification.md) for the broader lockfile inventory.

The baseline was resolved with Rust 1.100.1 on Apple Silicon using Cargo.lock SHA-256 `a6d2b7c8428c45520f3bd5e6f1624c0678f19d3d8daf1e381af2bd0af873beb2`. Repeat it with the release toolchain when comparing a batch. All five targets were resolved locally. Only the local debug executables were inspected.

| Target | GUI packages | GUI direct | GUI edges | TUI packages | TUI direct | TUI edges |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| aarch64-apple-darwin | 822 | 249 | 3298 | 880 | 55 | 3594 |
| x86_64-apple-darwin | 822 | 249 | 3299 | 880 | 55 | 3596 |
| aarch64-unknown-linux-gnu | 904 | 243 | 3590 | 959 | 55 | 3873 |
| x86_64-unknown-linux-gnu | 904 | 243 | 3590 | 959 | 55 | 3874 |
| x86_64-pc-windows-msvc | 858 | 242 | 3395 | 914 | 56 | 3682 |

The lockfile update from serde_json 1.0.150 to 1.0.157 changed all ten trees. On Windows, tauri-winrt-notification 0.7.3 dropped quick-xml 0.37.4, reducing each graph by one package and two edges.

The TUI depends on the GUI's `warp` library. Its graph enables 217 features on that library, compared with 214 for the desktop binary. All ten graphs enable `cloud_mode`, `billing_and_usage_page_v2`, `session_sharing_acls` and `autoupdate_ui_revamp`. None enables `crash_reporting` or `autoupdate`. The `sentry`, `sentry-log` and `self_update` packages were absent. Internal modules can still exist without a dedicated package or enabled feature.

| Existing Apple Silicon debug executable | Bytes | SHA-256 |
| --- | ---: | --- |
| ownterm | 789330896 | `9094468af63b713647b82b7ca5e27181a4c26fc7835000113331ab1876260ea0` |
| ownterm-tui | 800808784 | `4b7b8e7822562413bb28cc1f23af8ee6fc136344ec50f83c42d675ddd3998011` |

Both existing binaries contained Rust v0 symbol references to the 15 packages below, which also appear in all ten Cargo graphs. A generic parameter can account for a symbol reference. Stripping or optimization can remove symbols. Use the [offline behavior checks](OSS-SURFACES.md) to assess actual service activity. These binaries predate the final checkout changes and provide no release-size or build-time comparison.

| Package under review | Immediate consumers driving extraction |
| --- | --- |
| cloud_object_models | mcp, warp, cloud_object_client, warp_server_client |
| cloud_object_persistence | cloud_object_models, warp |
| cloud_objects | warp, cloud_object_models, cloud_object_persistence, cloud_object_client, warp_server_client |
| cloud_object_client | warp, warp_server_client |
| firebase | warp_server_client |
| warp_server_auth | cloud_objects, warp, warp_server_client |
| warp_server_client | warp, warp_multi_agent_client |
| warp_multi_agent_client | warp |
| warp_graphql | ai, warp_managed_secrets, warp, warp_server_auth, warp_server_client and the four cloud object crates above |
| warp_graphql_schema | warp_graphql |
| graphql-ws-client | warp_graphql, websocket |
| session-sharing-protocol | warp_terminal, warp, cloud_object_models, cloud_objects, warp_server_client |
| opentelemetry-otlp | warp |
| opentelemetry | warp, http_client and the telemetry stack |
| tracing-opentelemetry | warp, http_client |

## Extraction sequence

1. **Local data first.** Extract the stored MCP server, workflow arguments, execution permissions, rule text, theme references, IDs and preference codecs from `crates/cloud_object_models` and `crates/cloud_objects`. Keep the old SQLite schema, IDs and serialization names during this step. Move GraphQL conversions out to adapters. Separate `cloud_object_persistence/src/objects` read/write code from refresh and permission sync. Switch `mcp` and both front ends to the local types. Open a copy of an existing profile, edit and reopen each object, and compare the IDs, unknown fields, secrets and effective permissions. Test a new empty profile too.
2. **Server identity and clients.** Remove the `cloud_objects → warp_server_auth` edge. Replace app references to server credentials with local profile state, then remove the hosted paths from `warp_multi_agent_client` and `warp_server_client`. Removing the latter eliminates the only observed parent of Firebase. Preserve provider credentials, local agents, MCP OAuth and explicit remote connections. Test stale login state, local-only startup and provider calls against loopback.
3. **Hosted objects and billing.** Retire `cloud_object_client` and the old adapters. Remove billing, credits, cloud-only command handlers and default features from `app`. Decouple `ai` and `warp_managed_secrets` from generated GraphQL types before removing the schema and client. Check the independent edge from `websocket` to `graphql-ws-client`. Keep ordinary WebSockets required by user-selected transports. Reopen legacy SQLite fixtures and replay saved bindings and workflows.
4. **Collaboration.** Move local point and block ID representations out of protocol conversions in `crates/warp_terminal/src/shared_session.rs` and `model/block_id.rs`. Retire shared session state, ACL commands and protocol dependencies after persistence fixtures pass. Verify scrollback, selection, split panes, local SSH and session restoration.
5. **Export and update code.** Remove the OTLP exporter in `app/src/tracing`, then clear propagation and tracing bridges in `http_client`. Preserve local diagnostics. Remove obsolete updater UI and scheduling in app and TUI. Exercise inherited configuration, failed starts, crash recovery and a negative network control. Keep the external package installer and its verification independent.

After each batch, run the ten resolutions and add the removed package names as repeated `--forbid` arguments. The command writes the report and exits unsuccessfully if any named package survives. Check the `warp` feature list separately for modules with no dedicated crate.

```bash
python3 scripts/ownterm_dependencies.py --baseline /tmp/ownterm-before.json \
  --forbid firebase --forbid warp_server_auth > /tmp/ownterm-after.json
```

## Measure each batch

Use the same native host, compiler, SDK, target, job count, version environment and power settings for both revisions. The script allocates a fresh temporary Cargo target and build directory for each build, disables incremental compilation and compiler wrappers, and removes that directory after recording the size, digest and elapsed time. The Cargo source cache and OS caches remain warm. Budget enough free space for a full release build. Set the required release environment from the workflow, including the Windows icon on Windows. Do not mix existing executables and timed builds in a comparison.

```bash
target=aarch64-apple-darwin
binary=ownterm
python3 scripts/ownterm_dependencies.py --target "$target" --binary "$binary" \
  --inspect "target/debug/$binary" > /tmp/existing.json
python3 scripts/ownterm_dependencies.py --target "$target" --binary "$binary" \
  --build > /tmp/release-before.json
# After applying one batch, repeat with identical build settings.
python3 scripts/ownterm_dependencies.py --target "$target" --binary "$binary" \
  --build --baseline /tmp/release-before.json > /tmp/release-after.json
```

Repeat for both binaries on every supported native architecture. Use three or more independent builds per revision and compare median elapsed seconds. Record raw bytes and the package and edge deltas. A positive size or time delta indicates growth. On macOS and Linux the script also checks defined symbols with `nm`. Windows reports binary size and digest only. Release measurements, migration fixtures and physical removals remain open until tested with the corresponding code changes.
