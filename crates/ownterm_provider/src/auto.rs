//! Local cost router for the `auto` model id.
//!
//! Warp's custom model routers are YAML maps sent to Warp's servers. This one
//! stays on the machine: a checked-in catalog, a fixed classifier, and the
//! cheapest available model that meets the task. API keys are never written.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use url::Url;

use crate::{ENV_MODEL, ENV_SESSION_MODEL, ModelCatalog, find_preset, read_provider_file};

pub const AUTO_MODEL: &str = "auto";
const CATALOG_JSON: &str = include_str!("../catalog.json");
const ATTEMPT_TIMEOUT: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskClass {
    Command,
    Chat,
    Agent,
    LongContext,
}

impl TaskClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::Command => "a command",
            Self::Chat => "a short chat",
            Self::Agent => "an agent task",
            Self::LongContext => "a long context",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptFailure {
    Error,
    RateLimit,
    Timeout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogModel {
    pub provider: String,
    pub id: String,
    pub input_micros: i64,
    pub output_micros: i64,
    pub price_exact: bool,
    pub context_tokens: u32,
    pub tools: bool,
    pub vision: bool,
    pub reasoning: bool,
    pub code: bool,
    pub quality: u8,
    pub api_key_env: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub provider: String,
    pub key_present: bool,
    pub reachable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub provider: String,
    pub model: String,
    pub input_micros: i64,
    pub output_micros: i64,
    pub price_exact: bool,
    pub quality: u8,
    pub context_tokens: u32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Attempt {
    pub verify_catalog: bool,
    pub provider: String,
    pub protocol: crate::ApiProtocol,
    pub model: String,
    pub endpoint: Url,
    pub api_key: Option<String>,
    pub reason: String,
}

impl std::fmt::Debug for Attempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Attempt")
            .field("protocol", &self.protocol)
            .field("verify_catalog", &self.verify_catalog)
            .finish_non_exhaustive()
    }
}

pub enum ModelChoice {
    Explicit(crate::ResolvedEndpoint),
    Routed(Vec<Attempt>),
}

pub fn priced_on() -> &'static str {
    catalog().priced_on.as_str()
}

pub fn catalog_models() -> &'static [CatalogModel] {
    &catalog().models
}

pub fn classify(prompt: &str) -> TaskClass {
    let trimmed = prompt.trim();
    let lower = trimmed.to_lowercase();
    if is_agent(&lower) {
        return TaskClass::Agent;
    }
    if is_long(trimmed) {
        return TaskClass::LongContext;
    }
    if is_command(trimmed, &lower) {
        return TaskClass::Command;
    }
    TaskClass::Chat
}

pub fn classify_failure(status: Option<u16>, message: &str) -> AttemptFailure {
    if status == Some(429) {
        return AttemptFailure::RateLimit;
    }
    if status == Some(408) || status == Some(504) {
        return AttemptFailure::Timeout;
    }
    let lower = message.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        return AttemptFailure::Timeout;
    }
    AttemptFailure::Error
}

pub fn should_fallback(failure: AttemptFailure) -> bool {
    match failure {
        AttemptFailure::Error | AttemptFailure::RateLimit | AttemptFailure::Timeout => true,
    }
}

/// The model Auto will call, plus cheaper fits it skipped because that provider was down or had no key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub class: TaskClass,
    pub chosen: Candidate,
    pub ranked: Vec<Candidate>,
    pub skipped: Vec<String>,
    pub reason: String,
}

pub fn select(
    class: TaskClass,
    prompt_chars: usize,
    models: &[CatalogModel],
    access: &[Access],
    preferred_provider: Option<&str>,
) -> Result<Selection, String> {
    select_for_context(class, prompt_chars, models, access, preferred_provider, 0)
}

fn select_for_context(
    class: TaskClass,
    prompt_chars: usize,
    models: &[CatalogModel],
    access: &[Access],
    preferred_provider: Option<&str>,
    context_bytes: usize,
) -> Result<Selection, String> {
    let need = requirements(class, prompt_chars);
    let mut fits: Vec<&CatalogModel> = models
        .iter()
        .filter(|model| model_fits(model, &need))
        .collect();
    let input_tokens = context_bytes.div_ceil(3);
    let fits_context = |model: &&CatalogModel| {
        let window = model.context_tokens as usize;
        let reserve = (window / 4).min(8192);
        input_tokens <= window - reserve
    };
    // If every available window overflows, keep the original ranking so fit_request can trim history.
    if fits
        .iter()
        .any(|model| fits_context(model) && model_available(model, access))
    {
        fits.retain(fits_context);
    }
    fits.sort_by(|left, right| {
        cost(left)
            .cmp(&cost(right))
            .then(right.quality.cmp(&left.quality))
            .then(prefer(left, preferred_provider).cmp(&prefer(right, preferred_provider)))
            .then(left.provider.cmp(&right.provider))
            .then(left.id.cmp(&right.id))
    });
    let mut ranked = Vec::new();
    let mut skipped = Vec::new();
    for model in fits {
        if model_available(model, access) {
            ranked.push(to_candidate(model));
        } else if ranked.is_empty() {
            skipped.push(format!("{}/{}", model.provider, model.id));
        }
    }
    if ranked.is_empty() {
        return Err(
            "Auto found no available model for this task. Start a local server or set a provider key."
                .to_owned(),
        );
    }
    let chosen = ranked[0].clone();
    let reason = selection_reason(class, &chosen, &skipped);
    Ok(Selection {
        class,
        chosen,
        ranked,
        skipped,
        reason,
    })
}

pub fn rank(
    class: TaskClass,
    prompt_chars: usize,
    models: &[CatalogModel],
    access: &[Access],
    preferred_provider: Option<&str>,
) -> Result<Vec<Candidate>, String> {
    Ok(select(class, prompt_chars, models, access, preferred_provider)?.ranked)
}

fn selection_reason(class: TaskClass, candidate: &Candidate, skipped: &[String]) -> String {
    let line = reason_line(class, candidate, None);
    if skipped.is_empty() {
        line
    } else {
        format!("{line} Fell back: no provider for {}.", skipped.join(", "))
    }
}

pub fn next_candidate<'a>(ranked: &'a [Candidate], failed: &Candidate) -> Option<&'a Candidate> {
    let mut seen = false;
    for candidate in ranked {
        if seen {
            return Some(candidate);
        }
        if candidate.provider == failed.provider && candidate.model == failed.model {
            seen = true;
        }
    }
    None
}

pub fn reason_line(
    class: TaskClass,
    candidate: &Candidate,
    fell_back_from: Option<&str>,
) -> String {
    let price = price_phrase(candidate);
    match fell_back_from {
        Some(previous) => format!(
            "Auto fell back to {}/{} after {previous} failed — {price}, quality {}, context {}",
            candidate.provider, candidate.model, candidate.quality, candidate.context_tokens
        ),
        None => format!(
            "Auto: {}/{} for {} — {price}, quality {}, context {}",
            candidate.provider,
            candidate.model,
            class.label(),
            candidate.quality,
            candidate.context_tokens
        ),
    }
}

pub fn normalize_pin(text: &str) -> Result<Option<(String, String)>, String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case(AUTO_MODEL) {
        return Ok(None);
    }
    let models = catalog_models();
    if let Some((provider, model)) = text.split_once('/')
        && let Some(preset) = find_preset(provider)
    {
        let model = model.trim();
        if model.is_empty() {
            return Err(format!("Choose a model after {}/.", preset.id));
        }
        crate::validate_provider_token("model", model).map_err(|err| err.to_string())?;
        return Ok(Some((preset.id.to_owned(), model.to_owned())));
    }
    let matches: Vec<_> = models.iter().filter(|entry| entry.id == text).collect();
    match matches.as_slice() {
        [only] => Ok(Some((only.provider.clone(), only.id.clone()))),
        [] => Err(format!(
            "Unknown model {text}. Use provider/model, for example openai/gpt-4o-mini."
        )),
        _ => Err(format!(
            "{text} is offered by more than one provider. Use provider/model."
        )),
    }
}

pub fn settings_line(provider: &str, model: &str, session_pin: &str) -> String {
    settings_line_with_keys(provider, model, session_pin, &HashMap::new())
}

pub fn settings_line_with_keys(
    provider: &str,
    model: &str,
    session_pin: &str,
    stored_keys: &HashMap<String, String>,
) -> String {
    if let Ok(Some((pin_provider, pin_model))) = normalize_pin(session_pin) {
        return pin_reason(&pin_provider, &pin_model);
    }
    if !model.trim().eq_ignore_ascii_case(AUTO_MODEL) {
        let model = model.trim();
        if model.is_empty() {
            return "Set the model to Auto, or name one.".to_owned();
        }
        return format!("Default model is {model}. Set the model to Auto to route by cost.");
    }
    let access = match authorized_access(Some(provider), stored_keys) {
        Ok(access) => access,
        Err(err) => return err.to_string(),
    };
    match select(
        TaskClass::Chat,
        "hello".len(),
        catalog_models(),
        &access,
        Some(provider),
    ) {
        Ok(selection) => {
            let line = selection.reason;
            match read_last_choice() {
                Some(last) => format!("{line} Last request: {last}"),
                None => line,
            }
        }
        Err(message) => message,
    }
}

pub fn preview(prompt: &str) -> Result<Vec<String>, String> {
    let class = classify(prompt);
    let preferred = configured_model()
        .map_err(|err| err.to_string())?
        .map(|config| config.provider);
    let access =
        authorized_access(preferred.as_deref(), &HashMap::new()).map_err(|err| err.to_string())?;
    let selection = select(
        class,
        prompt.chars().count(),
        catalog_models(),
        &access,
        preferred.as_deref(),
    )?;
    let ranked = &selection.ranked;
    let mut lines = Vec::with_capacity(ranked.len());
    for (index, candidate) in ranked.iter().enumerate() {
        if index == 0 {
            lines.push(selection.reason.clone());
            continue;
        }
        let previous = index
            .checked_sub(1)
            .map(|earlier| format!("{}/{}", ranked[earlier].provider, ranked[earlier].model));
        lines.push(reason_line(class, candidate, previous.as_deref()));
    }
    Ok(lines)
}

pub fn choose_model(prompt: &str) -> anyhow::Result<Option<ModelChoice>> {
    choose_model_with_keys(prompt, &HashMap::new())
}

/// Like [`choose_model`], but falls back to `stored_keys` (keyed by provider id, such as from
/// OS Keychain) when the corresponding API key environment variable is unset.
pub fn choose_model_with_keys(
    prompt: &str,
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Option<ModelChoice>> {
    choose_model_for_session(prompt, stored_keys, None)
}

pub fn choose_model_for_session(
    prompt: &str,
    stored_keys: &HashMap<String, String>,
    session_id: Option<u64>,
) -> anyhow::Result<Option<ModelChoice>> {
    choose_model_for_context(prompt, stored_keys, session_id, prompt.len())
}

/// Classify only the current prompt, but size Auto candidates for the serialized messages and tools.
pub fn choose_model_for_context(
    prompt: &str,
    stored_keys: &HashMap<String, String>,
    session_id: Option<u64>,
    context_bytes: usize,
) -> anyhow::Result<Option<ModelChoice>> {
    if let Some((provider, model)) = session_pin(session_id)? {
        let attempt = pinned_attempt(&provider, &model, stored_keys)?;
        return Ok(Some(ModelChoice::Routed(vec![attempt])));
    }
    let Some(configured) = configured_model()? else {
        return Ok(None);
    };
    let ConfiguredModel {
        provider,
        model,
        base_url,
        ..
    } = configured;
    if !model.eq_ignore_ascii_case(AUTO_MODEL) {
        let endpoint = ModelCatalog::configured(&provider, base_url.as_deref())?
            .resolve_model(&model, stored_keys)?;
        return Ok(Some(ModelChoice::Explicit(endpoint)));
    }
    let attempts = route_auto_with_keys(
        prompt,
        stored_keys,
        Some(provider.as_str()),
        base_url.as_deref().map(|url| (provider.as_str(), url)),
        context_bytes,
    )?;
    Ok(Some(ModelChoice::Routed(attempts)))
}

/// Routes `prompt` across available catalog models regardless of whether `provider.env` pins a
/// default model, while still honoring any custom `base_url` configured for the preferred provider.
pub fn choose_auto_model_with_keys(
    prompt: &str,
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Vec<Attempt>> {
    let configured = configured_model()?;
    let preferred = configured.as_ref().map(|c| c.provider.as_str());
    let configured_base_url = configured
        .as_ref()
        .and_then(|c| c.base_url.as_deref().map(|url| (c.provider.as_str(), url)));
    route_auto_with_keys(
        prompt,
        stored_keys,
        preferred,
        configured_base_url,
        prompt.len(),
    )
}

fn route_auto_with_keys(
    prompt: &str,
    stored_keys: &HashMap<String, String>,
    preferred_provider: Option<&str>,
    configured_base_url: Option<(&str, &str)>,
    context_bytes: usize,
) -> anyhow::Result<Vec<Attempt>> {
    let class = classify(prompt);
    let access = authorized_access(preferred_provider, stored_keys)?;
    let selection = select_for_context(
        class,
        prompt.chars().count(),
        catalog_models(),
        &access,
        preferred_provider,
        context_bytes,
    )
    .map_err(|message| anyhow!(message))?;
    log::info!("{}", selection.reason);
    record_last_choice(&selection.reason);
    let ranked = &selection.ranked;
    let mut attempts = Vec::with_capacity(ranked.len());
    for (index, candidate) in ranked.iter().enumerate() {
        if index == 0 {
            attempts.push(attempt_for(
                candidate,
                selection.reason.clone(),
                true,
                configured_base_url,
                stored_keys,
            )?);
            continue;
        }
        let previous = index
            .checked_sub(1)
            .map(|earlier| format!("{}/{}", ranked[earlier].provider, ranked[earlier].model));
        attempts.push(attempt_for(
            candidate,
            reason_line(class, candidate, previous.as_deref()),
            true,
            configured_base_url,
            stored_keys,
        )?);
    }
    Ok(attempts)
}

pub fn write_session_pin(session_id: u64, text: &str) -> Result<(), String> {
    let pin = normalize_pin(text)?;
    let path = session_model_path(session_id).map_err(|err| err.to_string())?;
    let parent = path.parent().ok_or("Missing session directory")?;
    let _lock = crate::private_file::lock_directory(parent).map_err(|err| err.to_string())?;
    match pin {
        None => crate::private_file::remove_locked(&path),
        Some((provider, model)) => write_private_line(&path, &format!("{provider}/{model}\n")),
    }
    .map_err(|err| err.to_string())
}

pub fn read_session_pin_text(session_id: u64) -> String {
    session_pin(Some(session_id))
        .ok()
        .flatten()
        .map(|(provider, model)| format!("{provider}/{model}"))
        .unwrap_or_default()
}

pub fn record_last_choice(line: &str) {
    let Ok(path) = last_choice_path() else {
        return;
    };
    let _ = write_private_line(&path, &format!("{}\n", line.trim()));
}

pub fn loopback_port_open(base_url: &str) -> bool {
    let Ok(url) = Url::parse(base_url) else {
        return false;
    };
    let port = url.port_or_known_default().unwrap_or(80);
    let candidates: Vec<std::net::SocketAddr> = match url.host() {
        Some(url::Host::Domain(host)) if host.eq_ignore_ascii_case("localhost") => vec![
            std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)),
        ],
        Some(url::Host::Ipv4(ip)) if ip.is_loopback() => {
            vec![std::net::SocketAddr::from((ip, port))]
        }
        Some(url::Host::Ipv6(ip)) if ip.is_loopback() => {
            vec![std::net::SocketAddr::from((ip, port))]
        }
        _ => return false,
    };
    candidates
        .into_iter()
        .any(|addr| std::net::TcpStream::connect_timeout(&addr, ATTEMPT_TIMEOUT).is_ok())
}

fn is_agent(lower: &str) -> bool {
    const MARKERS: &[&str] = &[
        "step by step",
        "and then",
        "after that",
        "implement",
        "refactor",
        "fix the",
        "write a ",
        "create a file",
        "run the tests",
    ];
    let has_edit_word = lower.starts_with("edit ")
        || lower.contains(" edit ")
        || lower.contains("\nedit ")
        || lower.contains("\tedit ");
    has_edit_word
        || MARKERS.iter().any(|marker| lower.contains(marker))
        || spanish_agent_instruction(lower)
        || has_numbered_steps(lower)
}

fn spanish_agent_instruction(lower: &str) -> bool {
    let text = lower.trim_start_matches(['¿', '¡']);
    let text = text
        .strip_prefix("por favor, ")
        .or_else(|| text.strip_prefix("por favor "))
        .unwrap_or(text);
    let instruction = [
        "puedes ",
        "podrías ",
        "podrias ",
        "quiero que ",
        "necesito que ",
        "necesito ",
        "quiero ",
    ]
    .iter()
    .find_map(|prefix| text.strip_prefix(prefix))
    .unwrap_or(text)
    .trim_start();
    if instruction.starts_with("crees que ") {
        return false;
    }
    let verb = instruction.split(|ch: char| !ch.is_alphabetic()).next();
    matches!(
        verb,
        Some(
            "arregla"
                | "arreglar"
                | "arregles"
                | "corrige"
                | "corregir"
                | "corrijas"
                | "edita"
                | "editar"
                | "edites"
                | "modifica"
                | "modificar"
                | "modifiques"
                | "crea"
                | "crear"
                | "crees"
                | "añade"
                | "añadir"
                | "añadas"
                | "actualiza"
                | "actualizar"
                | "actualices"
                | "ejecuta"
                | "ejecutar"
                | "ejecutes"
                | "escribe"
                | "escribir"
                | "escribas"
                | "revisa"
                | "revisar"
                | "revises"
                | "analiza"
                | "analizar"
                | "analices"
                | "analízalo"
                | "analizalo"
        )
    ) || [
        " paso a paso",
        " y luego ",
        " y después ",
        " y despues ",
        " a continuación, ",
    ]
    .iter()
    .any(|marker| text.contains(marker))
}

fn has_numbered_steps(lower: &str) -> bool {
    let mut lines = lower.lines().map(str::trim_start);
    lines.any(|line| line.starts_with("1.") || line.starts_with("1)"))
        && lines.any(|line| line.starts_with("2.") || line.starts_with("2)"))
}

fn is_long(prompt: &str) -> bool {
    if prompt.chars().count() > 6000 || prompt.lines().count() > 80 {
        return true;
    }
    let fence = prompt.matches("```").count();
    if fence >= 2 {
        let inside = prompt.split("```").nth(1).unwrap_or("");
        if inside.lines().count() > 40 {
            return true;
        }
    }
    prompt.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("diff --git") || trimmed.starts_with("@@")
    })
}

fn is_command(prompt: &str, lower: &str) -> bool {
    if prompt.lines().count() != 1 || prompt.chars().count() > 120 {
        return false;
    }
    let Some(first) = lower.split_whitespace().next() else {
        return false;
    };
    const SHELL: &[&str] = &[
        "ls", "git", "cd", "cargo", "npm", "kubectl", "curl", "grep", "find", "sudo", "cat",
        "echo", "make", "docker", "python", "rg", "pwd", "mkdir",
    ];
    if SHELL.contains(&first) {
        return true;
    }
    let question = lower.trim_start_matches('¿');
    let spanish = question.starts_with("comando para ")
        || question.starts_with("dame el comando ")
        || question.starts_with("dame un comando ")
        || ["cómo ", "como "].iter().any(|prefix| {
            question.strip_prefix(prefix).is_some_and(|rest| {
                let action = rest
                    .strip_prefix("puedo ")
                    .unwrap_or(rest)
                    .split_whitespace()
                    .next();
                matches!(
                    action,
                    Some(
                        "listar"
                            | "listo"
                            | "ver"
                            | "veo"
                            | "buscar"
                            | "busco"
                            | "mostrar"
                            | "muestro"
                            | "instalar"
                            | "instalo"
                            | "ejecutar"
                            | "ejecuto"
                            | "copiar"
                            | "copio"
                            | "borrar"
                            | "borro"
                            | "abrir"
                            | "abro"
                            | "cambiar"
                            | "cambio"
                    )
                )
            })
        });
    (spanish || lower.starts_with("how do i ") || lower.starts_with("how to "))
        && prompt.chars().count() <= 64
        && !lower.contains("implement")
}

struct Need {
    min_quality: u8,
    min_context: u32,
    tools: bool,
    code: bool,
}

fn requirements(class: TaskClass, prompt_chars: usize) -> Need {
    let estimated = u32::try_from(prompt_chars / 4 + 1024).unwrap_or(u32::MAX);
    let (floor, min_quality, tools, code) = match class {
        TaskClass::Command => (4_096, 2, false, false),
        TaskClass::Chat => (8_192, 2, false, false),
        TaskClass::Agent => (16_384, 3, true, false),
        TaskClass::LongContext => (32_768, 3, false, true),
    };
    Need {
        min_quality,
        min_context: floor.max(estimated),
        tools,
        code,
    }
}

fn model_fits(model: &CatalogModel, need: &Need) -> bool {
    model.quality >= need.min_quality
        && model.context_tokens >= need.min_context
        && (!need.tools || model.tools)
        && (!need.code || model.code)
}

fn model_available(model: &CatalogModel, access: &[Access]) -> bool {
    let Some(access) = access.iter().find(|item| item.provider == model.provider) else {
        return false;
    };
    if model.api_key_env.is_some() {
        access.key_present
    } else {
        access.reachable
    }
}

fn cost(model: &CatalogModel) -> (bool, i64) {
    let unknown = !model.price_exact && model.input_micros == 0 && model.output_micros == 0;
    (
        unknown,
        model.input_micros.saturating_add(model.output_micros),
    )
}

fn prefer(model: &CatalogModel, preferred: Option<&str>) -> u8 {
    match preferred {
        Some(provider) if model.provider.eq_ignore_ascii_case(provider) => 0,
        _ => 1,
    }
}

fn to_candidate(model: &CatalogModel) -> Candidate {
    Candidate {
        provider: model.provider.clone(),
        model: model.id.clone(),
        input_micros: model.input_micros,
        output_micros: model.output_micros,
        price_exact: model.price_exact,
        quality: model.quality,
        context_tokens: model.context_tokens,
    }
}

fn pin_reason(provider: &str, model: &str) -> String {
    let price = catalog_models()
        .iter()
        .find(|entry| entry.provider == provider && entry.id == model)
        .map(|entry| price_phrase(&to_candidate(entry)))
        .unwrap_or_else(|| "price unknown".to_owned());
    format!("Session pin: {provider}/{model}. Auto is not choosing. {price}")
}

fn price_phrase(candidate: &Candidate) -> String {
    let date = priced_on();
    if candidate.input_micros == 0 && candidate.output_micros == 0 {
        if !candidate.price_exact {
            return "price unknown".to_owned();
        }
        if find_preset(&candidate.provider).is_some_and(|preset| preset.is_local) {
            return format!("local, $0 per 1M tokens (catalog {date})");
        }
    }
    let input = format_usd(candidate.input_micros);
    let output = format_usd(candidate.output_micros);
    if candidate.price_exact {
        format!("{input} in / {output} out per 1M tokens (exact in catalog {date})")
    } else {
        format!("~{input} in / ~{output} out per 1M tokens (approximate, catalog {date})")
    }
}

fn format_usd(micros: i64) -> String {
    let whole = micros / 1_000_000;
    let frac = (micros.abs() % 1_000_000) as u32;
    if frac == 0 {
        return format!("${whole}");
    }
    let mut fraction = format!("{frac:06}");
    while fraction.ends_with('0') {
        fraction.pop();
    }
    format!("${whole}.{fraction}")
}

fn pinned_attempt(
    provider: &str,
    model: &str,
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Attempt> {
    let candidate = catalog_models()
        .iter()
        .find(|entry| entry.provider == provider && entry.id == model)
        .map(to_candidate)
        .unwrap_or_else(|| Candidate {
            provider: provider.to_owned(),
            model: model.to_owned(),
            input_micros: 0,
            output_micros: 0,
            price_exact: false,
            quality: 3,
            context_tokens: 128_000,
        });
    let configured = configured_model()?;
    let configured_base_url = configured.as_ref().and_then(|cfg| {
        cfg.base_url
            .as_deref()
            .map(|url| (cfg.provider.as_str(), url))
    });
    attempt_for(
        &candidate,
        pin_reason(provider, model),
        false,
        configured_base_url,
        stored_keys,
    )
}

/// Builds the attempt for `candidate`. `configured_base_url` is the user's `(provider, base URL)`;
/// a candidate from that provider is reached there instead of at the preset's default address.
fn attempt_for(
    candidate: &Candidate,
    reason: String,
    automatic: bool,
    configured_base_url: Option<(&str, &str)>,
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Attempt> {
    let preset = find_preset(&candidate.provider)
        .with_context(|| format!("unknown provider {}", candidate.provider))?;
    let base_url = configured_base_url
        .filter(|(provider, _)| *provider == candidate.provider)
        .map(|(_, url)| url)
        .or(preset.default_base_url)
        .context("auto catalog provider has no base URL")?;
    let endpoint = ModelCatalog::configured(&candidate.provider, Some(base_url))?
        .resolve_model(&candidate.model, stored_keys)?;
    Ok(Attempt {
        verify_catalog: automatic && crate::is_loopback_url(&endpoint.endpoint),
        provider: candidate.provider.clone(),
        protocol: endpoint.protocol,
        model: candidate.model.clone(),
        endpoint: endpoint.endpoint,
        api_key: endpoint.api_key,
        reason,
    })
}

pub(crate) fn stored_key(provider: &str, stored_keys: &HashMap<String, String>) -> Option<String> {
    stored_keys
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(provider))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

pub struct ConfiguredModel {
    pub provider: String,
    pub provider_is_implicit: bool,
    pub model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
}

pub fn configured_model() -> anyhow::Result<Option<ConfiguredModel>> {
    let file = read_provider_file()?;
    let provider = crate::env_or(
        crate::ENV_PROVIDER,
        file.as_ref().and_then(|file| file.provider.clone()),
    );
    let file = file.filter(|saved| {
        saved
            .provider
            .as_deref()
            .and_then(find_preset)
            .map(|p| p.id)
            == provider.as_deref().and_then(find_preset).map(|p| p.id)
    });
    let model = crate::env_or(ENV_MODEL, file.as_ref().and_then(|file| file.model.clone()));
    let base_url = crate::env_or(
        crate::ENV_BASE_URL,
        file.as_ref().and_then(|file| file.base_url.clone()),
    );
    let api_key_env = file.and_then(|file| file.api_key_env);
    match (provider, model) {
        (None, None) if base_url.is_none() => Ok(None),
        (provider, model) => Ok(Some(ConfiguredModel {
            provider_is_implicit: provider.is_none(),
            provider: find_preset(provider.as_deref().unwrap_or("compatible"))
                .context("Unknown model provider")?
                .id
                .to_owned(),
            model: model.unwrap_or_default(),
            base_url,
            api_key_env,
        })),
    }
}

fn session_pin(session_id: Option<u64>) -> anyhow::Result<Option<(String, String)>> {
    let Some(session_id) = session_id else {
        return default_pin();
    };
    let path = session_model_path(session_id)?;
    let Some(text) = crate::private_file::read_config(&path)? else {
        return default_pin();
    };
    normalize_pin(text.trim()).map_err(|message| anyhow!(message))
}

pub fn access_from_environment_with_keys(stored_keys: &HashMap<String, String>) -> Vec<Access> {
    let configured = configured_model().ok().flatten();
    authorized_access(
        configured.as_ref().map(|config| config.provider.as_str()),
        stored_keys,
    )
    .unwrap_or_default()
}

fn authorized_providers(
    preferred: Option<&str>,
    allowlist: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let names = allowlist
        .or(preferred)
        .context("Choose a provider before using Auto")?;
    let mut ids = Vec::new();
    for name in names.split(',') {
        let preset = find_preset(name.trim()).context("Invalid provider in Auto selection")?;
        if !ids.iter().any(|id| id == preset.id) {
            ids.push(preset.id.to_owned());
        }
    }
    Ok(ids)
}

fn authorized_access(
    preferred: Option<&str>,
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Vec<Access>> {
    let configured = configured_model()?;
    let allowlist = std::env::var_os("OWNTERM_AUTO_PROVIDERS");
    let ids = authorized_providers(
        preferred,
        allowlist.as_deref().map(|v| v.to_str().unwrap_or_default()),
    )?;
    let mut access = Vec::new();
    for provider in ids {
        let preset = find_preset(&provider).context("Unknown Auto provider")?;
        let base_url = configured
            .as_ref()
            .filter(|cfg| cfg.provider.eq_ignore_ascii_case(&provider))
            .and_then(|cfg| cfg.base_url.as_deref())
            .or(preset.default_base_url)
            .context("Set a base URL before using Auto")?;
        let url = Url::parse(base_url)?;
        if crate::local_only() && !crate::is_loopback_url(&url) {
            continue;
        }
        let key_present = ModelCatalog::configured(&provider, Some(base_url))?
            .inference_key(stored_keys)
            .is_some();
        let reachable = loopback_port_open(base_url);
        access.push(Access {
            provider,
            key_present,
            reachable,
        });
    }
    if crate::local_only() && !access.iter().any(|entry| entry.reachable) {
        bail!(
            "Local-only mode: start your selected model server on loopback. Cloud fallback is disabled."
        );
    }
    Ok(access)
}

fn read_last_choice() -> Option<String> {
    let path = last_choice_path().ok()?;
    let text = crate::private_file::read_config(&path).ok()??;
    let line = text.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

fn default_pin() -> anyhow::Result<Option<(String, String)>> {
    nonempty_env(ENV_SESSION_MODEL)
        .map(|from_env| normalize_pin(&from_env).map_err(|message| anyhow!(message)))
        .transpose()
        .map(Option::flatten)
}

fn session_model_path(session_id: u64) -> anyhow::Result<std::path::PathBuf> {
    anyhow::ensure!(session_id != 0, "A live terminal session ID is required");
    Ok(crate::private_file::managed_dir("session-models")?.join(session_id.to_string()))
}

fn last_choice_path() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::private_file::managed_dir("")?.join("last-auto.txt"))
}

fn write_private_line(path: &std::path::Path, text: &str) -> anyhow::Result<()> {
    crate::write_provider_text(path, text.to_owned())
}

fn nonempty_env(name: &str) -> Option<String> {
    crate::nonempty_owned(std::env::var(name).ok())
}

struct CatalogFile {
    priced_on: String,
    models: Vec<CatalogModel>,
}

fn catalog() -> &'static CatalogFile {
    static CATALOG: std::sync::OnceLock<CatalogFile> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| parse_catalog(CATALOG_JSON).expect("ownterm catalog.json is valid"))
}

fn parse_catalog(text: &str) -> anyhow::Result<CatalogFile> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let priced_on = value
        .get("priced_on")
        .and_then(|item| item.as_str())
        .context("catalog priced_on")?
        .to_owned();
    let rows = value
        .get("models")
        .and_then(|item| item.as_array())
        .context("catalog models")?;
    let mut models = Vec::new();
    for row in rows {
        let provider = required_str(row, "provider")?;
        let id = required_str(row, "id")?;
        let quality = row
            .get("quality")
            .and_then(|item| item.as_u64())
            .context("quality")?;
        if !(1..=5).contains(&quality) {
            bail!("quality for {provider}/{id} must be 1..=5");
        }
        models.push(CatalogModel {
            provider,
            id,
            input_micros: parse_usd(&required_str(row, "input_usd_per_million")?)?,
            output_micros: parse_usd(&required_str(row, "output_usd_per_million")?)?,
            price_exact: row
                .get("price_exact")
                .and_then(|item| item.as_bool())
                .context("price_exact")?,
            context_tokens: row
                .get("context_tokens")
                .and_then(|item| item.as_u64())
                .and_then(|value| u32::try_from(value).ok())
                .context("context_tokens")?,
            tools: flag(row, "tools")?,
            vision: flag(row, "vision")?,
            reasoning: flag(row, "reasoning")?,
            code: flag(row, "code")?,
            quality: u8::try_from(quality)?,
            api_key_env: row
                .get("api_key_env")
                .and_then(|item| item.as_str())
                .map(str::to_owned),
            source: required_str(row, "source")?,
        });
    }
    if models.is_empty() {
        bail!("catalog has no models");
    }
    Ok(CatalogFile { priced_on, models })
}

fn required_str(row: &serde_json::Value, key: &str) -> anyhow::Result<String> {
    row.get(key)
        .and_then(|item| item.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .with_context(|| format!("catalog field {key}"))
}

fn flag(row: &serde_json::Value, key: &str) -> anyhow::Result<bool> {
    row.get(key)
        .and_then(|item| item.as_bool())
        .with_context(|| format!("catalog field {key}"))
}

fn parse_usd(text: &str) -> anyhow::Result<i64> {
    let text = text.trim();
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() || !whole.chars().all(|ch| ch.is_ascii_digit()) {
        bail!("bad USD amount {text}");
    }
    if fraction.len() > 6 || !fraction.chars().all(|ch| ch.is_ascii_digit()) {
        bail!("bad USD amount {text}");
    }
    let whole: i64 = whole.parse()?;
    let mut padded = fraction.to_owned();
    while padded.len() < 6 {
        padded.push('0');
    }
    let fraction: i64 = if padded.is_empty() {
        0
    } else {
        padded.parse()?
    };
    Ok(whole * 1_000_000 + fraction)
}

#[cfg(test)]
#[path = "auto_tests.rs"]
mod tests;
