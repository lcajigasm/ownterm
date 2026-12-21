use std::fs;

use instant::{Duration, Instant};
use warpui::App;
use warpui::r#async::Timer;
use warpui::platform::WindowStyle;

use super::*;
use crate::test_util::terminal::initialize_app_for_terminal_view;

#[test]
fn preview_escapes_control_characters_and_bounds_long_lines() {
    let chunks = pages(&format!("\u{202e}\x1b[31m{}", "中".repeat(900)));
    assert!(chunks.len() > 1);
    assert!(chunks[0].starts_with("\\u{202e}\\u{1b}[31m"));
    assert_eq!(chunks.concat().matches('中').count(), 900);
    assert!(chunks.iter().all(|chunk| chunk.lines().count() <= 12));
}

#[test]
fn hooks_never_offer_rule_approval_and_rules_require_complete_preview() {
    let mut review = Review::new(
        HOOKS,
        RulePreview {
            path: HOOKS.into(),
            content: "a".repeat(721),
            sha256: "test".into(),
            trusted: false,
        },
    );
    review.page = 1;
    assert!(!review.accepts(&Decision::Approve));
    assert!(!review.accepts(&Decision::Revoke));
    review.file = "AGENTS.md";
    review.page = 0;
    assert!(!review.accepts(&Decision::Approve));
    review.page = 1;
    assert!(review.accepts(&Decision::Approve));
    review.preview.trusted = true;
    assert!(!review.accepts(&Decision::Approve));
    assert!(review.accepts(&Decision::Revoke));
}

#[test]
fn project_review_approves_only_displayed_bytes_and_revokes() {
    const CHILD: &str = "OWNTERM_PROJECT_REVIEW_TEST";
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        #[expect(clippy::disallowed_types, reason = "The test harness already has a console")]
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "settings_view::project_review::tests::project_review_approves_only_displayed_bytes_and_revokes"])
            .env_clear()
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("OWNTERM_LOCAL_ONLY", "1")
            .env(CHILD,"1")
            .output().unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        return;
    }
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        let file = root.join("AGENTS.md");
        fs::write(&file, "first").unwrap();
        fs::create_dir(root.join(".cursor")).unwrap();
        fs::write(root.join(HOOKS), "{}").unwrap();
        assert_eq!(candidates(&root), ["AGENTS.md", HOOKS]);
        let (_, form) = app.add_window(WindowStyle::NotStealFocus, ProjectReviewView::new);
        let first = preview_rule(&root, &file).unwrap().sha256;
        for step in 0..5 {
            let action = match step {
                0 => ReviewAction::Open(root.clone()),
                1 => ReviewAction::Show("AGENTS.md"),
                2 => {
                    fs::write(&file, "second").unwrap();
                    ReviewAction::Decide(Decision::Approve, file.clone(), first.clone())
                }
                3 | 4 => form.read(&app, |view, _| {
                    let review = view.review.as_ref().unwrap();
                    assert_eq!(review.preview.content, "second");
                    ReviewAction::Decide(
                        if step == 3 {
                            Decision::Approve
                        } else {
                            Decision::Revoke
                        },
                        review.preview.path.clone(),
                        review.preview.sha256.clone(),
                    )
                }),
                _ => unreachable!(),
            };
            form.update(&mut app, |view, ctx| view.handle_action(&action, ctx));
            let deadline = Instant::now() + Duration::from_secs(8);
            while form.read(&app, |view, _| view.busy) {
                assert!(Instant::now() < deadline, "Review stalled on step {step}");
                Timer::after(Duration::from_millis(10)).await;
            }
            assert_eq!(
                ownterm_provider::trusted_rule(&root, &file, None).as_deref(),
                (step == 3).then_some("second")
            );
        }
    });
}
