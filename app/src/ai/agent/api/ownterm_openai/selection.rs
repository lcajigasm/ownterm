use super::{Context, HashMap, RequestParams, Url, anyhow};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct OpenAiCompatibleConfig {
    pub(super) provider_id: String,
    pub(super) protocol: ownterm_provider::ApiProtocol,
    pub(super) endpoint: Url,
    pub(super) model: String,
    pub(super) api_key: Option<String>,
}

impl std::fmt::Debug for OpenAiCompatibleConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatibleConfig")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

pub(super) struct LiveAttempt {
    pub(super) verify_catalog: bool,
    pub(super) provider_id: String,
    pub(super) protocol: ownterm_provider::ApiProtocol,
    pub(super) endpoint: Url,
    pub(super) model: String,
    pub(super) api_key: Option<String>,
    pub(super) reason: String,
    pub(super) announce: bool,
}

pub(super) fn unified_stored_keys(params: &RequestParams) -> HashMap<String, String> {
    let mut keys = HashMap::new();
    if let Some(api_keys) = &params.api_keys {
        if !api_keys.openai.trim().is_empty() {
            keys.insert("openai".to_owned(), api_keys.openai.trim().to_owned());
        }
        if !api_keys.anthropic.trim().is_empty() {
            keys.insert("anthropic".to_owned(), api_keys.anthropic.trim().to_owned());
        }
        if !api_keys.google.trim().is_empty() {
            keys.insert("gemini".to_owned(), api_keys.google.trim().to_owned());
        }
        if !api_keys.open_router.trim().is_empty() {
            keys.insert(
                "openrouter".to_owned(),
                api_keys.open_router.trim().to_owned(),
            );
        }
    }
    // Custom endpoint credentials belong only to an exact model selection.
    for (provider, key) in &params.ownterm_provider_keys {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            let normalized = ownterm_provider::find_preset(provider)
                .map(|preset| preset.id.to_owned())
                .unwrap_or_else(|| provider.to_ascii_lowercase());
            keys.insert(normalized, trimmed.to_owned());
        }
    }
    keys
}

fn attempt_from_explicit_picker_selection(
    params: &RequestParams,
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Option<LiveAttempt>> {
    let selected = params.model.as_str().trim();
    if let Some(rest) = selected.strip_prefix("ownterm:") {
        let (provider, model) = rest
            .split_once('/')
            .context("Invalid OwnTerm model selection")?;
        let preset = ownterm_provider::find_preset(provider)
            .with_context(|| format!("unknown provider '{provider}'"))?;
        let profile = ownterm_provider::ModelCatalog::configured(preset.id, None)?;
        let resolved = profile.resolve_model(model, stored_keys)?;
        return Ok(Some(LiveAttempt {
            provider_id: resolved.provider_id,
            protocol: resolved.protocol,
            endpoint: resolved.endpoint,
            model: resolved.model,
            api_key: resolved.api_key,
            reason: String::new(),
            announce: true,
            verify_catalog: false,
        }));
    }
    if let Some(config) = OpenAiCompatibleConfig::from_exact_custom_endpoint(params)? {
        return Ok(Some(LiveAttempt {
            provider_id: config.provider_id,
            protocol: config.protocol,
            endpoint: config.endpoint,
            model: config.model,
            api_key: config.api_key,
            reason: String::new(),
            announce: true,
            verify_catalog: false,
        }));
    }
    Ok(None)
}

pub(super) fn live_attempts(
    params: &RequestParams,
    prompt: &str,
    context_bytes: usize,
) -> anyhow::Result<Vec<LiveAttempt>> {
    let stored_keys = unified_stored_keys(params);
    if let Some(explicit) = attempt_from_explicit_picker_selection(params, &stored_keys)? {
        return Ok(vec![explicit]);
    }
    anyhow::ensure!(
        matches!(params.model.as_str().trim(), "" | "auto" | "cli-agent-auto"),
        "Selected model is unavailable. Choose a configured model or Auto."
    );
    // Warp supplies "auto" even for a fresh profile. Only a configured model or pin
    // authorizes inference when the picker has no exact OwnTerm selection.
    match ownterm_provider::choose_model_for_context(
        prompt,
        &stored_keys,
        params.session_context.terminal_session_id,
        context_bytes,
    )? {
        Some(ownterm_provider::ModelChoice::Explicit(endpoint)) => Ok(vec![LiveAttempt {
            provider_id: endpoint.provider_id,
            protocol: endpoint.protocol,
            endpoint: endpoint.endpoint,
            model: endpoint.model,
            api_key: endpoint.api_key,
            reason: String::new(),
            announce: true,
            verify_catalog: false,
        }]),
        Some(ownterm_provider::ModelChoice::Routed(attempts)) => Ok(attempts
            .into_iter()
            .map(|attempt| LiveAttempt {
                provider_id: attempt.provider,
                protocol: attempt.protocol,
                endpoint: attempt.endpoint,
                model: attempt.model,
                api_key: attempt.api_key,
                reason: attempt.reason,
                announce: true,
                verify_catalog: attempt.verify_catalog,
            })
            .collect()),
        None => Err(anyhow!(
            "Choose a model in Settings → Agent → Model provider or run ownterm-tui configure-provider --provider ollama --model <model-id>."
        )),
    }
}

impl OpenAiCompatibleConfig {
    fn protocol_from_proto(schema: i32) -> ownterm_provider::ApiProtocol {
        use warp_multi_agent_api::request::settings::custom_model_providers::CustomEndpointSchema as ProtoSchema;
        if schema == ProtoSchema::AnthropicMessages as i32 {
            ownterm_provider::ApiProtocol::AnthropicMessages
        } else if schema == ProtoSchema::OpenaiResponses as i32 {
            ownterm_provider::ApiProtocol::OpenAiResponses
        } else {
            ownterm_provider::ApiProtocol::OpenAiChatCompletions
        }
    }

    fn provider_id_for_protocol(protocol: ownterm_provider::ApiProtocol) -> String {
        match protocol {
            ownterm_provider::ApiProtocol::AnthropicMessages => "anthropic-compatible".to_owned(),
            ownterm_provider::ApiProtocol::OpenAiResponses => "openai-responses".to_owned(),
            ownterm_provider::ApiProtocol::OpenAiChatCompletions => "compatible".to_owned(),
        }
    }

    fn from_exact_custom_endpoint(params: &RequestParams) -> anyhow::Result<Option<Self>> {
        let selected = params.model.as_str().trim();
        if selected.is_empty() || selected.eq_ignore_ascii_case(ownterm_provider::AUTO_MODEL) {
            return Ok(None);
        }
        let Some(providers) = &params.custom_model_providers else {
            return Ok(None);
        };
        let mut matches = providers.providers.iter().flat_map(|provider| {
            provider
                .models
                .iter()
                .filter(move |model| model.config_key == selected)
                .map(move |model| (provider, model))
        });
        if let Some((provider, model)) = matches.next() {
            anyhow::ensure!(
                matches.next().is_none(),
                "Ambiguous custom model identifier. Choose a unique endpoint."
            );
            anyhow::ensure!(
                !model.slug.trim().is_empty(),
                "Missing custom model identifier"
            );
            let protocol = Self::protocol_from_proto(provider.schema);
            return Ok(Some(Self {
                provider_id: Self::provider_id_for_protocol(protocol),
                protocol,
                endpoint: ownterm_provider::endpoint_url_for_protocol(
                    &provider.base_url,
                    protocol,
                )?,
                model: model.slug.clone(),
                api_key: (!provider.api_key.trim().is_empty()).then(|| provider.api_key.clone()),
            }));
        }
        Ok(None)
    }
}
