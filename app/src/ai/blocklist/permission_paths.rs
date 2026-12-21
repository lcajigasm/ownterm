use std::io::ErrorKind;
use std::path::{Component, Path};

#[cfg(any(feature = "local_fs", test))]
pub(super) fn within_session(input: &Path, target: &Path, root: &Path) -> bool {
    root.is_absolute()
        && !input.components().any(|part| part == Component::ParentDir)
        && covered_by_grant(target, root)
}

pub(super) fn covered_by_grant(path: &Path, granted: &Path) -> bool {
    !granted.as_os_str().is_empty() && path.starts_with(granted) && !requires_path_review(path)
}

pub(super) fn requires_path_review(path: &Path) -> bool {
    if path
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return true;
    }
    // A grant for a directory does not cover links whose targets can change between turns.
    for ancestor in path.ancestors().filter(|part| !part.as_os_str().is_empty()) {
        match ancestor.symlink_metadata() {
            Ok(info) => {
                if info.is_symlink() {
                    return true;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if info.is_file() && info.nlink() > 1 {
                        return true;
                    }
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                    if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                        return true;
                    }
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(_) => return true,
        }
    }
    false
}

pub(super) fn agent_configuration(path: &Path) -> bool {
    path.components().any(|component| {
        let Component::Normal(name) = component else {
            return false;
        };
        let name = name.to_string_lossy();
        [
            ".ownterm",
            ".ownterm_cli",
            ".cursor",
            ".cursorrules",
            ".claude.json",
            ".claude",
            ".codex",
            ".agents",
            ".warp",
            "AGENTS.md",
            "CLAUDE.md",
            "WARP.md",
            ".mcp.json",
        ]
        .iter()
        .any(|protected| {
            name.trim_end_matches([' ', '.'])
                .eq_ignore_ascii_case(protected)
        })
    })
}

#[cfg(test)]
#[path = "permission_paths_tests.rs"]
mod tests;
