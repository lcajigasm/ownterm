mod anthropic;
mod budget;
mod chat_completions;
mod complete;
mod history;
mod responses;
mod selection;
mod transport;
mod usage;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, anyhow};
use futures_util::StreamExt;
use prost_types::FieldMask;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;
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

use self::anthropic::{
    ANTHROPIC_DEFAULT_MAX_TOKENS, AnthropicStreamState, build_anthropic_messages_request,
    parse_anthropic_sse_event,
};
use self::chat_completions::{build_chat_completions_request, parse_streaming_chunk};
use self::responses::{
    OpenAiResponsesStreamState, build_openai_responses_request, parse_openai_responses_sse_event,
};
use super::convert_to::{convert_input, serde_json_to_prost};
use super::{ConvertToAPITypeError, RequestParams, ResponseStream};
use crate::ai::agent::{AIAgentInput, MCPContext};
use crate::ai::credential_redaction::CredentialRedactor;
use crate::server::server_api::AIApiError;
use crate::terminal::model::session::SessionType;

use self::history::{ContextPolicy, MCP_DATA_NOTICE, plan_with_context, redact_history};
#[cfg(test)]
use self::history::{
    TurnPlan, build_chat_messages, chat_message_chars, chat_messages_with_context,
    check_tool_limits, fit_history, fit_with_budget, format_mcp_result,
    pair_tool_calls_with_results, plain_query_kind, plan_turn, render_tool_result,
    strip_auto_announcement, tool_call_request, truncate_middle,
};
use self::selection::live_attempts;
#[cfg(test)]
use self::selection::{LiveAttempt, OpenAiCompatibleConfig, unified_stored_keys};
use self::transport::stream_turn_with_mcp;
#[cfg(test)]
use self::transport::{
    CHAT_ONLY_NOTICE, MAX_DIAGNOSTIC_BYTES, diagnostic_issue, guard_turn, merge_tool_call_delta,
    next_or_idle, safe_stream_text, stream_turn, tool_echoes_key,
};

const AGENT_OUTPUT_TEXT_PATH: &str = "agent_output.text";

const MAX_TURN_DURATION: Duration = Duration::from_secs(900);
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOOL_CALLS: usize = 64;
const MAX_IDENTICAL_CALLS: usize = 3;
const HISTORY_NOTICE: &str = "[OwnTerm trimmed earlier context to fit this model. Start a new conversation for a fresh context.]\n";

const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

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
    let exclusions = std::env::var_os("OWNTERM_EXCLUDE_CONTEXT").unwrap_or_default();
    let mut policy =
        ContextPolicy::parse(exclusions.to_str().context("Invalid context exclusions")?)?;
    if matches!(
        params.session_context.session_type(),
        Some(SessionType::Local)
    ) {
        policy.local_root = params
            .session_context
            .current_working_directory()
            .as_deref()
            .map(Path::new);
    }
    let mut plan = plan_with_context(&params.tasks, input, &request_id, &policy)?;
    let (mcp_tools, mcp_servers) = mcp_tool_definitions_with_servers(params.mcp_context.as_ref());
    let context_bytes = plan.context_bytes(&mcp_tools)?;
    plan.budget = budget::session_limit()
        .map_err(anyhow::Error::msg)?
        .map(|limit| budget::Policy {
            session: params.session_context.terminal_session_id,
            limit,
        });
    let attempts = live_attempts(&params, &plan.routing_prompt, context_bytes)?;
    redact_history(&mut plan.messages, &attempts, &params);
    if attempts.is_empty() {
        return Err(anyhow!("No model is available for this request").into());
    }
    Ok(stream_turn_with_mcp(
        plan,
        attempts,
        mcp_tools,
        mcp_servers,
        request_id,
        conversation_id,
        cancellation_rx,
    ))
}

#[cfg(test)]
fn finished_tool_calls(
    pending: Vec<PendingToolCall>,
    finish_reason: Option<&str>,
    task_id: &str,
    request_id: &str,
) -> (Vec<Message>, Vec<String>) {
    finished_tool_calls_with_mcp(pending, finish_reason, task_id, request_id, &HashMap::new())
}

/// Turns the tool calls a finished stream collected into task messages. A call that cannot be
/// run safely is dropped and explained in a notice instead.
fn finished_tool_calls_with_mcp(
    pending: Vec<PendingToolCall>,
    finish_reason: Option<&str>,
    task_id: &str,
    request_id: &str,
    mcp_tool_servers: &HashMap<String, String>,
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
        match local_tool_call_with_mcp(&call.name, &call.arguments, mcp_tool_servers) {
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
    let mut counts = HashMap::new();
    for &(_, tool) in &raw_tools {
        *counts.entry(tool.name.trim()).or_insert(0usize) += 1;
    }
    for (server_id, tool) in raw_tools {
        let name = tool.name.trim();
        if name.is_empty() || builtin_names.contains(name) || counts[name] != 1 {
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
                description: format!(
                    "{MCP_DATA_NOTICE}{}",
                    tool.description.as_deref().unwrap_or("")
                ),
                parameters: serde_json::Value::Object(schema),
            },
        });
    }
    (definitions, servers)
}

#[cfg(test)]
fn chat_completions_url(base_url: &str) -> anyhow::Result<Url> {
    ownterm_provider::chat_completions_url(base_url)
}

fn build_protocol_request_body(
    protocol: ownterm_provider::ApiProtocol,
    model: &str,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
) -> serde_json::Value {
    match protocol {
        ownterm_provider::ApiProtocol::OpenAiChatCompletions => {
            build_chat_completions_request(model, messages, tools)
        }
        ownterm_provider::ApiProtocol::AnthropicMessages => {
            build_anthropic_messages_request(model, messages, tools)
        }
        ownterm_provider::ApiProtocol::OpenAiResponses => {
            build_openai_responses_request(model, messages, tools)
        }
    }
}

#[cfg(test)]
fn local_tool_call(name: &str, arguments_json: &str) -> Result<Tool, String> {
    local_tool_call_with_mcp(name, arguments_json, &HashMap::new())
}

/// Maps a model tool call to a client tool. The error is a notice for the user: a call with an
/// unknown name, malformed arguments, or nothing to do is never run.
fn local_tool_call_with_mcp(
    name: &str,
    arguments_json: &str,
    mcp_tool_servers: &HashMap<String, String>,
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
