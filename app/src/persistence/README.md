# How to perform migrations

## Session recovery

OwnTerm migrates an existing SQLite database in one write transaction. Before changing the schema,
it checks the original and writes a verified `warp.sqlite.pre-migration` beside `warp.sqlite`.
The backup includes committed WAL data. A fresh database has no backup. The next schema upgrade
replaces the previous backup. Treat the backup as private session history.

When macOS starts using a separate app group directory, OwnTerm checkpoints the legacy WAL
and switches the source to rollback journaling before moving it. The move runs under an
exclusive lock after an integrity check. A busy source, stale destination sidecars or a failed
rename aborts startup persistence. The original database may now be in rollback journal mode.
Quit other instances and preserve both directories before retrying. An existing destination
takes precedence over the legacy profile.

If setup or restoration fails, OwnTerm skips the session writer so a blank window cannot replace
the saved state. To bypass startup restoration and ad hoc SQLite readers, launch a new process with
`OWNTERM_TEMPORARY_SESSION=1`. This switch only covers the session database. Shell history, settings,
keychain entries and provider files have their own storage.

1. Quit all instances using the affected database. GUI and TUI have separate profiles.
2. Keep the original database, its `-wal` and `-shm` files if present, and the backup together in a
   private recovery directory. Work on copies only.
3. Check free space and ownership, then retry with the original if the issue was a lock or permissions.
4. For a damaged original, verify a copy of the pre-migration snapshot with
   `sqlite3 -readonly warp.sqlite.pre-migration 'PRAGMA quick_check;'`. Expect `ok`.
5. With all instances closed, move the damaged database and its sidecars out of the active directory.
   Place a copy of the verified snapshot there as `warp.sqlite` with owner-only permissions. Never
   pair a restored snapshot with sidecars from another database. Start a compatible version and
   check the restored state before discarding anything.

Run `cargo test -p warp --lib persistence::sqlite::recovery` to exercise failure recovery in temporary
directories. On Unix they deny backup directory writes (or use SQLite query-only mode when
running as root) and limit file sizes in a dedicated subprocess to force an actual backup
write failure. They also recover committed WAL data after abrupt process exit. Run
`cargo test -p warp --lib persistence::sqlite::tests::recovery_` to simulate a full database
during layout replacement via SQLite's page limit and check literal paths in read-only mode. Run
`cargo test -p warp --lib abrupt_exit_` to interrupt migration and session writes in child processes
and verify the last committed state after reopening.

Restored terminal blocks are transcripts. Their saved commands and output have no live shell session
ID, even when a command was still running when the session ended. An active pane flag identifies
the selected pane and does not imply a running process. OwnTerm keeps MCP installation settings but ignores both legacy and current SQLite flags that
would restart a server solely because it ran in a previous session. File-based MCP configurations
have their own startup policies.

### Replay checks

On macOS, run `python3 -B script/ci/gui_oss_recovery.py target/debug/ownterm` after building the
OSS GUI. The script runs zsh in disposable profiles, blocks outbound IP traffic and uses one and
two panes. A test client in each foreground shell initializes a local stdio MCP server. The script
records the installations and both SQLite startup flags, kills the GUI, waits for the old shell and
server PIDs to exit and reopens the profile. It checks installation retention, server launch counts,
zsh preexec events, block IDs, layout and a fresh command. This tests startup from persisted state.
It does not drive the MCP management UI or enable file-based autostart.

Run `cargo test -p warp --lib ai::blocklist::hooks::session::tests::` for the agent hook boundary.
The test adapter observes one session-start event for a new conversation and zero for transcripts,
viewers and conversations with previous exchanges. These are controller tests, separate from the
GUI crash and shell preexec checks.

## Step 1: One-time setup
Make sure you have run `/script/bootstrap` at least once before. That installs our fork of
`diesel_cli`. Our fork is an old version that [bundles](https://github.com/warpdotdev/diesel/blob/b2c58897c39c519a946314bd5b63765d3af56204/diesel_cli/Cargo.toml#L54)
SQLite in with the `diesel_cli`. We use these version of Diesel and SQLite instead of relying on
the versions on our machines. So do not follow the official Diesel CLI installation instructions.

Additionally, the `sqlite3` binary is useful in development. The one on your Macbook is ok, but
likely will be missing some basic language features. You can grab the latest binary from the
official website https://www.sqlite.org/download.html. Note that we use SQL language features that
are not available on old versions of sqlite. Note that you'll have to approve it to be run in your mac system preferences.

## Step 2: Write the migration
```
diesel migration generate <descriptive name of your migration>
```
This will create a new folder with an up.sql and down.sql.

## Step 3: Run the migration + generate the schema
```
cd <repo root>
diesel migration run --database-url="/Users/$USER/Library/Application Support/dev.warp.Warp-Local/warp.sqlite"
```
This will run the migration on the same warp that runs when you run the app locally. This automatically generates or updates the `crates/persistence/src/schema.rs`. We do not make manual edits to `schema.rs`.

You can also print the schema from a database that already has the migration with:
```
diesel print-schema --database-url="/Users/$USER/Library/Application Support/dev.warp.Warp-Local/warp.sqlite"
```

## Reverting/redo-ing migrations
As you are writing features and changing branches, you'll want to undo migrations to fix your database and make it compatible with older code. Redo-ing can also be helpful as you are iterating on your schema.
```
diesel migration revert --database-url="/Users/$USER/Library/Application Support/dev.warp.Warp-Local/warp.sqlite"
diesel migration redo --database-url="/Users/$USER/Library/Application Support/dev.warp.Warp-Local/warp.sqlite"
```

# Schema style
- We use `id` for integer primary keys. If there's something more special about the primary key, consider a more descriptive name.
- Plural table names, singular for structs in the rust model code.
- If there's a table `foos` and a table `bars`, and `bars` has a column with a foreign key that references `foos.id`, name it `foo_id`.

# The `schema.patch` file
The `crates/persistence/schema.patch` is manually updated by us. This file lets us make manual
changes on top of the auto-generated `schema.rs` file produced by `diesel_cli`.

To create the `schema.patch` file, we:
1. Run the diesel migrations
1. Manually edit `schema.rs`
1. Run `git diff -U6 > crates/persistence/schema.patch`.

You can read more about this patch file in the official [Diesel documentation](https://diesel.rs/guides/configuring-diesel-cli.html#the-patch_file-field).
