use crate::usage::Usage;
use regex::Regex;
use std::sync::LazyLock;

pub const MARKER: &str = "context capacity exceeded";

static CONTEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)context[_ ](?:length|window)[_ ]exceeded|prompt (?:is )?too long|input is too long for requested model|exceeds the context window|exceeds (?:the )?(?:model'?s )?maximum context length|input token count.*exceeds the maximum|maximum prompt length is \d+|reduce the length of the messages|maximum context length is \d+ tokens|exceeds (?:the )?maximum allowed input length of [\d,]+ tokens?|exceeds the available context size|greater than the context length|context window exceeds limit|exceeded model token limit|too large for model with \d+ maximum context length|prompt too long; exceeded (?:max )?context length|range of input length should be|input \(\d+ tokens\) is longer than the model'?s context length \(\d+ tokens\)|exceeds the limit of \d+|prompt has [\d,]+ tokens?, but the configured context size is [\d,]+ tokens?").expect("constant context pattern")
});
static OTHER_LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)rate.?limit|too many requests|throttl|billing|insufficient_quota|quota exceeded|available balance|out of budget|GoUsageLimitError|FreeUsageLimitError|Monthly usage limit|^service unavailable:").expect("constant non-context pattern")
});

pub fn raw_context_error(message: &str) -> bool {
    !OTHER_LIMIT.is_match(message) && CONTEXT.is_match(message)
}

pub fn is_context_error(message: &str) -> bool {
    message.ends_with(&format!("({MARKER})"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelLimits<'a> {
    pub provider: &'a str,
    pub id: &'a str,
    pub context_window: Option<u64>,
    pub max_tokens: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turn<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub stop_reason: &'a str,
    pub usage: Option<Usage>,
}

fn same_model(turn: &Turn<'_>, model: &ModelLimits<'_>) -> bool {
    !model.provider.is_empty()
        && !model.id.is_empty()
        && turn.provider == model.provider
        && turn.model == model.id
}

pub fn recoverable_length(turn: &Turn<'_>, model: &ModelLimits<'_>) -> bool {
    if turn.stop_reason != "length" || !same_model(turn, model) {
        return false;
    }
    let Some(usage) = turn.usage else {
        return false;
    };
    if model.max_tokens.is_some_and(|limit| limit > 0 && usage.output < limit) {
        return true;
    }
    let Some(window) = model.context_window.filter(|window| *window > 0) else {
        return false;
    };
    usage.output == 0
        && (u128::from(usage.input) + u128::from(usage.cache_read)) * 100 >= u128::from(window) * 99
}

pub fn completed_context_overflow(turn: &Turn<'_>, model: &ModelLimits<'_>) -> bool {
    if turn.stop_reason != "stop" || !same_model(turn, model) {
        return false;
    }
    let Some(window) = model.context_window.filter(|window| *window > 0) else {
        return false;
    };
    let Some(usage) = turn.usage else {
        return false;
    };
    u128::from(usage.input) + u128::from(usage.cache_read) > u128::from(window)
}

pub fn is_context_overflow(
    stop_reason: &str,
    error_message: Option<&str>,
    input_tokens: u64,
    output_tokens: u64,
    context_window: Option<u64>,
) -> bool {
    if stop_reason == "error" && error_message.is_some_and(raw_context_error) {
        return true;
    }
    let turn = Turn {
        provider: "provider",
        model: "model",
        stop_reason,
        usage: Some(Usage {
            input: input_tokens,
            output: output_tokens,
            ..Usage::default()
        }),
    };
    let model = ModelLimits {
        provider: "provider",
        id: "model",
        context_window,
        max_tokens: None,
    };
    completed_context_overflow(&turn, &model) || recoverable_length(&turn, &model)
}

