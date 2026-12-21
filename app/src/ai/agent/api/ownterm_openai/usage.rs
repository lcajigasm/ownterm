use ownterm_provider::ApiProtocol;
use warp_multi_agent_api::response_event::stream_finished::TokenUsage;

/// Counts are cumulative snapshots. Anthropic reports input at message_start, then output
/// at message_delta. A retry or fallback starts a new accounting scope.
#[derive(Default)]
pub(super) struct ReportedUsage {
    input: Option<u32>,
    output: Option<u32>,
    read: Option<u32>,
    write: Option<u32>,
}

impl ReportedUsage {
    pub(super) fn observe(&mut self, protocol: ApiProtocol, data: &str) {
        if !data.contains("\"usage\"") {
            return;
        }
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(data) else {
            return;
        };
        let usage = match protocol {
            ApiProtocol::AnthropicMessages => payload.pointer("/message/usage"),
            ApiProtocol::OpenAiResponses => payload.pointer("/response/usage"),
            ApiProtocol::OpenAiChatCompletions => None,
        }
        .or_else(|| payload.get("usage"));
        let Some(usage) = usage else { return };
        let count = |field: &str| usage.pointer(field)?.as_u64()?.try_into().ok();
        match protocol {
            ApiProtocol::OpenAiChatCompletions => {
                self.input = count("/prompt_tokens").or(self.input);
                self.output = count("/completion_tokens").or(self.output);
                self.read = count("/prompt_tokens_details/cached_tokens").or(self.read);
            }
            ApiProtocol::AnthropicMessages | ApiProtocol::OpenAiResponses => {
                self.input = count("/input_tokens").or(self.input);
                self.output = count("/output_tokens").or(self.output);
                if protocol == ApiProtocol::AnthropicMessages {
                    self.read = count("/cache_read_input_tokens").or(self.read);
                    self.write = count("/cache_creation_input_tokens").or(self.write);
                } else {
                    self.read = count("/input_tokens_details/cached_tokens").or(self.read);
                }
            }
        }
    }

    pub(super) fn complete_counts(&self, protocol: ApiProtocol) -> Option<(u64, u64)> {
        let mut input = u64::from(self.input?);
        if protocol == ApiProtocol::AnthropicMessages {
            input += u64::from(self.read.unwrap_or_default())
                + u64::from(self.write.unwrap_or_default());
        }
        Some((input, u64::from(self.output?)))
    }

    pub(super) fn finish(self, protocol: ApiProtocol, model: &str) -> Vec<TokenUsage> {
        if self
            .input
            .or(self.output)
            .or(self.read)
            .or(self.write)
            .is_none()
        {
            return Vec::new();
        }
        let input_cache_read = self.read.unwrap_or_default();
        let input_cache_write = self.write.unwrap_or_default();
        let input = self.input.unwrap_or_default();
        // OpenAI already includes cached tokens in the input count.
        let total_input = match protocol {
            ApiProtocol::AnthropicMessages => input
                .saturating_add(input_cache_read)
                .saturating_add(input_cache_write),
            ApiProtocol::OpenAiChatCompletions | ApiProtocol::OpenAiResponses => input,
        };
        vec![TokenUsage {
            model_id: model.to_owned(),
            total_input,
            output: self.output.unwrap_or_default(),
            input_cache_read: input_cache_read.min(total_input),
            input_cache_write,
            ..Default::default()
        }]
    }
}
