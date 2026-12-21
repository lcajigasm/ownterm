//! A project rule may enter the prompt only while the reviewed local bytes still match.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

use crate::{private_file, write_provider_text};

const MAX_RULE_BYTES: u64 = 256 * 1024;

pub struct RulePreview {
    pub path: PathBuf,
    pub content: String,
    pub sha256: String,
    pub trusted: bool,
}

fn rule_location(root: &Path, file: &Path) -> Result<(PathBuf, PathBuf)> {
    let root = dunce::simplified(root);
    let file = dunce::simplified(file);
    ensure!(
        root.is_absolute() && root.is_dir(),
        "Choose a local working directory"
    );
    let relative = if file.is_absolute() {
        file.strip_prefix(root)
            .context("Rule is outside the working directory")?
    } else {
        file
    };
    ensure!(
        !relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "Choose a rule file within the working directory"
    );
    let canonical_root = dunce::canonicalize(root)?;
    ensure!(
        canonical_root == root,
        "Use a canonical directory without links"
    );
    let path = canonical_root.join(relative);
    let mut scope = Sha256::new();
    scope.update(canonical_root.as_os_str().as_encoded_bytes());
    scope.update([0]);
    scope.update(path.as_os_str().as_encoded_bytes());
    Ok((path, PathBuf::from(format!("{:x}", scope.finalize()))))
}

fn read_review(root: &Path, file: &Path, grants: &Path) -> Result<RulePreview> {
    let root = dunce::simplified(root);
    let (path, scope) = rule_location(root, file)?;
    for item in path.ancestors().take_while(|part| *part != root) {
        let metadata = item.symlink_metadata()?;
        ensure!(!metadata.is_symlink(), "Rule paths cannot contain links");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                metadata.file_attributes() & 0x400 == 0,
                "Rule paths cannot contain reparse points"
            );
        }
        if item == path {
            ensure!(metadata.is_file(), "Expected a regular rule file");
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                ensure!(metadata.nlink() == 1, "Rule files cannot have hard links");
            }
        }
    }
    let mut content = String::new();
    File::open(&path)?
        .take(MAX_RULE_BYTES + 1)
        .read_to_string(&mut content)?;
    ensure!(
        content.len() as u64 <= MAX_RULE_BYTES,
        "Rule exceeds 256 KiB"
    );
    let sha256 = format!("{:x}", Sha256::digest(content.as_bytes()));
    let record = grants.join(scope);
    let trusted = grants.symlink_metadata().is_ok_and(|info| info.is_dir())
        && record
            .symlink_metadata()
            .is_ok_and(|info| info.is_file() && info.len() == 64)
        && fs::read_to_string(record).is_ok_and(|saved| saved == sha256);
    Ok(RulePreview {
        path,
        content,
        sha256,
        trusted,
    })
}

fn grants_dir() -> Result<PathBuf> {
    private_file::managed_dir("trusted-rules")
}

pub fn preview_rule(root: &Path, file: &Path) -> Result<RulePreview> {
    read_review(root, file, &grants_dir()?)
}

pub fn trusted_rule(root: &Path, file: &Path, expected: Option<&str>) -> Option<String> {
    let (_, scope) = rule_location(root, file).ok()?;
    let grants = grants_dir().ok()?;
    if !grants.symlink_metadata().ok()?.is_dir()
        || !grants.join(scope).symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let review = read_review(root, file, &grants).ok()?;
    (review.trusted && expected.is_none_or(|value| value == review.content))
        .then_some(review.content)
}

fn approve(root: &Path, file: &Path, sha256: &str, grants: &Path) -> Result<()> {
    let (_, scope) = rule_location(root, file)?;
    let _lock = private_file::lock_directory(grants)?;
    let preview = read_review(root, file, grants)?;
    ensure!(
        preview.sha256 == sha256,
        "Rule changed. Review the current contents and digest again"
    );
    write_provider_text(&grants.join(scope), preview.sha256)
}

pub fn trust_rule(root: &Path, file: &Path, sha256: &str) -> Result<()> {
    approve(root, file, sha256, &grants_dir()?)
}

fn revoke(root: &Path, file: &Path, grants: &Path) -> Result<()> {
    let (_, scope) = rule_location(root, file)?;
    let _lock = private_file::lock_directory(grants)?;
    private_file::remove_locked(&grants.join(scope))
}

pub fn revoke_rule(root: &Path, file: &Path) -> Result<()> {
    revoke(root, file, &grants_dir()?)
}

#[cfg(test)]
#[path = "rule_trust_tests.rs"]
mod tests;
