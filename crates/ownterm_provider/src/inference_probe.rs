use std::time::Duration;

use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};

use crate::{ApiProtocol, ResolvedEndpoint, model_client_builder, request_headers_for};

const PROMPT: &str = "Reply with OK.";
const MAX_BYTES: usize = 256 * 1024;

fn body(target: &ResolvedEndpoint) -> Value {
    let model = &target.model;
    let messages = json!([{"role": "user", "content": PROMPT}]);
    match target.protocol {
        ApiProtocol::OpenAiResponses => json!({
            "model": model, "input": PROMPT, "store": false, "max_output_tokens": 64,
        }),
        ApiProtocol::AnthropicMessages => json!({
            "model": model, "messages": messages, "max_tokens": 64,
        }),
        ApiProtocol::OpenAiChatCompletions => {
            let mut payload = json!({"model": model, "messages": messages});
            let limit = if target.provider_id == "openai"
                || crate::is_azure_openai_endpoint(&target.provider_id, &target.endpoint)
            {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            payload[limit] = json!(64);
            payload
        }
    }
}

fn has_text(protocol: ApiProtocol, value: &Value) -> bool {
    let text = |item: &Value| item.as_str().is_some_and(|s| !s.trim().is_empty());
    let part = |item: &Value, kind: &str| item["type"] == kind && text(&item["text"]);
    if !value["error"].is_null() {
        return false;
    }
    match protocol {
        ApiProtocol::OpenAiChatCompletions => {
            let choice = &value["choices"][0];
            choice["finish_reason"] != "error" && text(&choice["message"]["content"])
        }
        ApiProtocol::AnthropicMessages => value["content"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|item| part(item, "text"))),
        ApiProtocol::OpenAiResponses => {
            value["status"] == "completed"
                && value["output"].as_array().is_some_and(|items| {
                    items.iter().any(|item| {
                        item["type"] == "message"
                            && item["content"].as_array().is_some_and(|parts| {
                                parts.iter().any(|item| part(item, "output_text"))
                            })
                    })
                })
        }
    }
}

pub(super) async fn run(target: ResolvedEndpoint) -> Result<()> {
    let client = model_client_builder()?
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| anyhow!("Cannot create inference client"))?;
    let mut request = client.post(target.endpoint.clone()).json(&body(&target));
    for (name, value) in request_headers_for(
        &target.provider_id,
        target.protocol,
        &target.endpoint,
        target.api_key.as_deref(),
    ) {
        request = request.header(name, value);
    }
    let mut response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            anyhow!("Inference timed out. The provider may have processed the request.")
        } else {
            anyhow!("Inference connection failed. Check the endpoint and credentials.")
        }
    })?;
    ensure!(
        response.status().is_success(),
        "Inference failed (HTTP {})",
        response.status().as_u16()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow!("Incomplete inference response"))?
    {
        ensure!(
            bytes.len().saturating_add(chunk.len()) <= MAX_BYTES,
            "Inference response exceeds 256 KiB"
        );
        bytes.extend_from_slice(&chunk);
    }
    let reply: Value =
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("Invalid inference response"))?;
    ensure!(
        has_text(target.protocol, &reply),
        "No text in inference response"
    );
    Ok(())
}

#[cfg(test)]
#[path = "inference_probe_tests.rs"]
mod tests;
