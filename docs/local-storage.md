# OwnTerm local storage and retention

For a launch without session database restoration or writes, start a new process with `OWNTERM_TEMPORARY_SESSION=1`. This setting covers the SQLite session database only. The shell can still save commands. File logs, configuration, local model choices, credentials, user-initiated exports and recordings have their own lifetimes. See [session recovery](../app/src/persistence/README.md) before handling a database.

## Read-only size report

Use Python 3.11+ with an explicit absolute home directory and platform. For a test with no access to a real profile, run `python3 -B scripts/test_ownterm_storage.py`. To inspect your own local files, choose one matching command.

```bash
python3 -I -B scripts/ownterm_storage.py --home "$HOME" --platform macos
python3 -I -B scripts/ownterm_storage.py --home "$HOME" --platform linux --older-than-days 90
```

```powershell
py -3 -I -B scripts/ownterm_storage.py --home "$env:USERPROFILE" --platform windows --local-base "$env:LOCALAPPDATA" --roaming-base "$env:APPDATA"
```

Linux defaults assume the standard XDG layout. If you have moved an XDG root, pass its absolute path through `--state-base`, `--config-base`, `--data-base` or `--cache-base`. These options take the base directory **before** the app name. The script ignores ambient profile, provider and XDG overrides, so a synthetic home never pulls in the current user's redirected files.

The [script](../scripts/ownterm_storage.py) enumerates directories and reads file metadata. It never opens a regular file, runs SQLite, contacts a service or changes the profile. Output groups show file counts, logical bytes and bytes in files last modified more than 30 days ago by default. Names and absolute paths are omitted. Category labels use known names and directory locations. File modification time cannot establish the ages of individual conversations in a database. Free space reclaimed by deletion can differ from logical size.

The tool skips symbolic links, Windows reparse points, special files and duplicate files with matching nonzero device/inode identity. Unix traversal uses directory descriptors and rejects redirected ancestors. On Windows run against a stationary tree because directory checks and enumeration are separate. Missing roots are normal. A blocked root, traversal error, more than 100,000 inspected entries or over 32 levels of nesting produces a partial report and nonzero exit. The scanner includes both possible macOS application support locations, regardless of which one is active. It excludes project files, external configuration paths, shell history, keychains, registry keys, UserDefaults, remote machines, unrelated macOS logs and OS backups. Run on local storage only. A network-mounted home can trigger filesystem traffic.

## Default release paths

[GUI](../app/src/bin/oss.rs) and [TUI](../crates/warp_tui/src/bin/oss.rs) use distinct app IDs. The [path resolver](../crates/warp_core/src/paths.rs) derives the following roots. Development builds may append `-<WARP_DATA_PROFILE>` to some paths. The scanner covers default release profiles.

| Platform | GUI state | TUI state |
| --- | --- | --- |
| macOS | `~/Library/Application Support/dev.ownterm.OwnTerm` | `~/Library/Application Support/dev.ownterm.OwnTermTui/tui` |
| Linux | `$XDG_STATE_HOME/ownterm` | `$XDG_STATE_HOME/owntermtui/tui` |
| Windows | `%LOCALAPPDATA%\ownterm\OwnTerm\data` | `%LOCALAPPDATA%\ownterm\OwnTermTui\data\tui` |

On macOS, if the app group is usable, the session store takes precedence under `~/Library/Group Containers/2BBY89MBSN.dev.warp/Library/Application Support/<app-id>`, again with `/tui` for the TUI. A legacy copy may remain in the regular directory. Linux defaults to `~/.local/state` when XDG state is unset.

Each session directory contains its own `warp.sqlite`. SQLite may also create `warp.sqlite-wal`, `warp.sqlite-shm` or a rollback journal. Committed content may exist only in the WAL. Keep a database and its matching sidecars together during recovery. The [remote daemon](../crates/remote_server/src/setup.rs) has a separate `~/.ownterm/remote-server/<encoded-identity>/data/warp.sqlite` on its host for index metadata. Older builds selected `~/.warp-dev/remote-server`. The current OSS path ignores that shared legacy directory and performs no import or deletion.

## Database readers and retention

[Persistence scopes](../app/src/persistence/mod.rs) distinguish a full GUI restore, a TUI load without GUI pane restoration and a remote daemon index load. The [SQLite writer](../app/src/persistence/sqlite.rs) updates records in the active scope. Row limits operate during writes. They impose neither an age limit nor a byte quota.

| Data | Readers | Lifetime |
| --- | --- | --- |
| Windows, tabs, panes and [terminal blocks](../app/src/persistence/block_list.rs) | GUI restoration reads terminal transcripts with commands and output. Restored blocks do not have a live shell session. | The window layout is replaced on snapshot. The block writer and restore path retain the latest 100 blocks per pane. |
| [Commands](../app/src/persistence/commands.rs), working directory, shell, host, user, branch, status and timestamps | Both interactive front ends can read history from their own databases. Search and command navigation also use live session data. | The insertion path drops one oldest command at exactly 10,000 rows. It does not repair a pre-existing count above that threshold. |
| AI query history | The [query reader](../app/src/persistence/block_list.rs) loads up to 2,000 entries. Up-arrow uses up to 100. | A new exchange evicts oldest rows to maintain 10,000. Rewriting an existing exchange updates its row. |
| [Agent conversations and tasks](../app/src/persistence/agent.rs) | Startup can read summaries. Resuming a conversation reads task payloads. Missing summaries can be backfilled. | Saving a snapshot removes omitted tasks. Eviction targets 200 conversation rows by whole trees, retaining the freshest tree even if it alone exceeds 200. |
| [Project rules](../crates/persistence/src/schema.rs), workspace and MCP records | Project discovery, settings and the agent read project paths and installation metadata. Rule files are loaded separately. | Project rule rows store the path and project root until removed. Deleting a path record does not delete the rule file or its grant. |
| [Migration snapshot](../app/src/persistence/sqlite/recovery.rs) | Manual recovery can read `warp.sqlite.pre-migration` beside the database. | Before upgrading a nonempty schema, a verified snapshot includes committed WAL data. A later upgrade replaces it. The database removal event also attempts to remove this snapshot. Ordinary row eviction leaves the snapshot unchanged. |

Deleting individual rows does not establish that their bytes are absent from free pages, sidecars, backups, logs, exported files or other history sources. The size report provides no content-level deletion guarantee.

## Files outside the session database

* **Rules and agent configuration.** The [prompt resolver](../app/src/ai/agent/api/ownterm_openai/history.rs) can read `~/.ownterm/rules.md` and approved project rules. `ownterm-tui rules list` recognizes project `.ownterm/rules.md`, `AGENTS.md`, `CLAUDE.md`, `WARP.md` and `.cursorrules`. [Trust records](../crates/ownterm_provider/src/rule_trust.rs) in `~/.ownterm/trusted-rules/` bind a path to a digest. A content change invalidates approval. Revocation removes the grant. Project files remain under the user's control.
* **Named profiles.** `~/.ownterm/profiles/<name>.env` holds [templates](usage.md#named-provider-profiles) until you delete them. The file names the credential variable. Deleting it leaves the variable and OS credential store unchanged.
* **Provider state.** Both front ends read `~/.ownterm/provider.env` unless overridden by `OWNTERM_PROVIDER_FILE`. The [model catalog](../crates/ownterm_provider/src/models_cache.rs) replaces a profile's IDs and fetch timestamp in `models-cache.json` on refresh. Other profiles persist. [Model routing](../crates/ownterm_provider/src/auto.rs) reads `session-models/<session-id>` and `last-auto.txt`. These files under `~/.ownterm` have no general time-based expiration.
* **Configuration and assets.** [Settings](../app/src/settings/mod.rs) use `settings.toml` in the GUI or TUI configuration directory. macOS uses `~/.ownterm` and `~/.ownterm_cli`. Linux uses `$XDG_CONFIG_HOME/<lowercase-app>` and Windows uses `%LOCALAPPDATA%\ownterm\<app>\config`, with an extra `cli` subdirectory for TUI settings on both. [Native preferences](../app/src/settings/init.rs) can also use Linux `user_preferences.json`, macOS UserDefaults or Windows `HKCU\Software\Warp.dev\<app>`. GUI global MCP config uses `~/.ownterm/.mcp.json`, TUI uses its own config directory. Workflows under `~/.ownterm/workflows`, skills, themes and MCP configuration survive session resets. Portable assets also use `$XDG_DATA_HOME/<lowercase-app>` or `%APPDATA%\ownterm\<app>\data`. Default Linux bases are `~/.config`, `~/.local/share` and `~/.cache`.
* **Logs and ZIPs.** The [logger](../crates/warp_logging/src/native.rs) uses `~/Library/Logs`, the Linux app state root or the Windows app data root plus `logs`. Use the app root before adding the TUI database suffix. GUI logs use `ownterm.log`, TUI logs use `warp-cli/ownterm-tui.log`, and CLI processes use `oz/` with the launching binary's log name. [Launch mode](../app/src/lib.rs) determines file or stderr output. Rotation keeps five old GUI slots or ten TUI/CLI slots. The default configuration sets no in-session byte threshold. Log bundle creation reads current and rotated logs and writes a timestamped ZIP. No automatic expiry was found for exported ZIPs.
* **Recordings and diagnostics.** A [PTY recording](../app/src/terminal/recorder.rs) writes raw terminal bytes into `pty_recordings/*.pty.recording` under the application's ordinary state root. Stopping recording closes the stream. Recordings, manual exports, diagnostic profiles and user-created recovery copies can persist indefinitely, including outside these roots.

## Shell history is independent

The [session reader](../app/src/terminal/model/session.rs) can import history from a reported history file or [shell-specific fallbacks](../crates/warp_terminal/src/shell/mod.rs). The [history model](../app/src/terminal/history.rs) merges those entries with live commands for navigation. Remote shells can supply history from the remote host. The scanner never selects these fallback locations.

| Shell | Fallback history locations |
| --- | --- |
| Bash | `~/.bash_history` |
| Zsh | `~/.zsh_history` or `~/.zhistory` |
| Fish | `~/.local/share/fish/fish_history` |
| PowerShell | `~/.local/share/powershell/PSReadLine/ConsoleHost_history.txt` or `%APPDATA%\Microsoft\Windows\PowerShell\PSReadLine\ConsoleHost_history.txt` |

Shell configuration controls writing, flushing, sharing and pruning those files. A separate shell process can write its in-memory history on exit. A command can therefore reappear after clearing application state. Verify shell history, navigation, search, agent resume, restored tabs, logs and backups independently after restarting.
