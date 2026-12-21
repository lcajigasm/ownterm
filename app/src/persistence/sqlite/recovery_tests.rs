use std::fs;

use diesel::connection::SimpleConnection;
use diesel_migrations::FileBasedMigrations;
use tempfile::tempdir;

use super::*;

fn open(path: &Path) -> SqliteConnection {
    let mut conn = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    conn.batch_execute(
        "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;",
    )
    .unwrap();
    conn
}

fn migrations(dir: &Path, sql: &str) -> FileBasedMigrations {
    let migration = dir.join("migrations/20260101000000_change");
    fs::create_dir_all(&migration).unwrap();
    fs::write(migration.join("up.sql"), sql).unwrap();
    FileBasedMigrations::from_path(dir.join("migrations")).unwrap()
}

fn seed(conn: &mut SqliteConnection) {
    conn.batch_execute("CREATE TABLE state(value INTEGER); INSERT INTO state VALUES(42);")
        .unwrap();
}

fn assert_original(conn: &mut SqliteConnection) {
    let count = sql::<BigInt>("SELECT COUNT(*) FROM state WHERE value=42")
        .get_result::<i64>(conn)
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn migration_preserves_committed_wal_and_does_not_replace_backup_on_reopen() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("user's state.sqlite");
    let mut conn = open(&path);
    seed(&mut conn);
    let source = migrations(dir.path(), "DROP TABLE state;");
    migrate(&mut conn, &path, source.clone()).unwrap();
    let backup = snapshot_path(&path);
    let bytes = fs::read(&backup).unwrap();
    assert_original(&mut SqliteConnection::establish(backup.to_str().unwrap()).unwrap());
    migrate(&mut conn, &path, source).unwrap();
    assert_eq!(bytes, fs::read(&backup).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(backup).unwrap().permissions().mode() & 0o077,
            0
        );
    }
}

#[test]
fn failed_migration_rolls_back_all_steps() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let mut conn = open(&path);
    seed(&mut conn);
    let source = migrations(dir.path(), "DROP TABLE state;");
    let second = dir.path().join("migrations/20260102000000_fail");
    fs::create_dir(&second).unwrap();
    fs::write(second.join("up.sql"), "INVALID SQL;").unwrap();
    assert!(migrate(&mut conn, &path, source).is_err());
    assert_original(&mut conn);
    assert_original(&mut open(&snapshot_path(&path)));
}

#[test]
fn unavailable_backup_destination_prevents_migration() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let mut conn = open(&path);
    seed(&mut conn);
    fs::create_dir(snapshot_path(&path)).unwrap();
    assert!(
        migrate(
            &mut conn,
            &path,
            migrations(dir.path(), "DROP TABLE state;")
        )
        .is_err()
    );
    assert_original(&mut conn);
}

#[test]
fn busy_and_full_databases_preserve_original_state() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let mut conn = open(&path);
    seed(&mut conn);
    let mut other = open(&path);
    other.batch_execute("BEGIN IMMEDIATE;").unwrap();
    let source = migrations(
        dir.path(),
        "DELETE FROM state; INSERT INTO state VALUES(zeroblob(1048576));",
    );
    assert!(migrate(&mut conn, &path, source.clone()).is_err());
    other.batch_execute("ROLLBACK;").unwrap();
    assert_original(&mut conn);
    conn.batch_execute("PRAGMA max_page_count=12;").unwrap();
    let probe = conn
        .batch_execute("INSERT INTO state VALUES(zeroblob(1048576));")
        .unwrap_err();
    assert!(probe.to_string().contains("full"), "{probe}");
    // SQLITE_FULL automatically rolls back the transaction. Diesel can return the subsequent
    // savepoint rollback error instead of SQLITE_FULL.
    assert!(migrate(&mut conn, &path, source).is_err());
    assert_original(&mut open(&path));
    assert_original(&mut open(&snapshot_path(&path)));
}

#[test]
fn corrupt_source_does_not_overwrite_prior_backup() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    fs::write(&path, b"damaged database").unwrap();
    fs::write(snapshot_path(&path), b"previous snapshot").unwrap();
    let mut conn = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    assert!(
        migrate(
            &mut conn,
            &path,
            migrations(dir.path(), "DROP TABLE state;")
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"damaged database");
    assert_eq!(
        fs::read(snapshot_path(&path)).unwrap(),
        b"previous snapshot"
    );
}

#[test]
fn read_only_session_preserves_original_and_prior_snapshot() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let mut conn = open(&path);
    seed(&mut conn);
    fs::write(snapshot_path(&path), b"prior").unwrap();
    conn.batch_execute("PRAGMA query_only=ON;").unwrap();
    assert!(
        migrate(
            &mut conn,
            &path,
            migrations(dir.path(), "DROP TABLE state;")
        )
        .is_err()
    );
    assert_original(&mut conn);
    assert_eq!(fs::read(snapshot_path(&path)).unwrap(), b"prior");
}

#[test]
fn existing_profile_upgrades_from_first_embedded_schema() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let mut conn = open(&path);
    // The first embedded migration only initializes Diesel's bookkeeping.
    conn.run_next_migration(persistence::MIGRATIONS).unwrap();
    conn.run_next_migration(persistence::MIGRATIONS).unwrap();
    let versions = conn.applied_migrations().unwrap();
    assert_eq!(versions.len(), 2);
    migrate(&mut conn, &path, persistence::MIGRATIONS).unwrap();
    assert!(!conn.has_pending_migration(persistence::MIGRATIONS).unwrap());
    assert!(snapshot_path(&path).is_file());
    assert_eq!(
        open(&snapshot_path(&path)).applied_migrations().unwrap(),
        versions
    );
}

#[diesel::declare_sql_function]
extern "SQL" {
    fn interrupt_migration() -> Integer;
}

#[test]
fn abrupt_exit_during_migration_recovers_committed_wal() {
    const CHILD: &str = "OWNTERM_TEST_INTERRUPT_MIGRATION";
    const DB: &str = "interrupted.sqlite";
    if std::env::var_os(CHILD).is_some() {
        let path = std::env::current_dir().unwrap().join(DB);
        fs::File::create_new(&path).unwrap();
        let mut conn = open(&path);
        seed(&mut conn);
        interrupt_migration_utils::register_impl(&mut conn, || -> i32 {
            // Bypass destructors, including Diesel's normal transaction rollback.
            std::process::exit(73)
        })
        .unwrap();
        let source = migrations(
            path.parent().unwrap(),
            "DELETE FROM state; INSERT INTO state VALUES(zeroblob(1048576)); SELECT interrupt_migration();",
        );
        migrate(&mut conn, &path, source).unwrap();
        panic!("migration was not interrupted");
    }

    let dir = tempdir().unwrap();
    let status = command::blocking::Command::new(std::env::current_exe().unwrap())
        .arg("abrupt_exit_during_migration_recovers_committed_wal")
        .current_dir(dir.path())
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    let path = dir.path().join(DB);
    assert!(
        dir.path()
            .join("interrupted.sqlite-wal")
            .metadata()
            .unwrap()
            .len()
            > 0
    );
    let mut conn = open(&path);
    assert_original(&mut conn);
    assert_original(&mut open(&snapshot_path(&path)));
    assert!(conn.applied_migrations().unwrap().is_empty());
    let source = migrations(
        dir.path(),
        "ALTER TABLE state ADD COLUMN recovered INTEGER;",
    );
    migrate(&mut conn, &path, source).unwrap();
    assert_original(&mut conn);
    assert_eq!(conn.applied_migrations().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn relocation_fails_closed_for_busy_source_stale_sidecars_and_missing_parent() {
    let dir = tempdir().unwrap();
    let source = dir.path().join("legacy.sqlite");
    let destination = dir.path().join("secure/state.sqlite");
    let mut conn = open(&source);
    seed(&mut conn);
    fs::create_dir(dir.path().join("secure")).unwrap();
    conn.batch_execute("BEGIN IMMEDIATE; DELETE FROM state;")
        .unwrap();
    assert!(relocate(&source, &destination).is_err());
    assert!(!destination.exists());
    conn.batch_execute("ROLLBACK;").unwrap();
    drop(conn);
    let stale = destination.with_extension("sqlite-wal");
    fs::write(&stale, b"unrelated WAL").unwrap();
    assert!(relocate(&source, &destination).is_err());
    assert!(!destination.exists());
    assert_eq!(fs::read(&stale).unwrap(), b"unrelated WAL");
    fs::remove_file(stale).unwrap();
    fs::remove_dir(dir.path().join("secure")).unwrap();
    assert!(relocate(&source, &destination).is_err());
    assert!(!destination.exists());
    assert_original(&mut open(&source));
}

#[cfg(unix)]
#[test]
fn relocation_recovers_wal_after_process_exit_and_never_replaces_a_newer_database() {
    const CHILD: &str = "OWNTERM_TEST_RELOCATE_WAL";
    const DB: &str = "legacy # %25.sqlite";
    if std::env::var_os(CHILD).is_some() {
        let path = std::env::current_dir().unwrap().join(DB);
        fs::File::create_new(&path).unwrap();
        let mut conn = open(&path);
        seed(&mut conn);
        std::process::exit(73);
    }
    let dir = tempdir().unwrap();
    let status = command::blocking::Command::new(std::env::current_exe().unwrap())
        .arg("relocation_recovers_wal_after_process_exit_and_never_replaces_a_newer_database")
        .current_dir(dir.path())
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    let source = dir.path().join(DB);
    assert!(
        source
            .with_extension("sqlite-wal")
            .metadata()
            .unwrap()
            .len()
            > 0
    );
    let destination = dir.path().join("secure/state.sqlite");
    fs::create_dir(dir.path().join("secure")).unwrap();
    relocate(&source, &destination).unwrap();
    assert!(!source.exists());
    assert_original(&mut open(&destination));
    fs::write(&source, b"another profile").unwrap();
    relocate(&source, &destination).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"another profile");
    assert_original(&mut open(&destination));
}

#[cfg(unix)]
#[test]
fn denied_backup_directory_preserves_session_and_previous_snapshot() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let mut conn = open(&path);
    seed(&mut conn);
    fs::write(snapshot_path(&path), b"previous").unwrap();
    let source = migrations(dir.path(), "DROP TABLE state;");
    let original = fs::metadata(dir.path()).unwrap().permissions();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    // Privileged container jobs can bypass directory mode bits.
    if nix::unistd::geteuid().is_root() {
        conn.batch_execute("PRAGMA query_only=ON;").unwrap();
    } else {
        assert_eq!(
            fs::File::create_new(dir.path().join("denied"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
    let result = migrate(&mut conn, &path, source);
    fs::set_permissions(dir.path(), original).unwrap();
    assert!(result.is_err());
    assert_original(&mut conn);
    assert_eq!(fs::read(snapshot_path(&path)).unwrap(), b"previous");
}

#[cfg(unix)]
#[test]
fn interrupted_backup_write_preserves_session_and_previous_snapshot() {
    use nix::sys::resource::{Resource, setrlimit};
    use nix::sys::signal::{SigHandler, Signal, signal};

    const CHILD: &str = "OWNTERM_TEST_FULL_BACKUP";
    const DB: &str = "limited.sqlite";
    if std::env::var_os(CHILD).is_some() {
        let dir = std::env::current_dir().unwrap();
        let path = dir.join(DB);
        fs::File::create_new(&path).unwrap();
        let mut conn = open(&path);
        seed(&mut conn);
        conn.batch_execute("INSERT INTO state VALUES(zeroblob(1048576));")
            .unwrap();
        fs::write(snapshot_path(&path), b"previous").unwrap();
        let source = migrations(&dir, "DROP TABLE state;");
        // SAFETY: this isolated child ignores the signal so SQLite receives EFBIG.
        unsafe { signal(Signal::SIGXFSZ, SigHandler::SigIgn) }.unwrap();
        setrlimit(Resource::RLIMIT_FSIZE, 65536, 65536).unwrap();
        let error = migrate(&mut conn, &path, source).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("verified SQLite migration backup"),
            "{error:#}"
        );
        std::process::exit(73);
    }
    let dir = tempdir().unwrap();
    let status = command::blocking::Command::new(std::env::current_exe().unwrap())
        .arg("interrupted_backup_write_preserves_session_and_previous_snapshot")
        .current_dir(dir.path())
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    let path = dir.path().join(DB);
    assert_original(&mut open(&path));
    assert_eq!(fs::read(snapshot_path(&path)).unwrap(), b"previous");
}
