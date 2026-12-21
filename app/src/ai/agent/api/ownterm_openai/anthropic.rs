use std::collections::HashMap;

use anyhow::{Context, anyhow};

use super::{ChatDeltaFunction, ChatDeltaToolCall, ChatMessage, ParsedChunk, ToolDefinition};

pub(super) const ANTHROPIC_DEFAULT_MAX_TOKENS: u32 = 8192;

/// Converts internal chat history into an Anthropic Messages API request body with top-level
/// `system`, strict `user`/`assistant` alternation, and native `tool_use` / `tool_result` blocks.
pub(super) fn build_anthropic_messages_request(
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
pub(super) struct AnthropicStreamState {
    tool_indices_by_block: HashMap<usize, usize>,
    next_tool_index: usize,
}

pub(super) fn parse_anthropic_sse_event(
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
        "error" => Err(anyhow!("Anthropic API stream error")),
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
        "message_stop" => Ok(Some(ParsedChunk {
            text: None,
            tool_calls: None,
            finish_reason: Some("message_stop".to_owned()),
        })),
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
