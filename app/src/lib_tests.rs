use clap::Parser as _;

use super::*;
#[cfg(feature = "tui")]
use crate::ai::agent_sdk::authenticate_then_execute;
#[cfg(feature = "tui")]
use crate::auth::credentials::Credentials;

#[cfg(feature = "tui")]
fn initialize_tui_command_auth(app: &mut App) {
    app.add_singleton_model(|_| ServerApiProvider::new_for_test());
    app.add_singleton_model(|_| AuthStateProvider::new_for_test());
    app.update(|ctx| {
        AuthStateProvider::as_ref(ctx)
            .get()
            .set_credentials(Some(Credentials::Bearer("test-bearer".to_owned())));
    });
    app.add_singleton_model(AuthManager::new_for_test);
    app.add_singleton_model(|ctx| {
        IapManager::new(None, Box::new(|_| Box::pin(async { None })), None, ctx)
    });
}

#[cfg(feature = "tui")]
#[test]
fn command_auth_gate_waits_before_executing() {
    App::test((), |mut app| async move {
        initialize_tui_command_auth(&mut app);
        let (executed, mut completion) = futures::channel::oneshot::channel();
        app.update(|ctx| {
            authenticate_then_execute(None, "", ctx, move |_| {
                executed.send(()).unwrap();
                Ok(())
            })
            .unwrap();
        });

        assert_eq!(completion.try_recv().unwrap(), None);

        AuthManager::handle(&app).update(&mut app, |_, ctx| {
            ctx.emit(AuthManagerEvent::AuthComplete);
            ctx.emit(AuthManagerEvent::AuthComplete);
        });

        completion.await.unwrap();
        assert!(app.termination_result().is_none());
    });
}

fn command_line_launch_mode(arguments: &[&str]) -> LaunchMode {
    let args =
        warp_cli::Args::try_parse_from(std::iter::once("oz").chain(arguments.iter().copied()))
            .expect("arguments should parse");
    let Some(warp_cli::Command::CommandLine(command)) = args.command() else {
        panic!("expected a CLI command: {arguments:?}");
    };
    LaunchMode::command_line(
        command.as_ref().clone(),
        args.global_options().clone(),
        args.debug(),
    )
}

fn computer_use_override(launch_mode: &LaunchMode) -> Option<bool> {
    let LaunchMode::CommandLine {
        computer_use_override,
        ..
    } = launch_mode
    else {
        panic!("expected a CLI launch mode");
    };
    *computer_use_override
}

#[test]
fn agent_run_without_flags_is_unsandboxed_and_leaves_computer_use_to_defaults() {
    let launch_mode = command_line_launch_mode(&["agent", "run", "--prompt", "test"]);

    assert!(!launch_mode.is_sandboxed());
    assert_eq!(computer_use_override(&launch_mode), None);
}

#[test]
fn agent_run_preserves_sandboxed_and_enabled_computer_use() {
    let launch_mode = command_line_launch_mode(&[
        "agent",
        "run",
        "--prompt",
        "test",
        "--sandboxed",
        "--computer-use",
    ]);

    assert!(launch_mode.is_sandboxed());
    assert_eq!(computer_use_override(&launch_mode), Some(true));
}

#[test]
fn agent_run_preserves_disabled_computer_use() {
    let launch_mode =
        command_line_launch_mode(&["agent", "run", "--prompt", "test", "--no-computer-use"]);

    assert!(!launch_mode.is_sandboxed());
    assert_eq!(computer_use_override(&launch_mode), Some(false));
}

#[test]
fn run_cloud_standby_is_sandboxed_and_leaves_computer_use_to_defaults() {
    let launch_mode =
        command_line_launch_mode(&["agent", "run-cloud-standby", "--standby-id", "sandbox"]);

    assert!(launch_mode.is_sandboxed());
    assert_eq!(computer_use_override(&launch_mode), None);
}

#[test]
fn non_agent_command_is_unsandboxed_and_leaves_computer_use_to_defaults() {
    let launch_mode = command_line_launch_mode(&["whoami"]);

    assert!(!launch_mode.is_sandboxed());
    assert_eq!(computer_use_override(&launch_mode), None);
}

#[test]
fn command_line_launch_runs_in_sdk_execution_mode() {
    let launch_mode = command_line_launch_mode(&["whoami"]);

    assert_eq!(launch_mode.execution_mode(), ExecutionMode::Sdk);
}

#[test]
fn app_api_key_requires_validation() {
    let app = LaunchMode::App {
        args: Default::default(),
        api_key: Some("app-api-key".to_owned()),
    };

    assert!(matches!(
        app.auth_initialization(channel::Channel::Stable),
        AuthInitialization::PendingApiKey(api_key) if api_key == "app-api-key"
    ));
}

#[test]
fn tui_api_key_requires_validation() {
    let tui = LaunchMode::Tui {
        entrypoint: TuiEntryPoint::Interactive {
            mount: Box::new(|_| {}),
            api_key: Some("tui-api-key".to_owned()),
        },
    };

    assert!(matches!(
        tui.auth_initialization(channel::Channel::Stable),
        AuthInitialization::PendingApiKey(api_key) if api_key == "tui-api-key"
    ));
}

#[test]
fn command_line_api_key_requires_validation() {
    let command_line = LaunchMode::CommandLine {
        command: CliCommand::Whoami,
        global_options: GlobalOptions {
            api_key: Some("cli-api-key".to_owned()),
            ..Default::default()
        },
        debug: false,
        is_sandboxed: false,
        computer_use_override: None,
    };

    assert!(matches!(
        command_line.auth_initialization(channel::Channel::Stable),
        AuthInitialization::PendingApiKey(api_key) if api_key == "cli-api-key"
    ));
}

#[test]
fn startup_without_api_key_loads_persisted_auth() {
    let app = LaunchMode::App {
        args: Default::default(),
        api_key: None,
    };

    assert!(matches!(
        app.auth_initialization(channel::Channel::Stable),
        AuthInitialization::Persisted
    ));
}

#[test]
fn tui_uses_distinct_secure_storage_service_name() {
    let launch_mode = LaunchMode::Tui {
        entrypoint: TuiEntryPoint::Interactive {
            mount: Box::new(|_| {}),
            api_key: None,
        },
    };
    assert!(matches!(
        &launch_mode,
        LaunchMode::Tui {
            entrypoint: TuiEntryPoint::Interactive { .. }
        }
    ));

    assert_eq!(
        launch_mode.secure_storage_service_name("dev.warp.Warp-Dev"),
        "dev.warp.Warp-Dev.tui"
    );
}

#[test]
fn app_keeps_default_secure_storage_service_name() {
    let launch_mode = LaunchMode::App {
        args: Default::default(),
        api_key: None,
    };

    assert_eq!(
        launch_mode.secure_storage_service_name("dev.warp.Warp-Dev"),
        "dev.warp.Warp-Dev"
    );
}

#[test]
fn startup_auth_is_non_blocking_only_for_tui() {
    // Only the TUI front-end skips the startup IAP wait; every other launch mode
    // keeps the blocking behavior so this scope can't widen beyond the TUI.
    let tui = LaunchMode::Tui {
        entrypoint: TuiEntryPoint::Interactive {
            mount: Box::new(|_| {}),
            api_key: None,
        },
    };
    assert!(startup_auth_is_non_blocking(&tui));

    let blocking_modes = [
        LaunchMode::App {
            args: Default::default(),
            api_key: None,
        },
        LaunchMode::CommandLine {
            command: CliCommand::Whoami,
            global_options: GlobalOptions::default(),
            debug: false,
            is_sandboxed: false,
            computer_use_override: None,
        },
        LaunchMode::Test {
            driver: Box::new(None),
            is_integration_test: false,
        },
        LaunchMode::RemoteServerProxy,
        LaunchMode::RemoteServerDaemon {
            identity_key: "test".to_owned(),
        },
    ];
    for mode in blocking_modes {
        assert!(
            !startup_auth_is_non_blocking(&mode),
            "{} must block startup auth on IAP",
            mode.as_str_for_tracing()
        );
    }
}

#[test]
fn ownterm_never_loads_hosted_credentials_at_startup() {
    for api_key in [None, Some("inherited".to_owned())] {
        let gui = LaunchMode::App {
            args: Default::default(),
            api_key: api_key.clone(),
        };
        let tui = LaunchMode::Tui {
            entrypoint: TuiEntryPoint::Interactive {
                mount: Box::new(|_| {}),
                api_key,
            },
        };
        for launch in [gui, tui] {
            assert!(matches!(
                launch.auth_initialization(channel::Channel::Oss),
                AuthInitialization::Local
            ));
        }
    }
    let auth = AuthState::local_session();
    assert!(!auth.is_logged_in());
    assert!(auth.user_id().is_none());
}

#[test]
fn ownterm_skips_updater_artifacts() {
    let gui = LaunchMode::App {
        args: Default::default(),
        api_key: None,
    };
    let tui = LaunchMode::Tui {
        entrypoint: TuiEntryPoint::Interactive {
            mount: Box::new(|_| {}),
            api_key: None,
        },
    };
    assert!(!gui.manages_update_artifacts(channel::Channel::Oss));
    assert!(!tui.manages_update_artifacts(channel::Channel::Oss));
    assert!(gui.manages_update_artifacts(channel::Channel::Stable));
    assert!(!tui.manages_update_artifacts(channel::Channel::Stable));
}

#[test]
fn ownterm_app_skips_startup_authentication() {
    let app = LaunchMode::App {
        args: Default::default(),
        api_key: None,
    };

    assert!(should_skip_startup_authentication(
        &app,
        channel::Channel::Oss
    ));
    assert!(!should_skip_startup_authentication(
        &app,
        channel::Channel::Stable
    ));
    assert!(
        startup_authentication_for_launch(
            Some("server-key".to_owned()),
            true,
            &app,
            channel::Channel::Oss,
        )
        .is_none()
    );

    assert!(
        startup_authentication_for_launch(None, true, &app, channel::Channel::Stable,).is_some()
    );
}

#[test]
fn launch_modes_select_expected_logging_frontend() {
    let tui = LaunchMode::Tui {
        entrypoint: TuiEntryPoint::Interactive {
            mount: Box::new(|_| {}),
            api_key: None,
        },
    };
    let app = LaunchMode::App {
        args: Default::default(),
        api_key: None,
    };
    let test = LaunchMode::Test {
        driver: Box::new(None),
        is_integration_test: false,
    };

    assert_eq!(tui.log_frontend(), LogFrontend::Tui);
    assert_eq!(app.log_frontend(), LogFrontend::Gui);
    assert_eq!(test.log_frontend(), LogFrontend::Gui);
    assert_eq!(
        LaunchMode::RemoteServerProxy.log_frontend(),
        LogFrontend::Cli
    );
    assert_eq!(
        LaunchMode::RemoteServerDaemon {
            identity_key: "test".to_owned(),
        }
        .log_frontend(),
        LogFrontend::Cli
    );
}

#[test]
fn ownterm_keeps_local_outlines_without_hosted_embeddings() {
    let gui = LaunchMode::App {
        args: Default::default(),
        api_key: None,
    };
    assert!(gui.supports_indexing());
    assert!(!gui.supports_hosted_embeddings(channel::Channel::Oss));
    assert!(gui.supports_hosted_embeddings(channel::Channel::Stable));
}
