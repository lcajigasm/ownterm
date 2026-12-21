use std::path::PathBuf;
use std::time::Duration;

use warp::integration_testing::agent_mode::{
    ConversationTarget, assert_any_exchange_text, assert_last_requested_command,
    assert_latest_exchange_text, assert_task_is_blocked, set_execution_profile_no_auto_execute,
};
use warp::integration_testing::terminal::{
    assert_input_editor_contents, assert_input_is_focused, execute_command_successfully,
    wait_until_bootstrapped_single_pane_for_tab,
};
use warp::integration_testing::view_getters::single_terminal_view_for_tab;
use warpui_core::async_assert;
use warpui_core::integration::TestStep;

use crate::Builder;

fn fixture_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("OWNTERM_AGENT_FIXTURE_DIR").expect("fixture directory"))
}

fn agent_fixture(shortcut: &str) -> Builder {
    let report = fixture_dir();
    Builder::new()
        .with_real_display()
        .with_setup(move |utils| {
            if let Some(home) = std::env::var_os("OWNTERM_AGENT_PROFILE_HOME") {
                // Leave the provider file untouched across launches. The runner validates
                // this private profile directory separately from the disposable driver root.
                utils.set_env("HOME", Some(home));
                return;
            }
            if std::env::args().nth(1).as_deref() == Some("test_ownterm_agent_permissions")
                && std::env::var("OWNTERM_PERMISSION_TOOL").as_deref() == Ok("fixture_action")
            {
                let config = warp_core::paths::warp_home_mcp_config_file_path().unwrap();
                assert!(config.starts_with(utils.test_dir().canonicalize().unwrap()));
                std::fs::create_dir_all(config.parent().unwrap()).unwrap();
                std::fs::copy(report.join("fixture-mcp.json"), config).unwrap();
            }
            let port = std::env::var("OWNTERM_AGENT_FIXTURE_PORT").unwrap().parse::<u16>().unwrap();
            let config = report.join("provider.env");
            std::fs::write(&config, format!(
                "provider=compatible\nmodel=fixture-before\nbase_url=http://127.0.0.1:{port}/v1\napi_key_env=FIXTURE_KEY\n"
            )).unwrap();
            utils.set_env("OWNTERM_PROVIDER_FILE", Some(config.to_string_lossy().into_owned()));
        })
        .with_step(wait_until_bootstrapped_single_pane_for_tab(0))
        .with_step(
            TestStep::new("Switch to agent input")
                .with_keystrokes(&[shortcut])
                .add_assertion(|app, window_id| {
                    let terminal = single_terminal_view_for_tab(app, window_id, 0);
                    terminal.read(app, |view, app| {
                        async_assert!(view.input().as_ref(app).input_type(app).is_ai())
                    })
                }),
        )
}

pub fn test_ownterm_agent_cancel() -> Builder {
    let report = fixture_dir();
    let partial = report.join("partial");
    let cancelled = report.join("cancelled");
    let recovered = report.join("recovered");
    let timeout = Duration::from_secs(12);
    agent_fixture("cmd-i")
        .with_step(
            TestStep::new("Submit first request and wait for streaming")
                .set_timeout(timeout)
                .with_typed_characters(&["fixture cancel first request"])
                .with_keystrokes(&["enter"])
                .add_assertion(move |_, _| async_assert!(partial.exists()))
                .set_post_step_pause(Duration::from_millis(450)),
        )
        .with_step(
            TestStep::new("Cancel active SSE and recover the prompt")
                .with_keystrokes(&["ctrl-c"])
                .set_timeout(timeout)
                .add_assertion(move |_, _| async_assert!(cancelled.exists()))
                .add_assertion(assert_input_is_focused()),
        )
        .with_step(
            TestStep::new("Submit second request to a different model")
                .set_timeout(timeout)
                .with_typed_characters(&["fixture recover second request"])
                .with_keystrokes(&["enter"])
                .add_assertion(move |_, _| async_assert!(recovered.exists())),
        )
        .with_step(
            TestStep::new("Verify recovered exchange and prompt")
                .set_timeout(timeout)
                .add_assertion(assert_input_is_focused())
                .add_assertion(assert_latest_exchange_text(|text| {
                    text.contains("OWNTERM_GUI_RECOVERED")
                })),
        )
}

pub fn test_ownterm_agent_context() -> Builder {
    let separate = std::env::var("OWNTERM_AGENT_INPUT").as_deref() == Ok("separate");
    let (shortcut, omit) = if separate {
        (
            "cmd-i",
            "[[omit=tools,paths,system,rules,text,blocks,files,results]] fixture public",
        )
    } else {
        (
            "cmd-enter",
            "[[omit=history,tools,paths,system,rules,text,blocks,files,results]] fixture public",
        )
    };
    let preview_path = fixture_dir().join("preview.json");
    let submit = |name, query: &str| {
        TestStep::new(name)
            .set_timeout(Duration::from_secs(12))
            .with_typed_characters(&[query])
            .with_keystrokes(&["enter"])
            .add_assertion(assert_input_is_focused())
    };
    let reserved = "/queue /handoff private-queue-canary";
    agent_fixture(shortcut)
        .with_step(
            submit("Keep a disabled command out of inference", reserved)
                .add_assertion(assert_input_editor_contents(0, reserved))
                .set_post_step_pause(Duration::from_millis(350)),
        )
        .with_step(
            TestStep::new("Confirm draft survives deferred submission")
                .add_assertion(assert_input_editor_contents(0, reserved)),
        )
        .with_step(
            TestStep::new("Discard retained draft")
                .with_keystrokes(&["ctrl-e", "ctrl-u"])
                .add_assertion(assert_input_editor_contents(0, "")),
        )
        .with_step(
            submit("Seed a private exchange", "fixture prior question").add_assertion(
                assert_any_exchange_text(|text| text.contains("GUI_PRIOR_RESPONSE")),
            ),
        )
        .with_step(
            submit(
                "Preview local context before exclusions",
                "[[preview]] fixture private draft",
            )
            .add_assertion(assert_any_exchange_text(move |text| {
                text.contains("Local preview. No inference sent.")
                    && text.contains("fixture private draft")
                    && text.contains("fixture prior question") != separate
                    && text.contains("GUI_PRIOR_RESPONSE") != separate
                    && text.contains("GUI_RULE_FIXTURE")
                    && text.contains("run_shell_command")
            })),
        )
        .with_step(
            submit("Preview with exclusions", &format!("[[preview]] {omit}")).add_assertion(
                assert_any_exchange_text(move |text| {
                    if !text.contains("Local preview. No inference sent.")
                        || !text.contains("fixture public")
                        || [
                            "fixture private draft",
                            "fixture prior question",
                            "GUI_PRIOR_RESPONSE",
                            "GUI_RULE_FIXTURE",
                            "Working directory:",
                        ]
                        .iter()
                        .any(|marker| text.contains(marker))
                    {
                        return false;
                    }
                    let Some(start) = text.find('{') else {
                        return false;
                    };
                    let Ok(body) = serde_json::from_str::<serde_json::Value>(&text[start..]) else {
                        return false;
                    };
                    body.get("tools").is_none()
                        && std::fs::write(&preview_path, body.to_string()).is_ok()
                }),
            ),
        )
        .with_step(
            submit("Send only the approved context", omit).add_assertion(assert_any_exchange_text(
                |text| text.contains("GUI_CONTEXT_ACCEPTED"),
            )),
        )
}

pub fn test_ownterm_agent_tool() -> Builder {
    let report = fixture_dir();
    let command = report.join("temporary-tool");
    let effects = report.join("executions");
    let approved = report.join("approved");
    let interrupt_started = report.join("interrupt-started");
    let interrupted = report.join("interrupted");
    let running = report.join("running");
    let cancelled = report.join("cancelled");
    let recovered = report.join("recovered");
    let timeout = Duration::from_secs(8);
    let review = agent_fixture("cmd-enter")
        .with_step(set_execution_profile_no_auto_execute())
        .with_step(
            TestStep::new("Wait for the exact command to require approval")
                .set_timeout(timeout)
                .with_typed_characters(&["fixture request shell tool"])
                .with_keystrokes(&["enter"])
                .add_assertion(assert_task_is_blocked(ConversationTarget::Active))
                .add_assertion(assert_last_requested_command(move |text| {
                    text == command.to_string_lossy()
                }))
                .set_post_step_pause(Duration::from_millis(300)),
        )
        .with_step(
            TestStep::new("Command has no effect before permission")
                .add_assertion(move |_, _| async_assert!(!effects.exists())),
        );
    let decision = if std::env::var("OWNTERM_AGENT_TOOL").as_deref() == Ok("approve") {
        review
            .with_step(
                TestStep::new("Record approval boundary")
                    .with_action(move |_, _, _| std::fs::write(&approved, []).unwrap()),
            )
            .with_step(
                TestStep::new("Approve once and observe both processes")
                    .set_timeout(timeout)
                    .with_keystrokes(&["enter"])
                    .add_assertion(move |_, _| async_assert!(running.is_file())),
            )
    } else {
        review
    };
    decision
        .with_step(
            TestStep::new("Reject pending command or interrupt foreground tool")
                .with_setup(move |_| std::fs::write(&interrupt_started, []).unwrap())
                .set_timeout(timeout)
                .with_keystrokes(&["ctrl-c"])
                .with_action(move |_, _, _| std::fs::write(&interrupted, []).unwrap())
                .add_assertion(assert_input_is_focused())
                .add_assertion(move |_, _| async_assert!(cancelled.is_file())),
        )
        .with_step(
            TestStep::new("Continue on a second model after tool cancellation")
                .set_timeout(timeout)
                .with_typed_characters(&["fixture recover second request"])
                .with_keystrokes(&["enter"])
                .add_assertion(move |_, _| async_assert!(recovered.is_file()))
                .add_assertion(assert_latest_exchange_text(|text| {
                    text.contains("OWNTERM_GUI_RECOVERED")
                }))
                .add_assertion(assert_input_is_focused()),
        )
}

fn permission_request(prompt: &str, expected: &'static [&'static str]) -> TestStep {
    let report = fixture_dir();
    TestStep::new("Require a fresh permission prompt for the requested tool")
        .set_timeout(Duration::from_secs(12))
        .with_typed_characters(&[prompt])
        .with_keystrokes(&["enter"])
        .add_assertion(assert_task_is_blocked(ConversationTarget::Active))
        .add_assertion(move |app, window_id| {
            let terminal = single_terminal_view_for_tab(app, window_id, 0);
            let matches = terminal.read(app, |view, app| {
                view.last_ai_block().is_some_and(|block| {
                    block.read(app, |block, app| {
                        block.is_blocked_on_user_confirmation(app)
                            && block
                                .current_working_directory()
                                .is_some_and(|cwd| std::path::Path::new(cwd) == report.join("repo"))
                            && block.get_pending_action_type(app).is_some_and(|action| {
                                let pending = format!("{action:?}");
                                expected.iter().all(|part| pending.contains(*part))
                            })
                    })
                })
            });
            async_assert!(
                matches,
                "Expected blocked action with fixture directory and arguments"
            )
        })
        .set_post_step_pause(Duration::from_millis(300))
}

pub fn test_ownterm_agent_permissions() -> Builder {
    let tool = std::env::var("OWNTERM_PERMISSION_TOOL").unwrap();
    let expected: &'static [&'static str] = match tool.as_str() {
        "read_files" => &["ReadFiles", "source.txt"],
        "grep" => &["Grep", "matrix-needle", "data"],
        "file_glob" => &["FileGlob", "*.txt", "data"],
        "apply_file_diffs" => &["RequestFileEdits", "edit.txt", "before", "after"],
        "fixture_action" => &["CallMCPTool", "fixture_action", "example-target"],
        _ => panic!("Unknown permission fixture"),
    };
    let report = fixture_dir();
    let ready = report.join("mcp-ready");
    let completed = report.join("completed");
    let retry = report.join("retry");
    let approved = report.join("approved");
    let mut builder = agent_fixture("cmd-enter").with_step(execute_command_successfully(&format!(
        "cd -- '{}'",
        report.join("repo").display()
    )));
    if tool == "fixture_action" {
        builder = builder.with_step(
            TestStep::new("Wait for the isolated stdio server's tool list")
                .set_timeout(Duration::from_secs(15))
                .add_assertion(move |_, _| async_assert!(ready.is_file()))
                .set_post_step_pause(Duration::from_millis(500)),
        );
    }
    builder
        .with_step(permission_request("fixture-check", expected))
        .with_step(
            TestStep::new("Reject the first request")
                .with_keystrokes(&["ctrl-c"])
                .add_assertion(assert_input_is_focused())
                .set_post_step_pause(Duration::from_millis(750)),
        )
        .with_step(
            TestStep::new("Check rejection before retrying")
                .with_action(move |_, _, _| std::fs::write(&retry, []).unwrap()),
        )
        .with_step(permission_request("fixture-request-again", expected))
        .with_step(
            TestStep::new("Check no effects before explicit approval")
                .with_action(move |_, _, _| std::fs::write(&approved, []).unwrap()),
        )
        .with_step(
            TestStep::new("Approve once and receive one final response")
                .set_timeout(Duration::from_secs(15))
                .with_keystrokes(&["enter"])
                .add_assertion(move |_, _| async_assert!(completed.is_file()))
                .add_assertion(assert_any_exchange_text(|text| {
                    text.contains("FIXTURE_RESPONSE")
                }))
                .add_assertion(assert_input_is_focused()),
        )
}
