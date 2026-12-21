use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use diesel::dsl::sql;
use diesel::migration::MigrationSource;
use diesel::sql_types::{BigInt, Text};
use diesel::sqlite::{Sqlite, SqliteConnection};
use diesel::{Connection, RunQueryDsl, sql_query};
use diesel_migrations::MigrationHarness;
use tempfile::NamedTempFile;

pub(super) fn temporary_session() -> bool {
    std::env::var_os("OWNTERM_TEMPORARY_SESSION").is_some_and(|value| value == "1")
}

pub(super) fn file_uri(path: &str, mode: &str) -> String {
    let path = path
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    format!("file:{path}?mode={mode}")
}

#[cfg(target_os = "macos")]
fn rename_exclusive(source: &Path, destination: &Path) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: Both NUL-terminated paths remain alive for the duration of the system call.
    if unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub(super) fn relocate(source: &Path, destination: &Path) -> Result<()> {
    if source == destination || destination.try_exists()? || !source.try_exists()? {
        return Ok(());
    }
    ensure!(
        fs::symlink_metadata(source)?.is_file(),
        "Expected a regular SQLite database"
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = destination.as_os_str().to_owned();
        name.push(suffix);
        match fs::symlink_metadata(name) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => {
                anyhow::bail!("Refusing to attach stale SQLite sidecars to a relocated database")
            }
        }
    }

    // Switching out of WAL requires exclusive access and checkpoints committed frames. Never
    // move the main file and WAL independently, even when the previous process crashed.
    let path = source.to_str().context("invalid SQLite path")?;
    let mut conn = SqliteConnection::establish(&file_uri(path, "rw"))?;
    let mode = sql::<Text>("PRAGMA journal_mode=DELETE").get_result::<String>(&mut conn)?;
    ensure!(
        mode == "delete",
        "SQLite checkpoint did not leave rollback journal mode"
    );
    conn.exclusive_transaction(|conn| {
        check(conn)?;
        ensure!(
            !destination.try_exists()?,
            "SQLite destination already exists"
        );
        // Only macOS currently has a separate app group directory.
        #[cfg(target_os = "macos")]
        rename_exclusive(source, destination)?;
        #[cfg(not(target_os = "macos"))]
        fs::rename(source, destination)?;
        Ok(())
    })
}

pub(super) fn snapshot_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".pre-migration");
    PathBuf::from(name)
}

fn check(conn: &mut SqliteConnection) -> Result<()> {
    let result = sql::<Text>("PRAGMA quick_check(1)").get_result::<String>(conn)?;
    ensure!(result == "ok", "SQLite integrity check failed");
    Ok(())
}

fn snapshot(path: &Path) -> Result<()> {
    let parent = path.parent().context("missing database directory")?;
    let temp = NamedTempFile::new_in(parent)?;
    let target = temp.path().to_str().context("invalid snapshot path")?;
    // The writer holds BEGIN IMMEDIATE. Use a second reader so VACUUM sees a consistent
    // committed snapshot including WAL frames, while leaving the source transaction intact.
    let mut reader = SqliteConnection::establish(path.to_str().context("invalid SQLite path")?)?;
    sql_query("VACUUM main INTO ?")
        .bind::<Text, _>(target)
        .execute(&mut reader)?;
    let mut copy = SqliteConnection::establish(target)?;
    check(&mut copy)?;
    drop(copy);
    temp.as_file().sync_all()?;
    temp.persist(snapshot_path(path))?;
    Ok(())
}

pub(super) fn migrate(
    conn: &mut SqliteConnection,
    path: &Path,
    migrations: impl MigrationSource<Sqlite>,
) -> Result<()> {
    conn.immediate_transaction(|conn| {
        let pending = conn
            .pending_migrations(migrations)
            .map_err(|error| anyhow!(error))?;
        if pending.is_empty() {
            return Ok(());
        }
        let count = sql::<BigInt>(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table'
             AND name NOT LIKE 'sqlite_%' AND name != '__diesel_schema_migrations'",
        )
        .get_result::<i64>(conn)?;
        if count > 0 {
            check(conn)?;
            snapshot(path).context("could not save verified SQLite migration backup")?;
        }
        conn.run_migrations(&pending)
            .map_err(|error| anyhow!(error))?;
        check(conn)
    })
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
