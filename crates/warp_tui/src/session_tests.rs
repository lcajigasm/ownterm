use std::io;

use ai::LLMProvider;
use clap::Parser;
use warp::tui_export::{AuthStateProvider, register_tui_session_view_test_singletons};
use warp_core::channel::Channel;
use warpui::platform::WindowStyle;
use warpui::{AddWindowOptions, SingletonEntity};
use warpui_core::App;
use warpui_core::runtime::TuiDriverStartupError;

use super::{
    TuiArgs, TuiCommand, ensure_terminal_session, handle_tui_driver_startup_error,
    parse_resume_token, read_cached_git_jwt,
};
use crate::root_view::RootTuiView;
use crate::session_registry::TuiSessions;
use crate::test_fixtures::{add_test_semantic_selection, add_test_terminal_session};

#[test]
fn signed_out_saved_identity_cannot_use_cached_git_token() {
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| AuthStateProvider::new_for_test());
        app.update(|ctx| {
            let auth = AuthStateProvider::as_ref(ctx).get();
            assert!(auth.user_id().is_some());
            auth.set_credentials(None);

            // No secure-storage model is registered, so this also checks the early rejection.
            assert!(read_cached_git_jwt(ctx, "factory-id").is_none());
        });
    });
}

#[test]
fn parses_provider_api_key_setup_flag() {
    let args = TuiArgs::try_parse_from(["warp", "--set-provider-api-key", "anthropic"])
        .expect("provider API-key setup arguments should parse");

    assert_eq!(args.set_provider_api_key, Some(LLMProvider::Anthropic));
}
#[test]
fn parses_provider_api_key_clear_flag() {
    let args = TuiArgs::try_parse_from(["warp", "--clear-provider-api-key", "google"])
        .expect("provider API-key clear arguments should parse");

    assert_eq!(args.clear_provider_api_key, Some(LLMProvider::Google));
}

#[test]
fn rejects_unknown_provider_api_key_setup_value() {
    let error = TuiArgs::try_parse_from(["warp", "--set-provider-api-key", "other"])
        .expect_err("unknown providers should be rejected");

    assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
}

#[test]
fn provider_api_key_flags_are_mutually_exclusive() {
    let error = TuiArgs::try_parse_from([
        "warp",
        "--set-provider-api-key",
        "anthropic",
        "--clear-provider-api-key",
        "anthropic",
    ])
    .expect_err("setting and clearing a provider API key should conflict");

    assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn provider_api_key_help_lists_supported_providers() {
    let error = TuiArgs::try_parse_from(["warp", "--help"])
        .expect_err("--help should short-circuit clap parsing");

    assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
    let help = error.to_string();
    for flag in ["--set-provider-api-key", "--clear-provider-api-key"] {
        let expected = format!("{flag} <{}>", LLMProvider::API_KEY_PROVIDER_VALUE_NAME);
        assert!(help.contains(&expected));
    }
    assert!(help.contains("--auto-approve"));
}

#[test]
fn parses_configure_provider_and_models_commands() {
    let args = TuiArgs::try_parse_from([
        "warp",
        "configure-provider",
        "--provider",
        "ollama",
        "--model",
        "llama3.3",
        "--base-url",
        "http://127.0.0.1:11434/v1",
        "--api-key-env",
        "LOCAL_AGENT_KEY",
        "--file",
        "/tmp/provider.env",
    ])
    .expect("configure-provider should parse");
    match args.command {
        Some(TuiCommand::ConfigureProvider {
            provider,
            model,
            base_url,
            api_key_env,
            file,
        }) => {
            assert_eq!(provider, "ollama");
            assert_eq!(model, "llama3.3");
            assert_eq!(api_key_env.as_deref(), Some("LOCAL_AGENT_KEY"));
            assert_eq!(base_url.as_deref(), Some("http://127.0.0.1:11434/v1"));
            assert_eq!(
                file.as_deref(),
                Some(std::path::Path::new("/tmp/provider.env"))
            );
        }
        other => panic!("unexpected command: {other:?}"),
    }

    let args = TuiArgs::try_parse_from(["warp", "models", "--provider", "ollama"])
        .expect("models should parse");
    assert!(matches!(
        args.command,
        Some(TuiCommand::ListModels {
            ref provider,
            base_url: None,
            live: false,
        }) if provider == "ollama"
    ));

    let args = TuiArgs::try_parse_from(["warp", "models", "--provider", "ollama", "--live"])
        .expect("models --live should parse");
    assert!(matches!(
        args.command,
        Some(TuiCommand::ListModels {
            ref provider,
            base_url: None,
            live: true,
        }) if provider == "ollama"
    ));

    let args = TuiArgs::try_parse_from(["warp", "auto", "--prompt", "git status"])
        .expect("auto should parse");
    assert!(matches!(
        args.command,
        Some(TuiCommand::Auto { ref prompt }) if prompt.as_deref() == Some("git status")
    ));

    assert!(TuiArgs::try_parse_from(["warp", "pin-model", "openai/gpt-4o-mini"]).is_err());
    let args = TuiArgs::try_parse_from([
        "warp",
        "pin-model",
        "--session",
        "123",
        "openai/gpt-4o-mini",
    ])
    .expect("pin-model should parse");
    assert!(matches!(
        args.command,
        Some(TuiCommand::PinModel { ref model, session: 123 }) if model == "openai/gpt-4o-mini"
    ));

    let args = TuiArgs::try_parse_from([
        "warp",
        "workflow",
        "add",
        "--name",
        "Git status",
        "--command",
        "git status --short",
        "--description",
        "Working tree",
        "--dir",
        "/tmp/ownterm-workflows",
    ])
    .expect("workflow add should parse");
    match args.command {
        Some(TuiCommand::Workflow { action }) => match action {
            super::WorkflowAction::Add {
                name,
                command,
                description,
                dir,
            } => {
                assert_eq!(name, "Git status");
                assert_eq!(command, "git status --short");
                assert_eq!(description.as_deref(), Some("Working tree"));
                assert_eq!(
                    dir.as_deref(),
                    Some(std::path::Path::new("/tmp/ownterm-workflows"))
                );
            }
            other => panic!("unexpected workflow action: {other:?}"),
        },
        other => panic!("unexpected command: {other:?}"),
    }
}

#[test]
fn parses_resume_server_token() {
    let token = uuid::Uuid::new_v4().to_string();
    let args = TuiArgs::try_parse_from([
        "warp",
        "--resume",
        token.as_str(),
        "--auto-approve",
        "--api-key",
        "test-api-key",
    ])
    .expect("TUI launch arguments should parse together");

    assert_eq!(args.resume.as_deref(), Some(token.as_str()));
    assert!(args.auto_approve);
    assert_eq!(args.api_key.as_deref(), Some("test-api-key"));
    assert_eq!(
        parse_resume_token(token.clone())
            .expect("UUID token should validate")
            .as_str(),
        token
    );
}

#[test]
fn terminal_bootstrap_is_idempotent_after_background_terminal_exists() {
    App::test((), |mut app| async move {
        register_tui_session_view_test_singletons(&mut app);
        add_test_semantic_selection(&mut app);
        app.update(crate::autoupdate::TuiAutoupdater::register);
        let (window_id, root) = app.update(|ctx| {
            ctx.add_tui_window(
                AddWindowOptions {
                    window_style: WindowStyle::NotStealFocus,
                    ..Default::default()
                },
                RootTuiView::new,
            )
        });
        let sessions = app.add_singleton_model(|_| TuiSessions::new_for_test());
        let (surface, manager) = add_test_terminal_session(&mut app, window_id);
        app.update(|ctx| {
            TuiSessions::register_session(&sessions, surface, manager, true, ctx);
            ensure_terminal_session(&sessions, &root, ctx);
            ensure_terminal_session(&sessions, &root, ctx);
        });

        app.read(|ctx| assert_eq!(TuiSessions::as_ref(ctx).len(), 1));
    });
}
#[test]
fn terminal_disconnect_during_driver_startup_exits_without_error() {
    App::test((), |mut app| async move {
        app.update(|ctx| {
            handle_tui_driver_startup_error(
                TuiDriverStartupError::TerminalDisconnected(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "terminal disconnected",
                )),
                ctx,
            );
        });

        assert!(app.termination_result().is_none());
    });
}

#[test]
fn rejects_malformed_resume_server_token() {
    let error = parse_resume_token("not-a-token".to_owned())
        .expect_err("non-UUID token should be rejected");

    assert!(
        error
            .to_string()
            .contains("invalid server conversation token")
    );
}

#[test]
fn accepts_startup_without_resume() {
    let args = TuiArgs::try_parse_from(["warp"]).expect("empty arguments should parse");

    assert_eq!(args.resume, None);
    assert!(!args.auto_approve);
    assert_eq!(args.api_key, None);
    assert_eq!(args.set_provider_api_key, None);
    assert_eq!(args.clear_provider_api_key, None);
}

#[test]
fn version_flag_prints_cli_version() {
    let error = TuiArgs::try_parse_from(["warp", "--version"])
        .expect_err("--version should short-circuit clap parsing");

    assert_eq!(error.kind(), clap::error::ErrorKind::DisplayVersion);
    // `run()` prints only CLI_VERSION (no binary-name precursor). Clap's
    // DisplayVersion payload still contains the configured version string.
    assert!(
        error.to_string().contains(super::CLI_VERSION),
        "--version should be backed by the configured CLI version"
    );
}

#[test]
fn ownterm_rejects_hosted_options_before_session_initialization() {
    for argv in [
        ["ownterm-tui", "--resume", "token"],
        ["ownterm-tui", "--api-key", "synthetic"],
        ["ownterm-tui", "get-git-access-jwt", "test"],
    ] {
        let args = TuiArgs::try_parse_from(argv).unwrap();
        assert!(args.for_channel(Channel::Oss).is_err());
    }
    let args = TuiArgs::try_parse_from(["ownterm-tui"])
        .unwrap()
        .for_channel(Channel::Oss)
        .unwrap();
    assert!(args.api_key.is_none());
    let help = TuiArgs::try_parse_from(["ownterm-tui", "--help"])
        .unwrap_err()
        .to_string();
    for word in [
        "Warp",
        "Oz",
        "get-git-access-jwt",
        "--resume",
        "WARP_API_KEY",
    ] {
        assert!(!help.contains(word), "{help}");
    }
}

#[test]
fn rule_commands_require_a_path_and_digest_for_approval() {
    let base = ["ownterm-tui", "rules", "trust", "--file", "AGENTS.md"];
    assert!(TuiArgs::try_parse_from(base).is_err());
    let args = TuiArgs::try_parse_from(
        base.into_iter()
            .chain(["--sha256", "abc", "--root", "/repo"]),
    )
    .unwrap();
    assert!(matches!(
        args.command,
        Some(TuiCommand::Rules {
            root: Some(_),
            action: super::RuleAction::Trust { .. }
        })
    ));
    assert!(TuiArgs::try_parse_from(["ownterm-tui", "rules", "list"]).is_ok());
    assert!(
        TuiArgs::try_parse_from(["ownterm-tui", "rules", "revoke", "--file", "AGENTS.md"]).is_ok()
    );
}

#[test]
fn project_hook_files_can_only_be_previewed() {
    for name in [".cursor/hooks.json", "/work/.CURSOR/HOOKS.JSON"] {
        let result = super::run_rule_command(
            None,
            super::RuleAction::Trust {
                file: name.into(),
                sha256: String::new(),
            },
        );
        assert!(result.unwrap_err().to_string().contains("preview only"));
    }
    assert!(!super::is_project_hook(std::path::Path::new("AGENTS.md")));
    assert!(!super::is_project_hook(std::path::Path::new(
        "other/hooks.json"
    )));
}

#[test]
fn profile_actions_parse_and_delete_requires_confirmation() {
    for arguments in [
        vec!["list"],
        vec![
            "create",
            "local",
            "--provider",
            "ollama",
            "--model",
            "llama3.3",
        ],
        vec!["show", "local"],
        vec!["diagnose"],
        vec!["path", "local"],
        vec!["duplicate", "local", "copy"],
        vec!["import", "personal"],
        vec!["import", "personal", "provider.env"],
        vec!["delete", "copy", "--yes"],
    ] {
        let args = TuiArgs::try_parse_from(["ownterm-tui", "profile"].into_iter().chain(arguments))
            .unwrap()
            .for_channel(Channel::Oss)
            .unwrap();
        assert!(matches!(args.command, Some(TuiCommand::Profile { .. })));
    }
    let missing =
        TuiArgs::try_parse_from(["ownterm-tui", "profile", "delete", "local"]).unwrap_err();
    assert_eq!(
        missing.kind(),
        clap::error::ErrorKind::MissingRequiredArgument
    );
}

#[test]
fn profile_configure_provider_preserves_key_env_only_for_same_target() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("provider.env");
    let configure = |provider: &str, base_url: Option<&str>, key_env: Option<&str>| {
        super::run_provider_command(
            TuiCommand::ConfigureProvider {
                provider: provider.into(),
                model: "fixture".into(),
                base_url: base_url.map(str::to_owned),
                api_key_env: key_env.map(str::to_owned),
                file: Some(path.clone()),
            },
            None,
        )
        .unwrap();
        ownterm_provider::load_provider_form(&path)
            .unwrap()
            .unwrap()
            .api_key_env
    };
    let env = "LOCAL_AGENT_KEY";
    let url = "http://127.0.0.1:11434/v1";
    assert_eq!(configure("ollama", None, Some(env)), env);
    assert_eq!(configure("Ollama", Some(url), None), env);
    assert_eq!(
        configure("ollama", None, Some("ROTATED_KEY")),
        "ROTATED_KEY"
    );
    assert_eq!(
        configure("compatible", Some(url), None),
        ownterm_provider::ENV_API_KEY
    );
    assert_eq!(configure("compatible", Some(url), Some(env)), env);
    assert_eq!(configure("openai-compat", Some(url), None), env);
    for changed in [
        "http://127.0.0.1:11435/v1",
        "http://127.0.0.1:11434/other",
        "https://example.invalid/v1",
    ] {
        assert_eq!(configure("compatible", Some(url), Some(env)), env);
        assert_eq!(
            configure("compatible", Some(changed), None),
            ownterm_provider::ENV_API_KEY
        );
    }
}

#[test]
fn profile_configure_provider_refuses_ambiguous_prior_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("provider.env");
    let text = "provider=ollama\nmodel=fixture\napi_key_env=FIRST_KEY\napi_key_env=SECOND_KEY\n";
    std::fs::write(&path, text).unwrap();
    let result = super::run_provider_command(
        TuiCommand::ConfigureProvider {
            provider: "ollama".into(),
            model: "updated".into(),
            base_url: None,
            api_key_env: None,
            file: Some(path.clone()),
        },
        None,
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
}

#[test]
fn private_cli_rejects_control_paths_and_preserves_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("provider.env");
    let configure = |file, model: &str| {
        super::run_provider_command(
            TuiCommand::ConfigureProvider {
                provider: "ollama".into(),
                model: model.into(),
                base_url: None,
                api_key_env: None,
                file: Some(file),
            },
            None,
        )
    };
    assert!(configure(dir.path().join("bad\nname"), "initial").is_err());
    assert!(super::workflow_dir(Some(dir.path().join("bad\x1bname"))).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

    configure(path.clone(), "initial").unwrap();
    let initial = std::fs::read(&path).unwrap();
    assert!(configure(path.clone(), "invalid\nmodel").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), initial);
    let mut previous = std::fs::File::open(&path).unwrap();
    configure(path.clone(), "replacement").unwrap();
    let mut contents = Vec::new();
    io::Read::read_to_end(&mut previous, &mut contents).unwrap();
    assert_eq!(contents, initial);
    assert_ne!(std::fs::read(&path).unwrap(), initial);

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let linked = dir.path().join("linked");
        symlink(dir.path(), &linked).unwrap();
        let unchanged = std::fs::read(&path).unwrap();
        assert!(configure(linked.join("provider.env"), "linked").is_err());
        assert!(super::workflow_dir(Some(linked)).is_err());
        let target = dir.path().join("link.env");
        symlink(&path, &target).unwrap();
        assert!(configure(target, "linked").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), unchanged);
    }
}

#[test]
fn private_cli_concurrent_provider_updates_never_mix_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("provider.env");
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for id in 0..8 {
            let path = path.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                super::run_provider_command(
                    TuiCommand::ConfigureProvider {
                        provider: "ollama".into(),
                        model: format!("model-{id}"),
                        base_url: None,
                        api_key_env: Some(format!("KEY_{id}")),
                        file: Some(path.clone()),
                    },
                    None,
                )
                .unwrap();
                let loaded = ownterm_provider::load_provider_form(&path)
                    .unwrap()
                    .unwrap();
                let index = loaded.model.strip_prefix("model-").unwrap();
                assert_eq!(loaded.api_key_env, format!("KEY_{index}"));
            });
        }
    });
}

#[test]
fn private_cli_default_paths_share_private_storage() {
    const CHILD: &str = "OWNTERM_TUI_PRIVATE_PATH_FIXTURE";
    let Some(home) = std::env::var_os(CHILD) else {
        let home = tempfile::tempdir().unwrap();
        let output = command::blocking::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "session::tests::private_cli_default_paths_share_private_storage",
                "--nocapture",
            ])
            .env_clear()
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("OWNTERM_SESSION_MODEL", "ollama/fallback")
            .env(CHILD, home.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{output:?}"
        );
        assert!(stdout.contains("Cleared the session pin."));
        return;
    };
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&home));
    let root = std::path::PathBuf::from(home).join(".ownterm");
    assert!(!root.exists());
    let run = |args: &[&str]| {
        let command =
            TuiArgs::try_parse_from(["ownterm-tui"].into_iter().chain(args.iter().copied()))
                .unwrap()
                .for_channel(Channel::Oss)
                .unwrap()
                .command
                .unwrap();
        super::run_provider_command(command, None)
    };
    run(&[
        "configure-provider",
        "--provider",
        "ollama",
        "--model",
        "fixture",
    ])
    .unwrap();
    run(&["workflow", "add", "--name", "Inspect", "--command", "pwd"]).unwrap();
    run(&["pin-model", "--session", "42", "ollama/fixed"]).unwrap();
    ownterm_provider::record_last_choice("ollama/fixed");
    let catalog = ownterm_provider::ModelCatalog::new("ollama", None, None).unwrap();
    catalog.store(&["fixed".to_string()]).unwrap();
    assert_eq!(catalog.snapshot().unwrap().ids, ["fixed"]);
    for relative in [
        "provider.env",
        "session-models/42",
        "workflows/inspect.yaml",
        "last-auto.txt",
        "models-cache.json",
    ] {
        let info = root.join(relative).symlink_metadata().unwrap();
        assert!(info.is_file() && info.len() > 0, "{relative}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(info.permissions().mode() & 0o077, 0, "{relative}");
        }
    }
    assert!(run(&["pin-model", "--session", "42", "ollama/invalid model"]).is_err());
    assert_eq!(ownterm_provider::read_session_pin_text(42), "ollama/fixed");
    run(&["pin-model", "--session", "42", "auto"]).unwrap();
    assert!(!root.join("session-models/42").exists());
    assert_eq!(
        ownterm_provider::read_session_pin_text(42),
        "ollama/fallback"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let pin = root.join("session-models/42");
        let target = root.join("last-auto.txt");
        let initial = std::fs::read(&target).unwrap();
        symlink(&target, &pin).unwrap();
        for action in ["auto", "ollama/replacement"] {
            assert!(run(&["pin-model", "--session", "42", action]).is_err());
            assert!(pin.is_symlink());
            assert_eq!(std::fs::read(&target).unwrap(), initial);
        }
    }
}

#[test]
fn private_cli_rejects_oversized_provider_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("provider.env");
    let previous = format!(
        "provider=ollama\nmodel=initial\n# {}\n",
        "x".repeat(16 * 1024)
    );
    std::fs::write(&path, &previous).unwrap();
    let result = super::run_provider_command(
        TuiCommand::ConfigureProvider {
            provider: "ollama".into(),
            model: "updated".into(),
            base_url: None,
            api_key_env: None,
            file: Some(path.clone()),
        },
        None,
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), previous);
}

#[test]
fn profile_test_requires_exactly_one_mode_and_explicit_cost_confirmation() {
    let parse = |args: &[&str]| {
        TuiArgs::try_parse_from(
            ["ownterm-tui", "profile", "test", "example"]
                .into_iter()
                .chain(args.iter().copied()),
        )
    };
    for args in [
        &[][..],
        &["--confirm-cost"],
        &["--inference"],
        &["--catalog", "--confirm-cost"],
        &["--catalog", "--inference", "--confirm-cost"],
        &["--catalog", "--inference"],
    ] {
        assert!(parse(args).is_err(), "{args:?}");
    }
    for args in [&["--catalog"][..], &["--inference", "--confirm-cost"]] {
        assert!(parse(args).unwrap().for_channel(Channel::Oss).is_ok());
    }
}

#[test]
fn profile_test_isolated_requests_never_change_active_configuration() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    use instant::Instant;

    const CHILD: &str = "OWNTERM_TUI_PROFILE_TEST_FIXTURE";
    let Some(home) = std::env::var_os(CHILD) else {
        let home = tempfile::tempdir().unwrap();
        let output = command::blocking::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "session::tests::profile_test_isolated_requests_never_change_active_configuration",
                "--nocapture",
            ])
            .env_clear()
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("OWNTERM_LOCAL_ONLY", "1")
            .env("OWNTERM_API_KEY", "active-sentinel")
            .env("OWNTERM_MODEL", "wrong-model")
            .env("OWNTERM_BASE_URL", "http://127.0.0.1:1/v1")
            .env("NAMED_PROFILE_KEY", "fixture-sentinel")
            .env(CHILD, home.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{output:?}"
        );
        assert!(stdout.contains("Catalog OK. 1 model returned. Configured model listed."));
        for text in [stdout, stderr] {
            assert!(!text.contains("sentinel"));
        }
        return;
    };
    assert_eq!(std::env::var_os("HOME").as_ref(), Some(&home));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let active = ownterm_provider::default_provider_file_path().unwrap();
    ownterm_provider::save_provider_form(&active, &ownterm_provider::ProviderForm::default())
        .unwrap();
    let before = std::fs::read(&active).unwrap();
    let form = ownterm_provider::ProviderForm {
        provider: "compatible".into(),
        model: "fixture".into(),
        base_url: base,
        api_key_env: "NAMED_PROFILE_KEY".into(),
    };
    ownterm_provider::profiles::create("example", &form).unwrap();
    let invoke = |args: &[&str]| {
        let command = TuiArgs::try_parse_from(
            ["ownterm-tui", "profile", "test"]
                .into_iter()
                .chain(args.iter().copied()),
        )
        .unwrap()
        .command
        .unwrap();
        super::run_provider_command(command, None)
    };
    let mut automatic = form.clone();
    automatic.model = "auto".into();
    ownterm_provider::profiles::create("automatic", &automatic).unwrap();
    assert!(invoke(&["automatic", "--inference", "--confirm-cost"]).is_err());

    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        for (method, status, response) in [
            ("GET /v1/models", "200 OK", r#"{"data":[{"id":"fixture"}]}"#),
            (
                "POST /v1/chat/completions",
                "400 Bad Request",
                r#"{"error":"fixture-sentinel"}"#,
            ),
        ] {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("missing profile request: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(request.read_line(&mut headers).unwrap() > 0 && headers.len() < 8192);
            }
            assert!(headers.starts_with(method));
            assert!(!headers.contains("active-sentinel"));
            let headers = headers.to_ascii_lowercase();
            assert!(headers.contains("authorization: bearer fixture-sentinel\r\n"));
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map(|length| length.parse::<usize>().unwrap())
                .unwrap_or_default();
            assert!(length < 4096);
            let mut body = vec![0; length];
            request.read_exact(&mut body).unwrap();
            if method.starts_with("GET") {
                assert!(body.is_empty());
            } else {
                let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(payload["model"], "fixture");
                assert_eq!(
                    payload["messages"],
                    serde_json::json!([{"role":"user","content":"Reply with OK."}])
                );
                assert!(payload.get("tools").is_none());
            }
            write!(socket, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{response}", response.len()).unwrap();
        }
    });
    invoke(&["example", "--catalog"]).unwrap();
    let error = invoke(&["example", "--inference", "--confirm-cost"]).unwrap_err();
    assert_eq!(
        format!("{error:#}"),
        "Inference test failed. Check the endpoint, model and credentials."
    );
    server.join().unwrap();
    assert_eq!(std::fs::read(active).unwrap(), before);
    assert_eq!(ownterm_provider::profiles::load("example").unwrap(), form);
    let root = std::path::PathBuf::from(home).join(".ownterm");
    assert!(!root.join("models-cache.json").exists());
    assert!(!root.join("last-auto.txt").exists());
}

#[test]
fn profile_test_keychain_lookup_is_bound_to_profile_and_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = |profile: &str, endpoint: &str| {
        ownterm_provider::ModelCatalog::for_profile(
            "compatible",
            Some(endpoint),
            None,
            &dir.path().join(profile),
        )
        .unwrap()
    };
    let endpoint = "http://127.0.0.1:11111/v1";
    let original = catalog("a.env", endpoint);
    let lookup = |request: &ownterm_provider::ModelCatalog| {
        request.resolve_key(None, |id| {
            (id == original.credential_id()).then(|| ("stored".to_owned(), "synthetic".to_owned()))
        })
    };
    assert!(lookup(&original).is_some());
    assert!(lookup(&catalog("b.env", endpoint)).is_none());
    assert!(lookup(&catalog("a.env", "http://127.0.0.1:22222/v1")).is_none());
}

#[test]
fn profile_diagnose_reports_effective_sources_without_secrets_or_network() {
    const CHILD: &str = "OWNTERM_TUI_DIAGNOSTIC_FIXTURE";
    if let Ok(case) = std::env::var(CHILD) {
        let diagnostic = super::run_profile_command(super::ProfileAction::Diagnose);
        if case == "invalid" {
            println!("{}", diagnostic.unwrap_err());
        } else {
            diagnostic.unwrap();
        }
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("sentinel-provider.env");
    ownterm_provider::save_provider_form(
        &path,
        &ownterm_provider::ProviderForm {
            provider: "openai".to_owned(),
            model: "fixture".to_owned(),
            base_url: "http://127.0.0.1:19876/sentinel-path/v1".to_owned(),
            api_key_env: "PROJECT_KEY".to_owned(),
        },
    )
    .unwrap();
    let before = std::fs::read(&path).unwrap();
    for (case, overrides, expected) in [
        (
            "file",
            vec![],
            vec![
                "Provider: openai (active file)",
                "Model: fixture (active file)",
                "Endpoint: http://127.0.0.1:19876 (active file)",
                "Credential: environment (PROJECT_KEY)",
            ],
        ),
        (
            "override",
            vec![
                ("OWNTERM_PROVIDER", "openai"),
                ("OWNTERM_MODEL", "auto"),
                ("OWNTERM_BASE_URL", "https://api.openai.com/v1"),
            ],
            vec![
                "Provider: openai (OWNTERM_PROVIDER)",
                "Model: auto (OWNTERM_MODEL)",
                "Endpoint: https://api.openai.com (OWNTERM_BASE_URL)",
                "active file binding ignored",
                "Credential: environment (OPENAI_API_KEY)",
                "preferred provider only",
            ],
        ),
        (
            "pin",
            vec![
                ("OWNTERM_SESSION_MODEL", "anthropic/fixture-pin"),
                ("OWNTERM_MODEL", "unused"),
            ],
            vec![
                "Provider: anthropic (OWNTERM_SESSION_MODEL)",
                "Model: fixture-pin (OWNTERM_SESSION_MODEL)",
                "Endpoint: https://api.anthropic.com (preset)",
                "Credential: environment (ANTHROPIC_API_KEY)",
            ],
        ),
        (
            "invalid",
            vec![("OWNTERM_MODEL", "sk-sentinel")],
            vec!["invalid active endpoint or model"],
        ),
    ] {
        let output = command::blocking::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "session::tests::profile_diagnose_reports_effective_sources_without_secrets_or_network", "--nocapture"])
            .env_clear()
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("OWNTERM_PROVIDER_FILE", &path)
            .env("PROJECT_KEY", "file-sentinel")
            .env("OPENAI_API_KEY", "openai-sentinel")
            .env("ANTHROPIC_API_KEY", "anthropic-sentinel")
            .env("OWNTERM_API_KEY", "generic-sentinel")
            .env(CHILD, case)
            .envs(overrides)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{output:?}"
        );
        for fragment in expected {
            assert!(
                stdout.contains(fragment),
                "{case}: missing {fragment} in {stdout}"
            );
        }
        assert!(!stdout.contains("sentinel") && !stderr.contains("sentinel"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
