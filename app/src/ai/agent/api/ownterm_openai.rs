use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow};
use futures_util::StreamExt;
use prost_types::FieldMask;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;
use warp_core::features::FeatureFlag;
use warp_multi_agent_api::client_action::{AddMessagesToTask, AppendToMessageContent, CreateTask};
use warp_multi_agent_api::message::tool_call::apply_file_diffs::{DeleteFile, FileDiff, NewFile};
use warp_multi_agent_api::message::tool_call::read_files::File as ReadFilesFile;
use warp_multi_agent_api::message::tool_call::{
    ApplyFileDiffs, CallMcpTool, FileGlobV2, Grep, ReadFiles, RunShellCommand, Tool,
};
use warp_multi_agent_api::message::tool_call_result::Result as ToolResult;
use warp_multi_agent_api::message::{
    AgentOutput, Message as MessageKind, ToolCall, ToolCallResult, UserQuery,
};
use warp_multi_agent_api::request::input::tool_call_result::Result as RequestToolResult;
use warp_multi_agent_api::request::input::user_inputs::user_input::Input as UserInput;
use warp_multi_agent_api::request::input::{
    Type as RequestInputType, UserQuery as RequestUserQuery,
};
use warp_multi_agent_api::response_event::{StreamFinished, StreamInit, stream_finished};
use warp_multi_agent_api::{
    CallMcpToolResult, ClientAction, InputContext, Message, ResponseEvent, RunShellCommandResult,
    Task, call_mcp_tool_result, client_action, mcp_resource_content, read_files_result, request,
    response_event, run_shell_command_result,
};
use warpui::r#async::Timer;

use super::convert_to::{convert_input, serde_json_to_prost};
use super::{ConvertToAPITypeError, RequestParams, ResponseStream};
use crate::ai::agent::{AIAgentInput, MCPContext};
use crate::server::server_api::AIApiError;

const AGENT_OUTPUT_TEXT_PATH: &str = "agent_output.text";

/// How long the endpoint may stay silent before the request is abandoned. Local servers can take
/// minutes to load a model before the first token.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Largest tool result, in characters, replayed to the model in one message.
const MAX_TOOL_OUTPUT_CHARS: usize = 30_000;

/// Largest chat history, in characters, sent to the model unless `OWNTERM_MAX_HISTORY_CHARS` says
/// otherwise. About 60k tokens, which fits the windows of current hosted and larger local models.
const DEFAULT_MAX_HISTORY_CHARS: usize = 240_000;

/// Largest attached block, selection, file, or rule file, in characters.
const MAX_ATTACHMENT_CHARS: usize = 12_000;

const ANTHROPIC_DEFAULT_MAX_TOKENS: u32 = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenAiCompatibleConfig {
    provider_id: String,
    protocol: ownterm_provider::ApiProtocol,
    endpoint: Url,
    model: String,
    api_key: Option<String>,
}

#[derive(Serialize)]
struct ChatCompletionsRequest {
    model: String,
    messages: Vec<ChatMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ToolDefinition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<String>,
    stream: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct ToolDefinition {
    r#type: &'static str,
    function: FunctionDefinition,
}

#[derive(Clone, Serialize, Deserialize)]
struct FunctionDefinition {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct ChatMessage {
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<OpenAiToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct OpenAiToolCall {
    id: String,
    r#type: String,
    function: OpenAiFunctionCall,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct OpenAiFunctionCall {
    name: String,
    arguments: String,
}

#[derive(Deserialize)]
struct ChatCompletionsChunk {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    error: Option<ChatErrorPayload>,
}

#[derive(Deserialize)]
struct ChatErrorPayload {
    message: String,
}

#[derive(Deserialize, Default)]
struct ChatChoice {
    #[serde(default)]
    delta: ChatDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct ChatDelta {
    #[serde(default)]
    content: Option<serde_json::Value>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ChatDeltaToolCall>>,
}

#[derive(Deserialize, Clone, Debug)]
struct ChatDeltaToolCall {
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    r#type: Option<String>,
    #[serde(default)]
    function: Option<ChatDeltaFunction>,
}

#[derive(Deserialize, Clone, Debug)]
struct ChatDeltaFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Default, Debug, Clone)]
struct PendingToolCall {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Debug)]
struct ParsedChunk {
    text: Option<String>,
    tool_calls: Option<Vec<ChatDeltaToolCall>>,
    finish_reason: Option<String>,
}

struct LiveAttempt {
    provider_id: String,
    protocol: ownterm_provider::ApiProtocol,
    endpoint: Url,
    model: String,
    api_key: Option<String>,
    reason: String,
    announce: bool,
}

fn unified_stored_keys(params: &RequestParams) -> HashMap<String, String> {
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
    if let Some(providers) = &params.custom_model_providers {
        for provider in &providers.providers {
            let key = provider.api_key.trim();
            if key.is_empty() {
                continue;
            }
            if let Some(preset) = ownterm_provider::presets().iter().find(|preset| {
                preset.default_base_url.is_some_and(|default_url| {
                    provider
                        .base_url
                        .trim_end_matches('/')
                        .eq_ignore_ascii_case(default_url.trim_end_matches('/'))
                })
            }) {
                keys.entry(preset.id.to_owned())
                    .or_insert_with(|| key.to_owned());
            } else {
                keys.entry("compatible".to_owned())
                    .or_insert_with(|| key.to_owned());
            }
        }
    }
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
    if let Some(rest) = selected.strip_prefix("ownterm:")
        && let Some((provider, model)) = rest.split_once('/')
    {
        let preset = ownterm_provider::find_preset(provider)
            .with_context(|| format!("unknown provider '{provider}'"))?;
        let saved_form = ownterm_provider::default_provider_file_path()
            .ok()
            .and_then(|path| ownterm_provider::load_provider_form(&path).ok().flatten())
            .filter(|form| {
                ownterm_provider::find_preset(&form.provider)
                    .map(|p| p.id)
                    .unwrap_or(form.provider.as_str())
                    == preset.id
            });
        let base_url = saved_form
            .as_ref()
            .map(|form| form.base_url.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_owned);
        let api_key_env = saved_form
            .as_ref()
            .map(|form| form.api_key_env.trim())
            .filter(|env| !env.is_empty())
            .map(str::to_owned);
        let api_key = ownterm_provider::resolve_provider_env_key(preset.id, api_key_env.as_deref())
            .map(|(_, value)| value)
            .or_else(|| stored_keys.get(preset.id).cloned());
        let resolved = ownterm_provider::resolve(&ownterm_provider::ProviderInputs {
            provider: Some(preset.id.to_owned()),
            base_url,
            model: Some(model.to_owned()),
            api_key,
            api_key_env,
        })?;
        return Ok(Some(LiveAttempt {
            provider_id: resolved.provider_id,
            protocol: resolved.protocol,
            endpoint: resolved.endpoint,
            model: resolved.model,
            api_key: resolved.api_key,
            reason: String::new(),
            announce: false,
        }));
    }
    if let Some(config) = OpenAiCompatibleConfig::from_exact_custom_endpoint(params) {
        return Ok(Some(LiveAttempt {
            provider_id: config.provider_id,
            protocol: config.protocol,
            endpoint: config.endpoint,
            model: config.model,
            api_key: config.api_key,
            reason: String::new(),
            announce: false,
        }));
    }
    Ok(None)
}

fn attempt_from_available_byok_keys(
    stored_keys: &HashMap<String, String>,
) -> anyhow::Result<Option<LiveAttempt>> {
    const FALLBACK_ORDER: &[(&str, &str)] = &[
        ("anthropic", "claude-sonnet-4-6"),
        ("openai", "gpt-4o"),
        ("gemini", "gemini-2.5-flash"),
        ("openrouter", "openai/gpt-4o-mini"),
        ("xai", "grok-3"),
        ("groq", "llama-3.3-70b-versatile"),
        ("deepseek", "deepseek-chat"),
        ("mistral", "mistral-large-latest"),
    ];
    for (provider_id, default_model) in FALLBACK_ORDER {
        let api_key = ownterm_provider::resolve_provider_env_key(provider_id, None)
            .map(|(_, value)| value)
            .or_else(|| stored_keys.get(*provider_id).cloned());
        let Some(api_key) = api_key else {
            continue;
        };
        let resolved = ownterm_provider::resolve(&ownterm_provider::ProviderInputs {
            provider: Some((*provider_id).to_owned()),
            base_url: None,
            model: Some((*default_model).to_owned()),
            api_key: Some(api_key),
            api_key_env: None,
        })?;
        return Ok(Some(LiveAttempt {
            provider_id: resolved.provider_id,
            protocol: resolved.protocol,
            endpoint: resolved.endpoint,
            model: resolved.model,
            api_key: resolved.api_key,
            reason: String::new(),
            announce: false,
        }));
    }
    Ok(None)
}

fn live_attempts(params: &RequestParams, prompt: &str) -> anyhow::Result<Vec<LiveAttempt>> {
    let stored_keys = unified_stored_keys(params);
    if let Some(explicit) = attempt_from_explicit_picker_selection(params, &stored_keys)? {
        return Ok(vec![explicit]);
    }
    if params
        .model
        .as_str()
        .trim()
        .eq_ignore_ascii_case(ownterm_provider::AUTO_MODEL)
        && let Ok(attempts) = ownterm_provider::choose_auto_model_with_keys(prompt, &stored_keys)
        && !attempts.is_empty()
    {
        return Ok(attempts
            .into_iter()
            .map(|attempt| LiveAttempt {
                provider_id: attempt.provider,
                protocol: attempt.protocol,
                endpoint: attempt.endpoint,
                model: attempt.model,
                api_key: attempt.api_key,
                reason: attempt.reason,
                announce: true,
            })
            .collect());
    }
    match ownterm_provider::choose_model_with_keys(prompt, &stored_keys)? {
        Some(ownterm_provider::ModelChoice::Explicit(endpoint)) => Ok(vec![LiveAttempt {
            provider_id: endpoint.provider_id,
            protocol: endpoint.protocol,
            endpoint: endpoint.endpoint,
            model: endpoint.model,
            api_key: endpoint.api_key,
            reason: String::new(),
            announce: false,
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
            })
            .collect()),
        None => {
            if let Some(config) = OpenAiCompatibleConfig::from_custom_endpoint(params) {
                return Ok(vec![LiveAttempt {
                    provider_id: config.provider_id,
                    protocol: config.protocol,
                    endpoint: config.endpoint,
                    model: config.model,
                    api_key: config.api_key,
                    reason: String::new(),
                    announce: false,
                }]);
            }
            if let Some(byok) = attempt_from_available_byok_keys(&stored_keys)? {
                return Ok(vec![byok]);
            }
            Err(anyhow!(
                "Configure a provider in Settings → Agent → Model provider, or set OWNTERM_BASE_URL and OWNTERM_MODEL"
            ))
        }
    }
}

fn failure_kind(error: &reqwest_eventsource::Error) -> ownterm_provider::AttemptFailure {
    match error {
        reqwest_eventsource::Error::InvalidStatusCode(status, _) => {
            ownterm_provider::classify_failure(Some(status.as_u16()), "")
        }
        reqwest_eventsource::Error::Transport(source) => {
            ownterm_provider::classify_failure(None, &source.to_string())
        }
        other => ownterm_provider::classify_failure(None, &other.to_string()),
    }
}

/// The task messages one request adds before the model answers, and the chat history sent to the
/// model.
#[derive(Debug)]
struct TurnPlan {
    task_id: String,
    opening_actions: Vec<ClientAction>,
    messages: Vec<ChatMessage>,
    /// The latest user query, which model routing classifies.
    routing_prompt: String,
}

/// Plans a request the way the hosted agent service would. No server echoes the request back, so
/// this creates the root task on the first turn and records the incoming query or tool results as
/// task messages; later turns read the conversation from those messages.
fn plan_turn(
    tasks: &[Task],
    input: Vec<AIAgentInput>,
    request_id: &str,
) -> Result<TurnPlan, ConvertToAPITypeError> {
    let root_task = tasks
        .iter()
        .find(|task| {
            task.dependencies
                .as_ref()
                .is_none_or(|dependencies| dependencies.parent_task_id.is_empty())
        })
        .or(tasks.first());
    let task_id = root_task
        .map(|task| task.id.clone())
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let new_messages = input_messages(convert_input(input)?, &task_id, request_id)?;

    let mut opening_actions = Vec::new();
    if root_task.is_none() {
        opening_actions.push(ClientAction {
            action: Some(client_action::Action::CreateTask(CreateTask {
                task: Some(Task {
                    id: task_id.clone(),
                    ..Default::default()
                }),
            })),
        });
    }
    if !new_messages.is_empty() {
        opening_actions.push(add_messages_action(&task_id, new_messages.clone()));
    }

    let history: Vec<&Message> = root_task
        .into_iter()
        .flat_map(|task| &task.messages)
        .chain(&new_messages)
        .collect();
    let routing_prompt = history
        .iter()
        .rev()
        .find_map(|message| {
            let MessageKind::UserQuery(query) = message.message.as_ref()? else {
                return None;
            };
            let rendered = render_user_query(query);
            (!rendered.trim().is_empty()).then_some(rendered)
        })
        .ok_or_else(|| anyhow!("OwnTerm direct inference requires a user prompt"))?;

    Ok(TurnPlan {
        task_id,
        opening_actions,
        messages: fit_history(build_chat_messages(&history), max_history_chars()),
        routing_prompt,
    })
}

/// Converts a request's input into the task messages the hosted service would echo back.
fn input_messages(
    input: request::Input,
    task_id: &str,
    request_id: &str,
) -> Result<Vec<Message>, ConvertToAPITypeError> {
    // The request carries one context for all of its inputs; the first message records it.
    let mut context = input.context;
    let mut kinds = Vec::new();
    match input.r#type {
        Some(RequestInputType::UserInputs(inputs)) => {
            for input in inputs.inputs {
                match input.input {
                    Some(UserInput::UserQuery(query)) => {
                        kinds.push(user_query_kind(query, context.take()));
                    }
                    Some(UserInput::CliAgentUserQuery(query)) => {
                        if let Some(query) = query.user_query {
                            kinds.push(user_query_kind(query, context.take()));
                        }
                    }
                    Some(UserInput::ToolCallResult(result)) => {
                        kinds.push(MessageKind::ToolCallResult(ToolCallResult {
                            tool_call_id: result.tool_call_id,
                            context: context.take(),
                            result: Some(
                                result
                                    .result
                                    .map(message_tool_result)
                                    .unwrap_or(ToolResult::Cancel(())),
                            ),
                        }));
                    }
                    Some(
                        UserInput::MessagesReceivedFromAgents(_)
                        | UserInput::EventsFromAgents(_)
                        | UserInput::PassiveSuggestionResult(_)
                        | UserInput::OrchestrationConfigUpdate(_)
                        | UserInput::ConversationHandoff(_)
                        | UserInput::AgentWake(_),
                    )
                    | None => {}
                }
            }
        }
        Some(RequestInputType::QueryWithCannedResponse(query)) => {
            kinds.push(plain_query_kind(query.query, context.take()));
        }
        Some(RequestInputType::AutoCodeDiffQuery(query)) => {
            kinds.push(plain_query_kind(query.query, context.take()));
        }
        Some(RequestInputType::CreateNewProject(query)) => {
            kinds.push(plain_query_kind(query.query, context.take()));
        }
        Some(RequestInputType::ResumeConversation(_)) => {}
        // Every other request type asks for a hosted-service feature (passive suggestions,
        // summaries, cloud environments, skills) that has no local counterpart.
        _ => {
            return Err(anyhow!("The local agent does not support this kind of request").into());
        }
    }
    Ok(kinds
        .into_iter()
        .map(|kind| new_message(task_id, request_id, Uuid::new_v4().to_string(), kind))
        .collect())
}

fn user_query_kind(query: RequestUserQuery, context: Option<InputContext>) -> MessageKind {
    MessageKind::UserQuery(UserQuery {
        query: query.query,
        context,
        referenced_attachments: query.referenced_attachments,
        mode: query.mode,
        intended_agent: query.intended_agent,
        origin: query.origin,
        author: query.author,
        source_message: query.source_message,
    })
}

fn plain_query_kind(query: String, context: Option<InputContext>) -> MessageKind {
    MessageKind::UserQuery(UserQuery {
        query,
        context,
        ..Default::default()
    })
}

fn message_tool_result(result: RequestToolResult) -> ToolResult {
    match result {
        RequestToolResult::RunShellCommand(r) => ToolResult::RunShellCommand(r),
        RequestToolResult::ReadFiles(r) => ToolResult::ReadFiles(r),
        RequestToolResult::SearchCodebase(r) => ToolResult::SearchCodebase(r),
        RequestToolResult::ApplyFileDiffs(r) => ToolResult::ApplyFileDiffs(r),
        RequestToolResult::SuggestPlan(r) => ToolResult::SuggestPlan(r),
        RequestToolResult::SuggestCreatePlan(r) => ToolResult::SuggestCreatePlan(r),
        RequestToolResult::Grep(r) => ToolResult::Grep(r),
        #[allow(deprecated)]
        RequestToolResult::FileGlob(r) => ToolResult::FileGlob(r),
        RequestToolResult::ReadMcpResource(r) => ToolResult::ReadMcpResource(r),
        RequestToolResult::CallMcpTool(r) => ToolResult::CallMcpTool(r),
        RequestToolResult::WriteToLongRunningShellCommand(r) => {
            ToolResult::WriteToLongRunningShellCommand(r)
        }
        RequestToolResult::SuggestNewConversation(r) => ToolResult::SuggestNewConversation(r),
        RequestToolResult::FileGlobV2(r) => ToolResult::FileGlobV2(r),
        RequestToolResult::SuggestPrompt(r) => ToolResult::SuggestPrompt(r),
        RequestToolResult::OpenCodeReview(r) => ToolResult::OpenCodeReview(r),
        RequestToolResult::InitProject(r) => ToolResult::InitProject(r),
        RequestToolResult::ReadDocuments(r) => ToolResult::ReadDocuments(r),
        RequestToolResult::EditDocuments(r) => ToolResult::EditDocuments(r),
        RequestToolResult::CreateDocuments(r) => ToolResult::CreateDocuments(r),
        RequestToolResult::ReadShellCommandOutput(r) => ToolResult::ReadShellCommandOutput(r),
        RequestToolResult::UseComputer(r) => ToolResult::UseComputer(r),
        RequestToolResult::InsertReviewComments(r) => ToolResult::InsertReviewComments(r),
        RequestToolResult::RequestComputerUse(r) => ToolResult::RequestComputerUseResult(r),
        RequestToolResult::ReadSkill(r) => ToolResult::ReadSkill(r),
        RequestToolResult::FetchConversation(r) => ToolResult::FetchConversation(r),
        RequestToolResult::SendMessageToAgent(r) => ToolResult::SendMessageToAgent(r),
        RequestToolResult::TransferShellCommandControlToUser(r) => {
            ToolResult::TransferShellCommandControlToUser(r)
        }
        RequestToolResult::AskUserQuestion(r) => ToolResult::AskUserQuestion(r),
        RequestToolResult::UploadFileArtifact(r) => ToolResult::UploadFileArtifact(r),
        RequestToolResult::RunAgentsResult(r) => ToolResult::RunAgentsResult(r),
        RequestToolResult::WaitForEvents(r) => ToolResult::WaitForEvents(r),
        RequestToolResult::StartRecording(r) => ToolResult::StartRecording(r),
        RequestToolResult::StopRecording(r) => ToolResult::StopRecording(r),
        RequestToolResult::DeniedByHook(r) => ToolResult::DeniedByHook(r),
    }
}

pub(super) fn generate(
    mut params: RequestParams,
    cancellation_rx: futures::channel::oneshot::Receiver<()>,
) -> Result<ResponseStream, ConvertToAPITypeError> {
    let request_id = Uuid::new_v4().to_string();
    let conversation_id = params
        .conversation_token
        .as_ref()
        .map(|token| token.as_str().to_owned())
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let input = std::mem::take(&mut params.input);
    let plan = plan_turn(&params.tasks, input, &request_id)?;
    let attempts = live_attempts(&params, &plan.routing_prompt)?;
    if attempts.is_empty() {
        return Err(anyhow!("No model is available for this request").into());
    }
    let (mcp_tools, mcp_servers) = mcp_tool_definitions_with_servers(params.mcp_context.as_ref());
    let web_search_config = ownterm_provider::WebSearchProviderConfig {
        enabled: FeatureFlag::LocalWebSearch.is_enabled() && params.web_search_enabled,
        api_url: params.web_search_api_url.clone(),
        api_key: params.web_search_api_key.clone(),
    };
    Ok(stream_turn_with_mcp(
        plan,
        attempts,
        mcp_tools,
        mcp_servers,
        request_id,
        conversation_id,
        cancellation_rx,
        web_search_config,
    ))
}

/// Waits for the next stream item, or `None` when the endpoint stays silent for `idle`.
async fn next_or_idle<S>(stream: &mut S, idle: Duration) -> Option<Option<S::Item>>
where
    S: futures::Stream + Unpin,
{
    match futures::future::select(stream.next(), Box::pin(Timer::after(idle))).await {
        futures::future::Either::Left((item, _)) => Some(item),
        futures::future::Either::Right(_) => None,
    }
}

/// Merges one streamed tool-call fragment into the calls collected so far.
fn merge_tool_call_delta(pending: &mut Vec<PendingToolCall>, delta: ChatDeltaToolCall) {
    let id = delta.id.filter(|id| !id.is_empty());
    let index = delta.index.unwrap_or_else(|| {
        // Some servers omit the index; a fragment that names a different call id starts a new
        // call, and anything else continues the latest one.
        let starts_new_call = match (&id, pending.last()) {
            (Some(id), Some(last)) => !last.id.is_empty() && last.id != *id,
            (Some(_) | None, None) | (None, Some(_)) => false,
        };
        if starts_new_call {
            pending.len()
        } else {
            pending.len().saturating_sub(1)
        }
    });
    if index >= pending.len() {
        pending.resize_with(index + 1, PendingToolCall::default);
    }
    let call = &mut pending[index];
    // Servers that repeat the id or name on every fragment must not have them concatenated.
    if let Some(id) = id
        && call.id.is_empty()
    {
        call.id = id;
    }
    if let Some(function) = delta.function {
        if let Some(name) = function.name.filter(|name| !name.is_empty())
            && call.name.is_empty()
        {
            call.name = name;
        }
        if let Some(arguments) = function.arguments {
            call.arguments.push_str(&arguments);
        }
    }
}

#[cfg(test)]
fn stream_turn(
    plan: TurnPlan,
    attempts: Vec<LiveAttempt>,
    request_id: String,
    conversation_id: String,
    cancellation_rx: futures::channel::oneshot::Receiver<()>,
) -> ResponseStream {
    stream_turn_with_mcp(
        plan,
        attempts,
        Vec::new(),
        HashMap::new(),
        request_id,
        conversation_id,
        cancellation_rx,
        ownterm_provider::WebSearchProviderConfig::default(),
    )
}

fn stream_turn_with_mcp(
    plan: TurnPlan,
    attempts: Vec<LiveAttempt>,
    mcp_tools: Vec<ToolDefinition>,
    mcp_tool_servers: HashMap<String, String>,
    request_id: String,
    conversation_id: String,
    cancellation_rx: futures::channel::oneshot::Receiver<()>,
    web_search_config: ownterm_provider::WebSearchProviderConfig,
) -> ResponseStream {
    let TurnPlan {
        task_id,
        opening_actions,
        messages,
        routing_prompt: _,
    } = plan;
    let message_id = Uuid::new_v4().to_string();
    let mut tools = ownterm_tools_with_web_search(&web_search_config);
    tools.extend(mcp_tools);

    let output = async_stream::stream! {
        yield Ok(ResponseEvent {
            r#type: Some(response_event::Type::Init(StreamInit {
                request_id: request_id.clone(),
                conversation_id,
                run_id: String::new(),
            })),
        });
        if !opening_actions.is_empty() {
            yield Ok(ResponseEvent {
                r#type: Some(response_event::Type::ClientActions(
                    response_event::ClientActions {
                        actions: opening_actions,
                    },
                )),
            });
        }

        let client = http_client::Client::new_external();
        let mut started_message = false;
        let mut pending_tool_calls: Vec<PendingToolCall> = Vec::new();
        let mut finish_reason: Option<String>;
        let mut attempt_at = 0usize;
        let mut send_tools = true;

        'attempts: loop {
            let spec = &attempts[attempt_at];
            pending_tool_calls.clear();
            finish_reason = None;
            let active_tools = if send_tools {
                tools.as_slice()
            } else {
                &[]
            };
            let request_body = build_protocol_request_body(
                spec.protocol,
                &spec.model,
                &messages,
                active_tools,
            );
            let mut builder = client.post(spec.endpoint.clone()).json(&request_body);
            for (header_name, header_value) in ownterm_provider::request_headers_for(
                &spec.provider_id,
                spec.protocol,
                &spec.endpoint,
                spec.api_key.as_deref(),
            ) {
                builder = builder.header(header_name, header_value);
            }
            let mut events = builder.eventsource();
            let mut committed = false;
            let mut anthropic_state = AnthropicStreamState::default();
            let mut responses_state = OpenAiResponsesStreamState::default();

            loop {
                let Some(event) = next_or_idle(&mut events, STREAM_IDLE_TIMEOUT).await else {
                    if !committed && attempt_at + 1 < attempts.len() {
                        attempt_at += 1;
                        send_tools = true;
                        continue 'attempts;
                    }
                    yield Err(Arc::new(AIApiError::Other(anyhow!(
                        "The model endpoint sent nothing for {} seconds",
                        STREAM_IDLE_TIMEOUT.as_secs()
                    ))));
                    return;
                };
                let Some(event) = event else {
                    break;
                };
                match event {
                    Ok(reqwest_eventsource::Event::Open) => {}
                    Ok(reqwest_eventsource::Event::Message(message)) => {
                        let data = message.data.trim();
                        if data.is_empty() {
                            continue;
                        }
                        if data == "[DONE]" {
                            break;
                        }
                        if matches!(
                            (spec.protocol, message.event.as_str()),
                            (ownterm_provider::ApiProtocol::AnthropicMessages, "message_stop")
                                | (
                                    ownterm_provider::ApiProtocol::OpenAiResponses,
                                    "response.completed" | "response.incomplete"
                                )
                        ) {
                            break;
                        }
                        let parsed_result = match spec.protocol {
                            ownterm_provider::ApiProtocol::OpenAiChatCompletions => {
                                parse_streaming_chunk(data)
                            }
                            ownterm_provider::ApiProtocol::AnthropicMessages => {
                                parse_anthropic_sse_event(&message.event, data, &mut anthropic_state)
                            }
                            ownterm_provider::ApiProtocol::OpenAiResponses => {
                                parse_openai_responses_sse_event(
                                    &message.event,
                                    data,
                                    &mut responses_state,
                                )
                            }
                        };
                        match parsed_result {
                            Ok(Some(parsed)) => {
                                if let Some(reason) = parsed.finish_reason {
                                    finish_reason = Some(reason);
                                }
                                if parsed.text.is_none() && parsed.tool_calls.is_none() {
                                    continue;
                                }
                                if !committed && spec.announce {
                                    ownterm_provider::record_last_choice(&spec.reason);
                                    yield Ok(client_action_event(text_action(
                                        &mut started_message,
                                        &task_id,
                                        &request_id,
                                        &message_id,
                                        format!("{}\n", spec.reason),
                                    )));
                                }
                                committed = true;
                                if let Some(text) = parsed.text {
                                    yield Ok(client_action_event(text_action(
                                        &mut started_message,
                                        &task_id,
                                        &request_id,
                                        &message_id,
                                        text,
                                    )));
                                }
                                for delta in parsed.tool_calls.into_iter().flatten() {
                                    merge_tool_call_delta(&mut pending_tool_calls, delta);
                                }
                            }
                            Ok(None) => {}
                            Err(error) => {
                                if !committed && attempt_at + 1 < attempts.len() {
                                    attempt_at += 1;
                                    send_tools = true;
                                    continue 'attempts;
                                }
                                yield Err(Arc::new(AIApiError::Other(anyhow!(
                                    sanitize_error_message(
                                        format!("{error:#}"),
                                        spec.api_key.as_deref(),
                                    )
                                ))));
                                return;
                            }
                        }
                    }
                    Err(error) => {
                        // A model without tool support rejects any request that lists tools;
                        // the same model can still answer in plain text.
                        if !committed
                            && send_tools
                            && matches!(
                                &error,
                                reqwest_eventsource::Error::InvalidStatusCode(status, _)
                                    if matches!(status.as_u16(), 400 | 422)
                            )
                        {
                            send_tools = false;
                            continue 'attempts;
                        }
                        if !committed
                            && attempt_at + 1 < attempts.len()
                            && ownterm_provider::should_fallback(failure_kind(&error))
                        {
                            attempt_at += 1;
                            send_tools = true;
                            continue 'attempts;
                        }
                        let api_error =
                            AIApiError::from_stream_error("OwnTermModelProvider", error).await;
                        let sanitized = match api_error {
                            AIApiError::ErrorStatus(status, body) => AIApiError::ErrorStatus(
                                status,
                                sanitize_error_message(body, spec.api_key.as_deref()),
                            ),
                            AIApiError::Other(err) => AIApiError::Other(anyhow!(
                                sanitize_error_message(format!("{err:#}"), spec.api_key.as_deref())
                            )),
                            other => other,
                        };
                        yield Err(Arc::new(sanitized));
                        return;
                    }
                }
            }
            if !committed && attempt_at + 1 < attempts.len() {
                attempt_at += 1;
                send_tools = true;
                continue 'attempts;
            }
            break;
        }

        let (tool_messages, notices) = finished_tool_calls_with_mcp(
            pending_tool_calls,
            finish_reason.as_deref(),
            &task_id,
            &request_id,
            &mcp_tool_servers,
            &web_search_config,
        );
        if !notices.is_empty() {
            let separator = if started_message { "\n\n" } else { "" };
            yield Ok(client_action_event(text_action(
                &mut started_message,
                &task_id,
                &request_id,
                &message_id,
                format!("{separator}{}", notices.join("\n")),
            )));
        }
        if !tool_messages.is_empty() {
            yield Ok(client_action_event(add_messages_action(&task_id, tool_messages)));
        }

        yield Ok(ResponseEvent {
            r#type: Some(response_event::Type::Finished(StreamFinished {
                reason: Some(stream_finished::Reason::Done(stream_finished::Done {})),
                ..Default::default()
            })),
        });
    };

    Box::pin(output.take_until(cancellation_rx))
}

#[cfg(test)]
fn finished_tool_calls(
    pending: Vec<PendingToolCall>,
    finish_reason: Option<&str>,
    task_id: &str,
    request_id: &str,
) -> (Vec<Message>, Vec<String>) {
    finished_tool_calls_with_mcp(
        pending,
        finish_reason,
        task_id,
        request_id,
        &HashMap::new(),
        &Default::default(),
    )
}

/// Turns the tool calls a finished stream collected into task messages. A call that cannot be
/// run safely is dropped and explained in a notice instead.
fn finished_tool_calls_with_mcp(
    pending: Vec<PendingToolCall>,
    finish_reason: Option<&str>,
    task_id: &str,
    request_id: &str,
    mcp_tool_servers: &HashMap<String, String>,
    web_search_config: &ownterm_provider::WebSearchProviderConfig,
) -> (Vec<Message>, Vec<String>) {
    let mut messages = Vec::new();
    let mut notices = Vec::new();
    let pending: Vec<_> = pending
        .into_iter()
        .filter(|call| !call.name.is_empty() || !call.arguments.is_empty())
        .collect();
    if finish_reason == Some("length") && !pending.is_empty() {
        // The arguments of a call cut off by the output limit are incomplete.
        notices.push(
            "The model's reply hit its output limit before a tool call was complete, so the call was not run."
                .to_owned(),
        );
        return (messages, notices);
    }
    for call in pending {
        match local_tool_call_with_mcp(
            &call.name,
            &call.arguments,
            mcp_tool_servers,
            &web_search_config,
        ) {
            Ok(tool) => {
                let tool_call_id = if call.id.is_empty() {
                    Uuid::new_v4().to_string()
                } else {
                    call.id
                };
                messages.push(new_message(
                    task_id,
                    request_id,
                    Uuid::new_v4().to_string(),
                    MessageKind::ToolCall(ToolCall {
                        tool_call_id,
                        tool: Some(tool),
                    }),
                ));
            }
            Err(notice) => notices.push(notice),
        }
    }
    (messages, notices)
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

    fn from_exact_custom_endpoint(params: &RequestParams) -> Option<Self> {
        let selected_model = params.model.to_string();
        let providers = params.custom_model_providers.as_ref()?;
        providers.providers.iter().find_map(|provider| {
            let model = provider
                .models
                .iter()
                .find(|model| model.config_key == selected_model)?;
            let protocol = Self::protocol_from_proto(provider.schema);
            Some(Self {
                provider_id: Self::provider_id_for_protocol(protocol),
                protocol,
                endpoint: ownterm_provider::endpoint_url_for_protocol(&provider.base_url, protocol)
                    .ok()?,
                model: model.slug.clone(),
                api_key: (!provider.api_key.trim().is_empty()).then(|| provider.api_key.clone()),
            })
        })
    }

    fn from_custom_endpoint(params: &RequestParams) -> Option<Self> {
        Self::from_exact_custom_endpoint(params).or_else(|| {
            let providers = params.custom_model_providers.as_ref()?;
            providers.providers.iter().find_map(|provider| {
                let model = provider.models.first()?;
                let protocol = Self::protocol_from_proto(provider.schema);
                Some(Self {
                    provider_id: Self::provider_id_for_protocol(protocol),
                    protocol,
                    endpoint: ownterm_provider::endpoint_url_for_protocol(
                        &provider.base_url,
                        protocol,
                    )
                    .ok()?,
                    model: model.slug.clone(),
                    api_key: (!provider.api_key.trim().is_empty())
                        .then(|| provider.api_key.clone()),
                })
            })
        })
    }
}

fn ownterm_tools() -> Vec<ToolDefinition> {
    ownterm_provider::local_agent_tool_specs()
        .into_iter()
        .map(|spec| ToolDefinition {
            r#type: "function",
            function: FunctionDefinition {
                name: spec.name.to_owned(),
                description: spec.description.to_owned(),
                parameters: spec.parameters,
            },
        })
        .collect()
}

fn ownterm_tools_with_web_search(
    config: &ownterm_provider::WebSearchProviderConfig,
) -> Vec<ToolDefinition> {
    let specs = if config.enabled && !config.api_url.is_empty() {
        ownterm_provider::local_agent_tool_specs_with_web_search()
    } else {
        ownterm_provider::local_agent_tool_specs()
    };
    specs
        .into_iter()
        .map(|spec| ToolDefinition {
            r#type: "function",
            function: FunctionDefinition {
                name: spec.name.to_owned(),
                description: spec.description.to_owned(),
                parameters: spec.parameters,
            },
        })
        .collect()
}

fn mcp_tool_definitions_with_servers(
    mcp_context: Option<&MCPContext>,
) -> (Vec<ToolDefinition>, HashMap<String, String>) {
    let Some(context) = mcp_context else {
        return (Vec::new(), HashMap::new());
    };
    let builtin_names: HashSet<&str> = ownterm_provider::local_agent_tool_specs()
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    let mut servers = HashMap::new();
    let mut definitions = Vec::new();
    #[allow(deprecated)]
    let raw_tools: Vec<(String, &rmcp::model::Tool)> = if context.servers.is_empty() {
        context
            .tools
            .iter()
            .map(|tool| (String::new(), tool))
            .collect()
    } else {
        context
            .servers
            .iter()
            .flat_map(|server| {
                server
                    .tools
                    .iter()
                    .map(move |tool| (server.id.clone(), tool))
            })
            .collect()
    };
    for (server_id, tool) in raw_tools {
        let name = tool.name.trim();
        if name.is_empty() || builtin_names.contains(name) || servers.contains_key(name) {
            continue;
        }
        servers.insert(name.to_owned(), server_id);
        let mut schema = tool.input_schema.as_ref().clone();
        schema
            .entry("type".to_owned())
            .or_insert_with(|| serde_json::Value::String("object".to_owned()));
        definitions.push(ToolDefinition {
            r#type: "function",
            function: FunctionDefinition {
                name: name.to_owned(),
                description: tool.description.as_deref().unwrap_or("").to_owned(),
                parameters: serde_json::Value::Object(schema),
            },
        });
    }
    (definitions, servers)
}

const DEFAULT_SYSTEM_PROMPT: &str = "You are OwnTerm, an open-source, local-first terminal assistant. You assist with coding, debugging, and terminal operations. Use the tools on this machine: run_shell_command, read_files, grep, file_glob, and apply_file_diffs. Search with grep or file_glob. Change a file with apply_file_diffs instead of printing a patch.";

fn read_rules(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let content = content.trim();
    (!content.is_empty()).then(|| content.to_owned())
}

/// Resolves the base instructions: `OWNTERM_SYSTEM_PROMPT`, then `.ownterm/rules.md` in the
/// session's working directory, then `~/.ownterm/rules.md`, then the built-in prompt.
fn resolve_base_prompt(working_directory: Option<&str>) -> String {
    if let Ok(env_prompt) = std::env::var("OWNTERM_SYSTEM_PROMPT")
        && !env_prompt.trim().is_empty()
    {
        return env_prompt.trim().to_owned();
    }
    let project_rules = working_directory
        .filter(|directory| !directory.is_empty())
        .map(|directory| Path::new(directory).join(".ownterm/rules.md"))
        .unwrap_or_else(|| PathBuf::from(".ownterm/rules.md"));
    read_rules(&project_rules)
        .or_else(|| read_rules(&dirs::home_dir()?.join(".ownterm").join("rules.md")))
        .unwrap_or_else(|| DEFAULT_SYSTEM_PROMPT.to_owned())
}

/// Builds the system message from the base instructions plus the session facts and project rule
/// files in the conversation's latest context.
fn system_prompt(context: Option<&InputContext>) -> String {
    let working_directory = context
        .and_then(|context| context.directory.as_ref())
        .map(|directory| directory.pwd.as_str());
    let mut prompt = resolve_base_prompt(working_directory);
    let Some(context) = context else {
        return prompt;
    };

    let mut facts = Vec::new();
    if let Some(directory) = working_directory.filter(|directory| !directory.is_empty()) {
        facts.push(format!("Working directory: {directory}"));
    }
    if let Some(os) = &context.operating_system {
        let os = format!("{} {}", os.platform, os.distribution);
        if !os.trim().is_empty() {
            facts.push(format!("Operating system: {}", os.trim()));
        }
    }
    if let Some(shell) = &context.shell {
        let shell = format!("{} {}", shell.name, shell.version);
        if !shell.trim().is_empty() {
            facts.push(format!("Shell: {}", shell.trim()));
        }
    }
    if !facts.is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(&facts.join("\n"));
    }
    for rule_file in context
        .project_rules
        .iter()
        .flat_map(|rules| &rules.active_rule_files)
    {
        if rule_file.content.trim().is_empty() {
            continue;
        }
        prompt.push_str(&format!(
            "\n\nProject rules from {}:\n{}",
            rule_file.file_path,
            truncate_middle(rule_file.content.trim(), MAX_ATTACHMENT_CHARS)
        ));
    }
    prompt
}

/// Keeps the start and end of `text` when it is longer than `max_chars`.
fn truncate_middle(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_owned();
    }
    let head_len = max_chars * 2 / 3;
    let tail_len = max_chars - head_len;
    let head: String = text.chars().take(head_len).collect();
    let tail: String = text.chars().skip(total - tail_len).collect();
    format!(
        "{head}\n[... {} characters omitted ...]\n{tail}",
        total - max_chars
    )
}

#[cfg(test)]
fn chat_completions_url(base_url: &str) -> anyhow::Result<Url> {
    ownterm_provider::chat_completions_url(base_url)
}

fn extract_delta_text(delta: &ChatDelta) -> Option<String> {
    if let Some(content) = &delta.content {
        match content {
            serde_json::Value::String(text) if !text.is_empty() => return Some(text.clone()),
            serde_json::Value::Array(parts) => {
                let combined: String = parts
                    .iter()
                    .filter_map(|part| part.get("text").and_then(|value| value.as_str()))
                    .collect();
                if !combined.is_empty() {
                    return Some(combined);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_streaming_chunk(data: &str) -> anyhow::Result<Option<ParsedChunk>> {
    if data.trim().is_empty() {
        return Ok(None);
    }
    let chunk: ChatCompletionsChunk =
        serde_json::from_str(data).context("invalid OpenAI-compatible streaming response")?;
    if let Some(err) = chunk.error {
        return Err(anyhow!("{err}", err = err.message));
    }
    let choice = match chunk.choices.into_iter().next() {
        Some(choice) => choice,
        None => return Ok(None),
    };
    let text = extract_delta_text(&choice.delta);
    let _has_reasoning = choice
        .delta
        .reasoning_content
        .as_deref()
        .is_some_and(|s| !s.is_empty())
        || choice
            .delta
            .reasoning
            .as_deref()
            .is_some_and(|s| !s.is_empty());
    let tool_calls = choice.delta.tool_calls.filter(|t| !t.is_empty());
    let finish_reason = choice.finish_reason.filter(|reason| !reason.is_empty());
    if text.is_none() && tool_calls.is_none() && finish_reason.is_none() {
        return Ok(None);
    }
    Ok(Some(ParsedChunk {
        text,
        tool_calls,
        finish_reason,
    }))
}

fn build_protocol_request_body(
    protocol: ownterm_provider::ApiProtocol,
    model: &str,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
) -> serde_json::Value {
    match protocol {
        ownterm_provider::ApiProtocol::OpenAiChatCompletions => {
            serde_json::to_value(ChatCompletionsRequest {
                model: model.to_owned(),
                messages: messages.to_vec(),
                tools: tools.to_vec(),
                tool_choice: None,
                stream: true,
            })
            .expect("ChatCompletionsRequest serializes")
        }
        ownterm_provider::ApiProtocol::AnthropicMessages => {
            build_anthropic_messages_request(model, messages, tools)
        }
        ownterm_provider::ApiProtocol::OpenAiResponses => {
            build_openai_responses_request(model, messages, tools)
        }
    }
}

/// Converts internal chat history into an Anthropic Messages API request body with top-level
/// `system`, strict `user`/`assistant` alternation, and native `tool_use` / `tool_result` blocks.
fn build_anthropic_messages_request(
    model: &str,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
) -> serde_json::Value {
    let mut system_parts = Vec::new();
    let mut anthropic_messages: Vec<(String, Vec<serde_json::Value>)> = Vec::new();

    let push_blocks = |target: &mut Vec<(String, Vec<serde_json::Value>)>,
                       role: &str,
                       mut blocks: Vec<serde_json::Value>| {
        if blocks.is_empty() {
            return;
        }
        if let Some((last_role, last_blocks)) = target.last_mut()
            && last_role == role
        {
            last_blocks.append(&mut blocks);
            return;
        }
        target.push((role.to_owned(), blocks));
    };

    for message in messages {
        match message.role.as_str() {
            "system" => {
                if let Some(content) = message.content.as_deref()
                    && !content.trim().is_empty()
                {
                    system_parts.push(content.trim().to_owned());
                }
            }
            "user" => {
                if let Some(content) = message.content.as_deref()
                    && !content.is_empty()
                {
                    push_blocks(
                        &mut anthropic_messages,
                        "user",
                        vec![serde_json::json!({ "type": "text", "text": content })],
                    );
                }
            }
            "assistant" => {
                let mut blocks = Vec::new();
                if let Some(content) = message.content.as_deref()
                    && !content.trim().is_empty()
                {
                    blocks.push(serde_json::json!({ "type": "text", "text": content }));
                }
                for call in message.tool_calls.iter().flatten() {
                    let input = serde_json::from_str::<serde_json::Value>(&call.function.arguments)
                        .ok()
                        .filter(|value| value.is_object())
                        .unwrap_or_else(|| serde_json::json!({}));
                    blocks.push(serde_json::json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.function.name,
                        "input": input,
                    }));
                }
                push_blocks(&mut anthropic_messages, "assistant", blocks);
            }
            "tool" => {
                if let Some(tool_use_id) = message.tool_call_id.as_deref() {
                    let content = message.content.as_deref().unwrap_or("");
                    push_blocks(
                        &mut anthropic_messages,
                        "user",
                        vec![serde_json::json!({
                            "type": "tool_result",
                            "tool_use_id": tool_use_id,
                            "content": content,
                        })],
                    );
                }
            }
            _ => {}
        }
    }

    let formatted_messages: Vec<serde_json::Value> = anthropic_messages
        .into_iter()
        .map(|(role, content)| serde_json::json!({ "role": role, "content": content }))
        .collect();

    let mut body = serde_json::Map::new();
    body.insert(
        "model".to_owned(),
        serde_json::Value::String(model.to_owned()),
    );
    body.insert(
        "max_tokens".to_owned(),
        serde_json::Value::Number(ANTHROPIC_DEFAULT_MAX_TOKENS.into()),
    );
    if !system_parts.is_empty() {
        body.insert(
            "system".to_owned(),
            serde_json::Value::String(system_parts.join("\n\n")),
        );
    }
    body.insert(
        "messages".to_owned(),
        serde_json::Value::Array(formatted_messages),
    );
    if !tools.is_empty() {
        let anthropic_tools: Vec<serde_json::Value> = tools
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "name": tool.function.name,
                    "description": tool.function.description,
                    "input_schema": tool.function.parameters,
                })
            })
            .collect();
        body.insert(
            "tools".to_owned(),
            serde_json::Value::Array(anthropic_tools),
        );
    }
    body.insert("stream".to_owned(), serde_json::Value::Bool(true));
    serde_json::Value::Object(body)
}

#[derive(Default)]
struct AnthropicStreamState {
    tool_indices_by_block: HashMap<usize, usize>,
    next_tool_index: usize,
}

fn parse_anthropic_sse_event(
    event_name: &str,
    data: &str,
    state: &mut AnthropicStreamState,
) -> anyhow::Result<Option<ParsedChunk>> {
    let payload: serde_json::Value =
        serde_json::from_str(data).context("invalid Anthropic streaming response")?;
    let event_type = payload
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or(event_name);

    match event_type {
        "error" => {
            let message = payload
                .get("error")
                .and_then(|err| err.get("message"))
                .and_then(|msg| msg.as_str())
                .or_else(|| payload.get("message").and_then(|msg| msg.as_str()))
                .unwrap_or("Anthropic API stream error");
            Err(anyhow!("{message}"))
        }
        "content_block_start" => {
            let block_index = payload
                .get("index")
                .and_then(|value| value.as_u64())
                .unwrap_or(0) as usize;
            let Some(block) = payload.get("content_block") else {
                return Ok(None);
            };
            match block.get("type").and_then(|value| value.as_str()) {
                Some("tool_use") => {
                    let tool_index = state.next_tool_index;
                    state.next_tool_index += 1;
                    state.tool_indices_by_block.insert(block_index, tool_index);
                    let id = block
                        .get("id")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned);
                    let name = block
                        .get("name")
                        .and_then(|value| value.as_str())
                        .map(str::to_owned);
                    Ok(Some(ParsedChunk {
                        text: None,
                        tool_calls: Some(vec![ChatDeltaToolCall {
                            index: Some(tool_index),
                            id,
                            r#type: Some("function".to_owned()),
                            function: Some(ChatDeltaFunction {
                                name,
                                arguments: None,
                            }),
                        }]),
                        finish_reason: None,
                    }))
                }
                Some("text") => {
                    let initial = block
                        .get("text")
                        .and_then(|value| value.as_str())
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned);
                    Ok(initial.map(|text| ParsedChunk {
                        text: Some(text),
                        tool_calls: None,
                        finish_reason: None,
                    }))
                }
                _ => Ok(None),
            }
        }
        "content_block_delta" => {
            let block_index = payload
                .get("index")
                .and_then(|value| value.as_u64())
                .unwrap_or(0) as usize;
            let Some(delta) = payload.get("delta") else {
                return Ok(None);
            };
            match delta.get("type").and_then(|value| value.as_str()) {
                Some("text_delta") => {
                    let text = delta
                        .get("text")
                        .and_then(|value| value.as_str())
                        .filter(|text| !text.is_empty())
                        .map(str::to_owned);
                    Ok(text.map(|text| ParsedChunk {
                        text: Some(text),
                        tool_calls: None,
                        finish_reason: None,
                    }))
                }
                Some("input_json_delta") => {
                    let partial = delta
                        .get("partial_json")
                        .and_then(|value| value.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let Some(partial) = partial else {
                        return Ok(None);
                    };
                    let tool_index = state
                        .tool_indices_by_block
                        .get(&block_index)
                        .copied()
                        .unwrap_or_else(|| state.next_tool_index.saturating_sub(1));
                    Ok(Some(ParsedChunk {
                        text: None,
                        tool_calls: Some(vec![ChatDeltaToolCall {
                            index: Some(tool_index),
                            id: None,
                            r#type: None,
                            function: Some(ChatDeltaFunction {
                                name: None,
                                arguments: Some(partial),
                            }),
                        }]),
                        finish_reason: None,
                    }))
                }
                _ => Ok(None),
            }
        }
        "message_delta" => {
            let stop_reason = payload
                .get("delta")
                .and_then(|delta| delta.get("stop_reason"))
                .and_then(|value| value.as_str())
                .filter(|value| !value.is_empty())
                .map(|reason| {
                    if reason == "max_tokens" {
                        "length".to_owned()
                    } else {
                        reason.to_owned()
                    }
                });
            Ok(stop_reason.map(|reason| ParsedChunk {
                text: None,
                tool_calls: None,
                finish_reason: Some(reason),
            }))
        }
        _ => Ok(None),
    }
}

/// Converts internal chat history into an OpenAI Responses API request body.
fn build_openai_responses_request(
    model: &str,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
) -> serde_json::Value {
    let mut instructions = Vec::new();
    let mut input_items = Vec::new();

    for message in messages {
        match message.role.as_str() {
            "system" => {
                if let Some(content) = message.content.as_deref()
                    && !content.trim().is_empty()
                {
                    instructions.push(content.trim().to_owned());
                }
            }
            "user" => {
                if let Some(content) = message.content.as_deref()
                    && !content.is_empty()
                {
                    input_items.push(serde_json::json!({
                        "role": "user",
                        "content": content,
                    }));
                }
            }
            "assistant" => {
                if let Some(content) = message.content.as_deref()
                    && !content.trim().is_empty()
                {
                    input_items.push(serde_json::json!({
                        "role": "assistant",
                        "content": content,
                    }));
                }
                for call in message.tool_calls.iter().flatten() {
                    input_items.push(serde_json::json!({
                        "type": "function_call",
                        "call_id": call.id,
                        "name": call.function.name,
                        "arguments": call.function.arguments,
                    }));
                }
            }
            "tool" => {
                if let Some(call_id) = message.tool_call_id.as_deref() {
                    input_items.push(serde_json::json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": message.content.as_deref().unwrap_or(""),
                    }));
                }
            }
            _ => {}
        }
    }

    let mut body = serde_json::Map::new();
    body.insert(
        "model".to_owned(),
        serde_json::Value::String(model.to_owned()),
    );
    if !instructions.is_empty() {
        body.insert(
            "instructions".to_owned(),
            serde_json::Value::String(instructions.join("\n\n")),
        );
    }
    body.insert("input".to_owned(), serde_json::Value::Array(input_items));
    if !tools.is_empty() {
        let response_tools: Vec<serde_json::Value> = tools
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "type": "function",
                    "name": tool.function.name,
                    "description": tool.function.description,
                    "parameters": tool.function.parameters,
                })
            })
            .collect();
        body.insert("tools".to_owned(), serde_json::Value::Array(response_tools));
    }
    body.insert("stream".to_owned(), serde_json::Value::Bool(true));
    serde_json::Value::Object(body)
}

#[derive(Default)]
struct OpenAiResponsesStreamState {
    tool_indices_by_item_id: HashMap<String, usize>,
    streamed_args_by_item_id: HashSet<String>,
    next_tool_index: usize,
}

fn parse_openai_responses_sse_event(
    event_name: &str,
    data: &str,
    state: &mut OpenAiResponsesStreamState,
) -> anyhow::Result<Option<ParsedChunk>> {
    let payload: serde_json::Value =
        serde_json::from_str(data).context("invalid OpenAI Responses streaming response")?;
    let event_type = payload
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or(event_name);

    match event_type {
        "error" | "response.failed" => {
            let message = payload
                .get("error")
                .and_then(|err| err.get("message"))
                .and_then(|msg| msg.as_str())
                .or_else(|| {
                    payload
                        .get("response")
                        .and_then(|resp| resp.get("error"))
                        .and_then(|err| err.get("message"))
                        .and_then(|msg| msg.as_str())
                })
                .or_else(|| payload.get("message").and_then(|msg| msg.as_str()))
                .unwrap_or("OpenAI Responses stream error");
            Err(anyhow!("{message}"))
        }
        "response.output_text.delta" => {
            let delta = payload
                .get("delta")
                .and_then(|value| value.as_str())
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
            Ok(delta.map(|text| ParsedChunk {
                text: Some(text),
                tool_calls: None,
                finish_reason: None,
            }))
        }
        "response.output_item.added" => {
            let Some(item) = payload.get("item") else {
                return Ok(None);
            };
            if item.get("type").and_then(|value| value.as_str()) != Some("function_call") {
                return Ok(None);
            }
            let item_id = item
                .get("id")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_owned();
            let call_id = item
                .get("call_id")
                .or_else(|| item.get("id"))
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            let name = item
                .get("name")
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            let tool_index = state.next_tool_index;
            state.next_tool_index += 1;
            if !item_id.is_empty() {
                state.tool_indices_by_item_id.insert(item_id, tool_index);
            }
            Ok(Some(ParsedChunk {
                text: None,
                tool_calls: Some(vec![ChatDeltaToolCall {
                    index: Some(tool_index),
                    id: call_id,
                    r#type: Some("function".to_owned()),
                    function: Some(ChatDeltaFunction {
                        name,
                        arguments: None,
                    }),
                }]),
                finish_reason: None,
            }))
        }
        "response.function_call_arguments.delta" => {
            let delta = payload
                .get("delta")
                .and_then(|value| value.as_str())
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
            let Some(delta) = delta else {
                return Ok(None);
            };
            let item_id = payload
                .get("item_id")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if !item_id.is_empty() {
                state.streamed_args_by_item_id.insert(item_id.to_owned());
            }
            let tool_index = state
                .tool_indices_by_item_id
                .get(item_id)
                .copied()
                .unwrap_or_else(|| state.next_tool_index.saturating_sub(1));
            Ok(Some(ParsedChunk {
                text: None,
                tool_calls: Some(vec![ChatDeltaToolCall {
                    index: Some(tool_index),
                    id: None,
                    r#type: None,
                    function: Some(ChatDeltaFunction {
                        name: None,
                        arguments: Some(delta),
                    }),
                }]),
                finish_reason: None,
            }))
        }
        "response.function_call_arguments.done" => {
            let item_id = payload
                .get("item_id")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if !item_id.is_empty() && state.streamed_args_by_item_id.contains(item_id) {
                return Ok(None);
            }
            let arguments = payload
                .get("arguments")
                .and_then(|value| value.as_str())
                .filter(|text| !text.is_empty())
                .map(str::to_owned);
            let Some(arguments) = arguments else {
                return Ok(None);
            };
            let tool_index = state
                .tool_indices_by_item_id
                .get(item_id)
                .copied()
                .unwrap_or_else(|| state.next_tool_index.saturating_sub(1));
            Ok(Some(ParsedChunk {
                text: None,
                tool_calls: Some(vec![ChatDeltaToolCall {
                    index: Some(tool_index),
                    id: None,
                    r#type: None,
                    function: Some(ChatDeltaFunction {
                        name: None,
                        arguments: Some(arguments),
                    }),
                }]),
                finish_reason: None,
            }))
        }
        "response.incomplete" => Ok(Some(ParsedChunk {
            text: None,
            tool_calls: None,
            finish_reason: Some("length".to_owned()),
        })),
        "response.completed" => Ok(Some(ParsedChunk {
            text: None,
            tool_calls: None,
            finish_reason: Some("stop".to_owned()),
        })),
        _ => Ok(None),
    }
}

#[cfg(test)]
fn local_tool_call(name: &str, arguments_json: &str) -> Result<Tool, String> {
    local_tool_call_with_mcp(name, arguments_json, &HashMap::new(), &Default::default())
}

/// Executes a web search against the configured provider and returns formatted results.
///
/// Supports Brave Search API (GET with `X-Subscription-Token`) and Serper (POST with `api-key`).
/// Falls back to a Brave-compatible request when the URL contains "brave", and a Serper-compatible
/// request when it contains "serper" or "google", otherwise uses a Brave-compatible default.
fn run_web_search(api_url: &str, api_key: &str, query: &str) -> Result<String, String> {
    use reqwest::blocking::Client;

    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

    let encoded_query = url::form_urlencoded::byte_serialize(query.as_bytes());
    let encoded_query: String = encoded_query.collect();

    // Detect provider from URL and format the request accordingly.
    let url_lower = api_url.to_ascii_lowercase();
    let is_serper = url_lower.contains("serper")
        || url_lower.contains("google")
        || url_lower.contains("perplexity");
    let is_brave = url_lower.contains("brave");

    let request_url = if is_serper {
        // Serper API: POST /v1/search with JSON body and api-key header
        api_url.to_owned()
    } else {
        // Brave API (default): GET /res/v1/web/search?q=... with X-Subscription-Token header
        format!("{api_url}?q={encoded_query}&count=5")
    };

    let result = if is_serper {
        let body = serde_json::json!({
            "q": query,
            "num": 5,
        });
        let json_body = serde_json::to_string(&body)
            .map_err(|e| format!("Failed to serialize request: {e}"))?;

        let mut headers = reqwest::header::HeaderMap::new();
        if let Ok(val) = reqwest::header::HeaderValue::from_str(api_key) {
            headers.insert("X-Api-Key", val);
        }

        client
            .post(&request_url)
            .headers(headers)
            .body(json_body)
            .send()
            .map_err(|e| format!("Web search request failed: {e}"))
    } else {
        let mut headers = reqwest::header::HeaderMap::new();
        if let Ok(val) = reqwest::header::HeaderValue::from_str(api_key) {
            headers.insert("X-Subscription-Token", val);
        }

        client
            .get(&request_url)
            .headers(headers)
            .send()
            .map_err(|e| format!("Web search request failed: {e}"))
    }?;

    let status = result.status();
    let body = result
        .text()
        .map_err(|e| format!("Failed to read response body: {e}"))?;

    if !status.is_success() {
        return Err(format!("Web search API returned {status}: {body}"));
    }

    // Parse and format results.
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("Failed to parse search results: {e}"))?;

    let results = format_search_results(&json, is_brave || !is_serper);
    Ok(results)
}

fn format_search_results(json: &serde_json::Value, is_brave: bool) -> String {
    let mut results = Vec::new();

    if is_brave {
        // Brave Search API response format
        if let Some(web) = json.get("web") {
            if let Some(results_arr) = web.get("results").and_then(|r| r.as_array()) {
                for item in results_arr.iter().take(5) {
                    let title = item
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Untitled");
                    let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    let snippet = item
                        .get("snippet")
                        .or_else(|| item.get("description"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    results.push(format!("Title: {title}\nURL: {url}\nSnippet: {snippet}\n"));
                }
            }
        }
    } else {
        // Serper API response format
        if let Some(organic) = json.get("organic").and_then(|v| v.as_array()) {
            for item in organic.iter().take(5) {
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Untitled");
                let url = item.get("link").and_then(|v| v.as_str()).unwrap_or("");
                let snippet = item.get("snippet").and_then(|v| v.as_str()).unwrap_or("");
                results.push(format!("Title: {title}\nURL: {url}\nSnippet: {snippet}\n"));
            }
        }
    }

    if results.is_empty() {
        "No results found.".to_string()
    } else {
        results.join("\n---\n")
    }
}

/// Maps a model tool call to a client tool. The error is a notice for the user: a call with an
/// unknown name, malformed arguments, or nothing to do is never run.
fn local_tool_call_with_mcp(
    name: &str,
    arguments_json: &str,
    mcp_tool_servers: &HashMap<String, String>,
    web_search_config: &ownterm_provider::WebSearchProviderConfig,
) -> Result<Tool, String> {
    let arguments = arguments_json.trim();
    if (arguments.starts_with('{') || arguments.starts_with('['))
        && serde_json::from_str::<serde_json::Value>(arguments).is_err()
    {
        return Err(format!(
            "The model sent malformed arguments for `{name}`, so the call was not run."
        ));
    }
    if let Some(server_id) = mcp_tool_servers.get(name) {
        let parsed: serde_json::Value = if arguments.is_empty() {
            serde_json::Value::Object(serde_json::Map::new())
        } else {
            serde_json::from_str(arguments).map_err(|_| {
                format!("The model sent malformed arguments for `{name}`, so the call was not run.")
            })?
        };
        let prost_types::Value {
            kind: Some(prost_types::value::Kind::StructValue(args)),
        } = serde_json_to_prost(parsed).map_err(|_| {
            format!("The model sent unsupported arguments for `{name}`, so the call was not run.")
        })?
        else {
            return Err(format!(
                "The model sent non-object arguments for `{name}`, so the call was not run."
            ));
        };
        return Ok(Tool::CallMcpTool(CallMcpTool {
            name: name.to_owned(),
            args: Some(args),
            server_id: server_id.clone(),
            ..Default::default()
        }));
    }
    let Some(tool) = ownterm_provider::parse_local_agent_tool(name, arguments_json) else {
        return Err(format!(
            "The model called `{name}`, which is not a tool OwnTerm provides, so the call was not run."
        ));
    };
    let empty =
        || format!("The model called `{name}` without usable arguments, so the call was not run.");
    Ok(match tool {
        ownterm_provider::LocalAgentTool::Shell { command } => {
            if command.trim().is_empty() {
                return Err(empty());
            }
            Tool::RunShellCommand(RunShellCommand {
                command,
                ..Default::default()
            })
        }
        ownterm_provider::LocalAgentTool::ReadFiles { files } => {
            if files.is_empty() {
                return Err(empty());
            }
            Tool::ReadFiles(ReadFiles {
                files: files
                    .into_iter()
                    .map(|name| ReadFilesFile {
                        name,
                        line_ranges: Vec::new(),
                    })
                    .collect(),
            })
        }
        ownterm_provider::LocalAgentTool::Grep { queries, path } => {
            if queries.is_empty() {
                return Err(empty());
            }
            Tool::Grep(Grep { queries, path })
        }
        ownterm_provider::LocalAgentTool::Glob {
            patterns,
            search_dir,
        } => {
            if patterns.is_empty() {
                return Err(empty());
            }
            Tool::FileGlobV2(FileGlobV2 {
                patterns,
                search_dir,
                ..Default::default()
            })
        }
        ownterm_provider::LocalAgentTool::Edit {
            summary,
            replacements,
            new_files,
            deleted_files,
        } => {
            if replacements.is_empty() && new_files.is_empty() && deleted_files.is_empty() {
                return Err(empty());
            }
            Tool::ApplyFileDiffs(ApplyFileDiffs {
                summary,
                diffs: replacements
                    .into_iter()
                    .map(|edit| FileDiff {
                        file_path: edit.file_path,
                        search: edit.search,
                        replace: edit.replace,
                    })
                    .collect(),
                new_files: new_files
                    .into_iter()
                    .map(|file| NewFile {
                        file_path: file.file_path,
                        content: file.content,
                        allow_overwrite: false,
                    })
                    .collect(),
                deleted_files: deleted_files
                    .into_iter()
                    .map(|file_path| DeleteFile { file_path })
                    .collect(),
                ..Default::default()
            })
        }
        ownterm_provider::LocalAgentTool::WebSearch { query } => {
            if web_search_config.api_url.is_empty() {
                return Err(
                    "Web search is enabled but no provider URL is configured in the execution profile.".to_string(),
                );
            }
            let parsed_query = query.trim();
            if parsed_query.is_empty() {
                return Err("Web search query is empty.".to_string());
            }
            match run_web_search(
                &web_search_config.api_url,
                &web_search_config.api_key,
                parsed_query,
            ) {
                Ok(result) => Tool::RunShellCommand(RunShellCommand {
                    command: result,
                    ..Default::default()
                }),
                Err(err) => Tool::RunShellCommand(RunShellCommand {
                    command: format!("Web search failed: {err}"),
                    ..Default::default()
                }),
            }
        }
    })
}

impl ChatMessage {
    fn text(role: &str, content: String) -> Self {
        Self {
            role: role.to_owned(),
            content: Some(content),
            tool_calls: None,
            tool_call_id: None,
        }
    }

    fn tool_result(tool_call_id: String, content: String) -> Self {
        Self {
            role: "tool".to_owned(),
            content: Some(content),
            tool_calls: None,
            tool_call_id: Some(tool_call_id),
        }
    }
}

fn message_context(message: &Message) -> Option<&InputContext> {
    match message.message.as_ref()? {
        MessageKind::UserQuery(query) => query.context.as_ref(),
        MessageKind::ToolCallResult(result) => result.context.as_ref(),
        _ => None,
    }
}

/// Builds the chat history from task messages, in the shape `/chat/completions` accepts: the tool
/// calls of one reply share an assistant message, and each of them is answered by a tool message.
fn build_chat_messages(history: &[&Message]) -> Vec<ChatMessage> {
    let latest_context = history
        .iter()
        .rev()
        .find_map(|message| message_context(message));
    let mut messages = vec![ChatMessage::text("system", system_prompt(latest_context))];

    for message in history {
        match &message.message {
            Some(MessageKind::UserQuery(query)) => {
                let rendered = render_user_query(query);
                if !rendered.trim().is_empty() {
                    messages.push(ChatMessage::text("user", rendered));
                }
            }
            Some(MessageKind::AgentOutput(output)) => {
                let text = strip_auto_announcement(&output.text);
                if !text.trim().is_empty() {
                    messages.push(ChatMessage::text("assistant", text.to_owned()));
                }
            }
            Some(MessageKind::ToolCall(tool_call)) => {
                let (name, arguments) = tool_call_request(tool_call);
                let call = OpenAiToolCall {
                    id: tool_call.tool_call_id.clone(),
                    r#type: "function".to_owned(),
                    function: OpenAiFunctionCall { name, arguments },
                };
                match messages.last_mut() {
                    Some(last) if last.role == "assistant" => {
                        last.tool_calls.get_or_insert_default().push(call);
                    }
                    Some(_) | None => messages.push(ChatMessage {
                        role: "assistant".to_owned(),
                        content: None,
                        tool_calls: Some(vec![call]),
                        tool_call_id: None,
                    }),
                }
            }
            Some(MessageKind::ToolCallResult(result)) => {
                messages.push(ChatMessage::tool_result(
                    result.tool_call_id.clone(),
                    truncate_middle(&render_tool_result(result), MAX_TOOL_OUTPUT_CHARS),
                ));
            }
            _ => {}
        }
    }
    pair_tool_calls_with_results(messages)
}

fn max_history_chars() -> usize {
    std::env::var("OWNTERM_MAX_HISTORY_CHARS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_MAX_HISTORY_CHARS)
}

fn chat_message_chars(message: &ChatMessage) -> usize {
    let content = message.content.as_deref().map_or(0, str::len);
    let calls: usize = message
        .tool_calls
        .iter()
        .flatten()
        .map(|call| call.function.name.len() + call.function.arguments.len())
        .sum();
    content + calls
}

/// Drops the oldest turns (and, within a long single-turn tool loop, the oldest assistant + tool
/// step) until the history fits `max_chars`. A tool call is never separated from its result; the
/// system message, latest user message, and latest tool exchange stay.
fn fit_history(mut messages: Vec<ChatMessage>, max_chars: usize) -> Vec<ChatMessage> {
    let mut total: usize = messages.iter().map(chat_message_chars).sum();
    while total > max_chars {
        let turn_starts: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.role == "user")
            .map(|(index, _)| index)
            .collect();
        if let [first, second, ..] = turn_starts[..] {
            total -= messages
                .drain(first..second)
                .map(|message| chat_message_chars(&message))
                .sum::<usize>();
            continue;
        }
        let Some(&last_user) = turn_starts.last() else {
            break;
        };
        let assistant_steps: Vec<usize> = messages
            .iter()
            .enumerate()
            .skip(last_user + 1)
            .filter(|(_, message)| message.role == "assistant")
            .map(|(index, _)| index)
            .collect();
        let [first_step, second_step, ..] = assistant_steps[..] else {
            break;
        };
        total -= messages
            .drain(first_step..second_step)
            .map(|message| chat_message_chars(&message))
            .sum::<usize>();
    }
    messages
}

/// Strips OwnTerm's local Auto routing notice line before replaying assistant text to the model.
fn strip_auto_announcement(text: &str) -> &str {
    if let Some((first, rest)) = text.split_once('\n')
        && (first.starts_with("Auto: ")
            || first.starts_with("Auto fell back to ")
            || first.starts_with("Session pin: "))
    {
        return rest;
    }
    text
}

/// Reorders tool messages to follow the assistant message that made their calls, answers calls
/// that never got a result, and drops results with no call. Strict servers reject anything else.
fn pair_tool_calls_with_results(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut results: HashMap<String, VecDeque<String>> = HashMap::new();
    for message in &messages {
        if let (Some(id), Some(content)) = (&message.tool_call_id, &message.content) {
            results
                .entry(id.clone())
                .or_default()
                .push_back(content.clone());
        }
    }
    let mut paired = Vec::with_capacity(messages.len());
    for message in messages {
        if message.tool_call_id.is_some() {
            continue;
        }
        let call_ids: Vec<String> = message
            .tool_calls
            .iter()
            .flatten()
            .map(|call| call.id.clone())
            .collect();
        paired.push(message);
        for id in call_ids {
            let content = results
                .get_mut(&id)
                .and_then(VecDeque::pop_front)
                .unwrap_or_else(|| {
                    "No result: the call was cancelled before it finished.".to_owned()
                });
            paired.push(ChatMessage::tool_result(id, content));
        }
    }
    paired
}

fn render_user_query(query: &UserQuery) -> String {
    let Some(context) = &query.context else {
        return query.query.clone();
    };
    let mut attached = Vec::new();
    for selection in &context.selected_text {
        if !selection.text.trim().is_empty() {
            attached.push(format!(
                "Selected text:\n{}",
                truncate_middle(&selection.text, MAX_ATTACHMENT_CHARS)
            ));
        }
    }
    #[allow(deprecated)]
    let blocks = &context.executed_shell_commands;
    for command in blocks {
        attached.push(format!(
            "Terminal block:\n$ {}\n{}\n(exit code {})",
            command.command,
            truncate_middle(command.output.trim_end(), MAX_ATTACHMENT_CHARS),
            command.exit_code
        ));
    }
    for file in context
        .files
        .iter()
        .filter_map(|file| file.content.as_ref())
    {
        attached.push(format!(
            "File {}:\n{}",
            file.file_path,
            truncate_middle(&file.content, MAX_ATTACHMENT_CHARS)
        ));
    }
    if attached.is_empty() {
        return query.query.clone();
    }
    format!(
        "{}\n\nAttached context:\n\n{}",
        query.query,
        attached.join("\n\n")
    )
}

/// The function name and JSON arguments that reproduce a recorded tool call for the model.
fn tool_call_request(tool_call: &ToolCall) -> (String, String) {
    let (name, arguments) = match &tool_call.tool {
        Some(Tool::RunShellCommand(command)) => (
            "run_shell_command",
            serde_json::json!({ "command": command.command }),
        ),
        Some(Tool::ReadFiles(read)) => (
            "read_files",
            serde_json::json!({
                "files": read.files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(),
            }),
        ),
        Some(Tool::Grep(grep)) => (
            "grep",
            serde_json::json!({ "queries": grep.queries, "path": grep.path }),
        ),
        Some(Tool::FileGlobV2(glob)) => (
            "file_glob",
            serde_json::json!({ "patterns": glob.patterns, "search_dir": glob.search_dir }),
        ),
        Some(Tool::ApplyFileDiffs(diffs)) => (
            "apply_file_diffs",
            serde_json::json!({
                "summary": diffs.summary,
                "diffs": diffs.diffs.iter().map(|diff| serde_json::json!({
                    "file_path": diff.file_path,
                    "search": diff.search,
                    "replace": diff.replace,
                })).collect::<Vec<_>>(),
                "new_files": diffs.new_files.iter().map(|file| serde_json::json!({
                    "file_path": file.file_path,
                    "content": file.content,
                })).collect::<Vec<_>>(),
                "deleted_files": diffs
                    .deleted_files
                    .iter()
                    .map(|file| file.file_path.as_str())
                    .collect::<Vec<_>>(),
            }),
        ),
        Some(Tool::CallMcpTool(mcp)) => {
            let args = mcp
                .args
                .as_ref()
                .map(prost_struct_to_json)
                .unwrap_or_else(|| serde_json::json!({}));
            return (mcp.name.clone(), args.to_string());
        }
        // The local agent only issues the calls above; anything else comes from a conversation
        // recorded by another agent and is replayed without arguments.
        _ => ("unsupported_tool", serde_json::json!({})),
    };
    (name.to_owned(), arguments.to_string())
}

fn prost_value_to_json(value: &prost_types::Value) -> serde_json::Value {
    match &value.kind {
        None | Some(prost_types::value::Kind::NullValue(_)) => serde_json::Value::Null,
        Some(prost_types::value::Kind::NumberValue(n)) => serde_json::Number::from_f64(*n)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Some(prost_types::value::Kind::StringValue(s)) => serde_json::Value::String(s.clone()),
        Some(prost_types::value::Kind::BoolValue(b)) => serde_json::Value::Bool(*b),
        Some(prost_types::value::Kind::StructValue(s)) => prost_struct_to_json(s),
        Some(prost_types::value::Kind::ListValue(list)) => {
            serde_json::Value::Array(list.values.iter().map(prost_value_to_json).collect())
        }
    }
}

fn prost_struct_to_json(value: &prost_types::Struct) -> serde_json::Value {
    let map = value
        .fields
        .iter()
        .map(|(key, val)| (key.clone(), prost_value_to_json(val)))
        .collect();
    serde_json::Value::Object(map)
}

fn render_tool_result(result: &ToolCallResult) -> String {
    match &result.result {
        Some(ToolResult::RunShellCommand(result)) => render_shell_result(result),
        Some(ToolResult::ReadFiles(result)) => match &result.result {
            Some(read_files_result::Result::TextFilesSuccess(success)) => success
                .files
                .iter()
                .map(|file| format!("--- {}\n{}\n", file.file_path, file.content))
                .collect(),
            Some(read_files_result::Result::Error(error)) => {
                format!("Error reading files: {}", error.message)
            }
            _ => "The files were read, but their content is not text.".to_owned(),
        },
        Some(ToolResult::Grep(result)) => format_grep_result(result),
        Some(ToolResult::FileGlobV2(result)) => format_glob_result(result),
        Some(ToolResult::ApplyFileDiffs(result)) => format_diff_result(result),
        Some(ToolResult::CallMcpTool(result)) => format_mcp_result(result),
        Some(ToolResult::DeniedByHook(denied)) => {
            let reason = denied.reason.trim();
            if reason.is_empty() {
                "A local agent hook denied this tool call. Do not retry it unless asked.".to_owned()
            } else {
                format!("A local agent hook denied this tool call: {reason}")
            }
        }
        Some(ToolResult::Cancel(())) | None => {
            "The user cancelled this tool call. Do not retry it unless asked.".to_owned()
        }
        // Results of tools the local agent does not offer.
        Some(_) => "The tool finished, but its result cannot be shown to this model.".to_owned(),
    }
}

fn render_shell_result(result: &RunShellCommandResult) -> String {
    match &result.result {
        Some(run_shell_command_result::Result::CommandFinished(finished)) => {
            if finished.exit_code == 0 {
                finished.output.clone()
            } else {
                format!("(exit code: {})\n{}", finished.exit_code, finished.output)
            }
        }
        Some(run_shell_command_result::Result::LongRunningCommandSnapshot(snapshot)) => format!(
            "The command is still running. Output so far:\n{}",
            snapshot.output
        ),
        Some(run_shell_command_result::Result::PermissionDenied(_)) => {
            "The user did not allow this command to run.".to_owned()
        }
        Some(run_shell_command_result::Result::TerminalBusy(_)) => {
            "The terminal is busy with another command, so this one did not run.".to_owned()
        }
        None =>
        {
            #[allow(deprecated)]
            if result.exit_code == 0 {
                result.output.clone()
            } else {
                format!("(exit code: {})\n{}", result.exit_code, result.output)
            }
        }
    }
}

fn format_grep_result(result: &warp_multi_agent_api::GrepResult) -> String {
    match &result.result {
        Some(warp_multi_agent_api::grep_result::Result::Success(success)) => {
            if success.matched_files.is_empty() {
                return "No matches.".to_owned();
            }
            let mut out = String::new();
            for file in &success.matched_files {
                if file.matched_lines.is_empty() {
                    out.push_str(&file.file_path);
                    out.push('\n');
                    continue;
                }
                for line in &file.matched_lines {
                    out.push_str(&format!("{}:{}\n", file.file_path, line.line_number));
                }
            }
            out
        }
        Some(warp_multi_agent_api::grep_result::Result::Error(error)) => {
            format!("Grep error: {}", error.message)
        }
        None => "Grep finished.".to_owned(),
    }
}

fn format_glob_result(result: &warp_multi_agent_api::FileGlobV2Result) -> String {
    match &result.result {
        Some(warp_multi_agent_api::file_glob_v2_result::Result::Success(success)) => {
            if success.matched_files.is_empty() {
                "No files.".to_owned()
            } else {
                success
                    .matched_files
                    .iter()
                    .map(|file| file.file_path.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
        Some(warp_multi_agent_api::file_glob_v2_result::Result::Error(error)) => {
            format!("Glob error: {}", error.message)
        }
        None => "Glob finished.".to_owned(),
    }
}

fn format_diff_result(result: &warp_multi_agent_api::ApplyFileDiffsResult) -> String {
    match &result.result {
        Some(warp_multi_agent_api::apply_file_diffs_result::Result::Success(success)) => {
            let updated = success.updated_files_v2.len();
            let deleted = success.deleted_files.len();
            format!("Applied diffs. Updated {updated} file(s), deleted {deleted}.")
        }
        Some(warp_multi_agent_api::apply_file_diffs_result::Result::Error(error)) => {
            format!("Diff failed: {}", error.message)
        }
        None => "Diff finished.".to_owned(),
    }
}

fn format_mcp_result(result: &CallMcpToolResult) -> String {
    match &result.result {
        Some(call_mcp_tool_result::Result::Success(success)) => {
            let mut parts = Vec::new();
            for item in &success.results {
                match &item.result {
                    Some(call_mcp_tool_result::success::result::Result::Text(text)) => {
                        parts.push(text.text.clone());
                    }
                    Some(call_mcp_tool_result::success::result::Result::Image(image)) => {
                        parts.push(format!("[image: {}]", image.mime_type));
                    }
                    Some(call_mcp_tool_result::success::result::Result::Resource(resource)) => {
                        match &resource.content_type {
                            Some(mcp_resource_content::ContentType::Text(text)) => {
                                parts.push(text.content.clone());
                            }
                            Some(mcp_resource_content::ContentType::Binary(_)) => {
                                parts.push(format!("[binary resource: {}]", resource.uri));
                            }
                            None => {}
                        }
                    }
                    None => {}
                }
            }
            if parts.is_empty() {
                "MCP tool finished with no output.".to_owned()
            } else {
                parts.join("\n")
            }
        }
        Some(call_mcp_tool_result::Result::Error(error)) => {
            format!("MCP tool error: {}", error.message)
        }
        None => "MCP tool finished with no output.".to_owned(),
    }
}

fn sanitize_error_message(mut message: String, api_key: Option<&str>) -> String {
    if let Some(key) = api_key {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            message = message.replace(trimmed, "[REDACTED]");
        }
    }
    message
}

fn add_messages_action(task_id: &str, messages: Vec<Message>) -> ClientAction {
    ClientAction {
        action: Some(client_action::Action::AddMessagesToTask(
            AddMessagesToTask {
                task_id: task_id.to_owned(),
                messages,
            },
        )),
    }
}

/// Streams agent text: the first chunk adds the message and later chunks append to it.
fn text_action(
    started_message: &mut bool,
    task_id: &str,
    request_id: &str,
    message_id: &str,
    text: String,
) -> ClientAction {
    let message = new_message(
        task_id,
        request_id,
        message_id.to_owned(),
        MessageKind::AgentOutput(AgentOutput { text }),
    );
    if !*started_message {
        *started_message = true;
        return add_messages_action(task_id, vec![message]);
    }
    ClientAction {
        action: Some(client_action::Action::AppendToMessageContent(
            AppendToMessageContent {
                task_id: task_id.to_owned(),
                message: Some(message),
                mask: Some(FieldMask {
                    paths: vec![AGENT_OUTPUT_TEXT_PATH.to_owned()],
                }),
            },
        )),
    }
}

fn new_message(task_id: &str, request_id: &str, id: String, kind: MessageKind) -> Message {
    Message {
        id,
        task_id: task_id.to_owned(),
        request_id: request_id.to_owned(),
        timestamp: Some(prost_types::Timestamp::from(SystemTime::now())),
        message: Some(kind),
        ..Default::default()
    }
}

fn client_action_event(action: ClientAction) -> ResponseEvent {
    ResponseEvent {
        r#type: Some(response_event::Type::ClientActions(
            response_event::ClientActions {
                actions: vec![action],
            },
        )),
    }
}

#[cfg(test)]
#[path = "ownterm_openai_tests.rs"]
mod tests;
