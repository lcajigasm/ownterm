use super::{
    AIApiError, AnthropicStreamState, Arc, ChatDeltaToolCall, Duration, HISTORY_NOTICE, HashMap,
    MAX_STREAM_BYTES, MAX_TOOL_CALLS, MAX_TURN_DURATION, OpenAiResponsesStreamState,
    PendingToolCall, ResponseEvent, ResponseStream, STREAM_IDLE_TIMEOUT, StreamExt, StreamFinished,
    StreamInit, Timer, ToolDefinition, Uuid, add_messages_action, anyhow,
    build_protocol_request_body, client_action_event, complete::parse_complete,
    finished_tool_calls_with_mcp, history::TurnPlan, history::check_tool_limits,
    history::fit_request, history::truncate_middle, ownterm_tools, parse_anthropic_sse_event,
    parse_openai_responses_sse_event, parse_streaming_chunk, response_event,
    selection::LiveAttempt, stream_finished, text_action, usage::ReportedUsage,
};

pub(super) const MAX_DIAGNOSTIC_BYTES: usize = 8 * 1024;
const DIAGNOSTIC_TIMEOUT: Duration = Duration::from_secs(1);
pub(super) const CHAT_ONLY_NOTICE: &str = "This model rejected tools. Retrying in chat-only mode. Use [[omit=tools]] to start without tools.\n";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ModelIssue {
    Connection,
    Timeout,
    Catalog,
    MissingModel,
    Memory,
    Context,
    Tools,
    InvalidStream,
    Http(u16),
}

impl ModelIssue {
    fn message(self, provider: &str) -> String {
        match (self, provider) {
            (Self::Connection, "ollama") => "Cannot reach Ollama. Check that Ollama is running and confirm the API address in Model provider. The default is http://127.0.0.1:11434/v1.",
            (Self::Connection, "lmstudio") => "Cannot reach LM Studio. Check the local server in Developer and confirm the API address in Model provider. The default is http://127.0.0.1:1234/v1.",
            (Self::Connection, _) => "Cannot connect to model provider. Check the endpoint and TLS certificate.",
            (Self::Timeout, _) => "Model connection timed out. Check the server and whether the model is still loading.",
            (Self::Catalog, _) => "The local model catalog is unavailable. Check the API base URL or select a specific model if the server does not support /models.",
            (Self::MissingModel, "ollama") => "The selected model is unavailable in Ollama. Run ollama list, then select an installed model using its exact name and tag.",
            (Self::MissingModel, "lmstudio") => "The selected model is unavailable in LM Studio. Load a model in Developer, refresh the model list and select its exact identifier.",
            (Self::MissingModel, _) => "The model is unavailable. Check the exact model identifier and refresh the model list.",
            (Self::Memory, _) => "Insufficient memory to load or run the model. Unload other models or select a smaller model or context window.",
            (Self::Context, _) => "The request exceeds the model's context window. Start a new conversation or use [[omit=history,files,blocks]] to reduce the input.",
            (Self::Tools, _) => "The model does not support the requested tools. Start a new chat with [[omit=tools]] or choose a model with tool support.",
            (Self::InvalidStream, _) => "Model stream interrupted or invalid. Pending tools were discarded.",
            (Self::Http(status), _) => return format!("Model provider returned HTTP {status}"),
        }.to_owned()
    }
}

// Diagnostics never interpolate provider text. Match only error fields, even when a server
// includes other fields containing a prompt, a credential or a model response.
pub(super) fn diagnostic_issue(body: &[u8]) -> Option<ModelIssue> {
    if body.len() > MAX_DIAGNOSTIC_BYTES {
        return None;
    }
    let payload: serde_json::Value = serde_json::from_slice(body).ok()?;
    let error = payload
        .get("error")
        .or_else(|| payload.pointer("/response/error"))
        .unwrap_or(&payload);
    let classify = |text: &str| {
        let lower = text.to_ascii_lowercase();
        let has = |markers: &[&str]| markers.iter().any(|marker| lower.contains(marker));
        if has(&[
            "out of memory",
            "out_of_memory",
            "insufficient memory",
            "insufficient system memory",
            "not enough memory",
            "requires more system memory",
            "failed to allocate",
            "unable to allocate",
            "insufficient vram",
        ]) {
            Some(ModelIssue::Memory)
        } else if has(&[
            "context_length_exceeded",
            "context length exceeded",
            "exceeds the context",
            "exceeds the model's context",
            "maximum context length",
            "context window exceeded",
            "context size exceeded",
            "context overflow",
            "context length of only",
            "prompt is too long",
            "input is too long",
            "too many tokens",
            "n_ctx is too small",
        ]) {
            Some(ModelIssue::Context)
        } else if has(&[
            "model_not_found",
            "model_not_loaded",
            "no models loaded",
            "no model loaded",
            "no loaded model",
            "model is not loaded",
            "model not found",
            "unknown model",
            "no matching model",
        ]) || (lower.contains("model ")
            && has(&[" not found", " not loaded", "does not exist"]))
        {
            Some(ModelIssue::MissingModel)
        } else if has(&[
            "unsupported_tools",
            "tools_not_supported",
            "unsupported parameter: 'tools'",
            "does not support tools",
            "does not support tool calling",
            "does not support function calling",
            "tools are not supported",
            "tool calling is not supported",
            "tool use is not supported",
            "function calling is not supported",
        ]) {
            Some(ModelIssue::Tools)
        } else {
            None
        }
    };
    [
        error.get("code"),
        error.get("type"),
        error.get("message"),
        Some(error),
    ]
    .into_iter()
    .flatten()
    .filter_map(serde_json::Value::as_str)
    .find_map(classify)
}

async fn complete_body(response: reqwest::Response, limit: usize) -> anyhow::Result<String> {
    let overflow = || anyhow!("Model response exceeded its size limit");
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(overflow());
    }
    let mut bytes = Vec::new();
    let mut stream = Box::pin(response.bytes_stream());
    loop {
        match next_or_idle(&mut stream, STREAM_IDLE_TIMEOUT).await {
            Some(Some(Ok(chunk))) => {
                if chunk.len() > limit - bytes.len() {
                    return Err(overflow());
                }
                bytes.extend_from_slice(&chunk);
            }
            Some(None) => {
                return String::from_utf8(bytes).map_err(|_| anyhow!("Invalid response encoding"));
            }
            Some(Some(Err(_))) => return Err(anyhow!("Model response interrupted")),
            None => return Err(anyhow!("Model response timed out")),
        }
    }
}

async fn response_issue(response: reqwest::Response) -> Option<ModelIssue> {
    if response
        .content_length()
        .is_some_and(|size| size > MAX_DIAGNOSTIC_BYTES as u64)
    {
        return None;
    }
    let read = async move {
        let mut bytes = Vec::new();
        let mut stream = Box::pin(response.bytes_stream());
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.ok()?;
            if chunk.len() > MAX_DIAGNOSTIC_BYTES - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        diagnostic_issue(&bytes)
    };
    match futures::future::select(Box::pin(read), Box::pin(Timer::after(DIAGNOSTIC_TIMEOUT))).await
    {
        futures::future::Either::Left((issue, _)) => issue,
        futures::future::Either::Right(_) => None,
    }
}

async fn request_issue(error: reqwest_eventsource::Error) -> ModelIssue {
    use reqwest_eventsource::Error;
    match error {
        Error::InvalidStatusCode(status, response) => match status.as_u16() {
            400 | 404 | 409 | 413 | 422 | 500 | 501 | 503 | 507 => response_issue(response)
                .await
                .unwrap_or(ModelIssue::Http(status.as_u16())),
            code => ModelIssue::Http(code),
        },
        Error::InvalidContentType(_, response) => response_issue(response)
            .await
            .unwrap_or(ModelIssue::InvalidStream),
        Error::Transport(error) if error.is_timeout() => ModelIssue::Timeout,
        #[cfg(not(target_family = "wasm"))]
        Error::Transport(error) if error.is_connect() => ModelIssue::Connection,
        _ => ModelIssue::InvalidStream,
    }
}

/// Waits for the next stream item, or `None` when the endpoint stays silent for `idle`.
pub(super) async fn next_or_idle<S>(stream: &mut S, idle: Duration) -> Option<Option<S::Item>>
where
    S: futures::Stream + Unpin,
{
    match futures::future::select(stream.next(), Box::pin(Timer::after(idle))).await {
        futures::future::Either::Left((item, _)) => Some(item),
        futures::future::Either::Right(_) => None,
    }
}

/// Merges one streamed tool-call fragment into the calls collected so far.
pub(super) fn merge_tool_call_delta(
    pending: &mut Vec<PendingToolCall>,
    delta: ChatDeltaToolCall,
) -> bool {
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
    if index >= MAX_TOOL_CALLS {
        return false;
    }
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
    true
}

#[cfg(test)]
pub(super) fn stream_turn(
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
    )
}

async fn local_catalog(spec: &LiveAttempt) -> anyhow::Result<Vec<String>> {
    // A listener on the configured port may be unrelated. Probe without credentials or context.
    let catalog =
        ownterm_provider::ModelCatalog::new(&spec.provider_id, Some(spec.endpoint.as_str()), None)?;
    catalog.fetch(None).await
}

// A credential echoed by a server can span several SSE events. Keep only a potential
// prefix until the next event disambiguates it, so normal streaming remains immediate.
pub(super) fn safe_stream_text(
    mut text: String,
    pending: &mut String,
    key: Option<&str>,
) -> anyhow::Result<String> {
    let Some(key) = key.and_then(ownterm_provider::normalize_api_token) else {
        return Ok(text);
    };
    if !pending.is_empty() {
        text.insert_str(0, pending);
        pending.clear();
    }
    anyhow::ensure!(
        !text.contains(key),
        "The provider echoed a credential. Response stopped and pending tools discarded."
    );
    let start = text.len().saturating_sub(key.len() - 1);
    if let Some((index, _)) = text
        .char_indices()
        .rev()
        .take_while(|(offset, _)| *offset >= start)
        .filter(|(offset, _)| key.starts_with(&text[*offset..]))
        .last()
    {
        *pending = text.split_off(index);
    }
    Ok(text)
}

pub(super) fn tool_echoes_key(call: &PendingToolCall, key: &str) -> bool {
    if call.id.contains(key) || call.name.contains(key) || call.arguments.contains(key) {
        return true;
    }
    fn contains_token(value: &serde_json::Value, key: &str) -> bool {
        use serde_json::Value;
        match value {
            Value::String(text) => text.contains(key),
            Value::Array(values) => values.iter().any(|entry| contains_token(entry, key)),
            Value::Object(entries) => entries
                .iter()
                .any(|(name, entry)| name.contains(key) || contains_token(entry, key)),
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        }
    }
    // Re-serializing arguments would escape quotes and backslashes in the credential again.
    serde_json::from_str::<serde_json::Value>(&call.arguments)
        .is_ok_and(|args| contains_token(&args, key))
}

pub(super) fn guard_turn(
    mut stream: ResponseStream,
    mut cancellation: futures::channel::oneshot::Receiver<()>,
    limit: Duration,
) -> ResponseStream {
    use futures::future::{Either, select};

    Box::pin(async_stream::stream! {
        let mut deadline = Box::pin(Timer::after(limit));
        loop {
            let next = select(&mut deadline, stream.next());
            let item = match select(&mut cancellation, next).await {
                Either::Left(_) => return,
                Either::Right((Either::Left(_), _)) => None,
                Either::Right((Either::Right((item, _)), _)) => Some(item),
            };
            // A cancellation can arrive while a buffered tool call is being assembled.
            if !matches!(cancellation.try_recv(), Ok(None)) {
                return;
            }
            match item {
                Some(Some(event)) => yield event,
                Some(None) => return,
                None => {
                    drop(stream);
                    yield Err(Arc::new(AIApiError::Other(anyhow!("Model request exceeded its time limit"))));
                    return;
                }
            }
        }
    })
}

pub(super) fn stream_turn_with_mcp(
    plan: TurnPlan,
    attempts: Vec<LiveAttempt>,
    mcp_tools: Vec<ToolDefinition>,
    mcp_tool_servers: HashMap<String, String>,
    request_id: String,
    conversation_id: String,
    cancellation_rx: futures::channel::oneshot::Receiver<()>,
) -> ResponseStream {
    let TurnPlan {
        budget,
        task_id,
        opening_actions,
        messages,
        routing_prompt: _,
        preview,
        tools_allowed,
    } = plan;
    let message_id = Uuid::new_v4().to_string();
    let mut tools = Vec::new();
    if tools_allowed {
        tools = ownterm_tools();
        tools.extend(mcp_tools);
    }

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

        if preview {
            let mut report = String::from("Local preview. No inference sent. Remove [[preview]] to send.\n");
            for spec in &attempts {
                let (fitted, trimmed) = match fit_request(&messages, &tools, spec) {
                    Ok(value) => value,
                    Err(error) => {
                        yield Err(Arc::new(AIApiError::Other(error)));
                        return;
                    }
                };
                let mut body = build_protocol_request_body(spec.protocol, &spec.model, &fitted, &tools);
                if let Some(policy) = budget
                    && let Err(reason) = policy.prepare(spec, &mut body) {
                    report.push_str(reason);
                }
                let json = serde_json::to_string_pretty(&body).unwrap_or_default();
                report.push_str(&format!("\n{} · {} · {} bytes · trimmed={trimmed}\n", spec.endpoint.origin().ascii_serialization(), spec.model, json.len()));
                report.push_str(&truncate_middle(&json, 32000));
            }
            let mut started = false;
            yield Ok(client_action_event(text_action(&mut started, &task_id, &request_id, &message_id, report)));
            yield Ok(ResponseEvent {
                r#type: Some(response_event::Type::Finished(StreamFinished {
                    reason: Some(stream_finished::Reason::Done(stream_finished::Done {})),
                    ..Default::default()
                })),
            });
            return;
        }

        let client = match ownterm_provider::model_client_builder()
            .and_then(|builder| http_client::Client::external_from_builder(builder).map_err(Into::into))
        {
            Ok(client) => client,
            Err(error) => {
                yield Err(Arc::new(AIApiError::Other(error)));
                return;
            }
        };
        let mut started_message = false;
        let mut remaining_bytes = MAX_STREAM_BYTES;
        let mut pending_tool_calls: Vec<PendingToolCall> = Vec::new();
        let mut finish_reason: Option<String>;
        let mut usage;
        let mut attempt_at = 0usize;
        let mut retry_reason = "";
        let mut local_catalogs = HashMap::new();
        let mut send_tools = true;

        'attempts: loop {
            // Recheck cancellation before probing another provider, even for buffered failures.
            futures_lite::future::yield_now().await;
            let spec = &attempts[attempt_at];
            if spec.verify_catalog {
                let ids = match local_catalogs.entry(spec.endpoint.clone()) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(local_catalog(spec).await.map_err(|error| {
                            match error.downcast_ref::<reqwest::Error>() {
                                Some(error) if error.is_timeout() => ModelIssue::Timeout,
                                #[cfg(not(target_family = "wasm"))]
                                Some(error) if error.is_connect() => ModelIssue::Connection,
                                _ => ModelIssue::Catalog,
                            }
                        }))
                    }
                };
                let unavailable = match ids {
                    Ok(models) if models.contains(&spec.model) => None,
                    Ok(_) => Some(ModelIssue::MissingModel),
                    Err(issue) => Some(*issue),
                };
                if let Some(issue) = unavailable {
                    if attempt_at + 1 == attempts.len() {
                        yield Err(Arc::new(AIApiError::Other(anyhow!(issue.message(&spec.provider_id)))));
                        return;
                    }
                    retry_reason = "local model unavailable";
                    attempt_at += 1;
                    send_tools = true;
                    continue 'attempts;
                }
            }
            pending_tool_calls.clear();
            finish_reason = None;
            usage = ReportedUsage::default();
            let active_tools = if send_tools {
                tools.as_slice()
            } else {
                &[]
            };
            let (fitted, trimmed) = match fit_request(&messages, active_tools, spec) {
                Ok(fit) => fit,
                Err(error) => {
                    yield Err(Arc::new(AIApiError::Other(error)));
                    return;
                }
            };
            let mut request_body = build_protocol_request_body(
                spec.protocol,
                &spec.model,
                &fitted,
                active_tools,
            );
            if spec.announce && send_tools {
                let reason = if spec.reason.is_empty() {
                    format!("Fixed model: {}/{}", spec.provider_id, spec.model)
                } else if retry_reason.is_empty() {
                    spec.reason.clone()
                } else {
                    format!("{} · {retry_reason}", spec.reason)
                };
                if !spec.reason.is_empty() {
                    ownterm_provider::record_last_choice(&reason);
                }
                yield Ok(client_action_event(text_action(
                    &mut started_message,
                    &task_id,
                    &request_id,
                    &message_id,
                    format!("{reason} ({})\n", spec.endpoint.origin().ascii_serialization()),
                )));
            }
            if !send_tools && !tools.is_empty() {
                yield Ok(client_action_event(text_action(
                    &mut started_message, &task_id, &request_id, &message_id, CHAT_ONLY_NOTICE.to_owned(),
                )));
            }
            let quote = match budget.map(|policy| policy.prepare(spec, &mut request_body)).transpose() {
                Ok(quote) => quote,
                Err(reason) => {
                    yield Err(Arc::new(AIApiError::Other(anyhow!(reason))));
                    return;
                }
            };
            let estimated_input = quote.map(|_| serde_json::to_vec(&request_body).unwrap_or_default().len().div_ceil(3));
            let mut builder = client.post(spec.endpoint.clone()).json(&request_body);
            for (header_name, header_value) in ownterm_provider::request_headers_for(
                &spec.provider_id,
                spec.protocol,
                &spec.endpoint,
                spec.api_key.as_deref(),
            ) {
                builder = builder.header(header_name, header_value);
            }
            futures_lite::future::yield_now().await;
            let reservation = match budget.zip(quote).map(|(policy, quote)| policy.reserve(quote)).transpose() {
                Ok(reservation) => reservation,
                Err(reason) => {
                    yield Err(Arc::new(AIApiError::Other(anyhow!(reason))));
                    return;
                }
            };
            let mut events = builder.eventsource();
            let mut committed = false;
            let mut withheld = String::new();
            let mut anthropic_state = AnthropicStreamState::default();
            let mut responses_state = OpenAiResponsesStreamState::default();

            let mut batch_size = 0;
            loop {
                // A stream of immediately ready deltas may otherwise monopolize a single poll.
                if batch_size == 64 {
                    futures_lite::future::yield_now().await;
                    batch_size = 0;
                }
                batch_size += 1;
                let next = next_or_idle(&mut events, STREAM_IDLE_TIMEOUT).await;
                let Some(event) = next else {
                    if !committed && attempt_at + 1 < attempts.len() {
                        retry_reason = "idle timeout";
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
                    yield Err(Arc::new(AIApiError::Other(anyhow!("Model stream ended before completion"))));
                    return;
                };
                let (body, event_name, complete) = match event {
                    Ok(reqwest_eventsource::Event::Open) => continue,
                    Ok(reqwest_eventsource::Event::Message(message)) => (message.data, message.event, false),
                    Err(reqwest_eventsource::Error::InvalidContentType(header, response))
                        if response.status() == reqwest::StatusCode::OK
                            && header.to_str().ok().and_then(|value| value.split(';').next())
                                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json")) =>
                    {
                        let body = match complete_body(response, remaining_bytes).await {
                            Ok(body) => body,
                            Err(error) => {
                                yield Err(Arc::new(AIApiError::Other(error)));
                                return;
                            }
                        };
                        (body, String::new(), true)
                    }
                    Err(error) => {
                        let failure = match &error {
                            reqwest_eventsource::Error::InvalidStatusCode(status, _) =>
                                ownterm_provider::classify_failure(Some(status.as_u16()), ""),
                            reqwest_eventsource::Error::Transport(error) if error.is_timeout() =>
                                ownterm_provider::AttemptFailure::Timeout,
                            _ => ownterm_provider::AttemptFailure::Error,
                        };
                        let issue = request_issue(error).await;
                        if !committed && !active_tools.is_empty() && issue == ModelIssue::Tools {
                            send_tools = false;
                            continue 'attempts;
                        }
                        if !committed
                            && attempt_at + 1 < attempts.len()
                            && ownterm_provider::should_fallback(failure)
                        {
                            retry_reason = match failure {
                                ownterm_provider::AttemptFailure::RateLimit => "rate limited",
                                ownterm_provider::AttemptFailure::Timeout => "timeout",
                                ownterm_provider::AttemptFailure::Error => "request failed",
                            };
                            attempt_at += 1;
                            send_tools = true;
                            continue 'attempts;
                        }
                        yield Err(Arc::new(AIApiError::Other(anyhow!(issue.message(&spec.provider_id)))));
                        return;
                    }
                };
                let Some(remaining) = remaining_bytes.checked_sub(body.len()) else {
                    yield Err(Arc::new(AIApiError::Other(anyhow!("Model response exceeded its size limit"))));
                    return;
                };
                remaining_bytes = remaining;
                let data = body.trim();
                if !complete && data.is_empty() {
                    continue;
                }
                if !complete && data == "[DONE]" && matches!(spec.protocol, ownterm_provider::ApiProtocol::OpenAiChatCompletions) {
                    break;
                }
                usage.observe(spec.protocol, data);
                let parsed_result = if complete {
                    parse_complete(spec.protocol, data).map(Some)
                } else {
                    match spec.protocol {
                    ownterm_provider::ApiProtocol::OpenAiChatCompletions if event_name == "error" => {
                        Err(anyhow!("The model returned a streaming error"))
                    }
                    ownterm_provider::ApiProtocol::OpenAiChatCompletions => {
                        parse_streaming_chunk(data)
                    }
                    ownterm_provider::ApiProtocol::AnthropicMessages => {
                        parse_anthropic_sse_event(&event_name, data, &mut anthropic_state)
                    }
                    ownterm_provider::ApiProtocol::OpenAiResponses => {
                        parse_openai_responses_sse_event(
                            &event_name,
                            data,
                            &mut responses_state,
                        )
                    }
                    }
                };
                match parsed_result {
                    Ok(Some(mut parsed)) => {
                        if let Some(text) = parsed.text.take() {
                            match safe_stream_text(text, &mut withheld, spec.api_key.as_deref()) {
                                Ok(safe) => parsed.text = Some(safe),
                                Err(error) => {
                                    yield Err(Arc::new(AIApiError::Other(error)));
                                    return;
                                }
                            }
                        }
                        if let Some(reason) = parsed.finish_reason {
                            match reason.as_str() {
                                "message_stop" if spec.protocol == ownterm_provider::ApiProtocol::AnthropicMessages => break,
                                "response.completed" if spec.protocol == ownterm_provider::ApiProtocol::OpenAiResponses => {
                                    finish_reason = Some(reason);
                                    if !complete { break; }
                                }
                                "tool_calls" | "tool_use" | "stop" | "end_turn" | "stop_sequence" => {
                                    finish_reason = Some(reason);
                                }
                                _ => {
                                    if let Some(text) = parsed.text {
                                        yield Ok(client_action_event(text_action(
                                            &mut started_message, &task_id, &request_id, &message_id, text,
                                        )));
                                    }
                                    let detail = match reason.as_str() {
                                        "length" | "max_output_tokens" => "output limit reached",
                                        "content_filter" => "content filtered",
                                        "refusal" => "model refused",
                                        _ => "incomplete response",
                                    };
                                    yield Err(Arc::new(AIApiError::Other(anyhow!("Model stopped early ({detail}). Pending tools were discarded."))));
                                    return;
                                }
                            }
                        }
                        if parsed.text.is_none() && parsed.tool_calls.is_none() {
                            continue;
                        }
                        if !committed && trimmed {
                            yield Ok(client_action_event(text_action(
                                &mut started_message, &task_id, &request_id, &message_id,
                                HISTORY_NOTICE.to_owned(),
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
                            if !merge_tool_call_delta(&mut pending_tool_calls, delta) {
                                yield Err(Arc::new(AIApiError::Other(anyhow!("Too many tool calls in model response"))));
                                return;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(_) => {
                        let issue = diagnostic_issue(data.as_bytes()).unwrap_or(ModelIssue::InvalidStream);
                        if !committed && !active_tools.is_empty() && issue == ModelIssue::Tools {
                            send_tools = false;
                            continue 'attempts;
                        }
                        if !committed && attempt_at + 1 < attempts.len() {
                            retry_reason = "invalid stream";
                            attempt_at += 1;
                            send_tools = true;
                            continue 'attempts;
                        }
                        yield Err(Arc::new(AIApiError::Other(anyhow!(issue.message(&spec.provider_id)))));
                        return;
                    }
                }
                if complete {
                    break;
                }
            }
            if !withheld.is_empty() {
                yield Ok(client_action_event(text_action(
                    &mut started_message, &task_id, &request_id, &message_id, withheld,
                )));
            }
            if !committed && attempt_at + 1 < attempts.len() {
                retry_reason = "empty response";
                attempt_at += 1;
                send_tools = true;
                continue 'attempts;
            }
            if let Some((reservation, estimate)) = reservation.zip(estimated_input) {
                let report = if let Some((input, output)) = usage.complete_counts(spec.protocol) {
                    if let Err(reason) = reservation.settle(input, output) {
                        yield Err(Arc::new(AIApiError::Other(anyhow!(reason))));
                        return;
                    }
                    format!("Estimated input: {estimate} tokens. Provider reported {input} input and {output} output tokens.")
                } else {
                    format!("Estimated input: {estimate} tokens. Usage incomplete. Full budget reservation retained.")
                };
                yield Ok(client_action_event(text_action(
                    &mut started_message, &task_id, &request_id, &message_id, format!("\n\n{report}\n"),
                )));
            }
            break;
        }

        if let Some(key) = attempts[attempt_at].api_key.as_deref().and_then(ownterm_provider::normalize_api_token)
            && pending_tool_calls.iter().any(|call| tool_echoes_key(call, key))
        {
            yield Err(Arc::new(AIApiError::Other(anyhow!("The provider echoed a credential in a tool call. Nothing was run."))));
            return;
        }
        if !pending_tool_calls.is_empty() && (!send_tools || !tools_allowed) {
            yield Err(Arc::new(AIApiError::Other(anyhow!("The model requested tools in a chat-only response. Nothing was run."))));
            return;
        }
        if !pending_tool_calls.is_empty()
            && !matches!((attempts[attempt_at].protocol, finish_reason.as_deref()),
                (ownterm_provider::ApiProtocol::OpenAiChatCompletions, Some("tool_calls"))
                | (ownterm_provider::ApiProtocol::AnthropicMessages, Some("tool_use"))
                | (ownterm_provider::ApiProtocol::OpenAiResponses, Some("response.completed")))
        {
            yield Err(Arc::new(AIApiError::Other(anyhow!("Missing tool completion marker. Pending tools were discarded."))));
            return;
        }
        let (tool_messages, notices) = finished_tool_calls_with_mcp(
            pending_tool_calls,
            finish_reason.as_deref(),
            &task_id,
            &request_id,
            &mcp_tool_servers,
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
        if let Err(error) = check_tool_limits(&messages, &tool_messages) {
            yield Err(Arc::new(AIApiError::Other(error)));
            return;
        }
        if !tool_messages.is_empty() {
            futures_lite::future::yield_now().await;
            yield Ok(client_action_event(add_messages_action(&task_id, tool_messages)));
        }

        yield Ok(ResponseEvent {
            r#type: Some(response_event::Type::Finished(StreamFinished {
                token_usage: usage.finish(attempts[attempt_at].protocol, &attempts[attempt_at].model),
                reason: Some(stream_finished::Reason::Done(stream_finished::Done {})),
                ..Default::default()
            })),
        });
    };

    guard_turn(Box::pin(output), cancellation_rx, MAX_TURN_DURATION)
}
