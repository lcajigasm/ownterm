//! The headless `warp-tui` front-end's session bootstrap.
//!
//! [`run`] boots the real headless Warp app via [`warp::run_tui`]. Once shared
//! initialization is done, the mount built here starts the TUI driver and
//! creates the first terminal session once browser authentication starts, while
//! allowing authentication to complete in the background.

use std::io::{self, IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};

use ai::LLMProvider;
use ai::api_keys::ApiKeyManager;
use anyhow::{Context, Result, anyhow};
use clap::error::ErrorKind;
use clap::{Parser, Subcommand};
use inquire::{Confirm, InquireError, Password, PasswordDisplayMode};
use ownterm_provider::{ENV_API_KEY, ModelCatalog, ProviderForm, profiles};
use sha2::{Digest, Sha256};
use warp::settings::{TuiThemeSettings, TuiZeroStateSettings, TuiZeroStateSettingsChangedEvent};
#[cfg(feature = "voice_input")]
use warp::settings::{TuiVoiceSettings, TuiVoiceSettingsChangedEvent};
use warp::tui_export::{
    AIConversationAutoexecuteMode, Appearance, AuthStateProvider, FactoryGitTokenResponse,
    ServerApiProvider, ServerConversationToken, authenticate_then_execute,
};
use warp::{TuiLoginEvent, TuiLoginModel, TuiLoginPhase};
use warp_core::channel::{Channel, ChannelState};
use warp_core::settings::Setting as _;
use warp_core::telemetry::TelemetryEvent as _;
use warp_errors::report_error;
use warpui::SingletonEntity as _;
use warpui_core::platform::{TerminationMode, WindowStyle};
use warpui_core::runtime::{TuiDriverStartupError, TuiFocusPolicy, spawn_tui_driver};
use warpui_core::{AddWindowOptions, AppContext, ModelHandle, ViewHandle};
use warpui_extras::secure_storage::AppContextExt as _;

use crate::clipboard::copy_to_clipboard;
use crate::orchestration_model::TuiOrchestrationModel;
use crate::resume::TuiExitSummaryHandle;
use crate::root_view::RootTuiView;
use crate::session_registry::{TuiSessions, TuiSessionsEvent};
use crate::telemetry::TuiStartupTelemetryEvent;
use crate::terminal_background::probe_and_select_theme;
use crate::terminal_session_view::{
    TuiConversationRestoreOrigin, TuiConversationRestoreTarget, tui_resume_shell_command,
};
#[cfg(feature = "voice_input")]
use crate::voice_input::requires_modifier_key_reporting;

/// Version string printed by `--version`. Release builds get `GIT_RELEASE_TAG`;
/// local cargo builds fall back to the crate version.
const CLI_VERSION: &str = match option_env!("GIT_RELEASE_TAG") {
    Some(version) if !version.is_empty() => version,
    _ => concat!("v", env!("CARGO_PKG_VERSION")),
};

#[derive(Debug, Parser)]
#[command(name = "ownterm-tui", version = CLI_VERSION)]
struct TuiArgs {
    #[command(subcommand)]
    command: Option<TuiCommand>,

    /// Resume an Oz/Warp conversation by server token.
    #[arg(long, hide = true)]
    resume: Option<String>,

    /// Enable auto-approve by default for new conversations.
    #[arg(long)]
    auto_approve: bool,

    /// API key for non-interactive authentication.
    #[arg(long, hide = true)]
    api_key: Option<String>,

    /// Securely store a model-provider API key for OwnTerm Agent CLI.
    #[arg(
        long,
        value_name = LLMProvider::API_KEY_PROVIDER_VALUE_NAME,
        value_parser = LLMProvider::from_api_key_slug,
        conflicts_with_all = ["resume", "clear_provider_api_key"]
    )]
    set_provider_api_key: Option<LLMProvider>,

    /// Remove a securely stored model-provider API key from OwnTerm Agent CLI.
    #[arg(
        long,
        value_name = LLMProvider::API_KEY_PROVIDER_VALUE_NAME,
        value_parser = LLMProvider::from_api_key_slug,
        conflicts_with_all = ["resume", "set_provider_api_key"]
    )]
    clear_provider_api_key: Option<LLMProvider>,
}

impl TuiArgs {
    fn for_channel(mut self, channel: Channel) -> Result<Self> {
        if channel == Channel::Oss {
            if self.api_key.is_some()
                || self.resume.is_some()
                || matches!(self.command, Some(TuiCommand::GetGitAccessJwt { .. }))
            {
                return Err(anyhow!(
                    "Hosted sessions and account credentials are unavailable in OwnTerm. Use configure-provider for model settings."
                ));
            }
        } else if self.api_key.is_none() {
            self.api_key = std::env::var("WARP_API_KEY").ok();
        }
        Ok(self)
    }
}

enum ProviderApiKeyCommand {
    Set {
        provider: LLMProvider,
        api_key: String,
    },
    Clear {
        provider: LLMProvider,
    },
}

// One-shot commands available on the standalone TUI binaries. The full app
// binary implements the same `dump-settings-schema` contract (see
// `warp_cli::Command::DumpSettingsSchema`); this local copy lets
// `script/run-tui` seed a real settings schema from whichever TUI binary is
// about to run, without building the full GUI app binary just for that.
#[derive(Debug, Subcommand)]
enum TuiCommand {
    /// Print the JSON schema for the current settings and exit.
    DumpSettingsSchema {
        /// Write the schema to this path instead of standard output.
        output_path: Option<PathBuf>,
    },
    /// Write provider, model, and an optional base URL. Does not store an API key.
    ConfigureProvider {
        #[arg(long)]
        provider: String,
        #[arg(long)]
        model: String,
        /// Override the preset endpoint. HTTP is accepted only on loopback.
        #[arg(long)]
        base_url: Option<String>,
        /// Credential variable name. Omit to keep the current one for the same provider and endpoint.
        #[arg(long)]
        api_key_env: Option<String>,
        /// Destination file. Defaults to `~/.ownterm/provider.env`.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Manage local provider configurations under ~/.ownterm/profiles.
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// Rank available models for a prompt. Probes loopback servers only.
    Auto {
        /// Prompt to classify. Defaults to a short chat.
        #[arg(long)]
        prompt: Option<String>,
    },
    /// Pin `provider/model` for this session. `auto` clears the pin.
    PinModel {
        /// Numeric ID from the target shell ($WARP_SESSION_ID).
        #[arg(long)]
        session: u64,
        /// `provider/model`, a unique model id, or `auto` to clear.
        model: String,
    },
    /// Print suggested model ids and the OpenAI `/models` URL. Pass `--live` to fetch `/models`.
    #[command(name = "models")]
    ListModels {
        #[arg(long)]
        provider: String,
        /// Override the preset endpoint used to build the catalog URL.
        #[arg(long)]
        base_url: Option<String>,
        /// Fetch the live `/models` list from the endpoint.
        #[arg(long)]
        live: bool,
    },
    /// Review local project instructions before sharing them with a model.
    Rules {
        /// Absolute working directory of the agent session. Defaults to the current directory.
        #[arg(long, global = true)]
        root: Option<PathBuf>,
        #[command(subcommand)]
        action: RuleAction,
    },
    /// Save or list command workflows in `~/.ownterm/workflows`.
    Workflow {
        #[command(subcommand)]
        action: WorkflowAction,
    },
    #[command(hide = true)]
    GetGitAccessJwt { factory_id: String },
}

#[derive(Debug, Subcommand)]
enum RuleAction {
    /// Review a rule, or list common project files and their approval status.
    List {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Confirm the displayed contents and digest in an interactive terminal.
    Trust {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        sha256: String,
    },
    /// Remove a grant even if the file no longer exists.
    Revoke {
        #[arg(long)]
        file: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum WorkflowAction {
    /// Print the workflows in the directory.
    List {
        /// Directory to read. Defaults to `~/.ownterm/workflows`.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Write one workflow the command search and `/` menu can load.
    Add {
        /// Title shown in command search.
        #[arg(long)]
        name: String,
        /// Shell command. `{{name}}` becomes a prompted argument.
        #[arg(long)]
        command: String,
        /// One-line description. Optional.
        #[arg(long)]
        description: Option<String>,
        /// Directory to write. Defaults to `~/.ownterm/workflows`.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum ProfileAction {
    /// List local profile names.
    List,
    /// Save a new profile without storing a credential.
    Create {
        name: String,
        #[arg(long)]
        provider: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        base_url: Option<String>,
        /// Environment variable name, never the API key itself.
        #[arg(long)]
        api_key_env: Option<String>,
    },
    /// Describe a saved template without applying environment overrides or checking credentials.
    Show { name: String },
    /// Explain active process settings and credential source offline, excluding per-terminal pins.
    Diagnose,
    /// Test the saved profile without selecting it. Use "profile show" for an offline summary.
    #[command(group(clap::ArgGroup::new("probe").required(true).args(["catalog", "inference"])))]
    Test {
        name: String,
        /// Fetch only the model catalog. Does not send a prompt.
        #[arg(long)]
        catalog: bool,
        /// Send only "Reply with OK." to the saved model. May incur a charge.
        #[arg(long, requires = "confirm_cost")]
        inference: bool,
        /// Allow the potentially billable inference request.
        #[arg(long, conflicts_with = "catalog")]
        confirm_cost: bool,
    },
    /// Print the file path for use as OWNTERM_PROVIDER_FILE.
    Path { name: String },
    /// Copy an existing profile under a new name.
    Duplicate { source: String, destination: String },
    /// Import provider.env or the current OWNTERM_PROVIDER_FILE if no path is supplied.
    Import { name: String, path: Option<PathBuf> },
    /// Remove only the named profile. Leaves the credential untouched.
    Delete {
        name: String,
        #[arg(long, required = true)]
        yes: bool,
    },
}

mod profile_diagnostics;

fn run_profile_command(action: ProfileAction) -> Result<()> {
    match action {
        ProfileAction::List => {
            for name in profiles::list().map_err(anyhow::Error::msg)? {
                println!("{name}");
            }
        }
        ProfileAction::Create {
            name,
            provider,
            model,
            base_url,
            api_key_env,
        } => {
            let form = ProviderForm {
                provider,
                model,
                base_url: base_url.unwrap_or_default(),
                api_key_env: api_key_env.unwrap_or_else(|| ENV_API_KEY.to_owned()),
            };
            profiles::create(&name, &form).map_err(anyhow::Error::msg)?;
        }
        ProfileAction::Show { name } => {
            let form = profiles::load(&name).map_err(anyhow::Error::msg)?;
            println!("Saved template (overrides not applied, credentials not checked)");
            println!("{}", profiles::describe(&form).map_err(anyhow::Error::msg)?);
        }
        ProfileAction::Diagnose => return profile_diagnostics::run(),
        ProfileAction::Test {
            name,
            catalog,
            inference,
            confirm_cost,
        } => {
            let mode = match (catalog, inference, confirm_cost) {
                (true, false, false) => ProfileProbe::Catalog,
                (false, true, true) => ProfileProbe::Inference,
                _ => anyhow::bail!("Choose --catalog or --inference --confirm-cost."),
            };
            return test_named_profile(&name, mode);
        }
        ProfileAction::Path { name } => {
            profiles::load(&name).map_err(anyhow::Error::msg)?;
            let path = profiles::path(&name).map_err(anyhow::Error::msg)?;
            let path = path
                .to_str()
                .filter(|value| !value.chars().any(char::is_control))
                .context("The profile path cannot be printed safely.")?;
            println!("{path}");
        }
        ProfileAction::Duplicate {
            source,
            destination,
        } => {
            profiles::duplicate(&source, &destination).map_err(anyhow::Error::msg)?;
        }
        ProfileAction::Import { name, path } => {
            let path = match path {
                Some(path) => path,
                None => ownterm_provider::default_provider_file_path()?,
            };
            profiles::import(&name, &path).map_err(anyhow::Error::msg)?;
        }
        ProfileAction::Delete { name, yes } => {
            anyhow::ensure!(yes, "Use --yes to delete this profile.");
            profiles::delete(&name).map_err(anyhow::Error::msg)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ProfileProbe {
    Catalog,
    Inference,
}

fn test_named_profile(name: &str, mode: ProfileProbe) -> Result<()> {
    let form = profiles::load(name).map_err(anyhow::Error::msg)?;
    let path = profiles::path(name).map_err(anyhow::Error::msg)?;
    let catalog = ModelCatalog::for_profile(
        &form.provider,
        Some(&form.base_url),
        Some(&form.api_key_env),
        &path,
    )
    .map_err(|_| anyhow!("Invalid profile endpoint or credential configuration."))?;
    let model = form.model;
    if matches!(mode, ProfileProbe::Inference) {
        anyhow::ensure!(
            !model.eq_ignore_ascii_case(ownterm_provider::AUTO_MODEL)
                && !model.eq_ignore_ascii_case("cli-agent-auto"),
            "Choose a specific model before testing inference."
        );
    }
    if let Some((_, key)) = catalog.env_key() {
        return run_profile_probe(mode, &catalog, &model, Some(&key));
    }
    warp::run_tui_cli_command(Box::new(move |ctx| {
        let key = warp::tui_export::stored_catalog_key(&catalog, ctx);
        let result = run_profile_probe(mode, &catalog, &model, key.as_deref());
        ctx.terminate_app(TerminationMode::ForceTerminate, result.err().map(Err));
    }))
}

fn run_profile_probe(
    mode: ProfileProbe,
    catalog: &ModelCatalog,
    model: &str,
    key: Option<&str>,
) -> Result<()> {
    // The secure-storage entry point can already be running inside an async runtime.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("Cannot start the provider test runtime.")?;
            match mode {
                ProfileProbe::Catalog => {
                    let ids = runtime.block_on(catalog.fetch(key))
                        .map_err(|_| anyhow!("Catalog test failed. Check the endpoint and credentials."))?;
                    let listed = if ids.iter().any(|id| id == model) { "listed" } else { "not listed" };
                    let unit = if ids.len() == 1 { "model" } else { "models" };
                    println!("Catalog OK. {} {unit} returned. Configured model {listed}.", ids.len());
                }
                ProfileProbe::Inference => {
                    runtime.block_on(catalog.probe_inference(model, key))
                        .map_err(|_| anyhow!("Inference test failed. Check the endpoint, model and credentials."))?;
                    println!("Inference OK.");
                }
            }
            Ok(())
        })
        .join()
        .map_err(|_| anyhow!("Provider test stopped unexpectedly."))?
    })
}

fn check_cli_path(path: &Path) -> Result<()> {
    anyhow::ensure!(
        !path.as_os_str().is_empty() && !path.to_string_lossy().chars().any(char::is_control),
        "Use a nonempty path without control characters."
    );
    Ok(())
}

fn check_cli_directory(dir: &Path) -> Result<()> {
    match dir.symlink_metadata() {
        Ok(info) => anyhow::ensure!(info.is_dir(), "Expected a directory, not a link or file."),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn previous_key_env(path: &Path, provider: &str, base_url: &str) -> Result<Option<String>> {
    match path.symlink_metadata() {
        Ok(info) => anyhow::ensure!(info.is_file(), "Expected a regular provider file."),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let Some(previous) = ownterm_provider::load_provider_form(path)
        .map_err(|_| anyhow!("Cannot preserve the credential variable from the existing provider file. Check its contents or set --api-key-env explicitly."))?
    else {
        return Ok(None);
    };
    let Some(preset) = ownterm_provider::find_preset(provider) else {
        return Ok(None);
    };
    if ownterm_provider::find_preset(&previous.provider) != Some(preset) {
        return Ok(None);
    }
    let endpoint = |url: &str| {
        let base = match url.trim() {
            "" => preset.default_base_url?,
            base => base,
        };
        ownterm_provider::endpoint_url_for_protocol(base, preset.protocol).ok()
    };
    let Some(target) = endpoint(base_url) else {
        return Ok(None);
    };
    Ok((endpoint(&previous.base_url) == Some(target)).then_some(previous.api_key_env))
}

fn run_provider_command(command: TuiCommand, api_key: Option<&str>) -> Result<()> {
    match command {
        TuiCommand::DumpSettingsSchema { output_path } => {
            warp::features::init_feature_flags();
            warp::settings::dump_settings_schema(output_path.as_deref())
        }
        TuiCommand::Profile { action } => run_profile_command(action),
        TuiCommand::ConfigureProvider {
            provider,
            model,
            base_url,
            api_key_env,
            file,
        } => {
            let path = match file {
                Some(path) => path,
                None => ownterm_provider::default_provider_file_path()?,
            };
            check_cli_path(&path)?;
            if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                // Check before reading a previous credential variable from the destination.
                check_cli_directory(parent)?;
            }
            let base_url = base_url.unwrap_or_default();
            let api_key_env = match api_key_env {
                Some(name) => name,
                None => previous_key_env(&path, &provider, &base_url)?
                    .unwrap_or_else(|| ENV_API_KEY.to_owned()),
            };
            let form = ProviderForm {
                provider,
                model,
                base_url,
                api_key_env,
            };
            ownterm_provider::save_provider_form(&path, &form)
                .map_err(|message| anyhow!(message))?;
            println!("{}", path.display());
            Ok(())
        }
        TuiCommand::Auto { prompt } => {
            let prompt = prompt.unwrap_or_else(|| "hello".to_owned());
            for line in ownterm_provider::preview(&prompt).map_err(|message| anyhow!(message))? {
                println!("{line}");
            }
            Ok(())
        }
        TuiCommand::PinModel { model, session } => {
            // Reading back a cleared pin reports the environment fallback or a concurrent writer.
            let pin = ownterm_provider::normalize_pin(&model).map_err(anyhow::Error::msg)?;
            ownterm_provider::write_session_pin(session, &model).map_err(anyhow::Error::msg)?;
            match pin {
                Some((provider, model)) => println!("{provider}/{model}"),
                None => println!("Cleared the session pin."),
            }
            Ok(())
        }
        TuiCommand::ListModels {
            provider,
            base_url,
            live,
        } => {
            let catalog =
                ownterm_provider::ModelCatalog::configured(&provider, base_url.as_deref())?;
            if !live {
                if let Some(snapshot) = catalog.snapshot() {
                    for id in snapshot.ids {
                        println!("{id}");
                    }
                    println!("# Cached {}s ago", snapshot.age_seconds);
                } else {
                    for id in ownterm_provider::suggested_models(&provider) {
                        println!("{id}");
                    }
                    println!("# Built-in suggestions");
                }
                println!("# {}", catalog.url);
                return Ok(());
            }
            if let Some((_, key)) = catalog.env_key() {
                return print_live_catalog(&catalog, Some(key));
            }
            warp::run_tui_cli_command(Box::new(move |ctx| {
                let key = warp::tui_export::stored_catalog_key(&catalog, ctx);
                let result = print_live_catalog(&catalog, key);
                ctx.terminate_app(TerminationMode::ForceTerminate, result.err().map(Err));
            }))
        }
        TuiCommand::Rules { root, action } => run_rule_command(root, action),
        TuiCommand::Workflow { action } => run_workflow_command(action),
        TuiCommand::GetGitAccessJwt { factory_id } => {
            if ChannelState::channel() == warp_core::channel::Channel::Oss {
                return Err(anyhow!(
                    "Warp Factory Git access tokens are disabled in OwnTerm."
                ));
            }
            let cached_factory_id = factory_id.clone();
            let has_api_key = api_key.is_some();
            warp::run_tui_cli_command(Box::new(move |ctx| {
                if let Some(token) = read_cached_git_jwt(ctx, &cached_factory_id) {
                    println!("{token}");
                    ctx.terminate_app(TerminationMode::ForceTerminate, None);
                    return;
                }
                let login_hint = if has_api_key {
                    "Git access requires browser login and does not support \
                     API-key authentication. Unset WARP_API_KEY, restart Warp \
                     Agent CLI without --api-key, and sign in again using your browser."
                } else {
                    "Please open Warp Agent CLI to log in again."
                };
                if let Err(error) = authenticate_then_execute(None, login_hint, ctx, move |ctx| {
                    let factory = ServerApiProvider::as_ref(ctx).get_factory_client();
                    let app = ctx.weak_app();
                    ctx.foreground_executor()
                        .spawn(async move {
                            let result = factory.get_factory_git_token(factory_id.clone()).await;
                            let Some(mut app) = app.upgrade() else {
                                return;
                            };
                            app.update(|ctx| match result {
                                Ok(response) => {
                                    let _ = cache_git_jwt_response(ctx, &response, &factory_id);
                                    println!("{}", response.token);
                                    ctx.terminate_app(TerminationMode::ForceTerminate, None);
                                }
                                Err(error) => {
                                    ctx.terminate_app(
                                        TerminationMode::ForceTerminate,
                                        Some(Err(error)),
                                    );
                                }
                            });
                        })
                        .detach();
                    Ok(())
                }) {
                    ctx.terminate_app(TerminationMode::ForceTerminate, Some(Err(error)));
                }
            }))
        }
    }
}

fn print_live_catalog(catalog: &ownterm_provider::ModelCatalog, key: Option<String>) -> Result<()> {
    let ids = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .context("failed to initialize async runtime for /models request")?
                    .block_on(catalog.fetch(key.as_deref()))
            })
            .join()
            .map_err(|_| anyhow!("Model discovery stopped unexpectedly"))?
    })?;
    catalog.store(&ids)?;
    for id in ids {
        println!("{id}");
    }
    println!("# Live {}", catalog.url);
    Ok(())
}

const PROJECT_HOOKS: &str = ".cursor/hooks.json";

fn is_project_hook(file: &Path) -> bool {
    file.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("hooks.json"))
        && file
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case(".cursor"))
}

fn show_rule(root: &Path, file: &Path) -> Result<String> {
    let preview = ownterm_provider::preview_rule(root, file)?;
    let status = if is_project_hook(&preview.path) {
        "project hooks · preview only · not activated"
    } else if preview.trusted {
        "trusted"
    } else {
        "untrusted"
    };
    println!("{:?} ({status})", preview.path);
    for line in preview.content.split('\n') {
        println!("| {line:?}");
    }
    println!("SHA-256 {}", preview.sha256);
    Ok(preview.sha256)
}

fn run_rule_command(root: Option<PathBuf>, action: RuleAction) -> Result<()> {
    let root = match root {
        Some(dir) => dir,
        None => std::env::current_dir()?,
    };
    match action {
        RuleAction::List { file: Some(file) } => {
            show_rule(&root, &file)?;
        }
        RuleAction::List { file: None } => {
            if root
                .join(".cursor")
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_dir())
                && root.join(PROJECT_HOOKS).symlink_metadata().is_ok()
            {
                println!(
                    "Project hooks are inactive. Review locally with ownterm-tui rules list --file {PROJECT_HOOKS}"
                );
            }
            let mut count = 0;
            for name in [
                ".ownterm/rules.md",
                "AGENTS.md",
                "CLAUDE.md",
                "WARP.md",
                ".cursorrules",
            ] {
                if root.join(name).try_exists()? {
                    show_rule(&root, Path::new(name))?;
                    count += 1;
                }
            }
            if count == 0 {
                println!(
                    "No standard project rule files found. Use --file to review another path."
                );
            }
        }
        RuleAction::Trust { file, sha256 } => {
            if is_project_hook(&root.join(&file)) {
                return Err(anyhow!(
                    "Project hooks are preview only and cannot be approved as rules."
                ));
            }
            if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                return Err(anyhow!(
                    "Review and approve rules in an interactive terminal."
                ));
            }
            let digest = show_rule(&root, &file)?;
            if !digest.eq_ignore_ascii_case(&sha256) {
                return Err(anyhow!(
                    "Rule digest changed. Review it again before approving."
                ));
            }
            if !Confirm::new("Allow this exact rule as model instructions for this directory?")
                .with_default(false)
                .prompt()?
            {
                return Err(anyhow!("Rule approval cancelled."));
            }
            ownterm_provider::trust_rule(&root, &file, &digest)?;
            println!("Approved this version of the rule.");
        }
        RuleAction::Revoke { file } => {
            ownterm_provider::revoke_rule(&root, &file)?;
            println!("Rule approval removed.");
        }
    }
    Ok(())
}

fn workflow_dir(dir: Option<PathBuf>) -> Result<PathBuf> {
    let dir = match dir {
        Some(dir) => dir,
        None => ownterm_provider::default_workflows_dir()?,
    };
    check_cli_path(&dir)?;
    check_cli_directory(&dir)?;
    Ok(dir)
}

fn run_workflow_command(action: WorkflowAction) -> Result<()> {
    match action {
        WorkflowAction::List { dir } => {
            let dir = workflow_dir(dir)?;
            let workflows = ownterm_provider::list_local_workflows(&dir)?;
            if workflows.is_empty() {
                println!("No local workflows in {}", dir.display());
                return Ok(());
            }
            for workflow in workflows {
                if workflow.arguments.is_empty() {
                    println!("{} — {}", workflow.name, workflow.command);
                } else {
                    println!(
                        "{} — {} [{}]",
                        workflow.name,
                        workflow.command,
                        workflow.arguments.join(", ")
                    );
                }
            }
            Ok(())
        }
        WorkflowAction::Add {
            name,
            command,
            description,
            dir,
        } => {
            let dir = workflow_dir(dir)?;
            let workflow = ownterm_provider::LocalWorkflow::new(
                name,
                command,
                description.unwrap_or_default(),
            )?;
            let path = ownterm_provider::write_local_workflow(&dir, &workflow)?;
            println!("{}", path.display());
            Ok(())
        }
    }
}

/// Reads a provider API key from a masked TTY prompt or, when stdin is piped,
/// from stdin. Empty input and interactive cancellation return `Ok(None)`.
fn read_provider_api_key() -> Result<Option<String>> {
    if io::stdin().is_terminal() {
        return match Password::new("Provider API key:")
            .with_display_mode(PasswordDisplayMode::Masked)
            .without_confirmation()
            .prompt()
        {
            Ok(value) if value.trim().is_empty() => Ok(None),
            Ok(value) => Ok(Some(value)),
            Err(InquireError::OperationCanceled | InquireError::OperationInterrupted) => Ok(None),
            Err(error) => Err(error.into()),
        };
    }

    let mut value = String::new();
    io::stdin().read_to_string(&mut value)?;
    let value = value.trim().to_owned();
    Ok((!value.is_empty()).then_some(value))
}

/// Validates and wraps a server conversation token from the command line.
fn parse_resume_token(token: String) -> Result<ServerConversationToken> {
    uuid::Uuid::parse_str(&token)
        .with_context(|| format!("invalid server conversation token: {token}"))?;
    Ok(ServerConversationToken::new(token))
}

fn build_jwt_cache_key(ctx: &AppContext, factory_id: &str) -> Result<String> {
    let server = ChannelState::server_root_url().to_string();
    let user_uid = AuthStateProvider::as_ref(ctx)
        .get()
        .user_id()
        .ok_or_else(|| anyhow!("Authenticated user has no user ID"))?
        .as_string();
    let permission = "read";

    let input = serde_json::to_vec(&(server, user_uid, factory_id, permission))?;
    let key = hex::encode(Sha256::digest(input));
    Ok(format!("factory-git-token-v1-{key}"))
}

fn read_cached_git_jwt(ctx: &AppContext, factory_id: &str) -> Option<String> {
    if !AuthStateProvider::as_ref(ctx).get().is_logged_in() {
        return None;
    }
    let cache_key = build_jwt_cache_key(ctx, factory_id).ok()?;

    let cached = ctx
        .secure_storage()
        .read_value(&cache_key)
        .map(|cached_str| serde_json::from_str::<FactoryGitTokenResponse>(&cached_str).ok())
        .ok()
        .flatten()?;

    // Request a new token if the cached one is expired or expiring soon.
    if cached.expires_in(chrono::TimeDelta::seconds(30)) {
        return None;
    }

    Some(cached.token)
}

fn cache_git_jwt_response(
    ctx: &AppContext,
    response: &FactoryGitTokenResponse,
    factory_id: &str,
) -> Result<()> {
    let cache_key = build_jwt_cache_key(ctx, factory_id)?;
    let serialized = serde_json::to_string(response)?;
    ctx.secure_storage().write_value(&cache_key, &serialized)?;
    Ok(())
}

/// Boots the headless Warp app and mounts the transcript-capable TUI session.
pub fn run() -> Result<()> {
    // Protect this managed version before any worker dispatch or resource
    // access. The guard stays alive until this process exits.
    let _version_lease = if ChannelState::channel() == Channel::Oss {
        None
    } else {
        Some(crate::autoupdate::VersionLease::acquire_for_current_process()?)
    };
    // If this process was re-exec'd as a Warp worker (e.g. the terminal
    // server), dispatch that instead of starting another TUI — otherwise the
    // worker re-exec would recursively launch TUIs.
    if let Some(result) = warp::run_tui_worker_if_requested() {
        return result;
    }
    let args = match TuiArgs::try_parse() {
        Ok(args) => args,
        // Match the zero-state version line: bare tag/version, no binary name prefix.
        Err(error) if error.kind() == ErrorKind::DisplayVersion => {
            println!("{CLI_VERSION}");
            return Ok(());
        }
        Err(error) if error.kind() == ErrorKind::DisplayHelp => {
            error.print()?;
            return Ok(());
        }
        Err(error) => return Err(anyhow::Error::new(error)),
    };
    let args = args.for_channel(ChannelState::channel())?;
    if let Some(command) = args.command {
        return run_provider_command(command, args.api_key.as_deref());
    }
    let provider_api_key_command = if let Some(provider) = args.set_provider_api_key {
        if !provider.supports_pasted_api_key() {
            return Err(anyhow!(
                "Grok credentials must be connected with /api-keys in an active TUI"
            ));
        }
        let Some(api_key) = read_provider_api_key()? else {
            return Err(anyhow!("No provider API key was supplied"));
        };
        Some(ProviderApiKeyCommand::Set { provider, api_key })
    } else {
        match args.clear_provider_api_key {
            Some(LLMProvider::Xai) => {
                return Err(anyhow!(
                    "Grok credentials must be cleared with /api-keys in an active TUI"
                ));
            }
            Some(provider) => Some(ProviderApiKeyCommand::Clear { provider }),
            None => None,
        }
    };
    if let Some(command) = provider_api_key_command {
        return warp::run_tui_cli_command(Box::new(move |ctx| {
            let (provider, api_key, success_verb) = match command {
                ProviderApiKeyCommand::Set { provider, api_key } => {
                    (provider, Some(api_key), "saved")
                }
                ProviderApiKeyCommand::Clear { provider } => (provider, None, "cleared"),
            };
            let result = ApiKeyManager::handle(ctx)
                .update(ctx, |manager, ctx| {
                    manager.persist_provider_key(provider, api_key, ctx)
                })
                .and_then(|()| warp::tui_export::notify_tui_api_keys_changed());
            match result {
                Ok(()) => {
                    println!("{} API key {success_verb}", provider.display_name());
                    ctx.terminate_app(TerminationMode::ForceTerminate, None);
                }
                Err(error) => {
                    ctx.terminate_app(TerminationMode::ForceTerminate, Some(Err(error)));
                }
            }
        }));
    }
    let resume_token = args.resume.map(parse_resume_token).transpose()?;
    let default_autoexecute_mode = if args.auto_approve {
        AIConversationAutoexecuteMode::RunToCompletion
    } else {
        AIConversationAutoexecuteMode::RespectUserSettings
    };
    let exit_summary = TuiExitSummaryHandle::default();
    let exit_summary_for_app = exit_summary.clone();
    let result = warp::run_tui(
        args.api_key,
        Box::new(move |ctx| {
            init(
                resume_token,
                default_autoexecute_mode,
                exit_summary_for_app,
                ctx,
            )
        }),
    );
    if ChannelState::channel() != Channel::Oss
        && result.is_ok()
        && let Some(token) = exit_summary.token()
    {
        let token = token.as_str();
        println!("To continue this conversation, run:");
        let command = tui_resume_shell_command(ChannelState::channel(), token);
        println!("{command}");
    }
    result
}

/// Creates the login-gated root and starts the headless draw and input driver.
fn init(
    resume_token: Option<ServerConversationToken>,
    default_autoexecute_mode: AIConversationAutoexecuteMode,
    exit_summary: TuiExitSummaryHandle,
    ctx: &mut AppContext,
) {
    warp_core::send_telemetry_from_app_ctx!(TuiStartupTelemetryEvent::from_environment(), ctx);
    // Register the TUI views' keybindings (and, in debug builds, the
    // cross-surface binding validators) before any input can be dispatched.
    crate::keybindings::init(ctx);

    // Kick off the background auto-updater (its polling loop only runs for
    // release builds installed via the managed versioned layout; see the
    // `autoupdate` module docs).
    crate::autoupdate::TuiAutoupdater::register(ctx);
    crate::zero_state_animation::ZeroStateAnimationConfig::register(ctx);

    // Honor an explicit TUI theme or match the host terminal automatically.
    // Keep this scoped to the TUI process by overriding the already-initialized
    // Appearance theme at mount time, without changing normal GUI theme
    // selection or font settings.
    let selected_theme = TuiThemeSettings::as_ref(ctx).selected_theme();
    let theme = probe_and_select_theme(selected_theme);
    Appearance::handle(ctx).update(ctx, |appearance, ctx| {
        appearance.set_theme(theme, ctx);
    });

    let (window_id, root) = ctx.add_tui_window(
        AddWindowOptions {
            window_style: WindowStyle::NotStealFocus,
            ..Default::default()
        },
        RootTuiView::new,
    );
    #[cfg(feature = "voice_input")]
    let modifier_key_lifecycle_enabled = requires_modifier_key_reporting(ctx);
    #[cfg(not(feature = "voice_input"))]
    let modifier_key_lifecycle_enabled = false;
    let freeze_repaints_when_unfocused = *TuiZeroStateSettings::as_ref(ctx)
        .freeze_animation_when_unfocused
        .value();
    match spawn_tui_driver(
        ctx,
        window_id,
        root.clone(),
        TuiFocusPolicy::PresentedTree,
        modifier_key_lifecycle_enabled,
        freeze_repaints_when_unfocused,
    ) {
        Ok(driver) => {
            let sessions = ctx.add_singleton_model(|_| {
                TuiSessions::new(driver, exit_summary, resume_token, default_autoexecute_mode)
            });
            let sessions_for_zero_state_settings = sessions.clone();
            ctx.subscribe_to_model(
                &TuiZeroStateSettings::handle(ctx),
                move |settings, event, ctx| {
                    let TuiZeroStateSettingsChangedEvent::TuiZeroStateFreezeAnimationWhenUnfocusedSetting {
                        ..
                    } = event
                    else {
                        return;
                    };
                    let freeze =
                        *settings.as_ref(ctx).freeze_animation_when_unfocused.value();
                    sessions_for_zero_state_settings.update(ctx, |sessions, _| {
                        sessions.set_freeze_repaints_when_unfocused(freeze);
                    });
                    ctx.invalidate_all_views();
                },
            );
            #[cfg(feature = "voice_input")]
            let sessions_for_voice_settings = sessions.clone();
            #[cfg(feature = "voice_input")]
            ctx.subscribe_to_model(&TuiVoiceSettings::handle(ctx), move |_, event, ctx| {
                let TuiVoiceSettingsChangedEvent::TuiVoiceInputHoldKeySetting { .. } = event;
                let enabled = requires_modifier_key_reporting(ctx);
                let result = sessions_for_voice_settings.update(ctx, |sessions, ctx| {
                    sessions.set_modifier_key_lifecycle_enabled(enabled, ctx)
                });
                if let Err(error) = result {
                    report_error!(
                        anyhow::Error::new(error)
                            .context("failed to update TUI modifier key reporting")
                    );
                }
            });
            root.update(ctx, |_, ctx| {
                ctx.subscribe_to_model(&sessions, |_, _, event, ctx| match event {
                    TuiSessionsEvent::SessionRemoved(_) => ctx.notify(),
                    TuiSessionsEvent::FocusChanged(_) => ctx.notify(),
                });
            });
            let orchestration = TuiOrchestrationModel::register(ctx);
            TuiSessions::wire_orchestration(&sessions, &orchestration, ctx);
            let sessions_for_login = sessions.clone();
            let root_for_login = root.clone();
            let login_model = TuiLoginModel::handle(ctx);
            ctx.subscribe_to_model(&login_model, move |_, event, ctx| match event {
                TuiLoginEvent::PhaseChanged => {
                    root_for_login.update(ctx, |root, ctx| {
                        root.handle_login_phase_changed(ctx, copy_to_clipboard);
                    });
                }
                TuiLoginEvent::LoggedIn => {
                    ensure_terminal_session(&sessions_for_login, &root_for_login, ctx)
                }
                TuiLoginEvent::LoggedOut => {
                    root_for_login.update(ctx, |root, ctx| root.show_auth(ctx));
                    sessions_for_login.update(ctx, |sessions, ctx| sessions.clear(ctx));
                }
            });
            if matches!(TuiLoginModel::as_ref(ctx).phase(), TuiLoginPhase::LoggedIn) {
                // Already authenticated at mount: create the first session now.
                ensure_terminal_session(&sessions, &root, ctx);
            }
        }
        Err(error) => handle_tui_driver_startup_error(error, ctx),
    }
}

fn handle_tui_driver_startup_error(error: TuiDriverStartupError, ctx: &mut AppContext) {
    match error {
        TuiDriverStartupError::TerminalDisconnected(error) => {
            log::error!("failed to start the TUI driver: {error}");
            ctx.terminate_app(TerminationMode::ForceTerminate, None);
        }
        TuiDriverStartupError::Unexpected(error) => {
            let error = anyhow::Error::new(error);
            report_error!(&error);
            ctx.terminate_app(TerminationMode::ForceTerminate, Some(Err(error)));
        }
    }
}

/// Creates the focused bootstrap session and restores the requested conversation.
fn ensure_terminal_session(
    sessions: &ModelHandle<TuiSessions>,
    root: &ViewHandle<RootTuiView>,
    ctx: &mut AppContext,
) {
    if sessions.read(ctx, |sessions, _| !sessions.is_empty()) {
        return;
    }

    let resume_token = sessions.update(ctx, |sessions, _| sessions.take_resume_token());
    let window_id = root.window_id(ctx);
    let handles_first_run_onboarding =
        ChannelState::channel() != Channel::Oss && resume_token.is_none();
    let (_, surface) = TuiSessions::create_local_terminal_session(
        sessions,
        window_id,
        true,
        handles_first_run_onboarding,
        std::env::current_dir().ok(),
        ctx,
    );
    surface.update(ctx, |view, ctx| {
        view.enable_cli_agent_osc_event_publishing(ctx);
    });
    if let Some(token) = resume_token {
        surface.update(ctx, |view, ctx| {
            view.restore_conversation(
                TuiConversationRestoreTarget::Server(token),
                TuiConversationRestoreOrigin::Startup,
                ctx,
            );
        });
    }
    root.update(ctx, |root, ctx| root.show_terminal(ctx));
    TuiLoginModel::record_terminal_shown(ctx);
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
