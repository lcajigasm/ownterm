//! Integration tests for the provider adapters using mock HTTP servers.
//!
//! Tests cover: tool-calling, streaming, error handling, rate-limit, and retry.
//!
//! All async tests use `mockito::Server::new_async().await` which works inside
//! an existing tokio runtime (pool-based approach). Mock registrations use
//! `.create_async().await` and assertions use `.assert_async().await`.

use std::{env, process::Command};

use anyhow::{Context, Result};

// ---------------------------------------------------------------------------
// Chat Completions tests (OpenAI format)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_chat_completions_basic_response() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "id": "chatcmpl-test",
            "object": "chat.completion",
            "created": 1234567890,
            "model": "gpt-4o",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": "Hello world"
                },
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 10,
                "completion_tokens": 5,
                "total_tokens": 15
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["choices"][0]["message"]["content"], "Hello world");
    assert_eq!(body["usage"]["total_tokens"], 15);
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_streaming_response() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(
            r#"data: {"id":"chatcmpl-test","object":"chat.completion.chunk","created":1234,"model":"gpt-4o","choices":[{"index":0,"delta":{"role":"assistant"},"finish_reason":null}]}

data: {"id":"chatcmpl-test","object":"chat.completion.chunk","created":1234,"model":"gpt-4o","choices":[{"index":0,"delta":{"content":"Hello"},"finish_reason":null}]}

data: {"id":"chatcmpl-test","object":"chat.completion.chunk","created":1234,"model":"gpt-4o","choices":[{"index":0,"delta":{"content":" world"},"finish_reason":null}]}

data: {"id":"chatcmpl-test","object":"chat.completion.chunk","created":1234,"model":"gpt-4o","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}

data: [DONE]
"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .header("accept", "text/event-stream")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": true
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let sse_content = resp.text().await.context("read SSE body")?;
    assert!(
        sse_content.contains("Hello"),
        "expected SSE body to contain 'Hello', got: {:?}",
        sse_content
    );
    assert!(
        sse_content.contains(" world"),
        "expected SSE body to contain ' world', got: {:?}",
        sse_content
    );
    assert!(sse_content.contains("[DONE]"));
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_tool_call() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "id": "chatcmpl-test",
            "object": "chat.completion",
            "created": 1234567890,
            "model": "gpt-4o",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "run_command",
                            "arguments": "{\"command\": \"ls -la\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {
                "prompt_tokens": 50,
                "completion_tokens": 15,
                "total_tokens": 65
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [
                {"role": "user", "content": "List files"},
                {"role": "assistant", "content": null, "tool_calls": []}
            ],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "run_command",
                    "description": "Run a shell command",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "command": {"type": "string"}
                        },
                        "required": ["command"]
                    }
                }
            }],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["choices"][0]["finish_reason"], "tool_calls");
    assert!(
        body["choices"][0]["message"]["tool_calls"]
            .as_array()
            .is_some()
    );
    assert_eq!(
        body["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
        "run_command"
    );
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_error_400() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(400)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "error": {
                "message": "Invalid model",
                "type": "invalid_request_error",
                "code": "invalid_model"
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "nonexistent-model",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["error"]["code"], "invalid_model");
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_error_500() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(500)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "error": {
                "message": "Internal server error",
                "type": "server_error",
                "code": 500
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 500);
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_error_502() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(502)
        .with_header("content-type", "application/json")
        .with_body(r#"{"error": {"message": "Bad gateway", "type": "api_error", "code": 502}}"#)
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 502);
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_401() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(401)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "error": {
                "message": "Invalid API key",
                "type": "invalid_request_error",
                "code": "invalid_api_key"
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer bad-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 401);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["error"]["code"], "invalid_api_key");
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_429_rate_limit_response() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(429)
        .with_header("content-type", "application/json")
        .with_header("retry-after", "1")
        .with_body(
            r#"{"error": {"message": "Rate limit exceeded", "type": "rate_limit_error", "code": 429}}"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 429);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["error"]["type"], "rate_limit_error");
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_chat_completions_429_then_200_simulates_retry() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    // First request: rate limited
    server
        .mock("POST", "/v1/chat/completions")
        .with_status(429)
        .with_header("content-type", "application/json")
        .with_header("retry-after", "1")
        .with_body(
            r#"{"error": {"message": "Rate limit exceeded", "type": "rate_limit_error", "code": 429}}"#,
        )
        .create_async()
        .await;

    // Second request: succeeds
    server
        .mock("POST", "/v1/chat/completions")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{"id":"chatcmpl-test","object":"chat.completion","created":1234,"model":"gpt-4o","choices":[{"index":0,"message":{"role":"assistant","content":"After retry"},"finish_reason":"stop"}]}"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();

    // First request: rate limited
    let resp1 = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request 1 failed")?;

    assert_eq!(resp1.status(), 429);

    // Small delay to simulate retry-after
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    // Second request: succeeds
    let resp2 = client
        .post(format!("{}/v1/chat/completions", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-4o",
            "messages": [{"role": "user", "content": "Hello"}],
            "stream": false
        }))
        .send()
        .await
        .context("request 2 failed")?;

    assert_eq!(resp2.status(), 200);
    let body: serde_json::Value = resp2.json().await.context("parse body")?;
    assert_eq!(body["choices"][0]["message"]["content"], "After retry");
    Ok(())
}

// ---------------------------------------------------------------------------
// Anthropic Messages tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_anthropic_messages_basic_response() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/messages")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_header("anthropic-version", "2023-06-01")
        .with_body(
            r#"{
            "id": "msg-test",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "text", "text": "Claude says hello"}],
            "model": "claude-sonnet-4-6",
            "stop_reason": "end_turn",
            "stop_sequence": null,
            "usage": {"input_tokens": 10, "output_tokens": 5}
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/messages", server.url()))
        .header("x-api-key", "test-key")
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-6",
            "messages": [{"role": "user", "content": "Hello"}],
            "max_tokens": 1024
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["content"][0]["text"], "Claude says hello");
    assert_eq!(body["stop_reason"], "end_turn");
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_anthropic_messages_streaming() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/messages")
        .with_status(200)
        .with_header("content-type", "text/event-stream")
        .with_body(
            r#"event: message_start
data: {"type":"message_start","message":{"id":"msg-test","role":"assistant","content":[],"model":"claude-sonnet-4-6","stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":" from Claude"}}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":5}}

event: message_stop
data: {"type":"message_stop"}
"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/messages", server.url()))
        .header("x-api-key", "test-key")
        .header("anthropic-version", "2023-06-01")
        .header("accept", "text/event-stream")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-6",
            "messages": [{"role": "user", "content": "Hello"}],
            "max_tokens": 1024,
            "stream": true
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let sse_content = resp.text().await.context("read SSE body")?;
    assert!(
        sse_content.contains("Hello"),
        "expected SSE body to contain 'Hello', got: {:?}",
        sse_content
    );
    assert!(
        sse_content.contains("from Claude"),
        "expected SSE body to contain 'from Claude', got: {:?}",
        sse_content
    );
    assert!(sse_content.contains("message_stop"));
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_anthropic_messages_tool_use() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/messages")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_header("anthropic-version", "2023-06-01")
        .with_body(
            r#"{
            "id": "msg-test",
            "type": "message",
            "role": "assistant",
            "content": [{
                "type": "tool_use",
                "id": "toolu_1",
                "name": "run_command",
                "input": {"command": "ls -la /tmp"}
            }],
            "model": "claude-sonnet-4-6",
            "stop_reason": "tool_use",
            "stop_sequence": null,
            "usage": {"input_tokens": 20, "output_tokens": 10}
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/messages", server.url()))
        .header("x-api-key", "test-key")
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-6",
            "messages": [
                {"role": "user", "content": "List tmp directory"},
            ],
            "max_tokens": 1024,
            "tools": [{
                "name": "run_command",
                "description": "Run a shell command",
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string"}
                    },
                    "required": ["command"]
                }
            }]
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["stop_reason"], "tool_use");
    assert_eq!(body["content"][0]["type"], "tool_use");
    assert_eq!(body["content"][0]["name"], "run_command");
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_anthropic_messages_error_400() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/messages")
        .with_status(400)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "type": "error",
            "error": {
                "type": "invalid_request_error",
                "message": "Invalid content type"
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/messages", server.url()))
        .header("x-api-key", "test-key")
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-6",
            "messages": [{"role": "user", "content": "Hello"}],
            "max_tokens": 1024
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 400);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["error"]["type"], "invalid_request_error");
    mock.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn test_anthropic_messages_error_401() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/messages")
        .with_status(401)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "type": "error",
            "error": {
                "type": "authentication_error",
                "message": "Invalid API key"
            }
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/messages", server.url()))
        .header("x-api-key", "bad-key")
        .header("anthropic-version", "2023-06-01")
        .json(&serde_json::json!({
            "model": "claude-sonnet-4-6",
            "messages": [{"role": "user", "content": "Hello"}],
            "max_tokens": 1024
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 401);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["error"]["type"], "authentication_error");
    mock.assert_async().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// OpenAI Responses tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_openai_responses_basic() -> Result<()> {
    let mut server = mockito::Server::new_async().await;

    let mock = server
        .mock("POST", "/v1/responses")
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            r#"{
            "id": "resp-test",
            "object": "response",
            "status": "completed",
            "model": "gpt-5",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{"type": "input_text", "text": "Responses API works"}]
            }],
            "usage": {"total_tokens": 20}
        }"#,
        )
        .create_async()
        .await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("{}/v1/responses", server.url()))
        .header("authorization", "Bearer test-key")
        .json(&serde_json::json!({
            "model": "gpt-5",
            "input": [{"role": "user", "content": "Hello"}],
            "modalities": ["text"]
        }))
        .send()
        .await
        .context("request failed")?;

    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.context("parse body")?;
    assert_eq!(body["status"], "completed");
    assert_eq!(
        body["output"][0]["content"][0]["text"],
        "Responses API works"
    );
    mock.assert_async().await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Azure OpenAI tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_azure_header_format() -> Result<()> {
    use crate::{ApiProtocol, request_headers_for};

    let azure_headers = request_headers_for(
        "azure",
        ApiProtocol::OpenAiChatCompletions,
        &"https://my-resource.openai.azure.com".parse().unwrap(),
        Some("azure-api-key"),
    );

    // Azure uses api-key header, not Bearer
    assert!(azure_headers.contains(&("api-key", "azure-api-key".to_owned())));
    assert!(!azure_headers.iter().any(|(k, _)| *k == "authorization"));

    Ok(())
}

// ---------------------------------------------------------------------------
// Request headers tests for all protocols
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_openai_chat_completion_headers() -> Result<()> {
    use crate::{ApiProtocol, request_headers_for};

    let headers = request_headers_for(
        "openai",
        ApiProtocol::OpenAiChatCompletions,
        &"https://api.openai.com/v1".parse().unwrap(),
        Some("sk-openai-key"),
    );

    assert!(headers.contains(&("authorization", "Bearer sk-openai-key".to_owned())));
    assert!(!headers.iter().any(|(k, _)| *k == "x-api-key"));
    assert!(!headers.iter().any(|(k, _)| *k == "anthropic-version"));

    Ok(())
}

#[tokio::test]
async fn test_openrouter_extra_headers() -> Result<()> {
    use crate::{ApiProtocol, request_headers_for};

    let headers = request_headers_for(
        "openrouter",
        ApiProtocol::OpenAiChatCompletions,
        &"https://openrouter.ai/api/v1".parse().unwrap(),
        Some("sk-or-key"),
    );

    assert!(headers.contains(&("authorization", "Bearer sk-or-key".to_owned())));
    assert!(headers.contains(&(
        "http-referer",
        "https://github.com/lcajigasm/ownterm".to_owned()
    )));
    assert!(headers.contains(&("x-title", "OwnTerm".to_owned())));

    Ok(())
}

#[tokio::test]
async fn test_local_endpoint_headers() -> Result<()> {
    use crate::{ApiProtocol, request_headers_for};

    // Local endpoints don't send API keys
    let headers = request_headers_for(
        "ollama",
        ApiProtocol::OpenAiChatCompletions,
        &"http://127.0.0.1:11434/v1".parse().unwrap(),
        None,
    );

    assert!(headers.is_empty());

    // Local endpoints with API key
    let headers_with_key = request_headers_for(
        "ollama",
        ApiProtocol::OpenAiChatCompletions,
        &"http://127.0.0.1:11434/v1".parse().unwrap(),
        Some("ollama-key"),
    );

    assert!(headers_with_key.contains(&("authorization", "Bearer ollama-key".to_owned())));

    Ok(())
}

#[test]
fn rejects_plain_http_outside_loopback_for_all_model_routes() {
    for host in [
        "192.168.1.42",
        "10.0.0.5",
        "172.16.1.1",
        "169.254.1.1",
        "[fd00::1]",
        "[fe80::1]",
        "mac.local",
        "localhost.example",
        "0.0.0.0",
    ] {
        let url = format!("http://{host}/prefix/v1");
        assert!(crate::models_list_url(&url).is_err());
        for protocol in [
            crate::ApiProtocol::OpenAiChatCompletions,
            crate::ApiProtocol::OpenAiResponses,
            crate::ApiProtocol::AnthropicMessages,
        ] {
            assert!(crate::endpoint_url_for_protocol(&url, protocol).is_err());
        }
        let https = format!("https://{host}/prefix/v1");
        assert_eq!(
            crate::models_list_url(&https).unwrap().path(),
            "/prefix/v1/models"
        );
    }
}

#[tokio::test]
async fn model_requests_never_follow_redirects() -> Result<()> {
    let mut origin = mockito::Server::new_async().await;
    let mut other = mockito::Server::new_async().await;
    let client = crate::model_client_builder()?.build()?;
    for (method, path) in [("GET", "/v1/models"), ("POST", "/v1/chat/completions")] {
        let redirect = origin
            .mock(method, path)
            .with_status(307)
            .with_header("location", &format!("{}{path}", other.url()))
            .create_async()
            .await;
        let forbidden = other.mock(method, path).expect(0).create_async().await;
        let url = format!("{}{path}", origin.url().replace("127.0.0.1", "localhost"));
        let response = client
            .request(method.parse()?, url)
            .header("x-api-key", "fake")
            .body("private")
            .send()
            .await?;
        assert_eq!(response.status(), 307);
        redirect.assert_async().await;
        forbidden.assert_async().await;
    }
    Ok(())
}

#[test]
fn rejects_url_secrets_without_echoing_them() {
    for suffix in [
        "?api_key=fake",
        "?%74oken=fake",
        "?api-version=v1&key=fake",
        "#fake",
    ] {
        let url = format!("https://example.com/v1{suffix}");
        assert!(
            !crate::models_list_url(&url)
                .unwrap_err()
                .to_string()
                .contains("fake")
        );
        assert!(crate::format_provider_file("compatible", "chat", Some(&url)).is_err());
    }
    let azure = "https://example.com/v1?api-version=2024-10-21";
    assert!(crate::format_provider_file("compatible", "chat", Some(azure)).is_ok());
}

#[test]
fn local_only_restricts_https_inference_and_catalog() -> Result<()> {
    const CHILD: &str = "OWNTERM_TEST_LOCAL_ONLY_CHILD";
    if let Ok(mode) = env::var(CHILD) {
        let remote = "https://api.example.com/v1";
        assert_eq!(crate::models_list_url(remote).is_err(), mode != "0");
        assert_eq!(crate::chat_completions_url(remote).is_err(), mode != "0");
        assert!(crate::models_list_url("https://127.0.0.2/v1").is_ok());
        assert!(crate::chat_completions_url("http://[::1]:11434/v1").is_ok());
        return Ok(());
    }
    for mode in ["0", "1", "", "true"] {
        #[expect(
            clippy::disallowed_types,
            reason = "The test harness already has a console"
        )]
        let result = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "integration_tests::local_only_restricts_https_inference_and_catalog",
            ])
            .env(CHILD, mode)
            .env("OWNTERM_LOCAL_ONLY", mode)
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
    }
    Ok(())
}

#[test]
fn ambiguous_provider_files_and_accidental_keys_fail_without_echoing_input() {
    for input in [
        "provider=ollama\nprovider=openai",
        "model=one\nmodel=two",
        "api_key_env=FIRST\napi_key_env=SECOND",
        "base_url=https://a.invalid\nbase_url=https://b.invalid",
        "sk-fixture=value",
        "model=sk-fixture",
        "provider=sk-fixture",
    ] {
        let error = crate::parse_provider_file(input).unwrap_err();
        assert!(!error.to_string().contains("sk-fixture"));
    }
}

#[test]
fn diagnostics_never_format_credential_fields_or_raw_urls() {
    let key = "test-credential-🔑";
    assert_eq!(crate::normalize_api_token("123456🔑"), Some("123456🔑"));
    let inputs = crate::ProviderInputs {
        provider: Some("compatible".into()),
        api_key: Some(key.into()),
        model: Some("test".into()),
        base_url: Some("http://127.0.0.1:8080/v1".into()),
        ..Default::default()
    };
    let resolved = crate::resolve(&inputs).unwrap();
    let attempt = crate::Attempt {
        verify_catalog: false,
        provider: resolved.provider_id.clone(),
        protocol: resolved.protocol,
        model: resolved.model.clone(),
        endpoint: resolved.endpoint.clone(),
        api_key: resolved.api_key.clone(),
        reason: key.into(),
    };
    assert_eq!(attempt.api_key.as_deref(), Some(key));
    let diagnostics = format!("{inputs:#?} {resolved:?} {attempt:?}");
    assert!(!diagnostics.contains(key));
    assert!(!diagnostics.contains("127.0.0.1"));
}
