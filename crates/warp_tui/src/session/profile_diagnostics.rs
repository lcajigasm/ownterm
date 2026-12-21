use anyhow::{Result, anyhow};
use ownterm_provider::{
    AUTO_MODEL, ENV_BASE_URL, ENV_MODEL, ENV_PROVIDER, ENV_PROVIDER_FILE, ENV_SESSION_MODEL,
    ModelCatalog, catalog_models, configured_model, find_preset, format_provider_file,
    normalize_pin,
};
use warpui_core::platform::TerminationMode;

fn override_value(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.trim().is_empty())
}

fn active_summary() -> Result<(String, ModelCatalog)> {
    let configured = configured_model().map_err(|_| {
        anyhow!("Cannot read active configuration. Check the provider file and overrides.")
    })?;
    let pin = normalize_pin(&override_value(ENV_SESSION_MODEL).unwrap_or_default())
        .map_err(|_| anyhow!("Invalid {ENV_SESSION_MODEL} override."))?;
    let file = if override_value(ENV_PROVIDER_FILE).is_some() {
        ENV_PROVIDER_FILE
    } else {
        "default provider file"
    };
    let (provider, model, provider_source, model_source) = if let Some((provider, model)) = &pin {
        (provider, model, ENV_SESSION_MODEL, ENV_SESSION_MODEL)
    } else {
        let config = configured
            .as_ref()
            .ok_or_else(|| anyhow!("No active provider configured."))?;
        let provider_source = if override_value(ENV_PROVIDER).is_some() {
            ENV_PROVIDER
        } else if config.provider_is_implicit {
            "implicit compatible provider"
        } else {
            "active file"
        };
        let model_source = if override_value(ENV_MODEL).is_some() {
            ENV_MODEL
        } else {
            "active file"
        };
        (
            &config.provider,
            &config.model,
            provider_source,
            model_source,
        )
    };
    let preset = find_preset(provider).ok_or_else(|| anyhow!("Unknown active provider."))?;
    let configured_base = configured
        .as_ref()
        .filter(|config| config.provider == *provider)
        .and_then(|config| config.base_url.as_deref());
    let base_source = if configured_base.is_none() {
        "preset"
    } else if override_value(ENV_BASE_URL).is_some() {
        ENV_BASE_URL
    } else {
        "active file"
    };
    // A pin targeting another provider uses that preset, even if a different provider is configured.
    let base = configured_base.or(preset.default_base_url);
    format_provider_file(provider, model, base)
        .map_err(|_| anyhow!("Missing or invalid active endpoint or model."))?;
    let catalog = ModelCatalog::configured(provider, base)
        .map_err(|_| anyhow!("Invalid active endpoint or credential configuration."))?;
    let origin = catalog.url.origin().ascii_serialization();
    let protocol = preset.protocol.display_name();
    let capability = if pin.is_none() && model.eq_ignore_ascii_case(AUTO_MODEL) {
        "Auto: preferred provider only. Final destination and credentials depend on routing at request time.".to_owned()
    } else if let Some(entry) = catalog_models()
        .iter()
        .find(|m| m.provider == *provider && m.id == *model)
    {
        format!(
            "catalog estimate: {} tokens, tools {}, vision {}",
            entry.context_tokens, entry.tools, entry.vision
        )
    } else {
        "unknown (not in built-in catalog)".to_owned()
    };
    let model = model.escape_debug();
    let mut summary = format!(
        "Active process (offline, excludes per-terminal pins)\nConfiguration: {file}\nProvider: {provider} ({provider_source})\nProtocol: {protocol} (preset)\nEndpoint: {origin} ({base_source})\nModel: {model} ({model_source})\nCapabilities: {capability}"
    );
    if let Some(name) = &catalog.api_key_env {
        summary.push_str(&format!("\nCredential variable: {name} (active file)"));
    } else if configured.as_ref().is_some_and(|config| {
        config
            .api_key_env
            .as_deref()
            .is_some_and(|name| name != ownterm_provider::ENV_API_KEY)
    }) {
        summary
            .push_str("\nCredential variable: active file binding ignored for a different target");
    }
    Ok((summary, catalog))
}

pub(super) fn run() -> Result<()> {
    let (summary, catalog) = active_summary()?;
    if let Some((name, _)) = catalog.env_key() {
        println!("{summary}\nCredential: environment ({name})");
        return Ok(());
    }
    warp::run_tui_cli_command(Box::new(move |ctx| {
        let source = if warp::tui_export::stored_catalog_key(&catalog, ctx).is_some() {
            "local secure storage"
        } else {
            "none available (missing or storage unavailable)"
        };
        println!("{summary}\nCredential: {source}");
        ctx.terminate_app(TerminationMode::ForceTerminate, None);
    }))
}
