use std::fs;

use warpui::App;

use super::*;
use crate::ai::agent::CancellationReason;
use crate::ai::blocklist::hooks::test_utils::{
    action_model, hook_test_app, set_working_directory, settle, shell_action,
};

fn scope(root: &Path) -> Scope {
    Scope {
        session_id: Some(1u64.into()),
        session_type: Some(SessionType::Local),
        cwd: Some(root.display().to_string()),
        paths: vec![root.into()],
        action: shell_action("run", "pwd"),
    }
}

#[test]
fn approval_expires_and_is_bound_to_session_command_and_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mut approval = scope(dir.path()).prepare();
    let mut current = scope(dir.path());
    assert!(approval.current(&current));
    current.session_id = Some(2u64.into());
    assert!(!approval.current(&current));
    current = scope(dir.path());
    current.cwd = Some("/another".into());
    assert!(!approval.current(&current));
    current = scope(dir.path());
    current.action = shell_action("run", "whoami");
    assert!(!approval.current(&current));
    approval.created = Instant::now() - TOOL_APPROVAL_TTL;
    assert!(!approval.current(&scope(dir.path())));
}

#[test]
fn replaced_edited_or_new_targets_invalidate_the_review() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("target");
    let mut review = scope(dir.path());
    review.paths.push(file.clone());
    let absent = review.prepare();
    assert!(absent.unchanged());
    fs::write(&file, "first").unwrap();
    assert!(!absent.unchanged());
    let mut review = scope(dir.path());
    review.paths.push(file.clone());
    let original = review.prepare();
    fs::rename(&file, dir.path().join("saved")).unwrap();
    fs::write(&file, "second version").unwrap();
    assert!(!original.unchanged());
    let mut review = scope(dir.path());
    review.paths.push(file.clone());
    let replaced = review.prepare();
    fs::write(file, "third").unwrap();
    assert!(!replaced.unchanged());
}

#[test]
fn move_approval_includes_destination() {
    let edit = FileEdit::Edit(ParsedDiff::V4AEdit {
        file: Some("from".into()),
        move_to: Some("../outside".into()),
        hunks: Vec::new(),
    });
    assert_eq!(
        edit_paths(&edit).collect::<Vec<_>>(),
        ["from", "../outside"]
    );
}

#[cfg(unix)]
#[test]
fn retargeted_link_and_hard_link_cannot_reuse_approval() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("target");
    fs::write(&file, "data").unwrap();
    let mut review = scope(dir.path());
    review.paths.push(file.clone());
    let original = review.prepare();
    let other = dir.path().join("other");
    fs::hard_link(&file, &other).unwrap();
    assert!(!original.unchanged());
    assert!(identity(&file).is_none());
    fs::remove_file(&file).unwrap();
    symlink(other, &file).unwrap();
    assert!(!original.unchanged());
    assert!(identity(&file).is_none());
}

#[test]
fn denial_or_folder_change_cancels_the_batch_even_during_verification() {
    App::test((), |mut app| async move {
        let harness = hook_test_app(&mut app);
        for deny in [true, false] {
            let model = action_model(&mut app, &harness);
            let conversation = harness.conversation_id;
            let root = tempfile::tempdir().unwrap();
            set_working_directory(&mut app, &harness, root.path());
            let first = shell_action("first", "printf first");
            let second = shell_action("second", "printf second");
            let ids = [first.id.clone(), second.id.clone()];
            model.update(&mut app, |model, ctx| {
                model.queue_actions(vec![first, second], conversation, ctx)
            });
            settle(&mut app, |app| {
                model.read(app, |model, _| {
                    model
                        .get_action_status(&ids[0])
                        .is_some_and(|s| s.is_blocked())
                })
            })
            .await;
            if !deny {
                set_working_directory(&mut app, &harness, &root.path().join("changed"));
            }
            model.update(&mut app, |model, ctx| {
                model.execute_action(&ids[0], conversation, ctx);
                if deny {
                    model.cancel_action_with_id(
                        conversation,
                        &ids[0],
                        CancellationReason::ManuallyCancelled,
                        ctx,
                    );
                }
            });
            settle(&mut app, |app| {
                model.read(app, |model, _| {
                    ids.iter().all(|id| {
                        model
                            .get_action_status(id)
                            .is_some_and(|s| s.is_cancelled())
                    })
                })
            })
            .await;
        }
    });
}
