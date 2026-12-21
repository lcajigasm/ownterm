use super::*;

#[test]
fn approval_is_bound_to_directory_path_and_contents() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let grants = root.join("grants");
    let file = Path::new("AGENTS.md");
    let other = root.join("other");
    fs::create_dir(&other)?;
    fs::write(root.join(file), "first")?;
    fs::write(other.join(file), "first")?;
    fs::write(root.join("CLAUDE.md"), "first")?;
    let preview = read_review(&root, file, &grants)?;
    assert!(!preview.trusted);
    approve(&root, file, &preview.sha256, &grants)?;
    assert!(read_review(&root, &root.join(file), &grants)?.trusted);
    assert!(!read_review(&other, file, &grants)?.trusted);
    assert!(!read_review(&root, Path::new("CLAUDE.md"), &grants)?.trusted);
    fs::write(root.join(file), "second")?;
    assert!(!read_review(&root, file, &grants)?.trusted);
    assert!(approve(&root, file, &preview.sha256, &grants).is_err());
    fs::remove_file(root.join(file))?;
    revoke(&root, file, &grants)?;
    fs::write(root.join(file), "first")?;
    assert!(!read_review(&root, file, &grants)?.trusted);
    Ok(())
}

#[test]
fn refuses_outside_paths_and_oversize_rules() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let grants = root.join("grants");
    assert!(read_review(&root, Path::new("../file"), &grants).is_err());
    assert!(read_review(&root, root.parent().unwrap(), &grants).is_err());
    let path = root.join("large");
    fs::write(&path, vec![b'a'; MAX_RULE_BYTES as usize + 1])?;
    assert!(read_review(&root, &path, &grants).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn approved_rule_cannot_be_substituted_by_a_link() -> Result<()> {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let grants = root.join("grants");
    let path = root.join("AGENTS.md");
    fs::write(&path, "content")?;
    let preview = read_review(&root, &path, &grants)?;
    approve(&root, &path, &preview.sha256, &grants)?;
    let other = root.join("other");
    fs::rename(&path, &other)?;
    symlink(&other, &path)?;
    assert!(read_review(&root, &path, &grants).is_err());
    fs::remove_file(&path)?;
    fs::hard_link(&other, &path)?;
    assert!(read_review(&root, &path, &grants).is_err());
    Ok(())
}

#[test]
fn public_rule_api_verifies_context_against_approved_bytes() -> Result<()> {
    use std::{env, process::Command};
    const CHILD: &str = "OWNTERM_RULE_TEST_CHILD";
    if env::var_os(CHILD).is_some() {
        let root = crate::dirs_home().unwrap().join("repo");
        fs::create_dir(&root)?;
        let file = Path::new("AGENTS.md");
        fs::write(root.join(file), "approved\n")?;
        assert_eq!(trusted_rule(&root, file, None), None);
        let preview = preview_rule(&root, file)?;
        trust_rule(&root, file, &preview.sha256)?;
        assert_eq!(
            trusted_rule(&root, file, None).as_deref(),
            Some("approved\n")
        );
        assert_eq!(trusted_rule(&root, file, Some("stale")), None);
        assert_eq!(
            trusted_rule(&root, file, Some("approved\n")),
            Some(preview.content)
        );
        revoke_rule(&root, file)?;
        assert_eq!(trusted_rule(&root, file, None), None);
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    #[expect(
        clippy::disallowed_types,
        reason = "The test harness already has a console"
    )]
    let output = Command::new(env::current_exe()?)
        .args([
            "--exact",
            "rule_trust::tests::public_rule_api_verifies_context_against_approved_bytes",
        ])
        .env("HOME", dir.path().canonicalize()?)
        .env(CHILD, "1")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    Ok(())
}
