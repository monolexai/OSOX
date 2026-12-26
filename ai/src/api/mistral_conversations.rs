use super::openai_completions;
use crate::error::Error;
use crate::models::{ModelInfo, ThinkingLevel};
use crate::types::{AssistantTurn, ChatMsg, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use serde_json::Value;
use std::sync::atomic::AtomicBool;

pub fn chat_base(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    }
}

fn effective_max_tokens(model: &ModelInfo, requested: Option<u64>) -> u64 {
    requested.unwrap_or(model.max_tokens).min(model.max_tokens)
}

pub fn build_turn_body(
    origin: &ProviderOrigin,
    model: &ModelInfo,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<ThinkingLevel>,
    max_output_tokens: Option<u64>,
    stream: bool,
) -> Result<Value, Error> {
    let compat = openai_completions::CompletionsCompat::from_model(model);
    let options = openai_completions::CompletionsRequestOptions {
        provider: &origin.provider,
        api: origin.api,
        stream,
        max_output_tokens: Some(effective_max_tokens(model, max_output_tokens)),
        reasoning_effort: thinking,
        thinking_budget: None,
        compat: &compat,
    };
    openai_completions::build_completions_body(
        &origin.model,
        messages,
        tools,
        &options,
    )
}

pub fn complete_turn_for(
    base: &str,
    bearer: &str,
    origin: &ProviderOrigin,
    model: &ModelInfo,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<ThinkingLevel>,
    max_output_tokens: Option<u64>,
) -> Result<AssistantTurn, Error> {
    let compat = openai_completions::CompletionsCompat::from_model(model);
    let options = openai_completions::CompletionsRequestOptions {
        provider: &origin.provider,
        api: origin.api,
        stream: false,
        max_output_tokens: Some(effective_max_tokens(model, max_output_tokens)),
        reasoning_effort: thinking,
        thinking_budget: None,
        compat: &compat,
    };
    openai_completions::complete_turn_with_options(
        &chat_base(base),
        bearer,
        &model.id,
        messages,
        tools,
        &options,
    )
}

pub fn stream_turn_for(
    base: &str,
    bearer: &str,
    origin: &ProviderOrigin,
    model: &ModelInfo,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<ThinkingLevel>,
    max_output_tokens: Option<u64>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    let compat = openai_completions::CompletionsCompat::from_model(model);
    let options = openai_completions::CompletionsRequestOptions {
        provider: &origin.provider,
        api: origin.api,
        stream: true,
        max_output_tokens: Some(effective_max_tokens(model, max_output_tokens)),
        reasoning_effort: thinking,
        thinking_budget: None,
        compat: &compat,
    };
    openai_completions::stream_turn_with_options(
        &chat_base(base),
        bearer,
        &model.id,
        messages,
        tools,
        &options,
        abort,
        on,
    )
}

pub fn complete(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    openai_completions::complete(&chat_base(base), bearer, model, messages)
}

pub fn complete_turn(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    openai_completions::complete_turn(
        &chat_base(base),
        bearer,
        model,
        messages,
        tools,
        thinking,
    )
}

pub fn stream(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    openai_completions::stream(&chat_base(base), bearer, model, messages, on)
}

pub fn stream_text(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    openai_completions::stream_text(&chat_base(base), bearer, model, messages)
}

