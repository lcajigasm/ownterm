//! Resolves an OpenAI-compatible chat endpoint for OwnTerm.
//!
//! API keys are read from the environment variable named by the provider file
//! (`OWNTERM_API_KEY` when the file does not name one). The file may name the
//! provider, base URL, model, and that variable, and is rejected if it contains a secret.

mod agent_tools;
mod auto;
mod form;
#[cfg(not(target_family = "wasm"))]
mod inference_probe;
mod models_cache;
mod private_file;
pub mod profiles;
mod rule_trust;
mod workflows;

#[cfg(test)]
#[path = "integration_tests.rs"]
mod integration_tests;

pub use agent_tools::{
    LocalAgentTool, LocalAgentToolSpec, NewFile, SearchReplace, local_agent_tool_specs,
    parse_local_agent_tool,
};
use anyhow::{Context, anyhow, bail};
pub use auto::{
    AUTO_MODEL, Access, Attempt, AttemptFailure, Candidate, CatalogModel, ConfiguredModel,
    ModelChoice, TaskClass, access_from_environment_with_keys, catalog_models,
    choose_auto_model_with_keys, choose_model, choose_model_for_context, choose_model_for_session,
    choose_model_with_keys, classify, classify_failure, configured_model, loopback_port_open,
    next_candidate, normalize_pin, preview, priced_on, rank, read_session_pin_text, reason_line,
    record_last_choice, settings_line, settings_line_with_keys, should_fallback, write_session_pin,
};
pub use form::{ProviderForm, load_provider_form, model_choices, save_provider_form};
pub use models_cache::{
    CatalogSnapshot, ModelCatalog, available_models, cached_models, cached_models_for,
    default_models_cache_path,
};
pub use private_file::write_private_export;
pub use rule_trust::{RulePreview, preview_rule, revoke_rule, trust_rule, trusted_rule};
use std::io::Write;
pub use url::Url;
pub use workflows::{
    LocalWorkflow, default_workflows_dir, list_local_workflows, parse_workflow_file,
    write_local_workflow,
};

pub const ENV_PROVIDER: &str = "OWNTERM_PROVIDER";
pub const ENV_BASE_URL: &str = "OWNTERM_BASE_URL";
pub const ENV_MODEL: &str = "OWNTERM_MODEL";
pub const ENV_SESSION_MODEL: &str = "OWNTERM_SESSION_MODEL";
pub const ENV_API_KEY: &str = "OWNTERM_API_KEY";
pub const ENV_PROVIDER_FILE: &str = "OWNTERM_PROVIDER_FILE";

pub const ANTHROPIC_API_VERSION: &str = "2023-06-01";
pub const ANTHROPIC_OAUTH_BETA: &str = "oauth-2025-04-20";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ApiProtocol {
    #[default]
    OpenAiChatCompletions,
    OpenAiResponses,
    AnthropicMessages,
}

impl ApiProtocol {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenAiChatCompletions => "OpenAI Chat Completions",
            Self::OpenAiResponses => "OpenAI Responses",
            Self::AnthropicMessages => "Anthropic Messages",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub display_name: &'static str,
    pub default_base_url: Option<&'static str>,
    pub requires_api_key: bool,
    pub protocol: ApiProtocol,
    pub is_local: bool,
    pub standard_env_vars: &'static [&'static str],
}

const PRESETS: &[ProviderPreset] = &[
    ProviderPreset {
        id: "anthropic",
        display_name: "Anthropic (Claude)",
        default_base_url: Some("https://api.anthropic.com/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::AnthropicMessages,
        is_local: false,
        standard_env_vars: &[
            "ANTHROPIC_API_KEY",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_AUTH_TOKEN",
        ],
    },
    ProviderPreset {
        id: "openai",
        display_name: "OpenAI",
        default_base_url: Some("https://api.openai.com/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["OPENAI_API_KEY"],
    },
    ProviderPreset {
        id: "gemini",
        display_name: "Google Gemini",
        default_base_url: Some("https://generativelanguage.googleapis.com/v1beta/openai"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
    },
    ProviderPreset {
        id: "openrouter",
        display_name: "OpenRouter",
        default_base_url: Some("https://openrouter.ai/api/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["OPENROUTER_API_KEY"],
    },
    ProviderPreset {
        id: "xai",
        display_name: "xAI (Grok)",
        default_base_url: Some("https://api.x.ai/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["XAI_API_KEY"],
    },
    ProviderPreset {
        id: "groq",
        display_name: "Groq",
        default_base_url: Some("https://api.groq.com/openai/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["GROQ_API_KEY"],
    },
    ProviderPreset {
        id: "deepseek",
        display_name: "DeepSeek",
        default_base_url: Some("https://api.deepseek.com/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["DEEPSEEK_API_KEY"],
    },
    ProviderPreset {
        id: "mistral",
        display_name: "Mistral AI",
        default_base_url: Some("https://api.mistral.ai/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["MISTRAL_API_KEY"],
    },
    ProviderPreset {
        id: "together",
        display_name: "Together AI",
        default_base_url: Some("https://api.together.xyz/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["TOGETHER_API_KEY"],
    },
    ProviderPreset {
        id: "fireworks",
        display_name: "Fireworks AI",
        default_base_url: Some("https://api.fireworks.ai/inference/v1"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["FIREWORKS_API_KEY"],
    },
    ProviderPreset {
        id: "perplexity",
        display_name: "Perplexity",
        default_base_url: Some("https://api.perplexity.ai"),
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["PERPLEXITY_API_KEY"],
    },
    ProviderPreset {
        id: "azure",
        display_name: "Azure OpenAI",
        default_base_url: None,
        requires_api_key: true,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &["AZURE_OPENAI_API_KEY"],
    },
    ProviderPreset {
        id: "ollama",
        display_name: "Ollama (Local)",
        default_base_url: Some("http://127.0.0.1:11434/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "lmstudio",
        display_name: "LM Studio (Local)",
        default_base_url: Some("http://127.0.0.1:1234/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "llamacpp",
        display_name: "llama.cpp (Local)",
        default_base_url: Some("http://127.0.0.1:8080/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "vllm",
        display_name: "vLLM (Local)",
        default_base_url: Some("http://127.0.0.1:8000/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "mlx",
        display_name: "MLX Server (Local)",
        default_base_url: Some("http://127.0.0.1:8080/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "localai",
        display_name: "LocalAI (Local)",
        default_base_url: Some("http://127.0.0.1:8080/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "jan",
        display_name: "Jan (Local)",
        default_base_url: Some("http://127.0.0.1:1337/v1"),
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: true,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "compatible",
        display_name: "Custom OpenAI-compatible",
        default_base_url: None,
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiChatCompletions,
        is_local: false,
        standard_env_vars: &[],
    },
    ProviderPreset {
        id: "anthropic-compatible",
        display_name: "Custom Anthropic-compatible",
        default_base_url: None,
        requires_api_key: false,
        protocol: ApiProtocol::AnthropicMessages,
        is_local: false,
        standard_env_vars: &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"],
    },
    ProviderPreset {
        id: "openai-responses",
        display_name: "Custom OpenAI Responses",
        default_base_url: None,
        requires_api_key: false,
        protocol: ApiProtocol::OpenAiResponses,
        is_local: false,
        standard_env_vars: &["OPENAI_API_KEY"],
    },
];

#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedEndpoint {
    pub provider_id: String,
    pub protocol: ApiProtocol,
    pub endpoint: Url,
    pub model: String,
    pub api_key: Option<String>,
}

impl std::fmt::Debug for ResolvedEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedEndpoint")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProviderInputs {
    pub provider: Option<String>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key: Option<String>,
    /// Environment variable that holds the key. The file stores this name, not the key.
    pub api_key_env: Option<String>,
}

impl std::fmt::Debug for ProviderInputs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderInputs").finish_non_exhaustive()
    }
}

pub fn presets() -> &'static [ProviderPreset] {
    PRESETS
}

pub fn find_preset(id: &str) -> Option<&'static ProviderPreset> {
    let id = id.trim();
    let canonical = match id.to_ascii_lowercase().as_str() {
        "claude" => "anthropic",
        "google" | "google-gemini" => "gemini",
        "llama.cpp" | "llama-cpp" | "llama-server" => "llamacpp",
        "lm-studio" => "lmstudio",
        "anthropic-compat" => "anthropic-compatible",
        "openai-compat" => "compatible",
        _ => id,
    };
    PRESETS
        .iter()
        .find(|preset| preset.id.eq_ignore_ascii_case(canonical))
}

/// True when `token` is a Claude OAuth / setup token (`sk-ant-oat...`) or explicitly prefixed with
/// `Bearer `. Standard Anthropic API keys (`sk-ant-api...`) use `x-api-key` instead.
pub fn is_claude_oauth_token(token: &str) -> bool {
    let trimmed = token.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("sk-ant-oat") || lower.starts_with("bearer ")
}

/// Strips a redundant leading `Bearer ` prefix when a user pastes a full authorization header.
pub fn normalize_api_token(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = if trimmed
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("bearer "))
    {
        trimmed[7..].trim()
    } else {
        trimmed
    };
    (!stripped.is_empty()).then_some(stripped)
}

/// True when `endpoint` targets an Azure OpenAI deployment host.
pub fn is_azure_openai_endpoint(provider_id: &str, endpoint: &Url) -> bool {
    if provider_id.eq_ignore_ascii_case("azure") {
        return true;
    }
    endpoint.host_str().is_some_and(|host| {
        let lower = host.to_ascii_lowercase();
        lower.ends_with(".openai.azure.com") || lower.ends_with(".cognitiveservices.azure.com")
    })
}

/// Builds the HTTP authentication and provider-specific headers for a request.
pub fn request_headers_for(
    provider_id: &str,
    protocol: ApiProtocol,
    endpoint: &Url,
    api_key: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut headers = Vec::new();
    let raw_key = api_key.map(str::trim).filter(|value| !value.is_empty());
    let token = raw_key.and_then(normalize_api_token);

    match protocol {
        ApiProtocol::AnthropicMessages => {
            headers.push(("anthropic-version", ANTHROPIC_API_VERSION.to_owned()));
            if let (Some(raw), Some(tok)) = (raw_key, token) {
                if is_claude_oauth_token(raw) {
                    headers.push(("authorization", format!("Bearer {tok}")));
                    headers.push(("anthropic-beta", ANTHROPIC_OAUTH_BETA.to_owned()));
                } else {
                    headers.push(("x-api-key", tok.to_owned()));
                }
            }
        }
        ApiProtocol::OpenAiChatCompletions | ApiProtocol::OpenAiResponses => {
            if let Some(tok) = token {
                if is_azure_openai_endpoint(provider_id, endpoint) {
                    headers.push(("api-key", tok.to_owned()));
                } else {
                    headers.push(("authorization", format!("Bearer {tok}")));
                }
            }
            if provider_id.eq_ignore_ascii_case("openrouter")
                || endpoint
                    .host_str()
                    .is_some_and(|host| host.eq_ignore_ascii_case("openrouter.ai"))
            {
                headers.push((
                    "http-referer",
                    "https://github.com/lcajigasm/ownterm".to_owned(),
                ));
                headers.push(("x-title", "OwnTerm".to_owned()));
            }
        }
    }
    headers
}

/// Resolves a provider's API key from environment variables, returning `(env_var_name, value)`.
pub fn resolve_provider_env_key(
    provider_id: &str,
    configured_env: Option<&str>,
) -> Option<(String, String)> {
    let configured_env = configured_env
        .map(str::trim)
        .filter(|name| !name.is_empty());
    if let Some(name) = configured_env
        && name != ENV_API_KEY
        && let Some(value) = nonempty_owned(std::env::var(name).ok())
    {
        return Some((name.to_owned(), value));
    }
    let provider_env = provider_api_key_env(provider_id);
    if let Some(value) = nonempty_owned(std::env::var(&provider_env).ok()) {
        return Some((provider_env, value));
    }
    if let Some(preset) = find_preset(provider_id) {
        for name in preset.standard_env_vars {
            if let Some(value) = nonempty_owned(std::env::var(name).ok()) {
                return Some(((*name).to_owned(), value));
            }
        }
    }
    let fallback_env = configured_env.unwrap_or(ENV_API_KEY);
    if let Some(value) = nonempty_owned(std::env::var(fallback_env).ok()) {
        return Some((fallback_env.to_owned(), value));
    }
    None
}

/// True when any standard provider environment variable is populated in the current process.
pub fn any_standard_provider_env_key_present() -> bool {
    if env_nonempty(ENV_API_KEY) {
        return true;
    }
    PRESETS.iter().any(|preset| {
        env_nonempty(&provider_api_key_env(preset.id))
            || preset
                .standard_env_vars
                .iter()
                .any(|name| env_nonempty(name))
    })
}

/// True when process environment or a provider file names a direct endpoint.
///
/// Warp credit checks use this so a configured local or BYO model is not blocked
/// by a subscription quota.
pub fn direct_inference_configured() -> bool {
    if env_nonempty(ENV_PROVIDER) || env_nonempty(ENV_BASE_URL) || env_nonempty(ENV_MODEL) {
        return true;
    }
    match read_provider_file() {
        Ok(Some(file)) => {
            file.provider.is_some() || file.base_url.is_some() || file.model.is_some()
        }
        Ok(None) => false,
        // A present but unreadable file is still an explicit provider choice.
        // The request path surfaces the parse error instead of a Warp credit gate.
        Err(_) => true,
    }
}

pub fn provider_api_key_env(provider: &str) -> String {
    let normalized = find_preset(provider)
        .map(|preset| preset.id)
        .unwrap_or_else(|| provider.trim())
        .replace('-', "_");
    format!("OWNTERM_{}_API_KEY", normalized.to_ascii_uppercase())
}

pub fn resolve_from_process_env() -> anyhow::Result<Option<ResolvedEndpoint>> {
    let Some(configured) = configured_model()? else {
        return Ok(None);
    };
    let catalog = ModelCatalog::configured(&configured.provider, configured.base_url.as_deref())?;
    catalog
        .resolve_model(&configured.model, &Default::default())
        .map(Some)
}

pub fn resolve(inputs: &ProviderInputs) -> anyhow::Result<ResolvedEndpoint> {
    let preset = match inputs
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => {
            Some(find_preset(id).with_context(|| format!("unknown OWNTERM_PROVIDER '{id}'"))?)
        }
        None => None,
    };
    let protocol = preset
        .map(|preset| preset.protocol)
        .unwrap_or(ApiProtocol::OpenAiChatCompletions);
    let base_url = nonempty(inputs.base_url.as_deref())
        .map(str::to_owned)
        .or_else(|| preset.and_then(|preset| preset.default_base_url.map(str::to_owned)))
        .context("set OWNTERM_BASE_URL or OWNTERM_PROVIDER")?;
    let model = nonempty(inputs.model.as_deref())
        .map(str::to_owned)
        .context("OWNTERM_MODEL is required")?;
    let api_key = nonempty(inputs.api_key.as_deref()).map(str::to_owned);
    if preset.is_some_and(|preset| preset.requires_api_key) && api_key.is_none() {
        let id = preset.map(|preset| preset.id).unwrap_or("provider");
        let env_name = inputs
            .api_key_env
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or(ENV_API_KEY);
        let hint = preset
            .and_then(|preset| preset.standard_env_vars.first().copied())
            .map(|std_env| format!(" (or {std_env})"))
            .unwrap_or_default();
        bail!(
            "set {env_name}{hint} in the environment or save a key in Keychain for the {id} provider; the key is not stored in provider.env"
        );
    }
    Ok(ResolvedEndpoint {
        provider_id: preset
            .map(|preset| preset.id.to_owned())
            .unwrap_or_else(|| "compatible".to_owned()),
        protocol,
        endpoint: endpoint_url_for_protocol(&base_url, protocol)?,
        model,
        api_key,
    })
}

/// A direct connection prevents system proxies and redirects from receiving model data.
pub fn model_client_builder() -> anyhow::Result<reqwest::ClientBuilder> {
    #[cfg(target_family = "wasm")]
    bail!("Direct model connections require a native client");
    #[cfg(not(target_family = "wasm"))]
    {
        use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
        let addresses = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 0)),
        ];
        Ok(reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs("localhost", &addresses))
    }
}

fn is_loopback_url(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Restrict all model endpoints to this machine, including catalog requests.
pub fn local_only() -> bool {
    std::env::var_os("OWNTERM_LOCAL_ONLY").is_some_and(|value| value != "0")
}

fn validate_endpoint_url(base_url: &str) -> anyhow::Result<Url> {
    let url = Url::parse(base_url).context("invalid model provider base URL")?;
    if !url.username().is_empty() || url.password().is_some() {
        bail!("base_url must not contain credentials; set {ENV_API_KEY} or use the OS keychain");
    }
    if url.fragment().is_some() || url.query_pairs().any(|(name, _)| name != "api-version") {
        bail!(
            "Only api-version is allowed in a model URL query. Remove fragments and use a separate credential."
        );
    }
    if local_only() && !is_loopback_url(&url) {
        bail!("OWNTERM_LOCAL_ONLY requires localhost or a loopback address");
    }
    if url.scheme() != "https" && !(url.scheme() == "http" && is_loopback_url(&url)) {
        return Err(anyhow!(
            "OwnTerm model endpoints must use HTTPS; HTTP is allowed only for localhost and loopback addresses"
        ));
    }
    Ok(url)
}

pub fn endpoint_url_for_protocol(base_url: &str, protocol: ApiProtocol) -> anyhow::Result<Url> {
    let mut url = validate_endpoint_url(base_url)?;
    let trimmed_path = url.path().trim_end_matches('/').to_owned();
    match protocol {
        ApiProtocol::OpenAiChatCompletions => {
            if !trimmed_path.ends_with("/chat/completions") {
                url.set_path(&format!("{trimmed_path}/chat/completions"));
            }
        }
        ApiProtocol::OpenAiResponses => {
            if !trimmed_path.ends_with("/responses") {
                url.set_path(&format!("{trimmed_path}/responses"));
            }
        }
        ApiProtocol::AnthropicMessages => {
            if !trimmed_path.ends_with("/messages") {
                if trimmed_path.is_empty() {
                    url.set_path("/v1/messages");
                } else {
                    url.set_path(&format!("{trimmed_path}/messages"));
                }
            }
        }
    }
    Ok(url)
}

pub fn chat_completions_url(base_url: &str) -> anyhow::Result<Url> {
    endpoint_url_for_protocol(base_url, ApiProtocol::OpenAiChatCompletions)
}

/// `/models` URL for a base URL. Does not contact the network.
pub fn models_list_url(base_url: &str) -> anyhow::Result<Url> {
    let mut url = validate_endpoint_url(base_url)?;
    let path = url.path().trim_end_matches('/').to_owned();
    let prefix = path
        .strip_suffix("/chat/completions")
        .or_else(|| path.strip_suffix("/responses"))
        .or_else(|| path.strip_suffix("/messages"))
        .unwrap_or(path.as_str())
        .trim_end_matches('/');
    if prefix.is_empty() {
        url.set_path("/v1/models");
    } else {
        url.set_path(&format!("{prefix}/models"));
    }
    Ok(url)
}

/// Catalog URL for a preset, using `base_url` when it is set.
pub fn models_list_url_for_provider(provider: &str, base_url: Option<&str>) -> anyhow::Result<Url> {
    let preset = find_preset(provider).with_context(|| format!("unknown provider '{provider}'"))?;
    let base = nonempty(base_url)
        .map(str::to_owned)
        .or_else(|| preset.default_base_url.map(str::to_owned))
        .context("set a base URL for this provider")?;
    models_list_url(&base)
}

/// Static model ids a user can pass to `OWNTERM_MODEL`. Not a live catalog.
/// Prefer [`available_models`] / `models --live` so the picker reflects the
/// provider's actual `/models` response after a successful fetch.
pub fn suggested_models(provider_id: &str) -> &'static [&'static str] {
    match find_preset(provider_id).map(|preset| preset.id) {
        Some("anthropic") => &[
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-sonnet-4-6",
            "claude-opus-4-6",
            "claude-haiku-4-5",
        ],
        Some("openai") => &[
            "gpt-4.1",
            "gpt-4.1-mini",
            "gpt-4o",
            "gpt-4o-mini",
            "o4-mini",
        ],
        Some("gemini") => &["gemini-2.5-pro", "gemini-2.5-flash", "gemini-2.0-flash"],
        Some("openrouter") => &[
            "openai/gpt-4o-mini",
            "anthropic/claude-sonnet-4.6",
            "google/gemini-2.5-flash",
            "deepseek/deepseek-chat",
        ],
        Some("xai") => &["grok-3", "grok-3-mini"],
        Some("groq") => &["llama-3.3-70b-versatile", "qwen-qwq-32b"],
        Some("deepseek") => &["deepseek-chat", "deepseek-reasoner"],
        Some("mistral") => &[
            "mistral-large-latest",
            "codestral-latest",
            "mistral-small-latest",
        ],
        Some("together") => &[
            "meta-llama/Llama-3.3-70B-Instruct-Turbo",
            "Qwen/Qwen2.5-Coder-32B-Instruct",
        ],
        Some("fireworks") => &[
            "accounts/fireworks/models/deepseek-v3",
            "accounts/fireworks/models/llama-v3p3-70b-instruct",
        ],
        Some("perplexity") => &["sonar-pro", "sonar"],
        Some("ollama") => &["llama3.3", "qwen2.5-coder:7b"],
        Some("lmstudio") => &["qwen2.5-coder-7b-instruct"],
        Some("llamacpp") => &["local-model"],
        Some("vllm") => &["Qwen/Qwen2.5-Coder-7B-Instruct"],
        Some("mlx") => &["mlx-community/Qwen2.5-Coder-7B-Instruct-4bit"],
        Some("localai") => &["llama3.3"],
        Some("jan") => &["llama3.3"],
        _ => &[],
    }
}

/// Model ids from an OpenAI/Anthropic `/models` document (`{"data":[{"id":"..."}]}`),
/// or Ollama/Gemini `{"models":[{"name":"..."}]}` responses.
pub fn parse_model_ids(body: &str) -> anyhow::Result<Vec<String>> {
    let value: serde_json::Value =
        serde_json::from_str(body).context("model catalog is not JSON")?;
    let mut ids = Vec::new();
    if let Some(data) = value.get("data").and_then(|data| data.as_array()) {
        for item in data {
            let Some(id) = item.get("id").and_then(|id| id.as_str()) else {
                continue;
            };
            let id = id.trim();
            if !id.is_empty() {
                ids.push(id.to_owned());
            }
        }
        return Ok(ids);
    }
    if let Some(models) = value.get("models").and_then(|models| models.as_array()) {
        for item in models {
            let Some(raw) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|id| id.as_str())
            else {
                continue;
            };
            let id = raw.trim().strip_prefix("models/").unwrap_or(raw.trim());
            if !id.is_empty() {
                ids.push(id.to_owned());
            }
        }
        return Ok(ids);
    }
    bail!("model catalog is missing data")
}

/// `~/.ownterm/provider.env`, or `OWNTERM_PROVIDER_FILE` when that variable is set.
pub fn default_provider_file_path() -> anyhow::Result<std::path::PathBuf> {
    if let Some(path) = nonempty_owned(std::env::var(ENV_PROVIDER_FILE).ok()) {
        return Ok(std::path::PathBuf::from(path));
    }
    Ok(private_file::managed_dir("")?.join("provider.env"))
}

pub fn format_provider_file(
    provider: &str,
    model: &str,
    base_url: Option<&str>,
) -> anyhow::Result<String> {
    let preset = find_preset(provider).with_context(|| format!("unknown provider '{provider}'"))?;
    let model = validate_provider_token("model", model)?;
    let id = preset.id;
    let mut text = format!("provider={id}\nmodel={model}\n");
    if let Some(base_url) = nonempty(base_url) {
        let base_url = validate_provider_token("base_url", base_url)?;
        endpoint_url_for_protocol(&base_url, preset.protocol)?;
        text.push_str(&format!("base_url={base_url}\n"));
    } else if preset.default_base_url.is_none() {
        bail!("{} provider requires a base URL", preset.id);
    }
    Ok(text)
}

/// Writes `provider`, `model`, and an optional `base_url`. Never writes an API key.
pub fn write_provider_file(
    path: &std::path::Path,
    provider: &str,
    model: &str,
    base_url: Option<&str>,
) -> anyhow::Result<()> {
    let text = format_provider_file(provider, model, base_url)?;
    write_provider_text(path, text)
}

pub(crate) fn write_provider_text(path: &std::path::Path, text: String) -> anyhow::Result<()> {
    anyhow::ensure!(
        text.len() <= private_file::MAX_CONFIG_BYTES,
        "Configuration exceeds 16 KiB"
    );
    private_file::replace(path, |file| {
        file.write_all(text.as_bytes())?;
        Ok(())
    })
}

fn validate_provider_token(key: &str, value: &str) -> anyhow::Result<String> {
    let value = value.trim();
    if value.is_empty()
        || (key != "base_url" && value.contains('='))
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        bail!("{key} must be a single token");
    }
    let lower = value.to_ascii_lowercase();
    if lower.contains("api_key")
        || lower.contains("apikey")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.starts_with("sk-")
        || lower.starts_with("sk_")
        || lower.starts_with("xai-")
        || lower.starts_with("gsk_")
        || lower.starts_with("aiza")
        || lower.starts_with("bearer ")
    {
        bail!("{key} must not carry a secret; set {ENV_API_KEY} in the environment");
    }
    Ok(value.to_owned())
}

pub(crate) fn validate_env_var_name(value: &str) -> anyhow::Result<String> {
    let value = value.trim();
    let valid = !value.is_empty()
        && value.len() <= 64
        && value.chars().enumerate().all(|(index, ch)| {
            if index == 0 {
                ch.is_ascii_alphabetic() || ch == '_'
            } else {
                ch.is_ascii_alphanumeric() || ch == '_'
            }
        });
    if !valid {
        bail!(
            "name the environment variable that holds the API key, for example {ENV_API_KEY}; do not paste the key"
        );
    }
    Ok(value.to_owned())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ProviderFile {
    provider: Option<String>,
    base_url: Option<String>,
    model: Option<String>,
    api_key_env: Option<String>,
}

pub(crate) fn parse_provider_file(text: &str) -> anyhow::Result<ProviderFile> {
    let mut file = ProviderFile::default();
    let mut seen = std::collections::HashSet::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            bail!("provider file line {}: expected key=value", index + 1);
        };
        let key = key.trim();
        if !seen.insert(key) {
            bail!("provider file line {}: duplicate setting", index + 1);
        }
        let value = trim_value(value);
        if value.is_empty() {
            continue;
        }
        match key {
            "provider" => file.provider = Some(validate_provider_token(key, &value)?),
            "base_url" => file.base_url = Some(validate_provider_token(key, &value)?),
            "model" => file.model = Some(validate_provider_token(key, &value)?),
            "api_key_env" => file.api_key_env = Some(validate_env_var_name(&value)?),
            "api_key" | "apikey" | "token" | "secret" => {
                bail!(
                    "{key} must not be stored in the provider file; set {ENV_API_KEY} or the OS keychain"
                );
            }
            _ => bail!("provider file line {}: unknown setting", index + 1),
        }
    }
    Ok(file)
}

fn read_provider_file() -> anyhow::Result<Option<ProviderFile>> {
    let explicit = nonempty_owned(std::env::var(ENV_PROVIDER_FILE).ok());
    if explicit.is_none() && dirs_home().is_none() {
        return Ok(None);
    }
    let path = default_provider_file_path()?;
    match private_file::read_config(&path)
        .with_context(|| format!("failed to read provider file {}", path.display()))?
    {
        Some(text) => parse_provider_file(&text).map(Some),
        None if explicit.is_some() => bail!("failed to read provider file {}", path.display()),
        None => Ok(None),
    }
}

fn dirs_home() -> Option<std::path::PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(std::path::PathBuf::from)
        .find(|path| path.is_absolute())
}

fn env_or(name: &str, file_value: Option<String>) -> Option<String> {
    nonempty_owned(std::env::var(name).ok()).or(file_value)
}

fn env_nonempty(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|value| !value.trim().is_empty())
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn nonempty_owned(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

fn trim_value(value: &str) -> String {
    let trimmed = value.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_preset_builds_loopback_chat_url() {
        let resolved = resolve(&ProviderInputs {
            provider: Some("ollama".into()),
            model: Some("llama3.3".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(resolved.provider_id, "ollama");
        assert_eq!(
            resolved.endpoint.as_str(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert!(resolved.api_key.is_none());
    }

    #[test]
    fn xai_preset_requires_https_and_api_key() {
        let missing = resolve(&ProviderInputs {
            provider: Some("xai".into()),
            model: Some("grok-3".into()),
            ..Default::default()
        });
        assert!(missing.unwrap_err().to_string().contains("OWNTERM_API_KEY"));

        let resolved = resolve(&ProviderInputs {
            provider: Some("XAI".into()),
            model: Some("grok-3".into()),
            api_key: Some("xai-test".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(resolved.provider_id, "xai");
        assert_eq!(
            resolved.endpoint.as_str(),
            "https://api.x.ai/v1/chat/completions"
        );
        assert_eq!(resolved.api_key.as_deref(), Some("xai-test"));
    }

    #[test]
    fn explicit_base_url_overrides_preset() {
        let resolved = resolve(&ProviderInputs {
            provider: Some("openai".into()),
            base_url: Some("https://example.test/v1".into()),
            model: Some("gpt-4o".into()),
            api_key: Some("sk-test".into()),
            api_key_env: None,
        })
        .unwrap();
        assert_eq!(
            resolved.endpoint.as_str(),
            "https://example.test/v1/chat/completions"
        );
    }

    #[test]
    fn rejects_plain_http_for_remote_hosts() {
        assert!(chat_completions_url("http://example.com/v1").is_err());
        assert!(chat_completions_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(chat_completions_url("http://[::1]:11434/v1").is_ok());
        assert!(chat_completions_url("http://localhost:1234/v1").is_ok());
        assert!(chat_completions_url("https://user:pass@api.openai.com/v1").is_err());
    }

    #[test]
    fn preserves_complete_chat_completions_url() {
        assert_eq!(
            chat_completions_url("https://example.com/v1/chat/completions")
                .unwrap()
                .as_str(),
            "https://example.com/v1/chat/completions"
        );
    }

    #[test]
    fn provider_file_rejects_secrets_and_unknown_keys() {
        assert!(parse_provider_file("api_key=sk-secret\n").is_err());
        assert!(parse_provider_file("token=abc\n").is_err());
        let file = parse_provider_file(
            "# local\nprovider = xai\nmodel = \"grok-3\"\nbase_url = 'https://api.x.ai/v1'\n",
        )
        .unwrap();
        assert_eq!(file.provider.as_deref(), Some("xai"));
        assert_eq!(file.model.as_deref(), Some("grok-3"));
        assert_eq!(file.base_url.as_deref(), Some("https://api.x.ai/v1"));
    }

    #[test]
    fn unknown_provider_is_an_error() {
        let err = resolve(&ProviderInputs {
            provider: Some("not-a-provider".into()),
            model: Some("m".into()),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err.to_string().contains("unknown OWNTERM_PROVIDER"));
    }

    #[test]
    fn write_provider_file_round_trips_without_a_secret() {
        let dir =
            std::env::temp_dir().join(format!("ownterm-provider-{}-roundtrip", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let path = dir.join("provider.env");
        write_provider_file(
            &path,
            "Ollama",
            "llama3.3",
            Some("http://127.0.0.1:11434/v1"),
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.to_ascii_lowercase().contains("api_key"));
        let file = parse_provider_file(&text).unwrap();
        assert_eq!(file.provider.as_deref(), Some("ollama"));
        assert_eq!(file.model.as_deref(), Some("llama3.3"));
        assert_eq!(file.base_url.as_deref(), Some("http://127.0.0.1:11434/v1"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn write_provider_file_rejects_secrets_and_public_http() {
        assert!(format_provider_file("ollama", "api_key=sk", None).is_err());
        assert!(format_provider_file("ollama", "my-token", None).is_err());
        assert!(format_provider_file("ollama", "llama3.3", Some("http://example.com/v1")).is_err());
        assert!(format_provider_file("compatible", "m", None).is_err());
        assert!(format_provider_file("nope", "m", None).is_err());
    }

    #[test]
    fn suggested_models_and_catalog_url_stay_local() {
        assert_eq!(
            suggested_models("ollama"),
            &["llama3.3", "qwen2.5-coder:7b"]
        );
        assert!(suggested_models("compatible").is_empty());
        assert!(suggested_models("not-a-provider").is_empty());
        assert_eq!(
            models_list_url("http://127.0.0.1:11434/v1")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:11434/v1/models"
        );
        assert_eq!(
            models_list_url_for_provider("xai", None).unwrap().as_str(),
            "https://api.x.ai/v1/models"
        );
        let ids = parse_model_ids(r#"{"data":[{"id":"llama3.3"},{"id":"  "},{}]}"#).unwrap();
        assert_eq!(ids, vec!["llama3.3".to_owned()]);
        let ollama_ids =
            parse_model_ids(r#"{"models":[{"name":"qwen3:8b"},{"name":"models/gemini-2.5-pro"}]}"#)
                .unwrap();
        assert_eq!(
            ollama_ids,
            vec!["qwen3:8b".to_owned(), "gemini-2.5-pro".to_owned()]
        );
        assert!(parse_model_ids("not-json").is_err());
    }

    #[test]
    fn anthropic_preset_supports_api_keys_and_claude_oauth_tokens() {
        let resolved = resolve(&ProviderInputs {
            provider: Some("claude".into()),
            model: Some("claude-sonnet-4-6".into()),
            api_key: Some("sk-ant-api03-test".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(resolved.provider_id, "anthropic");
        assert_eq!(resolved.protocol, ApiProtocol::AnthropicMessages);
        assert_eq!(
            resolved.endpoint.as_str(),
            "https://api.anthropic.com/v1/messages"
        );

        let api_headers = request_headers_for(
            &resolved.provider_id,
            resolved.protocol,
            &resolved.endpoint,
            resolved.api_key.as_deref(),
        );
        assert!(api_headers.contains(&("anthropic-version", ANTHROPIC_API_VERSION.to_owned())));
        assert!(api_headers.contains(&("x-api-key", "sk-ant-api03-test".to_owned())));
        assert!(!api_headers.iter().any(|(k, _)| *k == "anthropic-beta"));

        let oauth_headers = request_headers_for(
            "anthropic",
            ApiProtocol::AnthropicMessages,
            &resolved.endpoint,
            Some("sk-ant-oat01-claude-token"),
        );
        assert!(oauth_headers.contains(&("anthropic-version", ANTHROPIC_API_VERSION.to_owned())));
        assert!(oauth_headers.contains(&(
            "authorization",
            "Bearer sk-ant-oat01-claude-token".to_owned()
        )));
        assert!(oauth_headers.contains(&("anthropic-beta", ANTHROPIC_OAUTH_BETA.to_owned())));
        assert!(!oauth_headers.iter().any(|(k, _)| *k == "x-api-key"));
    }

    #[test]
    fn allows_azure_and_responses_protocols() {
        assert!(chat_completions_url("http://example.com/v1").is_err());

        let azure_url = chat_completions_url(
            "https://my-resource.openai.azure.com/openai/deployments/gpt4/chat/completions?api-version=2024-10-21",
        )
        .unwrap();
        let azure_headers = request_headers_for(
            "azure",
            ApiProtocol::OpenAiChatCompletions,
            &azure_url,
            Some("azure-secret"),
        );
        assert_eq!(azure_headers, vec![("api-key", "azure-secret".to_owned())]);

        let responses = resolve(&ProviderInputs {
            provider: Some("openai-responses".into()),
            base_url: Some("https://api.openai.com/v1".into()),
            model: Some("gpt-5".into()),
            api_key: Some("sk-test".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(responses.protocol, ApiProtocol::OpenAiResponses);
        assert_eq!(
            responses.endpoint.as_str(),
            "https://api.openai.com/v1/responses"
        );
    }
}
