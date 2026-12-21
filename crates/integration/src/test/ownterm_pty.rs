use std::path::PathBuf;
use std::time::Duration;

use pathfinder_geometry::vector::vec2f;
use warp::integration_testing::clipboard::write_to_clipboard;
use warp::integration_testing::pane_group::assert_focused_pane_index;
use warp::integration_testing::terminal::{
    assert_active_block_received_precmd, assert_long_running_block_executing,
    assert_no_block_executing, assert_terminal_bootstrapped, assert_view_has_text_selection,
    wait_until_bootstrapped_single_pane_for_tab,
};
use warp::integration_testing::view_getters::pane_group_view;
use warpui_core::async_assert;
use warpui_core::event::{Event, ModifiersState};
use warpui_core::integration::TestStep;

use crate::Builder;

trait MenuStep {
    fn with_menu(self, section: &'static str, title: &'static str, shortcut: &'static str) -> Self;
}

impl MenuStep for TestStep {
    #[cfg(target_os = "macos")]
    fn with_menu(self, section: &'static str, title: &'static str, _: &'static str) -> Self {
        self.with_action(move |_, _, _| {
            use warp::integration_testing::menus::{
                native_menu_entries, perform_native_menu_action,
            };
            let entries = native_menu_entries().expect("AppKit menu");
            let path = format!("{section}/{title}");
            let mut matches = entries.iter().filter(|name| {
                name.eq_ignore_ascii_case(&path)
                    || (path == "File/Close Current Session"
                        && matches!(
                            name.to_ascii_lowercase().as_str(),
                            "file/close" | "file/close focused panel" | "file/close pane"
                        ))
            });
            let entry = matches.next().unwrap_or_else(|| {
                panic!(
                    "Missing {path}, available entries {:?}",
                    entries
                        .iter()
                        .filter(|item| item.starts_with(section))
                        .collect::<Vec<_>>()
                )
            });
            assert!(matches.next().is_none());
            let (section, title) = entry.split_once('/').unwrap();
            perform_native_menu_action(section, title);
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn with_menu(self, _: &'static str, _: &'static str, shortcut: &'static str) -> Self {
        self.with_keystrokes(&[shortcut])
    }
}

pub fn test_ownterm_pty_dispatch() -> Builder {
    let dir = PathBuf::from(std::env::var_os("OWNTERM_DISPATCH_DIR").expect("fixture directory"));
    let writer = dir.join("writing");
    let reader = dir.join("reading");
    let resumed = dir.join("resumed");
    let received = dir.join("received");
    let interrupted = dir.join("reader-cancelled");
    let stopped = dir.join("writer-cancelled");
    let payload = std::fs::read_to_string(dir.join("paste")).expect("paste fixture");
    let timeout = Duration::from_secs(15);
    let end = vec2f(510.0, 302.0);
    let builder = Builder::new()
        .with_real_display()
        .with_setup(move |utils| {
            utils.set_env(
                "PTY_PRESSURE_PROBE",
                Some(dir.join("worker").to_string_lossy().into_owned()),
            );
        })
        .with_step(wait_until_bootstrapped_single_pane_for_tab(0))
        .with_step(
            TestStep::new("Start continuous output in the first pane")
                .with_typed_characters(&[r#""$PTY_PRESSURE_PROBE" writer"#])
                .with_keystrokes(&["enter"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(writer.exists()))
                .add_assertion(assert_long_running_block_executing(true, 0, 0)),
        )
        .with_step(
            TestStep::new("Drag across live terminal output")
                .with_event(Event::LeftMouseDown {
                    position: vec2f(345.0, 250.0),
                    modifiers: ModifiersState::default(),
                    click_count: 1,
                    is_first_mouse: false,
                })
                .with_event(Event::LeftMouseDragged {
                    position: end,
                    modifiers: ModifiersState::default(),
                })
                .add_assertion(assert_view_has_text_selection(true)),
        )
        .with_step(
            TestStep::new("Copy the live selection into the integration clipboard")
                .with_event(Event::LeftMouseUp {
                    position: end,
                    modifiers: ModifiersState::default(),
                })
                .with_menu("Edit", "Copy", "cmd-c")
                .add_assertion(|app, _| {
                    let copied = app.update(|ctx| ctx.clipboard().read()).plain_text;
                    async_assert!(copied.contains("xxxxxxxx"))
                }),
        )
        .with_step(
            TestStep::new("Split while output continues")
                .with_menu("Tab", "Split pane right", "cmd-d")
                .set_timeout(timeout)
                .add_assertion(assert_focused_pane_index(0, 1)),
        )
        .with_step(
            TestStep::new("Wait for the reader pane while the first command remains active")
                .set_timeout(timeout)
                .add_assertion(assert_terminal_bootstrapped(0, 1))
                .add_assertion(assert_no_block_executing(0, 1))
                .add_assertion(assert_long_running_block_executing(true, 0, 0)),
        )
        .with_step(
            TestStep::new("Start a raw PTY reader in the new pane")
                .with_typed_characters(&[r#""$PTY_PRESSURE_PROBE" reader"#])
                .with_keystrokes(&["enter"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(reader.exists()))
                .add_assertion(assert_long_running_block_executing(true, 0, 1)),
        );
    #[cfg(target_os = "macos")]
    let builder = {
        use warp::integration_testing::command_palette::{
            assert_command_palette_is_open, close_command_palette,
        };
        use warp::integration_testing::menus::open_palette_from_native_menu;
        builder
            .with_step(
                TestStep::new("Open AppKit command palette while both PTYs are busy")
                    .with_action(|_, _, _| open_palette_from_native_menu())
                    .add_assertion(assert_command_palette_is_open()),
            )
            .with_step(close_command_palette())
            .with_step(
                TestStep::new("Recover focus in the reader")
                    .add_assertion(assert_focused_pane_index(0, 1)),
            )
    };
    builder
        .with_step(write_to_clipboard(payload))
        .with_step(
            TestStep::new("Paste one MiB and wait for exact byte confirmation")
                .with_menu("Edit", "Paste", "cmd-v")
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(received.exists())),
        )
        .with_step(
            TestStep::new("Interrupt the reader and recover its input")
                .with_keystrokes(&["ctrl-c"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(interrupted.exists()))
                .add_assertion(assert_active_block_received_precmd(0, 1))
                .add_assertion(assert_no_block_executing(0, 1)),
        )
        .with_step(
            TestStep::new("Type into the recovered shell")
                .with_typed_characters(&[r#"echo resumed > "${PTY_PRESSURE_PROBE%/*}/resumed""#])
                .with_keystrokes(&["enter"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| {
                    async_assert!(
                        std::fs::read_to_string(&resumed).as_deref().ok() == Some("resumed\n")
                    )
                })
                .add_assertion(assert_no_block_executing(0, 1)),
        )
        .with_step(
            TestStep::new("Close the second pane and return to the writer")
                .with_menu("File", "Close Current Session", "cmd-w")
                .set_timeout(timeout)
                // Undo Closed Pane retains the hidden session.
                .add_assertion(|app, window| {
                    pane_group_view(app, window, 0).read(app, |panes, _| {
                        async_assert!(panes.visible_pane_count() == 1)
                    })
                })
                .add_assertion(assert_focused_pane_index(0, 0)),
        )
        .with_step(
            TestStep::new("Interrupt the still-running writer")
                .with_keystrokes(&["ctrl-c"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(stopped.exists()))
                .add_assertion(assert_no_block_executing(0, 0)),
        )
}
