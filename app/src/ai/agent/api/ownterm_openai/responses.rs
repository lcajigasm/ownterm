use std::collections::{HashMap, HashSet};

use anyhow::{Context, anyhow};

use super::{ChatDeltaFunction, ChatDeltaToolCall, ChatMessage, ParsedChunk, ToolDefinition};

/// Converts internal chat history into an OpenAI Responses API request body.
pub(super) fn build_openai_responses_request(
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
pub(super) struct OpenAiResponsesStreamState {
    tool_indices_by_item_id: HashMap<String, usize>,
    streamed_args_by_item_id: HashSet<String>,
    next_tool_index: usize,
}

pub(super) fn parse_openai_responses_sse_event(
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
        "error" | "response.failed" => Err(anyhow!("OpenAI Responses stream error")),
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
            finish_reason: Some(
                match payload
                    .pointer("/response/incomplete_details/reason")
                    .and_then(|r| r.as_str())
                {
                    Some("max_output_tokens") => "length",
                    Some("content_filter") => "content_filter",
                    _ => "incomplete",
                }
                .to_owned(),
            ),
        })),
        "response.completed"
            if payload
                .pointer("/response/status")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s != "completed") =>
        {
            Err(anyhow!("Incomplete OpenAI response"))
        }
        "response.completed" => Ok(Some(ParsedChunk {
            text: None,
            tool_calls: None,
            finish_reason: Some("response.completed".to_owned()),
        })),
        _ => Ok(None),
    }
}
