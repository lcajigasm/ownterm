use std::process::Command;
use std::{env, fs};

use super::super::SecureStorage as _;
use super::{Error, SecureStorage};

#[test]
fn oss_secret_service_failure_preserves_the_original_error_without_disk_fallback() {
    let storage = SecureStorage::new("dev.ownterm.test");
    assert!(storage.collection.set(None).is_ok());
    let expect_unavailable = |result: Result<(), Error>| {
        let Err(Error::Unknown(cause)) = result else {
            panic!("expected unavailable service");
        };
        assert_eq!(
            cause.to_string(),
            "Failed to initialize Secret Service connection"
        );
    };
    expect_unavailable(storage.write_value("key", "synthetic"));
    expect_unavailable(storage.write_value_with_owner_only_fallback("key", "synthetic"));
    expect_unavailable(storage.read_value("key").map(drop));
    expect_unavailable(storage.remove_value("key"));
    assert!(storage.encryption_key.get().is_none());
}

#[test]
fn oss_secret_service_round_trip() {
    if env::var("OWNTERM_TEST_SECRET_SERVICE").as_deref() != Ok("1") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let status = Command::new("/usr/bin/dbus-run-session")
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("PATH", "/usr/bin:/bin")
        .current_dir(home.path())
        .args([
            "--",
            "/bin/sh",
            "-ec",
            r#"
            printf %s fixture | gnome-keyring-daemon --unlock --components=secrets >/dev/null
            export OWNTERM_TEST_PRIVATE_BUS="$DBUS_SESSION_BUS_ADDRESS"
            exec timeout 25 "$1" --ignored oss_private_keyring_operations
        "#,
            "probe",
        ])
        .arg(env::current_exe().unwrap())
        .status()
        .expect("install dbus and gnome-keyring for the private Secret Service probe");
    assert!(status.success());
    assert!(home.path().join("operations-complete").is_file());
}

#[test]
#[ignore = "only run through oss_secret_service_round_trip on a private D-Bus"]
fn oss_private_keyring_operations() {
    assert_eq!(
        env::var("OWNTERM_TEST_PRIVATE_BUS").expect("private session required"),
        env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(),
    );
    let first = SecureStorage::new("dev.ownterm.test.primary");
    let second = SecureStorage::new("dev.ownterm.test.secondary");
    let key = "test-provider";
    assert!(matches!(first.read_value(key), Err(Error::NotFound)));
    first.write_value(key, "fixture-first").unwrap();
    second.write_value(key, "fixture-second").unwrap();
    assert_eq!(first.read_value(key).unwrap(), "fixture-first");
    first
        .write_value_with_owner_only_fallback(key, "fixture-rotated")
        .unwrap();
    let reopened = SecureStorage::new("dev.ownterm.test.primary");
    assert_eq!(reopened.read_value(key).unwrap(), "fixture-rotated");
    reopened.remove_value(key).unwrap();
    assert!(matches!(first.read_value(key), Err(Error::NotFound)));
    assert!(matches!(first.remove_value(key), Err(Error::NotFound)));
    assert_eq!(second.read_value(key).unwrap(), "fixture-second");
    second.remove_value(key).unwrap();
    for storage in [first, second, reopened] {
        assert!(storage.encryption_key.get().is_none());
    }
    fs::write("operations-complete", []).unwrap();
}

#[test]
fn test_encrypt_decrypt_returns_same_value() {
    let storage = SecureStorage::new("darmok");

    let input = String::from("darmok and jalad at tanagra");
    let encrypted = storage.fallback_encrypt(&input).unwrap();
    let output = storage.fallback_decrypt(&encrypted).unwrap();

    assert_eq!(input, output)
}

#[test]
fn test_encrypt_decrypt_works_across_storage_instances() {
    let storage_1 = SecureStorage::new("darmok");
    let storage_2 = SecureStorage::new("jalad");

    let input = String::from("shaka when the walls fell");
    let encrypted = storage_1.fallback_encrypt(&input).unwrap();
    let output = storage_2.fallback_decrypt(&encrypted).unwrap();

    assert_eq!(input, output)
}

#[test]
fn test_decrypt_fails_on_malformed_data() {
    let storage = SecureStorage::new("darmok");

    let bad_datas: [&[u8]; 4] = [&[], &[0; 1], &[0; 11], &[0; 12]];

    for bad_data in bad_datas {
        let result = storage.fallback_decrypt(bad_data);

        assert!(result.is_err());
        let error = result.unwrap_err();
        let Error::Unknown(err) = error else {
            panic!("Expected error variant to be Error::Unknown, but found {error:?}")
        };
        assert_eq!(
            format!("{err}"),
            "Attempting to decrypt too small value for fallback decryption"
        );
    }
}

#[test]
fn fallback_value_is_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let temp_dir = tempfile::tempdir().expect("temp dir");
    let fallback_dir = temp_dir.path().join("secure-storage");
    let storage = SecureStorage::new_with_fallback("darmok", fallback_dir.clone());
    storage
        .write_owner_only_fallback_value("key", "value")
        .expect("fallback write");
    let dir_mode = std::fs::metadata(&fallback_dir)
        .expect("directory metadata")
        .permissions()
        .mode()
        & 0o777;
    let file_mode = std::fs::metadata(storage.fallback_file("key").expect("fallback file"))
        .expect("file metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    assert_eq!(file_mode, 0o600);
}

#[test]
fn default_fallback_does_not_create_missing_directory() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let fallback_dir = temp_dir.path().join("secure-storage");
    let storage = SecureStorage::new_with_fallback("darmok", fallback_dir.clone());

    assert!(storage.write_fallback_value("key", "value").is_err());
    assert!(!fallback_dir.exists());
}
