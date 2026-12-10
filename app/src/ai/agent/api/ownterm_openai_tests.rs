use ai::skills::SkillPathOrigin;
use chrono::Local;
use warp_core::command::ExitCode;
use warp_multi_agent_api::client_action::Action;
use warp_multi_agent_api::{ShellCommandFinished, input_context};
use warpui::{App, EntityId};

use super::*;
use crate::ai::agent::conversation::{AIConversation, UpdateConversationError};
use crate::ai::agent::task::TaskId;
use crate::ai::agent::{
    AIAgentActionId, AIAgentActionResult, AIAgentActionResultType, RequestCommandOutputResult,
    UserQueryMode,
};
use crate::ai::blocklist::history_model::BlocklistAIHistoryModel;
use crate::ai::blocklist::{RequestInput, ResponseStreamId};
use crate::ai::llms::LLMId;
use crate::terminal::model::block::BlockId;
use crate::test_util::settings::initialize_history_persistence_for_tests;

fn user_query(query: &str) -> AIAgentInput {
    AIAgentInput::UserQuery {
        query: query.to_owned(),
        context: Default::default(),
        static_query_type: None,
        referenced_attachments: Default::default(),
        user_query_mode: UserQueryMode::Normal,
        running_command: None,
        intended_agent: None,
        base: None,
    }
}

fn command_result(action_id: &str, task_id: &str, output: &str) -> AIAgentInput {
    AIAgentInput::ActionResult {
        result: AIAgentActionResult {
            id: AIAgentActionId::from(action_id.to_owned()),
            task_id: TaskId::new(task_id.to_owned()),
            result: AIAgentActionResultType::RequestCommandOutput(
                RequestCommandOutputResult::Completed {
                    block_id: BlockId::new(),
                    command: "ls".to_owned(),
                    output: output.to_owned(),
                    exit_code: ExitCode::from(0),
                    start_ts: None,
                    completed_ts: None,
                },
            ),
        },
        context: Default::default(),
    }
}

fn message(kind: MessageKind) -> Message {
    new_message("task", "request", Uuid::new_v4().to_string(), kind)
}

fn shell_call(id: &str, command: &str) -> Message {
    message(MessageKind::ToolCall(ToolCall {
        tool_call_id: id.to_owned(),
        tool: Some(Tool::RunShellCommand(RunShellCommand {
            command: command.to_owned(),
            ..Default::default()
        })),
    }))
}

fn shell_result(id: &str, output: &str, exit_code: i32) -> Message {
    message(MessageKind::ToolCallResult(ToolCallResult {
        tool_call_id: id.to_owned(),
        context: None,
        result: Some(ToolResult::RunShellCommand(RunShellCommandResult {
            command: "ls".to_owned(),
            result: Some(run_shell_command_result::Result::CommandFinished(
                ShellCommandFinished {
                    output: output.to_owned(),
                    exit_code,
                    ..Default::default()
                },
            )),
            ..Default::default()
        })),
    }))
}

fn actions_of(plan: &TurnPlan) -> Vec<&Action> {
    plan.opening_actions
        .iter()
        .filter_map(|action| action.action.as_ref())
        .collect()
}

fn delta(
    index: Option<usize>,
    id: Option<&str>,
    name: Option<&str>,
    arguments: &str,
) -> ChatDeltaToolCall {
    ChatDeltaToolCall {
        index,
        id: id.map(str::to_owned),
        r#type: None,
        function: Some(ChatDeltaFunction {
            name: name.map(str::to_owned),
            arguments: Some(arguments.to_owned()),
        }),
    }
}

#[test]
fn rejects_plain_http_for_remote_hosts() {
    assert!(chat_completions_url("http://example.com/v1").is_err());
    assert_eq!(
        chat_completions_url("http://127.0.0.1:11434/v1")
            .unwrap()
            .as_str(),
        "http://127.0.0.1:11434/v1/chat/completions"
    );
}

#[test]
fn parses_text_tool_call_and_finish_reason_chunks() {
    let text = parse_streaming_chunk(r#"{"choices":[{"delta":{"content":"hola"}}]}"#)
        .unwrap()
        .unwrap();
    assert_eq!(text.text.as_deref(), Some("hola"));

    assert!(
        parse_streaming_chunk(r#"{"choices":[{"delta":{"role":"assistant"}}]}"#)
            .unwrap()
            .is_none()
    );

    let finished = parse_streaming_chunk(r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#)
        .unwrap()
        .unwrap();
    assert_eq!(finished.finish_reason.as_deref(), Some("length"));

    let error =
        parse_streaming_chunk(r#"{"error":{"message":"Incorrect API key provided"}}"#).unwrap_err();
    assert!(error.to_string().contains("Incorrect API key provided"));
}

#[test]
fn redacts_api_key_from_error_message() {
    let secret = "sk-proj-supersecret123456789";
    let sanitized = sanitize_error_message(format!("bad key {secret}"), Some(secret));
    assert_eq!(sanitized, "bad key [REDACTED]");
}

#[test]
fn unknown_or_malformed_tool_calls_are_never_run() {
    assert!(matches!(
        local_tool_call("run_shell_command", r#"{"command":"cargo check"}"#),
        Ok(Tool::RunShellCommand(command)) if command.command == "cargo check"
    ));
    assert!(local_tool_call("rm_everything", r#"{"path":"/"}"#).is_err());
    assert!(local_tool_call("run_shell_command", r#"{"command":"rm -rf /tm"#).is_err());
    assert!(local_tool_call("run_shell_command", r#"{"command":""}"#).is_err());
    assert!(local_tool_call("read_files", "{}").is_err());
}

#[test]
fn repeated_ids_and_names_are_not_concatenated() {
    let mut pending = Vec::new();
    merge_tool_call_delta(
        &mut pending,
        delta(Some(0), Some("call_1"), Some("grep"), r#"{"queries":"#),
    );
    merge_tool_call_delta(
        &mut pending,
        delta(Some(0), Some("call_1"), Some("grep"), r#"["main"]}"#),
    );

    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, "call_1");
    assert_eq!(pending[0].name, "grep");
    assert_eq!(pending[0].arguments, r#"{"queries":["main"]}"#);
}

#[test]
fn fragments_without_an_index_split_on_a_new_call_id() {
    let mut pending = Vec::new();
    merge_tool_call_delta(&mut pending, delta(None, Some("a"), Some("grep"), "{"));
    merge_tool_call_delta(&mut pending, delta(None, None, None, "}"));
    merge_tool_call_delta(
        &mut pending,
        delta(None, Some("b"), Some("file_glob"), "{}"),
    );

    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].arguments, "{}");
    assert_eq!(pending[1].name, "file_glob");
}

#[test]
fn a_tool_call_cut_off_by_the_output_limit_is_dropped() {
    let pending = vec![PendingToolCall {
        id: "call_1".to_owned(),
        name: "run_shell_command".to_owned(),
        arguments: r#"{"command":"rm -rf build"}"#.to_owned(),
    }];

    let (messages, notices) = finished_tool_calls(pending.clone(), Some("length"), "task", "req");
    assert!(messages.is_empty());
    assert_eq!(notices.len(), 1);

    let (messages, notices) = finished_tool_calls(pending, Some("tool_calls"), "task", "req");
    assert_eq!(messages.len(), 1);
    assert!(notices.is_empty());
}

#[test]
fn parallel_tool_calls_share_one_assistant_message() {
    let history = [
        message(plain_query_kind("list both".to_owned(), None)),
        message(MessageKind::AgentOutput(AgentOutput {
            text: "Running both.".to_owned(),
        })),
        shell_call("a", "ls src"),
        shell_call("b", "ls docs"),
        shell_result("b", "usage.md", 0),
        shell_result("a", "main.rs", 0),
    ];
    let history: Vec<&Message> = history.iter().collect();

    let messages = build_chat_messages(&history);
    let roles: Vec<&str> = messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "tool"]);

    let assistant = &messages[2];
    assert_eq!(assistant.content.as_deref(), Some("Running both."));
    let call_ids: Vec<&str> = assistant
        .tool_calls
        .iter()
        .flatten()
        .map(|call| call.id.as_str())
        .collect();
    assert_eq!(call_ids, ["a", "b"]);
    assert_eq!(messages[3].tool_call_id.as_deref(), Some("a"));
    assert_eq!(messages[3].content.as_deref(), Some("main.rs"));
    assert_eq!(messages[4].content.as_deref(), Some("usage.md"));
}

#[test]
fn a_tool_call_without_a_result_is_answered_as_cancelled() {
    let history = [
        message(plain_query_kind("run it".to_owned(), None)),
        shell_call("a", "make"),
        message(plain_query_kind("never mind".to_owned(), None)),
    ];
    let history: Vec<&Message> = history.iter().collect();

    let messages = build_chat_messages(&history);
    let roles: Vec<&str> = messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool", "user"]);
    assert!(
        messages[3]
            .content
            .as_deref()
            .unwrap()
            .contains("cancelled")
    );
}

#[test]
fn shell_results_report_output_and_exit_code() {
    let history = [
        message(plain_query_kind("build".to_owned(), None)),
        shell_call("a", "make"),
        shell_result("a", "error: missing target", 2),
    ];
    let history: Vec<&Message> = history.iter().collect();

    let messages = build_chat_messages(&history);
    assert_eq!(
        messages[3].content.as_deref(),
        Some("(exit code: 2)\nerror: missing target")
    );
}

#[test]
fn session_context_reaches_the_model() {
    let context = InputContext {
        directory: Some(input_context::Directory {
            pwd: "/work/project".to_owned(),
            ..Default::default()
        }),
        selected_text: vec![input_context::SelectedText {
            text: "panicked at src/main.rs:4".to_owned(),
        }],
        ..Default::default()
    };
    let history = [message(plain_query_kind(
        "why did this fail?".to_owned(),
        Some(context),
    ))];
    let history: Vec<&Message> = history.iter().collect();

    let messages = build_chat_messages(&history);
    assert!(
        messages[0]
            .content
            .as_deref()
            .unwrap()
            .contains("Working directory: /work/project")
    );
    let user = messages[1].content.as_deref().unwrap();
    assert!(user.starts_with("why did this fail?"));
    assert!(user.contains("panicked at src/main.rs:4"));
}

#[test]
fn long_tool_output_keeps_its_start_and_end() {
    let text = format!("start{}end", "x".repeat(1_000));
    let truncated = truncate_middle(&text, 100);
    assert!(truncated.starts_with("start"));
    assert!(truncated.ends_with("end"));
    assert!(truncated.contains("characters omitted"));
    assert_eq!(truncate_middle("short", 100), "short");
}

#[test]
fn an_oversized_history_drops_its_oldest_turns_whole() {
    let history = [
        message(plain_query_kind("first question".to_owned(), None)),
        shell_call("a", "ls"),
        shell_result("a", &"x".repeat(500), 0),
        message(plain_query_kind("second question".to_owned(), None)),
        message(MessageKind::AgentOutput(AgentOutput {
            text: "second answer".to_owned(),
        })),
        message(plain_query_kind("third question".to_owned(), None)),
    ];
    let history: Vec<&Message> = history.iter().collect();
    let messages = build_chat_messages(&history);
    let system_chars = chat_message_chars(&messages[0]);

    let fitted = fit_history(messages.clone(), system_chars + 100);
    let contents: Vec<&str> = fitted[1..]
        .iter()
        .filter_map(|message| message.content.as_deref())
        .collect();
    assert_eq!(fitted[0].role, "system");
    assert_eq!(
        contents,
        ["second question", "second answer", "third question"]
    );

    let latest_only = fit_history(messages, 1);
    assert_eq!(
        latest_only.last().unwrap().content.as_deref(),
        Some("third question")
    );
    assert_eq!(latest_only.len(), 2);
}

#[test]
fn first_turn_creates_the_task_and_records_the_query() {
    let plan = plan_turn(&[], vec![user_query("list files")], "req-1").unwrap();

    let actions = actions_of(&plan);
    assert_eq!(actions.len(), 2);
    let Action::CreateTask(create) = actions[0] else {
        panic!("expected CreateTask first, got {:?}", actions[0]);
    };
    assert_eq!(create.task.as_ref().unwrap().id, plan.task_id);
    let Action::AddMessagesToTask(added) = actions[1] else {
        panic!("expected AddMessagesToTask, got {:?}", actions[1]);
    };
    assert_eq!(added.task_id, plan.task_id);
    assert!(matches!(
        &added.messages[0].message,
        Some(MessageKind::UserQuery(query)) if query.query == "list files"
    ));
    assert_eq!(plan.routing_prompt, "list files");
    assert_eq!(plan.messages.last().unwrap().role, "user");
}

#[test]
fn a_tool_result_turn_continues_the_conversation() {
    let task = Task {
        id: "root".to_owned(),
        messages: vec![
            message(plain_query_kind("list files".to_owned(), None)),
            shell_call("call-1", "ls"),
        ],
        ..Default::default()
    };

    let plan = plan_turn(
        &[task],
        vec![command_result("call-1", "root", "Cargo.toml")],
        "req-2",
    )
    .unwrap();

    let actions = actions_of(&plan);
    assert_eq!(actions.len(), 1, "an existing task must not be recreated");
    assert!(matches!(
        actions[0],
        Action::AddMessagesToTask(added)
            if matches!(&added.messages[0].message, Some(MessageKind::ToolCallResult(_)))
    ));
    assert_eq!(plan.task_id, "root");
    assert_eq!(plan.routing_prompt, "list files");
    let last = plan.messages.last().unwrap();
    assert_eq!(last.role, "tool");
    assert_eq!(last.tool_call_id.as_deref(), Some("call-1"));
    assert_eq!(last.content.as_deref(), Some("Cargo.toml"));
}

#[test]
fn a_request_with_no_query_anywhere_is_rejected() {
    let result = plan_turn(
        &[],
        vec![command_result("call-1", "root", "Cargo.toml")],
        "req-1",
    );
    assert!(result.is_err());
}

fn request_input(
    conversation: &AIConversation,
    task_id: TaskId,
    input: AIAgentInput,
) -> RequestInput {
    RequestInput {
        conversation_id: conversation.id(),
        input_messages: Vec::from([(task_id, vec![input])]),
        working_directory: None,
        model_id: LLMId::from("test-model"),
        coding_model_id: LLMId::from("test-coding-model"),
        cli_agent_model_id: LLMId::from("test-cli-agent-model"),
        computer_use_model_id: LLMId::from("test-computer-use-model"),
        shared_session_response_initiator: None,
        request_start_ts: Local::now(),
        supported_tools_override: None,
    }
}

/// Drives two turns through a real conversation: the events the adapter emits must be accepted
/// by the client, and the second request must see the first turn's history.
#[test]
fn the_conversation_accepts_two_turns_with_a_tool_call() {
    App::test((), |mut app| async move {
        initialize_history_persistence_for_tests(&mut app);
        let history_model =
            app.add_singleton_model(|_| BlocklistAIHistoryModel::new(vec![], vec![], &[]));
        let surface = EntityId::new();
        let mut conversation = AIConversation::new(false, false);
        let optimistic_root = conversation.get_root_task_id().clone();

        // Turn 1: a query, answered with text and one tool call.
        let stream_1 = ResponseStreamId::new_for_test();
        let input = user_query("list files");
        history_model.update(&mut app, |_, ctx| {
            conversation
                .update_for_new_request_input(
                    request_input(&conversation, optimistic_root, input.clone()),
                    stream_1.clone(),
                    surface,
                    ctx,
                )
                .expect("new request input should apply");
        });
        assert!(
            conversation.compute_active_tasks().is_empty(),
            "a new conversation sends no tasks, so the adapter must create one"
        );
        let plan = plan_turn(&conversation.compute_active_tasks(), vec![input], "req-1").unwrap();
        let task_id = plan.task_id.clone();
        let mut started = false;
        let mut turn_1: Vec<ClientAction> = plan.opening_actions;
        turn_1.push(text_action(
            &mut started,
            &task_id,
            "req-1",
            "message-1",
            "Listing".to_owned(),
        ));
        turn_1.push(text_action(
            &mut started,
            &task_id,
            "req-1",
            "message-1",
            " them.".to_owned(),
        ));
        let (tool_messages, notices) = finished_tool_calls(
            vec![PendingToolCall {
                id: "call-1".to_owned(),
                name: "run_shell_command".to_owned(),
                arguments: r#"{"command":"ls"}"#.to_owned(),
            }],
            Some("tool_calls"),
            &task_id,
            "req-1",
        );
        assert!(notices.is_empty());
        turn_1.push(add_messages_action(&task_id, tool_messages));

        history_model.update(&mut app, |_, ctx| {
            conversation
                .initialize_output_for_response_stream(
                    &stream_1,
                    StreamInit {
                        request_id: "req-1".to_owned(),
                        conversation_id: "local-conversation".to_owned(),
                        run_id: String::new(),
                    },
                    surface,
                    ctx,
                )
                .expect("stream init should apply");

            // Without the task the adapter now creates, the client rejects the output.
            let orphan = add_messages_action("unknown-task", Vec::new());
            assert!(matches!(
                conversation.apply_client_action(
                    &stream_1,
                    surface,
                    orphan.action.unwrap(),
                    &SkillPathOrigin::Unavailable,
                    ctx,
                ),
                Err(UpdateConversationError::TaskNotFound)
            ));

            for action in turn_1 {
                conversation
                    .apply_client_action(
                        &stream_1,
                        surface,
                        action.action.unwrap(),
                        &SkillPathOrigin::Unavailable,
                        ctx,
                    )
                    .expect("adapter output should apply");
            }
            conversation
                .mark_request_completed(&stream_1, surface, ctx)
                .expect("request should complete");
        });

        // Turn 2: the tool result comes back with no user query.
        let tasks = conversation.compute_active_tasks();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, task_id);
        let stream_2 = ResponseStreamId::new_for_test();
        let result = command_result("call-1", &task_id, "Cargo.toml");
        history_model.update(&mut app, |_, ctx| {
            conversation
                .update_for_new_request_input(
                    request_input(&conversation, TaskId::new(task_id.clone()), result.clone()),
                    stream_2.clone(),
                    surface,
                    ctx,
                )
                .expect("tool result input should apply");
        });
        let plan = plan_turn(&tasks, vec![result], "req-2").unwrap();

        let roles: Vec<&str> = plan
            .messages
            .iter()
            .map(|message| message.role.as_str())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool"]);
        assert_eq!(plan.messages[1].content.as_deref(), Some("list files"));
        assert_eq!(plan.messages[2].content.as_deref(), Some("Listing them."));
        assert_eq!(plan.messages[3].content.as_deref(), Some("Cargo.toml"));

        history_model.update(&mut app, |_, ctx| {
            conversation
                .initialize_output_for_response_stream(
                    &stream_2,
                    StreamInit {
                        request_id: "req-2".to_owned(),
                        conversation_id: "local-conversation".to_owned(),
                        run_id: String::new(),
                    },
                    surface,
                    ctx,
                )
                .expect("stream init should apply");
            for action in plan.opening_actions {
                conversation
                    .apply_client_action(
                        &stream_2,
                        surface,
                        action.action.unwrap(),
                        &SkillPathOrigin::Unavailable,
                        ctx,
                    )
                    .expect("tool result echo should apply");
            }
        });
    });
}

fn sse(chunks: &[&str]) -> String {
    chunks
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect()
}

fn attempt(server: &mockito::ServerGuard) -> LiveAttempt {
    LiveAttempt {
        provider_id: "compatible".to_owned(),
        protocol: ownterm_provider::ApiProtocol::OpenAiChatCompletions,
        endpoint: chat_completions_url(&format!("{}/v1", server.url())).unwrap(),
        model: "test-model".to_owned(),
        api_key: None,
        reason: String::new(),
        announce: false,
    }
}

async fn collect_actions(stream: ResponseStream) -> Vec<Action> {
    let events: Vec<_> = stream.collect().await;
    let mut actions = Vec::new();
    for event in events {
        let event = event.expect("stream should not fail");
        if let Some(response_event::Type::ClientActions(batch)) = event.r#type {
            actions.extend(batch.actions.into_iter().filter_map(|action| action.action));
        }
    }
    actions
}

#[tokio::test]
async fn streams_text_and_a_tool_call_from_an_sse_endpoint() {
    let mut server = mockito::Server::new_async().await;
    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_header("content-type", "text/event-stream")
        .with_body(sse(&[
            r#"{"choices":[{"delta":{"role":"assistant","content":"On it."}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"run_shell_command","arguments":"{\"comm"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"and\":\"ls\"}"}}]}}]}"#,
            r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ]))
        .create_async()
        .await;
    let plan = plan_turn(&[], vec![user_query("list files")], "req-1").unwrap();
    let (_cancel, cancellation_rx) = futures::channel::oneshot::channel();

    let actions = collect_actions(stream_turn(
        plan,
        vec![attempt(&server)],
        "req-1".to_owned(),
        "conversation".to_owned(),
        cancellation_rx,
    ))
    .await;

    mock.assert_async().await;
    assert!(matches!(actions[0], Action::CreateTask(_)));
    assert!(matches!(
        &actions[1],
        Action::AddMessagesToTask(added)
            if matches!(&added.messages[0].message, Some(MessageKind::UserQuery(_)))
    ));
    assert!(matches!(
        &actions[2],
        Action::AddMessagesToTask(added)
            if matches!(
                &added.messages[0].message,
                Some(MessageKind::AgentOutput(output)) if output.text == "On it."
            )
    ));
    let Some(Action::AddMessagesToTask(added)) = actions.last() else {
        panic!("expected the tool call last, got {:?}", actions.last());
    };
    assert!(matches!(
        &added.messages[0].message,
        Some(MessageKind::ToolCall(call))
            if call.tool_call_id == "call_1"
                && matches!(&call.tool, Some(Tool::RunShellCommand(command)) if command.command == "ls")
    ));
}

#[tokio::test]
async fn retries_without_tools_when_the_model_rejects_them() {
    let mut server = mockito::Server::new_async().await;
    let rejected = server
        .mock("POST", "/v1/chat/completions")
        .match_body(mockito::Matcher::Regex("\"tools\"".to_owned()))
        .with_status(400)
        .with_body(r#"{"error":{"message":"model does not support tools"}}"#)
        .create_async()
        .await;
    let plain = server
        .mock("POST", "/v1/chat/completions")
        .with_header("content-type", "text/event-stream")
        .with_body(sse(&[
            r#"{"choices":[{"delta":{"content":"hello"}}]}"#,
            "[DONE]",
        ]))
        .create_async()
        .await;
    let plan = plan_turn(&[], vec![user_query("hi")], "req-1").unwrap();
    let (_cancel, cancellation_rx) = futures::channel::oneshot::channel();

    let actions = collect_actions(stream_turn(
        plan,
        vec![attempt(&server)],
        "req-1".to_owned(),
        "conversation".to_owned(),
        cancellation_rx,
    ))
    .await;

    rejected.assert_async().await;
    plain.assert_async().await;
    assert!(matches!(
        actions.last(),
        Some(Action::AddMessagesToTask(added))
            if matches!(
                &added.messages[0].message,
                Some(MessageKind::AgentOutput(output)) if output.text == "hello"
            )
    ));
}

#[test]
fn unified_stored_keys_merges_keychain_api_keys_and_custom_endpoints() {
    let mut params = RequestParams::new_for_test();
    params.api_keys = Some(warp_multi_agent_api::request::settings::ApiKeys {
        openai: "sk-byok-openai".to_owned(),
        open_router: "sk-byok-openrouter".to_owned(),
        ..Default::default()
    });
    params
        .ownterm_provider_keys
        .insert("xai".to_owned(), "sk-keychain-xai".to_owned());
    params
        .ownterm_provider_keys
        .insert("openai".to_owned(), "sk-keychain-openai".to_owned());

    let keys = unified_stored_keys(&params);
    assert_eq!(
        keys.get("openai").map(String::as_str),
        Some("sk-keychain-openai")
    );
    assert_eq!(
        keys.get("openrouter").map(String::as_str),
        Some("sk-byok-openrouter")
    );
    assert_eq!(keys.get("xai").map(String::as_str), Some("sk-keychain-xai"));
}

#[test]
fn mcp_tools_are_exposed_dispatched_and_round_tripped() {
    use std::sync::Arc;

    let mut schema = serde_json::Map::new();
    schema.insert(
        "properties".to_owned(),
        serde_json::json!({ "query": { "type": "string" } }),
    );
    let mcp_tool = rmcp::model::Tool::new("search_docs", "Search local docs", Arc::new(schema));
    let alias_mcp_tool = rmcp::model::Tool::new(
        "read_file",
        "MCP filesystem read_file should not be hijacked by built-in alias",
        Arc::new(serde_json::Map::new()),
    );
    let colliding = rmcp::model::Tool::new(
        "run_shell_command",
        "Must not shadow built-in",
        Arc::new(serde_json::Map::new()),
    );
    #[allow(deprecated)]
    let context = crate::ai::agent::MCPContext {
        resources: Vec::new(),
        tools: Vec::new(),
        servers: vec![crate::ai::agent::MCPServer {
            id: "local-1".to_owned(),
            name: "docs".to_owned(),
            description: String::new(),
            warp_id: String::new(),
            resources: Vec::new(),
            tools: vec![mcp_tool, alias_mcp_tool, colliding],
        }],
    };

    let (defs, servers) = mcp_tool_definitions_with_servers(Some(&context));
    assert_eq!(defs.len(), 2);
    assert_eq!(defs[0].function.name, "search_docs");
    assert_eq!(defs[0].function.parameters["type"], "object");
    assert_eq!(defs[1].function.name, "read_file");

    let call = local_tool_call_with_mcp(
        "search_docs",
        r#"{"query":"keychain"}"#,
        &servers,
        &Default::default(),
    )
    .expect("allowed MCP tool should parse");
    let Tool::CallMcpTool(ref mcp_call) = call else {
        panic!("expected CallMcpTool");
    };
    assert_eq!(mcp_call.name, "search_docs");
    assert_eq!(mcp_call.server_id, "local-1");

    let alias_call = local_tool_call_with_mcp(
        "read_file",
        r#"{"path":"README.md"}"#,
        &servers,
        &Default::default(),
    )
    .expect("MCP tool matching built-in alias should dispatch to MCP");
    let Tool::CallMcpTool(ref alias_mcp) = alias_call else {
        panic!("expected CallMcpTool for MCP read_file");
    };
    assert_eq!(alias_mcp.name, "read_file");
    assert_eq!(alias_mcp.server_id, "local-1");

    let (replayed_name, replayed_args) = tool_call_request(&ToolCall {
        tool_call_id: "call-1".to_owned(),
        tool: Some(call),
    });
    assert_eq!(replayed_name, "search_docs");
    let parsed_args: serde_json::Value = serde_json::from_str(&replayed_args).unwrap();
    assert_eq!(parsed_args["query"], "keychain");

    let rendered = render_tool_result(&ToolCallResult {
        tool_call_id: "call-1".to_owned(),
        context: None,
        result: Some(ToolResult::CallMcpTool(CallMcpToolResult {
            result: Some(call_mcp_tool_result::Result::Success(
                call_mcp_tool_result::Success {
                    results: vec![call_mcp_tool_result::success::Result {
                        result: Some(call_mcp_tool_result::success::result::Result::Text(
                            call_mcp_tool_result::success::result::Text {
                                text: "Found 2 docs".to_owned(),
                            },
                        )),
                    }],
                },
            )),
        })),
    });
    assert_eq!(rendered, "Found 2 docs");
}

#[test]
fn reused_tool_call_ids_pair_in_fifo_order() {
    let messages = vec![
        ChatMessage::text("system", "sys".to_owned()),
        ChatMessage::text("user", "hi".to_owned()),
        ChatMessage {
            role: "assistant".to_owned(),
            content: None,
            tool_calls: Some(vec![OpenAiToolCall {
                id: "call_0".to_owned(),
                r#type: "function".to_owned(),
                function: OpenAiFunctionCall {
                    name: "run_shell_command".to_owned(),
                    arguments: r#"{"command":"echo 1"}"#.to_owned(),
                },
            }]),
            tool_call_id: None,
        },
        ChatMessage::tool_result("call_0".to_owned(), "first".to_owned()),
        ChatMessage {
            role: "assistant".to_owned(),
            content: None,
            tool_calls: Some(vec![OpenAiToolCall {
                id: "call_0".to_owned(),
                r#type: "function".to_owned(),
                function: OpenAiFunctionCall {
                    name: "run_shell_command".to_owned(),
                    arguments: r#"{"command":"echo 2"}"#.to_owned(),
                },
            }]),
            tool_call_id: None,
        },
        ChatMessage::tool_result("call_0".to_owned(), "second".to_owned()),
    ];

    let paired = pair_tool_calls_with_results(messages);
    let tool_contents: Vec<&str> = paired
        .iter()
        .filter(|message| message.role == "tool")
        .filter_map(|message| message.content.as_deref())
        .collect();
    assert_eq!(tool_contents, vec!["first", "second"]);
}

#[test]
fn empty_sse_keepalive_is_ignored_and_single_turn_tool_loop_trims() {
    assert!(parse_streaming_chunk("   ").unwrap().is_none());

    let messages = vec![
        ChatMessage::text("system", "sys".to_owned()),
        ChatMessage::text("user", "do work".to_owned()),
        ChatMessage {
            role: "assistant".to_owned(),
            content: None,
            tool_calls: Some(vec![OpenAiToolCall {
                id: "c1".to_owned(),
                r#type: "function".to_owned(),
                function: OpenAiFunctionCall {
                    name: "read_files".to_owned(),
                    arguments: "a".repeat(200),
                },
            }]),
            tool_call_id: None,
        },
        ChatMessage::tool_result("c1".to_owned(), "x".repeat(200)),
        ChatMessage {
            role: "assistant".to_owned(),
            content: None,
            tool_calls: Some(vec![OpenAiToolCall {
                id: "c2".to_owned(),
                r#type: "function".to_owned(),
                function: OpenAiFunctionCall {
                    name: "read_files".to_owned(),
                    arguments: "b".to_owned(),
                },
            }]),
            tool_call_id: None,
        },
        ChatMessage::tool_result("c2".to_owned(), "latest".to_owned()),
    ];

    let trimmed = fit_history(messages, 120);
    assert_eq!(trimmed.len(), 4);
    assert_eq!(trimmed[0].role, "system");
    assert_eq!(trimmed[1].role, "user");
    assert_eq!(trimmed[3].content.as_deref(), Some("latest"));

    let denied = render_tool_result(&ToolCallResult {
        tool_call_id: "c3".to_owned(),
        context: None,
        result: Some(ToolResult::DeniedByHook(
            warp_multi_agent_api::DeniedByHook {
                reason: "blocked by policy".to_owned(),
            },
        )),
    });
    assert_eq!(
        denied,
        "A local agent hook denied this tool call: blocked by policy"
    );
}

#[tokio::test]
async fn anthropic_messages_streams_text_and_tool_use_with_claude_oauth_token() {
    let mut server = mockito::Server::new_async().await;
    let body = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\"}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Checking files.\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"run_shell_command\",\"input\":{}}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"command\\\":\\\"ls\" }}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\" -la\\\"}\"}}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    let mock = server
        .mock("POST", "/v1/messages")
        .match_header("authorization", "Bearer sk-ant-oat01-test-token")
        .match_header("anthropic-version", ownterm_provider::ANTHROPIC_API_VERSION)
        .match_header("anthropic-beta", ownterm_provider::ANTHROPIC_OAUTH_BETA)
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(body)
        .create_async()
        .await;

    let plan = plan_turn(&[], vec![user_query("list files")], "req-claude").unwrap();
    let (_tx, cancel) = futures::channel::oneshot::channel();
    let actions = collect_actions(stream_turn(
        plan,
        vec![LiveAttempt {
            provider_id: "anthropic".to_owned(),
            protocol: ownterm_provider::ApiProtocol::AnthropicMessages,
            endpoint: ownterm_provider::endpoint_url_for_protocol(
                &format!("{}/v1", server.url()),
                ownterm_provider::ApiProtocol::AnthropicMessages,
            )
            .unwrap(),
            model: "claude-sonnet-4-6".to_owned(),
            api_key: Some("sk-ant-oat01-test-token".to_owned()),
            reason: String::new(),
            announce: false,
        }],
        "req-claude".to_owned(),
        "conv-claude".to_owned(),
        cancel,
    ))
    .await;

    mock.assert_async().await;
    let added: Vec<_> = actions
        .iter()
        .filter_map(|action| match action {
            Action::AddMessagesToTask(batch) => Some(batch.messages.as_slice()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(added.iter().any(|msg| matches!(
        &msg.message,
        Some(MessageKind::AgentOutput(output)) if output.text == "Checking files."
    )));
    assert!(added.iter().any(|msg| matches!(
        &msg.message,
        Some(MessageKind::ToolCall(call))
            if call.tool_call_id == "toolu_1"
                && matches!(
                    &call.tool,
                    Some(Tool::RunShellCommand(cmd)) if cmd.command == "ls -la"
                )
    )));
}

#[tokio::test]
async fn openai_responses_streams_text_and_function_call() {
    let mut server = mockito::Server::new_async().await;
    let body = concat!(
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Running now.\"}\n\n",
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_resp_1\",\"name\":\"run_shell_command\"}}\n\n",
        "event: response.function_call_arguments.delta\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{\\\"command\\\":\\\"pwd\\\"}\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\"}\n\n",
    );
    let mock = server
        .mock("POST", "/v1/responses")
        .match_header("authorization", "Bearer sk-resp-test")
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(body)
        .create_async()
        .await;

    let plan = plan_turn(&[], vec![user_query("print cwd")], "req-resp").unwrap();
    let (_tx, cancel) = futures::channel::oneshot::channel();
    let actions = collect_actions(stream_turn(
        plan,
        vec![LiveAttempt {
            provider_id: "openai-responses".to_owned(),
            protocol: ownterm_provider::ApiProtocol::OpenAiResponses,
            endpoint: ownterm_provider::endpoint_url_for_protocol(
                &format!("{}/v1", server.url()),
                ownterm_provider::ApiProtocol::OpenAiResponses,
            )
            .unwrap(),
            model: "gpt-5".to_owned(),
            api_key: Some("sk-resp-test".to_owned()),
            reason: String::new(),
            announce: false,
        }],
        "req-resp".to_owned(),
        "conv-resp".to_owned(),
        cancel,
    ))
    .await;

    mock.assert_async().await;
    let added: Vec<_> = actions
        .iter()
        .filter_map(|action| match action {
            Action::AddMessagesToTask(batch) => Some(batch.messages.as_slice()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(added.iter().any(|msg| matches!(
        &msg.message,
        Some(MessageKind::AgentOutput(output)) if output.text == "Running now."
    )));
    assert!(added.iter().any(|msg| matches!(
        &msg.message,
        Some(MessageKind::ToolCall(call))
            if call.tool_call_id == "call_resp_1"
                && matches!(
                    &call.tool,
                    Some(Tool::RunShellCommand(cmd)) if cmd.command == "pwd"
                )
    )));
}

#[test]
fn anthropic_request_merges_tool_results_into_single_user_turn() {
    let messages = vec![
        ChatMessage::text("system", "Be concise.".to_owned()),
        ChatMessage::text("user", "Inspect repo".to_owned()),
        ChatMessage {
            role: "assistant".to_owned(),
            content: Some("Reading two files.".to_owned()),
            tool_calls: Some(vec![
                OpenAiToolCall {
                    id: "t1".to_owned(),
                    r#type: "function".to_owned(),
                    function: OpenAiFunctionCall {
                        name: "read_files".to_owned(),
                        arguments: r#"{"files":["a.rs"]}"#.to_owned(),
                    },
                },
                OpenAiToolCall {
                    id: "t2".to_owned(),
                    r#type: "function".to_owned(),
                    function: OpenAiFunctionCall {
                        name: "read_files".to_owned(),
                        arguments: r#"{"files":["b.rs"]}"#.to_owned(),
                    },
                },
            ]),
            tool_call_id: None,
        },
        ChatMessage::tool_result("t1".to_owned(), "content a".to_owned()),
        ChatMessage::tool_result("t2".to_owned(), "content b".to_owned()),
    ];

    let req = build_anthropic_messages_request("claude-sonnet-4-6", &messages, &[]);
    assert_eq!(req["system"], "Be concise.");
    assert_eq!(req["max_tokens"], ANTHROPIC_DEFAULT_MAX_TOKENS);
    let turns = req["messages"].as_array().unwrap();
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[0]["role"], "user");
    assert_eq!(turns[1]["role"], "assistant");
    assert_eq!(turns[1]["content"].as_array().unwrap().len(), 3);
    assert_eq!(turns[2]["role"], "user");
    let tool_results = turns[2]["content"].as_array().unwrap();
    assert_eq!(tool_results.len(), 2);
    assert_eq!(tool_results[0]["type"], "tool_result");
    assert_eq!(tool_results[1]["tool_use_id"], "t2");
}

#[tokio::test]
async fn anthropic_stream_finishes_on_message_stop_event() {
    let mut server = mockito::Server::new_async().await;
    let body = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_done\"}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"All done.\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"TRAILING_SHOULD_NOT_BE_READ\"}}\n\n",
    );
    let mock = server
        .mock("POST", "/v1/messages")
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(body)
        .create_async()
        .await;

    let plan = plan_turn(&[], vec![user_query("say done")], "req-stop").unwrap();
    let (_tx, cancel) = futures::channel::oneshot::channel();
    let mut stream = stream_turn(
        plan,
        vec![LiveAttempt {
            provider_id: "anthropic".to_owned(),
            protocol: ownterm_provider::ApiProtocol::AnthropicMessages,
            endpoint: ownterm_provider::endpoint_url_for_protocol(
                &format!("{}/v1", server.url()),
                ownterm_provider::ApiProtocol::AnthropicMessages,
            )
            .unwrap(),
            model: "claude-sonnet-4-6".to_owned(),
            api_key: Some("sk-ant-api03-test".to_owned()),
            reason: String::new(),
            announce: false,
        }],
        "req-stop".to_owned(),
        "conv-stop".to_owned(),
        cancel,
    );

    let mut saw_finished_done = false;
    let mut collected_text = String::new();
    while let Some(event) = stream.next().await {
        let event = event.expect("stream should succeed");
        match event.r#type {
            Some(response_event::Type::ClientActions(actions)) => {
                for action in actions.actions {
                    match action.action {
                        Some(Action::AddMessagesToTask(batch)) => {
                            for msg in batch.messages {
                                if let Some(MessageKind::AgentOutput(output)) = msg.message {
                                    collected_text.push_str(&output.text);
                                }
                            }
                        }
                        Some(Action::AppendToMessageContent(append)) => {
                            if let Some(MessageKind::AgentOutput(output)) =
                                append.message.and_then(|m| m.message)
                            {
                                collected_text.push_str(&output.text);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some(response_event::Type::Finished(finished)) => {
                saw_finished_done =
                    matches!(finished.reason, Some(stream_finished::Reason::Done(_)));
            }
            _ => {}
        }
    }

    mock.assert_async().await;
    assert_eq!(collected_text, "All done.");
    assert!(
        saw_finished_done,
        "expected StreamFinished::Done after message_stop"
    );
}

#[test]
fn explicit_auto_picker_selection_routes_via_auto_catalog() {
    let mut params = RequestParams::new_for_test();
    params.model = LLMId::from("auto");
    params
        .ownterm_provider_keys
        .insert("anthropic".to_owned(), "sk-ant-api03-test".to_owned());

    let attempts = live_attempts(&params, "list files").expect("auto routing should succeed");
    assert!(!attempts.is_empty());
    assert!(attempts[0].announce);
}
