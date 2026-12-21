use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ai::agent::action::FileEdit;
use ai::diff_validation::ParsedDiff;
use instant::Instant;
use warp_core::SessionId;
use warp_core::channel::{Channel, ChannelState};
use warpui::AppContext;

use super::{AIAgentAction, AIAgentActionType, TOOL_APPROVAL_TTL};
use crate::ai::paths::host_native_absolute_path;
use crate::terminal::model::session::SessionType;
use crate::terminal::model::session::active_session::ActiveSession;

pub(super) fn edit_paths(edit: &FileEdit) -> impl Iterator<Item = &str> {
    let destination = match edit {
        FileEdit::Edit(ParsedDiff::V4AEdit { move_to, .. }) => move_to.as_deref(),
        _ => None,
    };
    edit.file().into_iter().chain(destination)
}

pub(super) fn protected(action: &AIAgentActionType) -> bool {
    ChannelState::channel() == Channel::Oss
        && matches!(
            action,
            AIAgentActionType::RequestCommandOutput { .. }
                | AIAgentActionType::WriteToLongRunningShellCommand { .. }
                | AIAgentActionType::ReadShellCommandOutput { .. }
                | AIAgentActionType::ReadFiles(_)
                | AIAgentActionType::RequestFileEdits { .. }
                | AIAgentActionType::Grep { .. }
                | AIAgentActionType::FileGlob { .. }
                | AIAgentActionType::FileGlobV2 { .. }
                | AIAgentActionType::ReadMCPResource { .. }
                | AIAgentActionType::CallMCPTool { .. }
        )
}

#[derive(PartialEq, Eq)]
pub(super) struct Scope {
    session_id: Option<SessionId>,
    session_type: Option<SessionType>,
    cwd: Option<String>,
    action: AIAgentAction,
    paths: Vec<PathBuf>,
}

impl Scope {
    pub(super) fn capture(
        action: &AIAgentAction,
        session: &ActiveSession,
        ctx: &AppContext,
    ) -> Self {
        let session_type = session.session_type(ctx);
        let cwd = session.current_working_directory().cloned();
        let mut paths = Vec::new();
        if session_type == Some(SessionType::Local) {
            let shell = session.shell_launch_data(ctx);
            let mut add = |name: &str| {
                paths.push(PathBuf::from(host_native_absolute_path(name, &shell, &cwd)))
            };
            if cwd.is_some() {
                add(".");
            }
            match &action.action {
                AIAgentActionType::ReadFiles(request) => {
                    for file in &request.locations {
                        add(&file.name);
                    }
                }
                AIAgentActionType::RequestFileEdits { file_edits, .. } => {
                    for file in file_edits.iter().flat_map(edit_paths) {
                        add(file);
                    }
                }
                AIAgentActionType::Grep { path, .. } => add(path),
                AIAgentActionType::FileGlob { path, .. }
                | AIAgentActionType::FileGlobV2 {
                    search_dir: path, ..
                } => add(path.as_deref().unwrap_or(".")),
                _ => {}
            }
        }
        Self {
            session_id: session.session_id(ctx),
            session_type,
            cwd,
            action: action.clone(),
            paths,
        }
    }

    pub(super) fn prepare(self) -> Approval {
        let files = snapshot(&self.paths);
        Approval {
            scope: self,
            files,
            created: Instant::now(),
        }
    }
}

pub(super) struct Approval {
    scope: Scope,
    files: Option<Vec<Identity>>,
    created: Instant,
}

impl Approval {
    pub(super) fn edit_command(&mut self, command: &str) {
        if let AIAgentActionType::RequestCommandOutput {
            command: reviewed, ..
        } = &mut self.scope.action.action
        {
            command.clone_into(reviewed);
        }
    }

    pub(super) fn current(&self, scope: &Scope) -> bool {
        self.created.elapsed() < TOOL_APPROVAL_TTL && self.scope == *scope
    }

    pub(super) fn unchanged(&self) -> bool {
        self.files.is_some() && self.files == snapshot(&self.scope.paths)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Identity {
    resolved: PathBuf,
    missing: usize,
    created: Option<SystemTime>,
    size_and_mtime: Option<(u64, SystemTime)>,
    #[cfg(unix)]
    unix_id: (u64, u64),
    #[cfg(unix)]
    changed: Option<(i64, i64)>,
}

fn snapshot(paths: &[PathBuf]) -> Option<Vec<Identity>> {
    paths.iter().map(|path| identity(path)).collect()
}

// Pin the nearest existing parent too, so creating or replacing a missing path invalidates approval.
fn identity(path: &Path) -> Option<Identity> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    if !path.is_absolute() {
        return None;
    }
    for (missing, ancestor) in path.ancestors().enumerate() {
        let metadata = match ancestor.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        if !metadata.is_file() && !metadata.is_dir() {
            return None;
        }
        #[cfg(unix)]
        if metadata.is_file() && metadata.nlink() > 1 {
            return None;
        }
        let resolved = ancestor.canonicalize().ok()?;
        let size_and_mtime = if metadata.is_file() {
            Some((metadata.len(), metadata.modified().ok()?))
        } else {
            None
        };
        return Some(Identity {
            resolved,
            missing,
            created: metadata.created().ok(),
            size_and_mtime,
            #[cfg(unix)]
            unix_id: (metadata.dev(), metadata.ino()),
            #[cfg(unix)]
            changed: metadata
                .is_file()
                .then(|| (metadata.ctime(), metadata.ctime_nsec())),
        });
    }
    None
}

#[cfg(test)]
#[path = "approval_tests.rs"]
mod tests;
