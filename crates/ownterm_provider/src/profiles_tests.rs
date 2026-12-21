use super::*;

fn sample() -> ProviderForm {
    ProviderForm {
        provider: "compatible".into(),
        model: "sample-1".into(),
        api_key_env: "PROJECT_MODEL_KEY".into(),
        base_url: "http://127.0.0.1:49191/private-path".into(),
    }
}

#[test]
fn profiles_preserve_variable_names_and_never_replace_existing_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let form = sample();
    save_in(root, "lab", &form).unwrap();
    let file = entry(root, "lab").unwrap();
    assert_eq!(read_form(&file).unwrap(), form);
    assert!(save_in(root, "LAB", &ProviderForm::default()).is_err());
    assert!(save_in(root, "lab", &ProviderForm::default()).is_err());
    assert_eq!(list_in(root).unwrap(), ["lab"]);
    assert_eq!(read_form(&file).unwrap(), form);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(remove_in(root, "lab", &file).is_err());
    remove_in(root, "lab", &root.join("provider.env")).unwrap();
    assert!(list_in(root).unwrap().is_empty());
}

#[test]
fn profiles_reject_device_names_traversal_and_ambiguous_names() {
    for name in [
        "", "../work", "a/b", "a\\b", "work.env", "NUL", "lpt9", "CON", "com0", "A ", "/root",
        "..", "x:y", "a\n",
    ] {
        assert!(!valid(name), "{name:?}");
    }
    assert!(!valid(&"a".repeat(65)));
    assert!(valid("my-lab_2"));
}

#[test]
fn profiles_do_not_copy_invalid_files_or_echo_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("import.env");
    for data in [
        "api_key=SECRET_VALUE\n".to_string(),
        "SECRET_VALUE=1\n".to_string(),
        "X".repeat(private_file::MAX_CONFIG_BYTES + 1),
    ] {
        fs::write(&file, data).unwrap();
        assert_eq!(read_form(&file).unwrap_err(), INVALID);
    }
    assert!(read_form(dir.path()).is_err());
    let mut form = sample();
    form.base_url = "https://foo:SECRET_VALUE@example.test".into();
    assert_eq!(describe(&form).unwrap_err(), INVALID);
}

#[cfg(unix)]
#[test]
fn profiles_refuse_links_for_import_creation_and_deletion() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("provider.env");
    fs::write(&file, provider_form_to_text(&sample()).unwrap()).unwrap();
    let link = root.join("link.env");
    symlink(&file, &link).unwrap();
    assert!(read_form(&link).is_err());
    assert!(save_in(root, "link", &sample()).is_err());
    assert!(remove_in(root, "link", &file).is_err());
    assert!(link.is_symlink());
    assert_eq!(read_form(&file).unwrap(), sample());
}

#[test]
fn profiles_preview_is_offline_and_omits_paths_and_query_strings() {
    let report = describe(&sample()).unwrap();
    for field in [
        "Offline",
        "PROJECT_MODEL_KEY",
        "sample-1",
        "OpenAI Chat Completions",
        "http://127.0.0.1:49191",
        "capabilities unknown",
    ] {
        assert!(report.contains(field), "{field}");
    }
    assert!(!report.contains("private-path"));
}
