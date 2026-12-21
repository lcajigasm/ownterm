use super::*;

#[test]
fn grants_are_component_scoped() {
    let dir = Path::new("workspace");
    assert!(covered_by_grant(&dir.join("file"), dir));
    assert!(!covered_by_grant(Path::new("workspace2/file"), dir));
    assert!(!covered_by_grant(&dir.join("../outside"), dir));
    assert!(!covered_by_grant(&dir.join("file"), Path::new("")));
}

#[test]
fn agent_files_need_review() {
    for name in [
        ".cursor/hooks.json",
        ".cursorrules",
        "project/.CursorRules. ",
        ".ownterm_cli/settings.toml",
        ".claude.json",
        ".agents/.mcp.json",
        ".ownterm/rules.md",
        ".OwnTerm/provider.env",
        ".ownterm/workflows/run.yaml",
        ".claude/settings.json",
        "project/AGENTS.md",
        ".codex/config.toml",
    ] {
        assert!(agent_configuration(Path::new(name)), "{name}");
    }
    assert!(!agent_configuration(Path::new("src/project.rs")));
}

#[cfg(unix)]
#[test]
fn granting_parent_does_not_authorize_link() {
    use std::{env, fs, os::unix::fs::symlink, process};
    let dir = env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("ownterm-grants-{}", process::id()));
    fs::create_dir(&dir).unwrap();
    let link = dir.join("link");
    symlink("missing", &link).unwrap();
    assert!(!covered_by_grant(&link.join("file"), &dir));
    assert!(requires_path_review(&link));
    fs::remove_file(link).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn session_boundary_is_checked_before_and_after_normalization() {
    let dir = std::env::temp_dir().canonicalize().unwrap();
    let target = dir.join("child");
    assert!(within_session(Path::new("child"), &target, &dir));
    assert!(!within_session(Path::new("link/../child"), &target, &dir));
    assert!(!within_session(Path::new("file"), &dir, &target));
    assert!(!within_session(Path::new("file"), &target, Path::new(".")));
}
