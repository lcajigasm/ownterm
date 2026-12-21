use super::*;
use crate::write_provider_text;

#[test]
fn failed_write_keeps_previous_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("provider.env");
    write_provider_text(&path, "original".into())?;
    let failure = replace(&path, |file| {
        file.write_all(b"partial")?;
        Err(io::Error::from(io::ErrorKind::StorageFull).into())
    });
    assert!(failure.is_err());
    assert_eq!(fs::read(&path)?, b"original");
    assert_eq!(dir.path().read_dir()?.count(), 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn file_is_private_before_write_and_rejects_symlink() -> Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("provider.env");
    replace(&path, |file| {
        assert_eq!(file.metadata()?.permissions().mode() & 0o777, 0o600);
        file.write_all(b"original")?;
        Ok(())
    })?;
    let link = dir.path().join("linked");
    symlink(&path, &link)?;
    assert!(write_provider_text(&link, "changed".into()).is_err());
    assert_eq!(fs::read(&path)?, b"original");
    Ok(())
}

#[test]
fn concurrent_replacements_are_complete() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("provider.env");
    std::thread::scope(|scope| {
        for value in ["a", "b", "c"] {
            let path = &path;
            scope.spawn(move || {
                replace(path, |file| {
                    Ok(file.write_all(value.repeat(65536).as_bytes())?)
                })
                .unwrap()
            });
        }
    });
    let text = fs::read(&path)?;
    assert_eq!(text.len(), 65536);
    assert!(text.iter().all(|byte| *byte == text[0]));
    Ok(())
}

#[test]
fn abrupt_exit_before_rename_keeps_previous_file() -> Result<()> {
    use std::{
        env,
        process::{self, Command},
    };
    const CHILD: &str = "OWNTERM_PRIVATE_FILE_TEST_CHILD";
    if let Some(dir) = env::var_os(CHILD) {
        let path = Path::new(&dir).join("provider.env");
        return replace(&path, |file| {
            file.write_all(b"partial")?;
            process::exit(42);
        });
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("provider.env");
    write_provider_text(&path, "original".into())?;
    #[expect(
        clippy::disallowed_types,
        reason = "The test harness already has a console"
    )]
    let status = Command::new(env::current_exe()?)
        .args([
            "--exact",
            "private_file::tests::abrupt_exit_before_rename_keeps_previous_file",
        ])
        .env(CHILD, dir.path())
        .status()?;
    assert_eq!(status.code(), Some(42));
    assert_eq!(fs::read(&path)?, b"original");
    write_provider_text(&path, "recovered".into())?;
    assert_eq!(fs::read(path)?, b"recovered");
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_file_has_protected_single_entry_dacl() -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
            DACL_SECURITY_INFORMATION, GetSecurityDescriptorControl, SE_DACL_PROTECTED,
        },
    };
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("provider.env");
    write_provider_text(&path, "original".into())?;
    let file = File::open(path)?;
    let mut acl = null_mut();
    let mut descriptor = null_mut();
    let mut control = 0;
    let mut revision = 0;
    // SAFETY: the live file handle and output pointers remain valid until the descriptor is freed.
    unsafe {
        assert_eq!(
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor
            ),
            0
        );
        assert!(!acl.is_null());
        assert_eq!((*acl).AceCount, 1);
        assert_ne!(
            GetSecurityDescriptorControl(descriptor, &mut control, &mut revision),
            0
        );
        assert_ne!(control & SE_DACL_PROTECTED, 0);
        LocalFree(descriptor);
    }
    Ok(())
}

#[test]
fn export_requires_existing_directory_and_replaces_private_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("export.md");
    let missing = dir.path().join("missing/export.md");
    assert_eq!(
        write_private_export(&missing, b"private")
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert!(!missing.parent().unwrap().exists());
    fs::write(&path, "original")?;
    let other = dir.path().join("other.md");
    fs::hard_link(&path, &other)?;
    write_private_export(&path, b"private")?;
    assert_eq!(fs::read(&path)?, b"private");
    assert_eq!(fs::read(&other)?, b"original");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        assert_eq!(path.metadata()?.permissions().mode() & 0o077, 0);
        let link = dir.path().join("linked.md");
        symlink(&other, &link)?;
        assert!(write_private_export(&link, b"no").is_err());
        assert_eq!(fs::read(&other)?, b"original");
    }
    Ok(())
}

#[test]
fn managed_storage_requires_absolute_home_and_one_component() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for home in ["", ".", "relative"] {
        assert!(managed_dir_in(Path::new(home), "workflows").is_err());
    }
    for child in ["../outside", "a/b", ".", ".."] {
        assert!(managed_dir_in(dir.path(), child).is_err());
    }
    assert_eq!(
        managed_dir_in(dir.path(), "session-models")?,
        dir.path().join(".ownterm/session-models")
    );
    assert!(!dir.path().join(".ownterm").exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn managed_storage_refuses_both_levels_of_symlinks_and_linked_pins() -> Result<()> {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let config = home.path().join(".ownterm");
    symlink(outside.path(), &config)?;
    for child in [
        "",
        "session-models",
        "profiles",
        "workflows",
        "trusted-rules",
    ] {
        assert!(managed_dir_in(home.path(), child).is_err());
    }
    fs::remove_file(&config)?;
    fs::create_dir(&config)?;
    let dir = config.join("session-models");
    symlink(outside.path(), &dir)?;
    assert!(managed_dir_in(home.path(), "session-models").is_err());
    fs::remove_file(&dir)?;
    let _lock = lock_directory(&dir)?;
    let previous = outside.path().join("pin");
    fs::write(&previous, "ollama/model")?;
    let path = dir.join("1");
    symlink(&previous, &path)?;
    assert!(read_config(&path).is_err());
    assert!(remove_locked(&path).is_err());
    assert!(path.is_symlink());
    assert_eq!(fs::read(&previous)?, b"ollama/model");
    Ok(())
}

#[test]
fn configuration_limit_and_durable_removal_preserve_previous_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let _lock = lock_directory(dir.path())?;
    let path = dir.path().join("value");
    let bytes = "a".repeat(MAX_CONFIG_BYTES);
    write_provider_text(&path, bytes.clone())?;
    assert!(write_provider_text(&path, "b".repeat(MAX_CONFIG_BYTES + 1)).is_err());
    assert_eq!(read_config(&path)?, Some(bytes));
    fs::write(&path, "b".repeat(MAX_CONFIG_BYTES + 1))?;
    assert!(read_config(&path).is_err());
    assert!(crate::load_provider_form(&path).is_err());
    remove_locked(&path)?;
    remove_locked(&path)?;
    assert!(read_config(&path)?.is_none());
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "requires OWNTERM_SMALL_TMPFS pointing to a dedicated 1 MiB tmpfs"]
fn storage_full_preserves_configuration_and_allows_retry() -> Result<()> {
    let dir = tempfile::tempdir_in(
        std::env::var_os("OWNTERM_SMALL_TMPFS").context("missing small tmpfs")?,
    )?;
    let path = dir.path().join("provider.env");
    write_provider_text(&path, "original".into())?;
    let failure = replace(&path, |file| {
        let block = [0x55; 8192];
        for _ in 0..256 {
            file.write_all(&block)?;
        }
        Ok(())
    })
    .unwrap_err();
    assert_eq!(
        failure.downcast_ref::<io::Error>().map(io::Error::kind),
        Some(io::ErrorKind::StorageFull)
    );
    assert_eq!(fs::read(&path)?, b"original");
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    write_provider_text(&path, "recovered".into())?;
    assert_eq!(fs::read(path)?, b"recovered");
    Ok(())
}
