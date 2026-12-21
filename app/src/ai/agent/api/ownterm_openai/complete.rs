use anyhow::{Context, ensure};
use ownterm_provider::ApiProtocol;
use serde_json::Value;

use super::{ChatDeltaFunction, ChatDeltaToolCall, MAX_TOOL_CALLS, ParsedChunk};

/// Some compatible servers respond to a streaming request with a complete JSON document.
/// Require an explicit success marker before accepting any calls from that document.
pub(super) fn parse_complete(protocol: ApiProtocol, data: &str) -> anyhow::Result<ParsedChunk> {
    let payload: Value = serde_json::from_str(data)?;
    ensure!(payload["error"].is_null(), "Provider error");
    let mut reply = Reply::default();
    let reason = match protocol {
        ApiProtocol::OpenAiChatCompletions => {
            let choice = &payload["choices"][0];
            let message = &choice["message"];
            ensure!(message["role"] == "assistant", "Invalid assistant message");
            match &message["content"] {
                Value::String(text) => reply.text.push_str(text),
                Value::Array(parts) => {
                    for part in parts {
                        if part["type"] == "text" {
                            reply.append(part)?;
                        }
                    }
                }
                Value::Null => {}
                _ => anyhow::bail!("Invalid message content"),
            }
            if !message["tool_calls"].is_null() {
                for call in message["tool_calls"].as_array().context("Invalid calls")? {
                    ensure!(call["type"] == "function", "Invalid tool call");
                    reply.call(
                        &call["id"],
                        &call["function"],
                        &call["function"]["arguments"],
                    )?;
                }
            }
            let reason = choice["finish_reason"]
                .as_str()
                .context("Missing finish reason")?;
            ensure!(
                matches!(reason, "stop" | "tool_calls"),
                "Incomplete response"
            );
            reason
        }
        ApiProtocol::AnthropicMessages => {
            ensure!(
                payload["type"] == "message" && payload["role"] == "assistant",
                "Invalid message"
            );
            for block in payload["content"]
                .as_array()
                .context("Missing message content")?
            {
                match block["type"].as_str() {
                    Some("text") => reply.append(block)?,
                    Some("tool_use") => {
                        ensure!(block["input"].is_object(), "Invalid tool input");
                        reply.call(
                            &block["id"],
                            block,
                            &Value::String(block["input"].to_string()),
                        )?;
                    }
                    Some("thinking" | "redacted_thinking") => {}
                    _ => anyhow::bail!("Unsupported message block"),
                }
            }
            let reason = payload["stop_reason"]
                .as_str()
                .context("Missing stop reason")?;
            ensure!(
                matches!(reason, "end_turn" | "stop_sequence" | "tool_use"),
                "Incomplete response"
            );
            reason
        }
        ApiProtocol::OpenAiResponses => {
            ensure!(payload["status"] == "completed", "Incomplete response");
            for item in payload["output"]
                .as_array()
                .context("Missing response output")?
            {
                ensure!(
                    item["status"].is_null() || item["status"] == "completed",
                    "Incomplete output item"
                );
                match item["type"].as_str() {
                    Some("message") => {
                        ensure!(item["role"] == "assistant", "Invalid output role");
                        for part in item["content"]
                            .as_array()
                            .context("Missing output content")?
                        {
                            ensure!(part["type"] == "output_text", "Unsupported output");
                            reply.append(part)?;
                        }
                    }
                    Some("function_call") => {
                        reply.call(&item["call_id"], item, &item["arguments"])?
                    }
                    Some("reasoning") => {}
                    _ => anyhow::bail!("Unsupported response item"),
                }
            }
            "response.completed"
        }
    };
    ensure!(
        !reply.text.is_empty() || !reply.calls.is_empty(),
        "Empty response"
    );
    Ok(ParsedChunk {
        text: (!reply.text.is_empty()).then_some(reply.text),
        tool_calls: (!reply.calls.is_empty()).then_some(reply.calls),
        finish_reason: Some(reason.to_owned()),
    })
}

#[derive(Default)]
struct Reply {
    text: String,
    calls: Vec<ChatDeltaToolCall>,
}

impl Reply {
    fn append(&mut self, part: &Value) -> anyhow::Result<()> {
        self.text
            .push_str(part["text"].as_str().context("Missing output text")?);
        Ok(())
    }

    fn call(&mut self, id: &Value, function: &Value, arguments: &Value) -> anyhow::Result<()> {
        ensure!(self.calls.len() < MAX_TOOL_CALLS, "Too many calls");
        let id = id.as_str().context("Missing call ID")?;
        let name = function["name"].as_str().context("Missing tool name")?;
        let arguments = arguments.as_str().context("Missing arguments")?;
        ensure!(!id.is_empty() && !name.is_empty(), "Incomplete call");
        ensure!(
            serde_json::from_str::<Value>(arguments)?.is_object(),
            "Invalid arguments"
        );
        self.calls.push(ChatDeltaToolCall {
            index: Some(self.calls.len()),
            id: Some(id.to_owned()),
            r#type: Some("function".to_owned()),
            function: Some(ChatDeltaFunction {
                name: Some(name.to_owned()),
                arguments: Some(arguments.to_owned()),
            }),
        });
        Ok(())
    }
}
