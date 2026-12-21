use std::path::PathBuf;
use std::time::Duration;

use warp::integration_testing::clipboard::{assert_clipboard_contains_string, write_to_clipboard};
use warp::integration_testing::command_palette::{
    assert_command_palette_is_open, close_command_palette,
};
use warp::integration_testing::terminal::{
    assert_input_editor_contents, assert_no_block_executing, assert_terminal_bootstrapped,
    wait_until_bootstrapped_single_pane_for_tab,
};
use warp::integration_testing::view_getters::single_terminal_view_for_tab;
use warp::integration_testing::workspace::assert_focused_tab_index;
use warp::terminal::model::ansi::Handler;
use warpui_core::async_assert;
use warpui_core::event::Event;
use warpui_core::integration::TestStep;

use crate::Builder;

#[cfg(target_os = "macos")]
use warp::integration_testing::input::compose_in_host_view;

#[cfg(not(target_os = "macos"))]
fn compose_in_host_view(name: &str, commit: Option<&'static str>) -> TestStep {
    let step = TestStep::new(name)
        .with_event(Event::SetMarkedText {
            marked_text: "かな".into(),
            selected_range: 2..2,
        })
        .with_event(Event::ClearMarkedText);
    if let Some(text) = commit {
        step.with_typed_characters(&[text])
    } else {
        step
    }
}

fn paste(name: &'static str) -> TestStep {
    let step = TestStep::new(name);
    #[cfg(target_os = "macos")]
    let step = step.with_action(|_, _, _| {
        warp::integration_testing::menus::perform_native_menu_action("Edit", "Paste")
    });
    #[cfg(not(target_os = "macos"))]
    let step = step.with_keystrokes(&["ctrl-shift-v"]);
    step
}

pub fn test_ownterm_keyboard_routing() -> Builder {
    let dir = PathBuf::from(std::env::var_os("OWNTERM_KEYBOARD_DIR").expect("fixture directory"));
    #[cfg(target_os = "macos")]
    let translated = std::env::var("OWNTERM_SPANISH_INPUT").expect("macOS keyboard fixture");
    #[cfg(not(target_os = "macos"))]
    let translated = String::from("éñ@€");
    assert_eq!(translated, "éñ@€");
    let remote = dir.join("ssh_config").is_file();
    let command = if remote {
        r#"/usr/bin/ssh -F "$OWNTERM_KEYBOARD_DIR/ssh_config" ownterm-fixture"#
    } else {
        r#""$KEYBOARD_PROBE""#
    };
    let recovered = dir.join("recovered");
    let done = dir.join("done");
    let timeout = Duration::from_secs(15);
    let draft = "borrador ñ\nsegunda línea";
    #[cfg(target_os = "macos")]
    let (new_tab, palette) = {
        use warp::integration_testing::menus::{
            open_palette_from_native_menu, perform_native_menu_action,
        };
        (
            TestStep::new("Open a new tab while the reader runs")
                .with_action(|_, _, _| perform_native_menu_action("File", "New Terminal Tab")),
            TestStep::new("Open command palette from AppKit")
                .with_action(|_, _, _| open_palette_from_native_menu())
                .add_assertion(assert_command_palette_is_open()),
        )
    };
    #[cfg(not(target_os = "macos"))]
    let (new_tab, palette) = (
        TestStep::new("Open a new tab while the reader runs").with_keystrokes(&["ctrl-shift-t"]),
        warp::integration_testing::command_palette::open_command_palette(),
    );
    Builder::new()
        .with_real_display()
        .with_setup(move |utils| {
            utils.set_env(
                "KEYBOARD_PROBE",
                Some(dir.join("reader").to_string_lossy().into_owned()),
            );
        })
        .with_step(wait_until_bootstrapped_single_pane_for_tab(0))
        .with_step(write_to_clipboard("local-only".into()))
        .with_step(
            TestStep::new("Start a raw alternate-screen reader without bracketed paste")
                .with_typed_characters(&[command])
                .with_keystrokes(&["enter"])
                .set_timeout(timeout)
                .add_assertion(move |app, window_id| {
                    single_terminal_view_for_tab(app, window_id, 0).read(app, |view, _| {
                        let mut model = view.model.lock();
                        async_assert!(
                            model.is_alt_screen_active()
                                && !model.needs_bracketed_paste()
                                && model.allows_local_osc() != remote
                        )
                    })
                }),
        )
        .with_step(
            TestStep::new("Keep the local clipboard")
                .add_assertion(assert_clipboard_contains_string("local-only".into())),
        )
        .with_step(write_to_clipboard("uno\ndos".into()))
        .with_step(paste("Reject plain multiline paste"))
        .with_step(write_to_clipboard("áñ€\r\n".into()))
        .with_step(paste(
            "Strip trailing line breaks and commit composition only once",
        ))
        .with_step(compose_in_host_view(
            "Cancel preedit without sending bytes",
            None,
        ))
        .with_step(compose_in_host_view(
            "Commit host composition to PTY once",
            Some("仮名"),
        ))
        .with_step(
            TestStep::new("Commit composition once")
                .with_keystrokes_in_composing(&["e"])
                .with_event(Event::SetMarkedText {
                    marked_text: "´".into(),
                    selected_range: 1..1,
                })
                .with_event(Event::ClearMarkedText)
                .with_typed_characters(&[translated.as_str(), "!"])
                .set_timeout(timeout)
                .add_assertion(|app, window_id| {
                    single_terminal_view_for_tab(app, window_id, 0).read(app, |view, _| {
                        let mut model = view.model.lock();
                        async_assert!(model.is_alt_screen_active() && model.needs_bracketed_paste())
                    })
                }),
        )
        .with_step(new_tab)
        // The default bootstrap helper requires tab zero to be idle, but it owns the reader.
        .with_step(
            TestStep::new("Wait for the second tab while the reader remains active")
                .set_timeout(timeout)
                .add_assertion(assert_focused_tab_index(1))
                .add_assertion(assert_terminal_bootstrapped(1, 0))
                .add_assertion(assert_no_block_executing(1, 0)),
        )
        .with_step(
            compose_in_host_view("Cancel editor composition", None)
                .add_assertion(assert_input_editor_contents(1, ""))
                .add_assertion(assert_no_block_executing(1, 0)),
        )
        .with_step(write_to_clipboard(draft.into()))
        .with_step(
            paste("Paste into the shell editor without executing")
                .add_assertion(assert_input_editor_contents(1, draft))
                .add_assertion(assert_no_block_executing(1, 0)),
        )
        .with_step(palette)
        .with_step(
            compose_in_host_view("Commit text only to the palette", Some("検索"))
                .add_assertion(assert_command_palette_is_open())
                .add_assertion(assert_input_editor_contents(1, draft)),
        )
        .with_step(
            TestStep::new("Modal input must not reach either tab")
                .with_typed_characters(&["palette-only"])
                .add_assertion(assert_command_palette_is_open())
                .add_assertion(assert_input_editor_contents(1, draft)),
        )
        .with_step(close_command_palette())
        .with_step(
            TestStep::new("Switch tabs rapidly and restore the alternate screen")
                .with_keystrokes(&["cmdorctrl-1", "cmdorctrl-2", "cmdorctrl-1"])
                .add_assertion(assert_focused_tab_index(0)),
        )
        .with_step(write_to_clipboard("a\u{3}b".into()))
        .with_step(paste("Reject embedded control bytes"))
        .with_step(write_to_clipboard("áñ€\r\nb\nc".into()))
        .with_step(paste("Send one bracketed paste and return to the shell"))
        .with_step(
            TestStep::new("Finish input and recover the shell")
                .with_typed_characters(&["!"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(done.is_file()))
                .add_assertion(assert_no_block_executing(0, 0))
                .add_assertion(assert_input_editor_contents(0, ""))
                .add_assertion(|app, window_id| {
                    single_terminal_view_for_tab(app, window_id, 0).read(app, |view, _| {
                        async_assert!(view.model.lock().allows_local_osc())
                    })
                }),
        )
        .with_step(
            TestStep::new("Execute a local command after leaving the alternate screen")
                .with_typed_characters(&[r#": > "$OWNTERM_KEYBOARD_DIR/recovered""#])
                .with_keystrokes(&["enter"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(recovered.is_file()))
                .add_assertion(assert_no_block_executing(0, 0)),
        )
        .with_step(
            TestStep::new("Focus an empty agent draft")
                .with_keystrokes(&["cmd-enter"])
                .add_assertion(|app, window_id| {
                    single_terminal_view_for_tab(app, window_id, 0).read(app, |view, ctx| {
                        async_assert!(view.input().as_ref(ctx).input_type(ctx).is_ai())
                    })
                }),
        )
        .with_step(
            compose_in_host_view("Commit composed agent draft", Some("仮名"))
                .add_assertion(assert_input_editor_contents(0, "仮名")),
        )
        .with_step(
            TestStep::new("Leave the agent draft unsent and recover the other editor")
                .with_typed_characters(&["agente ñ"])
                .with_keystrokes(&["cmdorctrl-2"])
                .add_assertion(assert_focused_tab_index(1))
                .add_assertion(assert_input_editor_contents(0, "仮名agente ñ"))
                .add_assertion(assert_input_editor_contents(1, draft))
                .add_assertion(assert_no_block_executing(1, 0)),
        )
}
