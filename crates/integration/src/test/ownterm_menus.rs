use warp::integration_testing::command_palette::{
    assert_command_palette_is_open, close_command_palette,
};
use warp::integration_testing::menus::oss_menu_entries;
use warp::integration_testing::settings::open_settings_page;
use warp::integration_testing::terminal::{
    assert_context_menu_is_open, assert_selected_block_index_is_last_renderable,
    execute_command_successfully, wait_until_bootstrapped_single_pane_for_tab,
};
use warp::integration_testing::view_getters::{command_palette_view, single_terminal_view_for_tab};
use warp::search::command_palette::mixer::CommandPaletteItemAction;
use warp::settings_view::SettingsSection;
use warp::util::bindings::CustomAction;
use warpui_core::async_assert;
use warpui_core::integration::{AssertionOutcome, TestStep};
use warpui_core::keymap::{Keystroke, Trigger};

use crate::Builder;

fn commercial_label(label: &str) -> bool {
    let label = label.to_ascii_lowercase();
    label == "drive"
        || [
            "sentry",
            "warp drive",
            "share...",
            "share block",
            "share session",
            "shared blocks",
            "permalink",
            "log in",
            "sign in",
            "log out",
            "sign up",
            "create anonymous user",
            "account",
            "upgrade",
            "credits",
            "billing",
            "refer a friend",
            "referrals",
            "team ",
            "teams",
            "oz launch",
            "factory",
            "resource center",
            "check for updates",
            "update and relaunch",
            "slack community",
            "send feedback",
            "contact support",
            "save as workflow",
            "<no description>",
        ]
        .iter()
        .any(|needle| label.contains(needle))
}

fn commercial_binding(name: &str) -> bool {
    matches!(
        name,
        "terminal:open_share_block_modal"
            | "terminal:share_current_session"
            | "terminal:toggle_teams_modal"
            | "workspace:panic"
            | "workspace:crash"
            | "workspace:log_out"
            | "workspace:toggle_resource_center"
            | "workspace:show_settings_account_page"
            | "workspace:show_settings_teams_page"
            | "workspace:show_settings_shared_blocks_page"
            | "workspace:show_settings_referrals_page"
            | "workspace:show_settings_billing_and_usage_page"
            | "workspace:search_drive"
            | "workspace:check_for_updates"
            | "workspace:update_and_relaunch"
            | "workspace:open_oz_launch_modal"
            | "workspace:open_openwarp_launch_modal"
            | "workspace:reset_openwarp_launch_modal_state"
            | "workspace:open_auto_handoff_sleep_modal"
            | "workspace:trigger_auto_handoff_to_cloud"
            | "workspace:view_changelog"
    ) || name.starts_with("workspace:create_team_")
}

pub fn test_ownterm_oss_menus() -> Builder {
    let shortcut = "ctrl-alt-shift-P";
    let builder = Builder::new()
        .with_real_display()
        .use_tmp_filesystem_for_test_root_directory()
        .with_setup(|utils| {
            let home = utils.test_dir();
            utils.set_env("ZDOTDIR", Some(&home));
            utils.set_env("CFFIXED_USER_HOME", Some(&home));
            if std::env::var_os("OWNTERM_UI_IMPORT").is_some() {
                let active = home.join("active.env");
                std::fs::write(&active, ACTIVE).unwrap();
                utils.set_env("OWNTERM_PROVIDER_FILE", Some(&active));
            }
            let original = std::env::current_dir().expect("isolated menu fixture");
            if original.join(".ownterm/settings.toml").is_file() {
                for directory in [".warp", ".warp-dev", ".ownterm", ".ownterm_cli"] {
                    let target = home.join(directory);
                    std::fs::create_dir_all(&target).unwrap();
                    std::fs::copy(
                        original.join(directory).join("settings.toml"),
                        target.join("settings.toml"),
                    )
                    .unwrap();
                }
                std::fs::copy(
                    original.join(".ownterm/session-model"),
                    home.join(".ownterm/session-model"),
                )
                .unwrap();
                println!("Installed legacy OSS settings in test home");
            }
        })
        .with_step(wait_until_bootstrapped_single_pane_for_tab(0));
    #[cfg(target_os = "macos")]
    let builder = builder.with_step(warp::integration_testing::lifecycle::oss_sleep_wake());
    let builder = builder
        .with_step(
            TestStep::new("Inspect application and Dock menus with active terminal").add_assertion(
                |app, _| {
                    #[cfg(target_os = "macos")]
                    {
                        let paths = match warp::integration_testing::menus::native_menu_entries() {
                            Ok(entries) => entries,
                            Err(reason) => return AssertionOutcome::failure(reason),
                        };
                        let forbidden: Vec<_> =
                            paths.iter().filter(|path| commercial_label(path)).collect();
                        if !forbidden.is_empty() {
                            return AssertionOutcome::failure(format!(
                                "Commercial AppKit items: {forbidden:?}"
                            ));
                        }
                        for required in [
                            "File/New Window",
                            "File/New Terminal Tab",
                            "View/Command Palette",
                        ] {
                            if !paths.iter().any(|entry| entry == required) {
                                return AssertionOutcome::failure(format!(
                                    "Missing AppKit item {required}: {paths:?}"
                                ));
                            }
                        }
                    }
                    let entries = app.update(oss_menu_entries);
                    let forbidden: Vec<_> = entries
                        .iter()
                        .filter(|(path, _)| commercial_label(path))
                        .collect();
                    if !forbidden.is_empty() {
                        return AssertionOutcome::failure(format!(
                            "Commercial menu entries: {forbidden:?}"
                        ));
                    }
                    for required in [
                        "Dock/New Window",
                        "File/New Window",
                        "File/New Terminal Tab",
                        "OwnTerm/Preferences/Settings",
                        "View/Command Palette",
                        "Help/OwnTerm Documentation...",
                        "Help/GitHub Repository...",
                    ] {
                        if !entries
                            .iter()
                            .any(|(path, enabled)| *enabled && path == required)
                        {
                            return AssertionOutcome::failure(format!(
                                "Missing or disabled menu command {required}: {entries:?}"
                            ));
                        }
                    }
                    app.read(|ctx| {
                        #[cfg(target_os = "macos")]
                        if !ctx
                            .editable_bindings()
                            .any(|binding| binding.name == "workspace:sample_process")
                        {
                            return AssertionOutcome::failure(
                                "Missing local process sampling".into(),
                            );
                        }
                        #[cfg(debug_assertions)]
                        if !ctx
                            .editable_bindings()
                            .any(|binding| binding.name == "workspace:open_view_tree_debug_view")
                        {
                            return AssertionOutcome::failure("Missing local view debugger".into());
                        }
                        let forbidden: Vec<_> = ctx
                            .get_key_bindings()
                            .chain(ctx.custom_action_bindings())
                            .map(|binding| binding.name)
                            .filter(|name| commercial_binding(name))
                            .collect();
                        async_assert!(
                            forbidden.is_empty(),
                            "Enabled service actions: {forbidden:?}"
                        )
                    })
                },
            ),
        )
        .with_step(
            TestStep::new(
                "Assign a temporary keyboard shortcut instead of the native menu accelerator",
            )
            .with_action(move |app, _, _| {
                app.update(|ctx| {
                    ctx.set_custom_trigger(
                        "workspace:toggle_command_palette".to_owned(),
                        Trigger::Keystrokes(vec![Keystroke::parse(shortcut).unwrap()]),
                    )
                });
            }),
        )
        .with_step(
            TestStep::new("Open the command palette with its custom shortcut")
                .with_keystrokes(&[shortcut])
                .add_assertion(assert_command_palette_is_open()),
        )
        .with_step(
            TestStep::new("Find local settings without any account or billing result")
                .with_take_screenshot("ownterm-palette.png")
                .with_typed_characters(&["Open Settings"])
                .add_assertion(|app, window_id| {
                    command_palette_view(app, window_id).read(app, |palette, ctx| {
                        let mut local = false;
                        for item in palette.search_results(ctx) {
                            if let CommandPaletteItemAction::AcceptBinding { binding } =
                                item.accept_result()
                            {
                                if commercial_binding(&binding.name) {
                                    return AssertionOutcome::failure(format!(
                                        "Service result: {}",
                                        binding.name
                                    ));
                                }
                                local |= binding.name == "workspace:show_settings"
                                    && !item.is_disabled();
                            }
                        }
                        async_assert!(local, "Expected the local settings action")
                    })
                }),
        )
        .with_step(close_command_palette())
        .with_step(execute_command_successfully("echo ownterm-menu-probe"))
        .with_step(
            TestStep::new("Select a completed command")
                .with_action(|app, window_id, _| {
                    app.dispatch_custom_action(CustomAction::SelectBlockAbove, window_id);
                })
                .add_assertion(assert_selected_block_index_is_last_renderable()),
        )
        .with_step(
            TestStep::new("Check the block menu including disabled items")
                .with_keystrokes(&["ctrl-m"])
                .add_assertion(assert_context_menu_is_open(true))
                .add_assertion(|app, window_id| {
                    single_terminal_view_for_tab(app, window_id, 0).read(app, |view, ctx| {
                        let entries = view.context_menu_entries(ctx);
                        if entries.iter().any(|(label, _)| commercial_label(label)) {
                            return AssertionOutcome::failure(format!(
                                "Commercial block entries: {entries:?}"
                            ));
                        }
                        async_assert!(
                            entries
                                .iter()
                                .any(|(label, enabled)| *enabled && label == "Copy output"),
                            "Missing Copy output: {entries:?}"
                        )
                    })
                }),
        )
        .with_step(
            TestStep::new("Close block menu")
                .with_keystrokes(&["escape"])
                .add_assertion(assert_context_menu_is_open(false)),
        )
        .with_step(open_settings_page(SettingsSection::WarpAgent))
        .with_step(
            TestStep::new("Wait for local provider settings").add_assertion(|app, window_id| {
                let ready = app.presenter(window_id).is_some_and(|presenter| {
                    presenter
                        .borrow()
                        .position_cache()
                        .get_position("ownterm-profiles-toggle")
                        .is_some()
                });
                async_assert!(ready)
            }),
        )
        .with_step(
            TestStep::new("Expand the profile manager")
                .with_click_on_saved_position("ownterm-profiles-toggle")
                .add_assertion(|app, window_id| {
                    let ready = app.presenter(window_id).is_some_and(|presenter| {
                        presenter
                            .borrow()
                            .position_cache()
                            .get_position("ownterm-profiles-create")
                            .is_some()
                    });
                    async_assert!(ready)
                })
                .with_take_screenshot("ownterm-profiles.png"),
        );
    let Ok(import) = std::env::var("OWNTERM_UI_IMPORT") else {
        return builder;
    };
    builder
        .with_step(scroll_profile("ownterm-profiles-name"))
        .with_step(type_profile("ownterm-profiles-name", "first"))
        .with_step(scroll_profile("ownterm-profiles-create"))
        .with_step(click_profile(
            "ownterm-profiles-create",
            "ownterm-profiles-duplicate",
        ))
        .with_step(scroll_profile("ownterm-profiles-name"))
        .with_step(type_profile("ownterm-profiles-name", "-copy"))
        .with_step(scroll_profile("ownterm-profiles-duplicate"))
        .with_step(click_profile(
            "ownterm-profiles-duplicate",
            "ownterm-profiles-duplicated",
        ))
        .with_step(scroll_profile("ownterm-profiles-name"))
        .with_step(type_profile("ownterm-profiles-name", "-import"))
        .with_step(scroll_profile("ownterm-profiles-path"))
        .with_step(type_profile("ownterm-profiles-path", &import))
        .with_step(scroll_profile("ownterm-profiles-import"))
        .with_step(click_profile(
            "ownterm-profiles-import",
            "ownterm-profiles-imported",
        ))
        .with_step(scroll_profile("ownterm-profiles-load"))
        .with_step(click_profile(
            "ownterm-profiles-load",
            "ownterm-profiles-loaded",
        ))
        .with_step(scroll_profile("ownterm-profiles-validate"))
        .with_step(click_profile(
            "ownterm-profiles-validate",
            "ownterm-profiles-valid",
        ))
        .with_step(scroll_profile("ownterm-inference-test"))
        .with_step(click_profile(
            "ownterm-inference-test",
            "ownterm-inference-cancel",
        ))
        .with_step(scroll_profile("ownterm-inference-cancel"))
        .with_step(click_profile(
            "ownterm-inference-cancel",
            "ownterm-inference-test",
        ))
        .with_step(scroll_profile("ownterm-profiles-delete"))
        .with_step(click_profile(
            "ownterm-profiles-delete",
            "ownterm-profiles-cancel",
        ))
        .with_step(scroll_profile("ownterm-profiles-cancel"))
        .with_step(
            click_profile("ownterm-profiles-cancel", "ownterm-profiles-delete").add_assertion(
                |_, _| {
                    let ready = profile_files(true);
                    async_assert!(ready)
                },
            ),
        )
        .with_step(scroll_profile("ownterm-profiles-delete"))
        .with_step(click_profile(
            "ownterm-profiles-delete",
            "ownterm-profiles-confirm",
        ))
        .with_step(scroll_profile("ownterm-profiles-confirm"))
        .with_step(
            click_profile("ownterm-profiles-confirm", "ownterm-profiles-create").add_assertion(
                |_, _| {
                    let ready = profile_files(false);
                    async_assert!(ready)
                },
            ),
        )
}

const ACTIVE: &str = "provider=compatible\nmodel=original\nbase_url=http://127.0.0.1:19876/v1\napi_key_env=FIXTURE_ACTIVE\n";

fn profile_files(imported: bool) -> bool {
    let active = std::path::PathBuf::from(std::env::var_os("OWNTERM_PROVIDER_FILE").unwrap());
    let dir = active.parent().unwrap().join(".ownterm/profiles");
    let read = |name| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    std::fs::read_to_string(active).unwrap() == ACTIVE
        && read("first.env").contains("FIXTURE_ACTIVE")
        && read("first.env") == read("first-copy.env")
        && if imported {
            read("first-copy-import.env").contains("FIXTURE_IMPORT")
        } else {
            !dir.join("first-copy-import.env").exists()
        }
}

fn scroll_profile(tag: &'static str) -> TestStep {
    TestStep::new(&format!("Scroll to {tag}"))
        .with_action(move |app, window_id, _| {
            warp::integration_testing::view_getters::settings_view(app, window_id)
                .update(app, |view, ctx| {
                    view.scroll_to_settings_widget(SettingsSection::WarpAgent, tag, ctx)
                });
        })
        .add_assertion(move |app, window_id| {
            let visible = app.presenter(window_id).is_some_and(|presenter| {
                presenter
                    .borrow()
                    .position_cache()
                    .get_position(tag)
                    .is_some_and(|bounds| {
                        bounds.min_y() > 0.
                            && bounds.max_y() < app.window_bounds(&window_id).unwrap().size().y()
                    })
            });
            async_assert!(visible)
        })
}

fn type_profile(tag: &'static str, text: &str) -> TestStep {
    TestStep::new(&format!("Edit {tag}"))
        .with_click_on_saved_position(tag)
        .with_typed_characters(&[text])
}

fn click_profile(tag: &'static str, expected: &'static str) -> TestStep {
    TestStep::new(&format!("Click {tag}"))
        .with_click_on_saved_position(tag)
        .add_assertion(move |app, window_id| {
            let ready = app.presenter(window_id).is_some_and(|presenter| {
                presenter
                    .borrow()
                    .position_cache()
                    .get_position(expected)
                    .is_some()
            });
            async_assert!(ready)
        })
}
