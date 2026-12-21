use tempfile::tempdir;

use super::*;

#[test]
fn explicit_filename_is_trimmed_and_gets_markdown_extension() {
    assert_eq!(
        conversation_export_filename_at(
            Some("  notes/session  "),
            Some("ignored"),
            "20260710_120000"
        ),
        "notes/session.md"
    );
    assert_eq!(
        conversation_export_filename_at(
            Some("conversation.md"),
            Some("ignored"),
            "20260710_120000"
        ),
        "conversation.md"
    );
}

#[test]
fn default_filename_sanitizes_the_conversation_title() {
    assert_eq!(
        conversation_export_filename_at(None, Some("Fix: slash commands / TUI"), "20260710_120000"),
        "20260710_120000-Fix__slash_commands___TUI.md"
    );
    assert_eq!(
        conversation_export_filename_at(None, None, "20260710_120000"),
        "20260710_120000-conversation.md"
    );
}

#[test]
fn export_writes_markdown_and_reports_overwrites() {
    let directory = tempdir().unwrap();
    let directory_path = directory.path().to_string_lossy();

    let first = export_conversation_markdown(
        Some(&directory_path),
        Some("conversation"),
        None,
        "# First",
        &CredentialRedactor::default(),
    )
    .unwrap();
    assert_eq!(first.path(), directory.path().join("conversation.md"));
    assert!(!first.overwrote_existing());
    assert_eq!(std::fs::read_to_string(first.path()).unwrap(), "# First");

    let second = export_conversation_markdown(
        Some(&directory_path),
        Some("conversation.md"),
        None,
        "# Second",
        &CredentialRedactor::default(),
    )
    .unwrap();
    assert!(second.overwrote_existing());
    assert_eq!(std::fs::read_to_string(second.path()).unwrap(), "# Second");
}

#[test]
fn missing_subdirectory_returns_a_friendly_error() {
    let directory = tempdir().unwrap();
    let directory_path = directory.path().to_string_lossy();
    let error = export_conversation_markdown(
        Some(&directory_path),
        Some("missing/conversation.md"),
        None,
        "content",
        &CredentialRedactor::default(),
    )
    .unwrap_err();

    assert_eq!(
        error.path(),
        directory.path().join("missing/conversation.md")
    );
    assert_eq!(
        error.user_message(),
        format!(
            "Directory not found: {}",
            directory.path().join("missing").display()
        )
    );
}

#[test]
fn ownterm_export_protects_contents_filenames_and_errors() {
    let directory = tempdir().unwrap();
    let root = directory.path().to_str();
    let key = "fixture-test-credential";
    let redactor = CredentialRedactor::with_credentials([key]);
    let export = export_conversation_markdown(
        root,
        None,
        Some(key),
        &format!("before {key} after"),
        &redactor,
    )
    .unwrap();
    assert!(!export.path().to_string_lossy().contains(key));
    assert_eq!(
        std::fs::read_to_string(export.path()).unwrap(),
        "before [REDACTED] after"
    );
    let error = export_conversation_markdown(root, Some(key), None, key, &redactor).unwrap_err();
    assert!(!format!("{error:?} {error} {}", error.user_message()).contains(key));
    let cwd = directory.path().join(key);
    std::fs::create_dir(&cwd).unwrap();
    let error = export_conversation_markdown(cwd.to_str(), Some("export"), None, key, &redactor)
        .unwrap_err();
    assert!(!format!("{error:?} {error} {}", error.user_message()).contains(key));
    assert_eq!(cwd.read_dir().unwrap().count(), 0);
    assert_eq!(directory.path().read_dir().unwrap().count(), 2);
}
