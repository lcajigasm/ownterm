use anyhow::{Context, anyhow};
use serde::{Deserialize, Serialize};

use super::{ChatDeltaToolCall, ChatMessage, ParsedChunk, ToolDefinition};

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

#[derive(Deserialize)]
struct ChatCompletionsChunk {
    #[serde(default)]
    choices: Vec<ChatChoice>,
    #[serde(default)]
    error: Option<serde_json::Value>,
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

pub(super) fn build_chat_completions_request(
    model: &str,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
) -> serde_json::Value {
    serde_json::to_value(ChatCompletionsRequest {
        model: model.to_owned(),
        messages: messages.to_vec(),
        tools: tools.to_vec(),
        tool_choice: None,
        stream: true,
    })
    .expect("ChatCompletionsRequest serializes")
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

pub(super) fn parse_streaming_chunk(data: &str) -> anyhow::Result<Option<ParsedChunk>> {
    if data.trim().is_empty() {
        return Ok(None);
    }
    let chunk: ChatCompletionsChunk =
        serde_json::from_str(data).context("invalid OpenAI-compatible streaming response")?;
    if chunk.error.is_some() {
        return Err(anyhow!("The model returned a streaming error"));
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
