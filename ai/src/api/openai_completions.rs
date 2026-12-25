use crate::budget::BudgetRequest;
use crate::error::Error;
use crate::models::{
    ChatTemplateValue, ChatTemplateVariable, MaxTokensField, ModelCompat, ModelInfo,
    ThinkingFormat, ThinkingLevel, ThinkingLevelMap, ThinkingTokenBudgetField, ThinkingVariable,
};
use crate::provider_content::{CompletionsReasoningField, ProviderContent};
use crate::types::{
    Api, AssistantTurn, ChatMsg, InputContentBlock, LlmMsg, ProviderOrigin, StreamEvent, ToolCall,
    ToolSpec,
};
use crate::utils::event_stream::parse_data_line;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const THINK: &str = "<think>";
const THOUGHT: &str = "</think>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MistralReasoningMode {
    PromptMode,
    ReasoningEffort,
}

pub fn chat_completions_url(base: &str) -> String {
    format!("{}/chat/completions", base.trim_end_matches('/'))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CompletionsCompat<'a> {
    pub model_supports_reasoning: bool,
    pub thinking_level_map: Option<&'a ThinkingLevelMap>,
    pub model_compat: Option<&'a ModelCompat>,
    pub mistral_reasoning_mode: Option<MistralReasoningMode>,
    pub leaves_thinking: bool,
    model_info: Option<&'a ModelInfo>,
}

impl<'a> CompletionsCompat<'a> {
    pub fn custom(model_supports_reasoning: bool) -> Self {
        Self { model_supports_reasoning, ..Self::default() }
    }

    pub fn from_model(model: &'a ModelInfo) -> Self {
        Self {
            model_supports_reasoning: model.reasoning,
            thinking_level_map: model.thinking_level_map.as_ref(),
            model_compat: model.compat.as_ref(),
            mistral_reasoning_mode: if model.api == Api::MistralConversations && model.reasoning {
                Some(if matches!(
                    model.id.as_str(),
                    "mistral-small-2603" | "mistral-small-latest" | "zai-glm-5-2"
                ) || model.id.starts_with("mistral-medium-") {
                    MistralReasoningMode::ReasoningEffort
                } else {
                    MistralReasoningMode::PromptMode
                })
            } else {
                None
            },
            leaves_thinking: false,
            model_info: Some(model),
        }
    }

    fn settings(self) -> Option<&'a ModelCompat> {
        self.model_compat
    }

    fn max_tokens_field(self, api: Api) -> MaxTokensField {
        self.settings()
            .and_then(|compat| compat.max_tokens_field)
            .unwrap_or_else(|| {
                if api == Api::MistralConversations {
                    MaxTokensField::MaxTokens
                } else {
                    MaxTokensField::MaxCompletionTokens
                }
            })
    }

    fn thinking_format(self) -> ThinkingFormat {
        self.settings()
            .and_then(|compat| compat.thinking_format)
            .unwrap_or(ThinkingFormat::Openai)
    }

    fn supports_reasoning_effort(self) -> bool {
        self.settings()
            .and_then(|compat| compat.supports_reasoning_effort)
            .unwrap_or(true)
    }

    fn supports_usage_in_streaming(self) -> bool {
        self.settings()
            .and_then(|compat| compat.supports_usage_in_streaming)
            .unwrap_or(true)
    }

    fn requires_reasoning_content(self) -> bool {
        self.settings()
            .and_then(|compat| compat.requires_reasoning_content_on_assistant_messages)
            .unwrap_or(false)
    }

    fn requires_thinking_as_text(self) -> bool {
        self.settings()
            .and_then(|compat| compat.requires_thinking_as_text)
            .unwrap_or(false)
    }

    fn zai_tool_stream(self) -> bool {
        self.settings()
            .and_then(|compat| compat.zai_tool_stream)
            .unwrap_or(false)
    }

    fn mistral_effort(self, level: ThinkingLevel) -> &'a str {
        self.thinking_level_map
            .and_then(|levels| levels.get(&level))
            .and_then(Option::as_deref)
            .filter(|value| matches!(*value, "none" | "high"))
            .unwrap_or("high")
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CompletionsRequestOptions<'request, 'model> {
    pub provider: &'request str,
    pub api: Api,
    pub stream: bool,
    pub max_output_tokens: Option<u64>,
    pub reasoning_effort: Option<ThinkingLevel>,
    pub thinking_budget: Option<u64>,
    pub compat: &'request CompletionsCompat<'model>,
}

impl<'request, 'model> CompletionsRequestOptions<'request, 'model> {
    pub fn streaming(
        provider: &'request str,
        compat: &'request CompletionsCompat<'model>,
    ) -> Self {
        Self {
            provider,
            api: Api::OpenaiCompletions,
            stream: true,
            max_output_tokens: None,
            reasoning_effort: None,
            thinking_budget: None,
            compat,
        }
    }
}

fn parse_legacy_thinking(value: Option<&str>) -> Option<ThinkingLevel> {
    let value = value.map(str::trim).filter(|value| !value.is_empty())?;
    let normalized = value.to_ascii_lowercase();
    let level = ThinkingLevel::parse(&normalized).ok()?;
    (level != ThinkingLevel::Off).then_some(level)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionsOutputPart {
    Text,
    Thinking,
    ToolCall(usize),
}

#[derive(Debug)]
pub struct CompletionsStreamResult {
    pub turn: AssistantTurn,
    pub reasoning_alias: Option<CompletionsReasoningField>,
    pub content_order: Vec<CompletionsOutputPart>,
}

fn json_agent() -> ureq::Agent {
    let builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_write(Duration::from_secs(30));
    match crate::request_settings::read_timeout(Some(Duration::from_secs(30))) {
        Some(timeout) => builder.timeout_read(timeout),
        None => builder,
    }.build()
}

fn stream_agent() -> ureq::Agent {
    let builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_write(Duration::from_secs(30));
    match crate::request_settings::read_timeout(Some(Duration::from_secs(30))) {
        Some(timeout) => builder.timeout_read(timeout),
        None => builder,
    }.build()
}

fn require_content_type(
    response: &ureq::Response,
    expected: &str,
    family: &'static str,
) -> Result<(), Error> {
    let actual = response
        .header("Content-Type")
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if actual.is_none_or(|actual| !actual.eq_ignore_ascii_case(expected)) {
        return Err(Error::Model(
            format!("{family} returned an unexpected content type").into(),
        ));
    }
    Ok(())
}

pub fn complete(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    let msgs: Vec<Value> = messages
        .iter()
        .map(|m| json!({"role": m.role, "content": m.text}))
        .collect();
    let resp = json_agent().post(&chat_completions_url(base))
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("Content-Type", "application/json")
        .send_budgeted_json(json!({"model": model, "messages": msgs, "stream": false}))?;
    require_content_type(&resp, "application/json", "Chat Completions response")?;
    let v: Value = crate::budget::read_json(resp)?;
    let turn=response_turn(&v)?;
    if turn.stop_reason!="stop" {return Err(Error::Limited("Chat Completions text did not complete normally".into()));}
    Ok(turn.text)
}

fn image_url_block(img: &crate::types::ImageBlock) -> Value {
    json!({
        "type": "image_url",
        "image_url": {"url": format!("data:{};base64,{}", img.mime_type, img.data)}
    })
}

fn current_origin(
    model: &str,
    options: &CompletionsRequestOptions<'_, '_>,
) -> ProviderOrigin {
    ProviderOrigin::new(options.provider, model, options.api)
}

fn reasoning_field_name(field: CompletionsReasoningField) -> &'static str {
    match field {
        CompletionsReasoningField::ReasoningContent => "reasoning_content",
        CompletionsReasoningField::Reasoning => "reasoning",
        CompletionsReasoningField::ReasoningText => "reasoning_text",
    }
}

fn is_same_origin(origin: Option<&ProviderOrigin>, current: &ProviderOrigin) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    origin == current
}

fn append_request_text(target: &mut String, text: &str) -> Result<(), Error> {
    let next = target
        .len()
        .checked_add(text.len())
        .ok_or_else(|| Error::Limited("provider request text byte limit".into()))?;
    if target.capacity() < next {
        target
            .try_reserve(next.saturating_sub(target.len()))
            .map_err(|_| Error::Limited("provider request text allocation unavailable".into()))?;
    }
    target.push_str(text);
    Ok(())
}

fn user_content(message: &LlmMsg) -> Value {
    if message.ordered_content.is_none() && message.images.is_empty() {
        return json!(message.text);
    }
    let blocks = message.input_content_blocks();
    Value::Array(
        blocks
            .iter()
            .filter(|block| !matches!(block, InputContentBlock::Text(text) if text.is_empty()))
            .map(|block| match block {
                InputContentBlock::Text(text) => json!({"type":"text","text":text}),
                InputContentBlock::Image(image) => image_url_block(image),
            })
            .collect(),
    )
}

fn instruction_content(message: &LlmMsg) -> Result<String, Error> {
    let mut text = String::new();
    for block in message.input_content_blocks() {
        match block {
            InputContentBlock::Text(part) => append_request_text(&mut text, part.as_str())?,
            InputContentBlock::Image(_) => {}
        }
    }
    Ok(text)
}

fn tool_result_parts(message: &LlmMsg) -> Result<(String, Vec<Value>), Error> {
    let mut text = String::new();
    let mut images = Vec::new();
    if message.ordered_content.is_none() && message.images.is_empty() {
        append_request_text(&mut text, message.text.as_str())?;
        return Ok((text,images));
    }
    let mut text_blocks = 0usize;
    for block in message.input_content_blocks() {
        match block {
            InputContentBlock::Text(part) => {
                if text_blocks > 0 {
                    append_request_text(&mut text, "\n")?;
                }
                append_request_text(&mut text, part.as_str())?;
                text_blocks += 1;
            }
            InputContentBlock::Image(image) => images.push(image_url_block(&image)),
        }
    }
    Ok((text, images))
}

fn take_utf16_prefix(value: &str, maximum: usize) -> String {
    let units: Vec<u16> = value.encode_utf16().take(maximum).collect();
    String::from_utf16_lossy(&units)
}

fn sanitize_tool_id_component(value: &str) -> String {
    value
        .encode_utf16()
        .map(|unit| {
            if unit <= u16::from(u8::MAX)
                && ((unit as u8).is_ascii_alphanumeric()
                    || matches!(unit as u8, b'_' | b'-'))
            {
                char::from(unit as u8)
            } else {
                '_'
            }
        })
        .collect()
}

pub fn normalize_completions_tool_id(id: &str, provider: &str) -> String {
    if provider == "mistral" {
        return derive_mistral_tool_id(id, 0);
    }
    if let Some((call, item)) = id.split_once('|') {
        let call = sanitize_tool_id_component(call);
        let item = sanitize_tool_id_component(item);
        let combined = if item.is_empty() {
            call.clone()
        } else {
            format!("{call}_{item}")
        };
        if combined.len() <= 40 {
            return combined;
        }
        let hash = short_hash(id);
        let hash = &hash[..hash.len().min(8)];
        let prefix_len = 40usize.saturating_sub(hash.len() + 1).max(1);
        return format!("{}_{}", &call[..call.len().min(prefix_len)], hash);
    }
    if provider == "openai" && id.encode_utf16().count() > 40 {
        take_utf16_prefix(id, 40)
    } else {
        id.to_owned()
    }
}

const MISTRAL_TOOL_CALL_ID_LENGTH: usize = 9;

fn derive_mistral_tool_id(id: &str, attempt: usize) -> String {
    let normalized: String = id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    if attempt == 0 && normalized.len() == MISTRAL_TOOL_CALL_ID_LENGTH {
        return normalized;
    }
    let base = if normalized.is_empty() { id } else { &normalized };
    let seed = if attempt == 0 {
        base.to_owned()
    } else {
        format!("{base}:{attempt}")
    };
    let mut hash = short_hash(&seed)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(MISTRAL_TOOL_CALL_ID_LENGTH)
        .collect::<String>();
    while hash.len() < MISTRAL_TOOL_CALL_ID_LENGTH {
        hash.push('0');
    }
    hash
}

fn is_mistral_tool_id(id: &str) -> bool {
    id.len() == MISTRAL_TOOL_CALL_ID_LENGTH && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn short_hash(text: &str) -> String {
    let mut h1 = 0xdeadbeefu32;
    let mut h2 = 0x41c6ce57u32;
    for unit in text.encode_utf16() {
        h1 = (h1 ^ u32::from(unit)).wrapping_mul(2_654_435_761);
        h2 = (h2 ^ u32::from(unit)).wrapping_mul(1_597_334_677);
    }
    h1 = (h1 ^ (h1 >> 16)).wrapping_mul(2_246_822_507)
        ^ (h2 ^ (h2 >> 13)).wrapping_mul(3_266_489_909);
    h2 = (h2 ^ (h2 >> 16)).wrapping_mul(2_246_822_507)
        ^ (h1 ^ (h1 >> 13)).wrapping_mul(3_266_489_909);
    format!("{}{}", base36(h2), base36(h1))
}

fn base36(mut value: u32) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit(value % 36, 36).expect("base36 digit"));
        value /= 36;
        if value == 0 {
            break;
        }
    }
    digits.into_iter().rev().collect()
}

fn normalized_tool_id(
    original: &str,
    same_origin: bool,
    provider: &str,
    api: Api,
    by_original: &mut BTreeMap<String, String>,
) -> String {
    let normalized = if same_origin {
        original.to_owned()
    } else if api == Api::MistralConversations {
        derive_mistral_tool_id(original, 0)
    } else {
        normalize_completions_tool_id(original, provider)
    };
    by_original.insert(original.to_owned(), normalized.clone());
    normalized
}

pub fn build_completions_messages(
    model: &str,
    messages: &[LlmMsg],
    options: &CompletionsRequestOptions<'_, '_>,
) -> Result<Vec<Value>, Error> {
    completions_messages_with_updates(model, messages, options, &[])
}

fn completions_messages_with_updates(
    model: &str, messages: &[LlmMsg], options: &CompletionsRequestOptions<'_, '_>,
    changes: &[(usize, &str)],
) -> Result<Vec<Value>, Error> {
    let current = current_origin(model, options);
    let mut output = Vec::new();
    let mut by_original = BTreeMap::new();
    let mut index = 0;
    let mut changes = changes.iter().peekable();
    while index < messages.len() {
        let message = &messages[index];
        let role = message.role.as_str();
        if matches!(role, "tool" | "toolResult") {
            let mut images = Vec::new();
            let mut next = index;
            while next < messages.len()
                && matches!(messages[next].role.as_str(), "tool" | "toolResult")
            {
                let item = &messages[next];
                let Some(id) = item
                    .tool_call_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .and_then(|original| by_original.get(original).cloned())
                else {
                    next += 1;
                    continue;
                };
                let (text, mut item_images) = tool_result_parts(item)?;
                let content = if text.is_empty() {
                    if item_images.is_empty() {
                        "(no tool output)".to_owned()
                    } else {
                        "(see attached image)".to_owned()
                    }
                } else {
                    text
                };
                let mut result=json!({"role":"tool","content":null,"tool_call_id":id});
                result["content"]=Value::String(content);
                output.push(result);
                images.append(&mut item_images);
                next += 1;
            }
            by_original.clear();
            if !images.is_empty() {
                let mut content = vec![json!({
                    "type":"text",
                    "text":"Attached image(s) from tool result:"
                })];
                content.extend(images);
                let mut user = json!({"role":"user","content":null});
                user["content"] = Value::Array(content);
                output.push(user);
            }
            index = next;
            continue;
        }

        if changes.peek().is_some_and(|(at, _)| *at <= index) {
            let (_, level) = changes.next().unwrap();
            output.push(json!({"role":"system","content":"","configuration_update":{"reasoning":{"effort":level}}}));
        }
        match role {
            "system" | "developer" => {
                output.push(json!({"role":role,"content":instruction_content(message)?}));
            }
            "user" => {
                let content = user_content(message);
                if content.as_array().is_some_and(Vec::is_empty) {
                    index += 1;
                    continue;
                }
                let mut user = json!({"role":"user","content":null});
                user["content"] = content;
                output.push(user);
            }
            "assistant" => {
                let continuity = message
                    .provider_content
                    .as_deref()
                    .and_then(ProviderContent::as_completions);
                let same = is_same_origin(
                    message
                        .provider_content
                        .as_deref()
                        .and_then(ProviderContent::origin),
                    &current,
                );
                let mut visible = String::new();
                let in_text = message.provider_content.as_deref().is_some_and(|content| content.in_text(&current));
                if in_text && !message.thinking.is_empty() {
                    append_request_text(&mut visible, &format!("{THINK}\n{}\n{THOUGHT}\n\n", message.thinking.as_str()))?;
                }
                append_request_text(&mut visible, message.text.as_str())?;
                let mut reasoning_alias = None;
                let mut mistral_native_thinking = false;
                let normalized_reasoning = if in_text { "" } else { message.thinking.as_str() };
                if same {
                    if let Some((_, field, stored)) = continuity {
                        let reasoning = if options.provider == "openrouter" { stored } else { normalized_reasoning };
                        if !reasoning.is_empty() && !options.compat.requires_thinking_as_text() {
                            if options.api == Api::MistralConversations {
                                mistral_native_thinking = true;
                            } else {
                                let field = if options.provider == "opencode-go"
                                    && field == CompletionsReasoningField::Reasoning
                                {
                                    CompletionsReasoningField::ReasoningContent
                                } else {
                                    field
                                };
                                reasoning_alias = Some((field, reasoning));
                            }
                        }
                    }
                }
                let thinking_as_text = options.compat.requires_thinking_as_text()
                    && !normalized_reasoning.trim().is_empty();
                let downgrade = !thinking_as_text
                    && !normalized_reasoning.trim().is_empty()
                    && !message.provider_content.as_deref().and_then(ProviderContent::origin)
                        .is_some_and(|origin| origin.provider == "openrouter")
                    && !mistral_native_thinking
                    && reasoning_alias.is_none();
                if downgrade {
                    let mut downgraded = String::new();
                    append_request_text(&mut downgraded, normalized_reasoning)?;
                    if !visible.is_empty() {
                        append_request_text(&mut downgraded, "\n\n")?;
                        append_request_text(&mut downgraded, &visible)?;
                    }
                    visible = downgraded;
                }
                let mut wire = json!({"role":"assistant","content":null});
                if let Some(details) = message.provider_content.as_deref().map(|c| c.chat_details(&current))
                    .filter(|details| !details.is_empty()) {
                    wire["reasoning_details"] = json!(details);
                }
                if thinking_as_text {
                    let mut content = vec![json!({"type":"text","text":normalized_reasoning})];
                    if !visible.is_empty() {
                        content.push(json!({"type":"text","text":visible}));
                    }
                    wire["content"] = Value::Array(content);
                } else if mistral_native_thinking {
                    let mut content = vec![json!({
                        "type":"thinking",
                        "thinking":[{"type":"text","text":normalized_reasoning}]
                    })];
                    if !visible.is_empty() {
                        content.push(json!({"type":"text","text":visible}));
                    }
                    wire["content"] = Value::Array(content);
                } else if !visible.is_empty() {
                    wire["content"] = Value::String(visible);
                }
                if options.api == Api::MistralConversations {
                    wire["prefix"] = json!(false);
                }
                if let Some((alias, text)) = reasoning_alias {
                    wire[reasoning_field_name(alias)] = json!(text);
                }
                if !message.tool_calls.is_empty() {
                    let mut calls = Vec::with_capacity(message.tool_calls.len());
                    for (call_index, call) in message.tool_calls.iter().enumerate() {
                        let original = call.id.as_str();
                        let id = normalized_tool_id(
                            original,
                            same,
                            options.provider,
                            options.api,
                            &mut by_original,
                        );
                        let mut wire_call = json!({
                            "id":id,
                            "type":"function",
                            "function":{"name":call.name,"arguments":call.arguments}
                        });
                        if options.api == Api::MistralConversations {
                            wire_call["index"] = json!(call_index);
                        }
                        calls.push(wire_call);
                    }
                    wire["tool_calls"] = Value::Array(calls);
                }
                if options
                    .compat
                    .requires_reasoning_content()
                    && options.compat.model_supports_reasoning
                    && wire.get("reasoning_content").is_none()
                {
                    wire["reasoning_content"] = json!("");
                }
                if wire["content"].is_null()
                    && wire.get("tool_calls").is_none()
                    && wire.get("reasoning_details").is_none()
                    && !mistral_native_thinking
                    && reasoning_alias.is_none()
                {
                    index += 1;
                    continue;
                }
                output.push(wire);
            }
            _ => {}
        }
        index += 1;
    }
    if let Some((_, level)) = changes.next() {
        output.push(json!({"role":"system","content":"","configuration_update":{"reasoning":{"effort":level}}}));
    }
    Ok(output)
}

fn mapped_effort<'a>(
    compat: &CompletionsCompat<'a>,
    level: ThinkingLevel,
    null_falls_back: bool,
) -> Option<&'a str> {
    match compat.thinking_level_map.and_then(|levels| levels.get(&level)) {
        Some(Some(value)) => Some(value.as_str()),
        Some(None) if !null_falls_back => None,
        Some(None) | None => Some(level.as_str()),
    }
}

const MIN_REASONING_ANSWER_TOKENS: u64 = 1024;

fn default_thinking_budget(level: ThinkingLevel) -> Option<u64> {
    match level {
        ThinkingLevel::Off => None,
        ThinkingLevel::Minimal => Some(1024),
        ThinkingLevel::Low => Some(2048),
        ThinkingLevel::Medium => Some(8192),
        ThinkingLevel::High
        | ThinkingLevel::Xhigh
        | ThinkingLevel::Max => Some(16_384),
    }
}

fn resolve_thinking_budget(
    options: &CompletionsRequestOptions<'_, '_>,
) -> Option<u64> {
    let Some(level) = options.reasoning_effort else {
        return None;
    };
    if level == ThinkingLevel::Off {
        return None;
    }
    let requested = match options.thinking_budget {
        Some(value) => value,
        None => default_thinking_budget(level).expect("non-off level has a default budget"),
    };
    let Some(model) = options.compat.model_info else {
        return Some(requested);
    };
    let ceiling = options
        .max_output_tokens
        .map_or(model.max_tokens, |caller| caller.min(model.max_tokens));
    let budget = requested.min(ceiling.saturating_sub(MIN_REASONING_ANSWER_TOKENS));
    (budget > 0).then_some(budget)
}

fn resolve_template_values(
    values: Option<&BTreeMap<String, ChatTemplateValue>>,
    level: Option<ThinkingLevel>,
    thinking_budget: Option<u64>,
    off_effort: Option<&str>,
    compat: &CompletionsCompat<'_>,
) -> Option<Value> {
    let mut output = serde_json::Map::new();
    for (key, value) in values? {
        let value = match value {
            ChatTemplateValue::String(value) => Some(json!(value)),
            ChatTemplateValue::Number(value) => Some(Value::Number(value.clone())),
            ChatTemplateValue::Bool(value) => Some(json!(value)),
            ChatTemplateValue::Null(()) => Some(Value::Null),
            ChatTemplateValue::Variable(variable) => {
                if level.is_none() && variable.omit_when_off == Some(true) {
                    None
                } else {
                    match variable.variable {
                        ThinkingVariable::Enabled => Some(json!(level.is_some())),
                        ThinkingVariable::Effort => level
                            .and_then(|level| mapped_effort(compat, level, false))
                            .or(off_effort)
                            .map(|effort| json!(effort)),
                        ThinkingVariable::Budget => thinking_budget.map(|budget| json!(budget)),
                    }
                }
            }
        };
        if let Some(value) = value {
            output.insert(key.clone(), value);
        }
    }
    (!output.is_empty()).then_some(Value::Object(output))
}

fn apply_completions_thinking(
    body: &mut Value,
    api: Api,
    level: Option<ThinkingLevel>,
    thinking_budget: Option<u64>,
    compat: &CompletionsCompat<'_>,
) {
    if !compat.model_supports_reasoning || compat.leaves_thinking {
        return;
    }
    let explicit_off = level == Some(ThinkingLevel::Off);
    let level = level.filter(|level| *level != ThinkingLevel::Off);
    if api == Api::MistralConversations {
        if let (Some(level), Some(mode)) = (level, compat.mistral_reasoning_mode) {
            match mode {
                MistralReasoningMode::PromptMode => body["prompt_mode"] = json!("reasoning"),
                MistralReasoningMode::ReasoningEffort => {
                    body["reasoning_effort"] = json!(compat.mistral_effort(level));
                }
            }
        }
        return;
    }
    let off = compat
        .thinking_level_map
        .and_then(|levels| levels.get(&ThinkingLevel::Off));
    let off_is_explicit_null = matches!(off, Some(None));
    let off_value = off.and_then(|value| value.as_deref());
    let off_effort = off_value.or_else(|| explicit_off.then_some("none"));
    match compat.thinking_format() {
        ThinkingFormat::Zai => {
            body["thinking"] = if level.is_some() {
                json!({"type":"enabled","clear_thinking":false})
            } else {
                json!({"type":"disabled"})
            };
            if let Some(level) = level.filter(|_| compat.supports_reasoning_effort()) {
                if let Some(effort) = mapped_effort(compat, level, false) {
                    body["reasoning_effort"] = json!(effort);
                }
            }
        }
        ThinkingFormat::Qwen => {
            body["enable_thinking"] = json!(level.is_some());
            if let Some(level) = level.filter(|_| compat.supports_reasoning_effort()) {
                if let Some(effort) = mapped_effort(compat, level, true) {
                    body["reasoning_effort"] = json!(effort);
                }
            }
        }
        ThinkingFormat::QwenChatTemplate => {
            body["chat_template_kwargs"] =
                json!({"enable_thinking":level.is_some(),"preserve_thinking":true});
        }
        ThinkingFormat::ChatTemplate => {
            if let Some(values) = resolve_template_values(
                compat
                    .settings()
                    .and_then(|settings| settings.chat_template_kwargs.as_ref()),
                level,
                thinking_budget,
                off_effort,
                compat,
            ) {
                body["chat_template_kwargs"] = values;
            }
        }
        ThinkingFormat::Baseten => {
            if let Some(values) = resolve_template_values(
                compat
                    .settings()
                    .and_then(|settings| settings.chat_template_args.as_ref()),
                level,
                thinking_budget,
                off_effort,
                compat,
            ) {
                body["chat_template_args"] = values;
            }
            let selected = level
                .and_then(|level| mapped_effort(compat, level, false))
                .or(off_effort);
            if compat.supports_reasoning_effort() {
                if let Some(effort) = selected {
                    body["reasoning_effort"] = json!(effort);
                }
            }
        }
        ThinkingFormat::Deepseek => {
            if level.is_some() {
                body["thinking"] = json!({"type":"enabled"});
            } else if !off_is_explicit_null {
                body["thinking"] = json!({"type":"disabled"});
            }
            if let Some(level) = level.filter(|_| compat.supports_reasoning_effort()) {
                if let Some(effort) = mapped_effort(compat, level, true) {
                    body["reasoning_effort"] = json!(effort);
                }
            }
        }
        ThinkingFormat::Openrouter => {
            if let Some(level) = level {
                if let Some(effort) = mapped_effort(compat, level, true) {
                    body["reasoning"] = json!({"effort":effort});
                }
            } else {
                body["reasoning"] = json!({"enabled":false});
            }
        }
        ThinkingFormat::AntLing => {
            if let Some(level) = level {
                if let Some(Some(effort)) =
                    compat.thinking_level_map.and_then(|levels| levels.get(&level))
                {
                    body["reasoning"] = json!({"effort":effort});
                }
            }
        }
        ThinkingFormat::Together => {
            body["reasoning"] = json!({"enabled":level.is_some()});
            if let Some(level) = level.filter(|_| compat.supports_reasoning_effort()) {
                if let Some(effort) = mapped_effort(compat, level, true) {
                    body["reasoning_effort"] = json!(effort);
                }
            }
        }
        ThinkingFormat::StringThinking => {
            if let Some(level) = level {
                if let Some(effort) = mapped_effort(compat, level, true) {
                    body["thinking"] = json!(effort);
                }
            } else if !off_is_explicit_null {
                body["thinking"] = json!(off_effort.unwrap_or("none"));
            }
        }
        ThinkingFormat::Openai => {
            let selected = level
                .and_then(|level| mapped_effort(compat, level, true))
                .or(off_effort);
            if compat.supports_reasoning_effort() {
                if let Some(effort) = selected {
                    body["reasoning_effort"] = json!(effort);
                }
            }
        }
    }
    let budget_field = compat
        .settings()
        .and_then(|settings| settings.thinking_token_budget_field)
        .or_else(|| {
            compat
                .settings()
                .and_then(|settings| settings.supports_thinking_token_budget)
                .filter(|supported| *supported)
                .map(|_| ThinkingTokenBudgetField::ThinkingTokenBudget)
        });
    if level.is_some() {
        if let (Some(field), Some(budget)) = (budget_field, thinking_budget.filter(|value| *value > 0)) {
            let field = match field {
                ThinkingTokenBudgetField::ThinkingTokenBudget => "thinking_token_budget",
                ThinkingTokenBudgetField::ThinkingBudget => "thinking_budget",
                ThinkingTokenBudgetField::ThinkingBudgetTokens => "thinking_budget_tokens",
            };
            body[field] = json!(budget);
        }
    }
}

pub fn build_completions_body(
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &CompletionsRequestOptions<'_, '_>,
) -> Result<Value, Error> {
    let max_output_tokens = options.compat.model_info.map_or(options.max_output_tokens, |model| {
        Some(
            options
                .max_output_tokens
                .map_or(model.max_tokens, |caller| caller.min(model.max_tokens)),
        )
    });
    let thinking_budget = resolve_thinking_budget(options);
    let router = options.provider == "openrouter";
    let selected = options.reasoning_effort.map(|effort| if effort == ThinkingLevel::Off { "none" } else { effort.as_str() });
    let origin = current_origin(model, options);
    let inline = router && super::openrouter::inline_effort(model)
        && !messages.iter().any(|m| m.provider_content.as_deref().is_some_and(|c| c.request_level_effort(&origin)));
    let (baseline, changes) = if inline {
        selected.map(|level| crate::provider_content::effort_history(&origin, messages, level))
            .map_or((selected, Vec::new()), |(first, changes)| (Some(first), changes))
    } else { (selected, Vec::new()) };
    let claude_disable = model.starts_with("anthropic/") && (baseline == Some("none")
        || changes.iter().any(|(_, level)| *level == "none"));
    let changes = if claude_disable { &[][..] } else { changes.as_slice() };
    let mut body = json!({
        "model":model,
        "messages":null,
        "stream":options.stream
    });
    body["messages"]=Value::Array(completions_messages_with_updates(model,messages,options,changes)?);
    if options.stream && options.compat.supports_usage_in_streaming() {
        body["stream_options"] = json!({"include_usage":true});
    }
    if let Some(limit) = max_output_tokens {
        let field = match options.compat.max_tokens_field(options.api) {
            MaxTokensField::MaxTokens => "max_tokens",
            MaxTokensField::MaxCompletionTokens => "max_completion_tokens",
        };
        body[field] = json!(limit);
    }
    if !tools.is_empty() {
        body["tools"] = Value::Array(
            tools
                .iter()
                .map(|tool| {
                    json!({"type":"function","function":{
                        "name":tool.name,
                        "description":tool.description,
                        "parameters":tool.parameters
                    }})
                })
                .collect(),
        );
        if options.compat.zai_tool_stream() && options.stream {
            body["tool_stream"] = json!(true);
        }
    }
    if router {
        super::openrouter::request_effort(&mut body, model, if claude_disable { selected } else { baseline }, inline);
        super::openrouter::cache_markers(&mut body, model);
    } else { apply_completions_thinking(
        &mut body,
        options.api,
        options.reasoning_effort,
        thinking_budget,
        options.compat,
    ); }
    Ok(body)
}

pub fn complete_turn_with_options(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &CompletionsRequestOptions<'_, '_>,
) -> Result<AssistantTurn, Error> {
    let origin = current_origin(model, options);
    let body = build_completions_body(model, messages, tools, options)?;
    let response = json_agent()
        .post(&chat_completions_url(base))
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    require_content_type(&response, "application/json", "Chat Completions response")?;
    let value: Value = crate::budget::read_json(response)?;
    let mut turn = response_turn_for(&origin, &value)?;
    if origin.provider == "openrouter" {
        if let (Some(content), Some(level)) = (&mut turn.provider_content, options.reasoning_effort) {
            std::sync::Arc::make_mut(content).record_effort(if level == ThinkingLevel::Off { "none" } else { level.as_str() });
        }
    }
    Ok(turn)
}

pub fn complete_turn(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let compat = CompletionsCompat {
        model_supports_reasoning: true,
        ..CompletionsCompat::default()
    };
    let options = CompletionsRequestOptions {
        provider: "legacy",
        api: Api::OpenaiCompletions,
        stream: false,
        max_output_tokens: None,
        reasoning_effort: parse_legacy_thinking(thinking),
        thinking_budget: None,
        compat: &compat,
    };
    complete_turn_with_options(base, bearer, model, messages, tools, &options)
}

fn response_turn(v:&Value)->Result<AssistantTurn,Error> {response_turn_inner(None,v)}

pub fn response_turn_for(origin:&ProviderOrigin,v:&Value)->Result<AssistantTurn,Error> {
    response_turn_inner(Some(origin),v)
}

fn mistral_response_content(value: &Value) -> Result<(String, String), Error> {
    match value {
        Value::Null => Ok((String::new(), String::new())),
        Value::String(text) => Ok((text.clone(), String::new())),
        Value::Array(items) => {
            let mut text = String::new();
            let mut thinking = String::new();
            for item in items {
                let object = item.as_object().ok_or_else(|| {
                    Error::Model("invalid Mistral response content chunk".into())
                })?;
                match object.get("type").and_then(Value::as_str) {
                    Some("text") => match object.get("text") {
                        None | Some(Value::Null) => {}
                        Some(Value::String(delta)) => text.push_str(delta),
                        Some(_) => {
                            return Err(Error::Model(
                                "invalid Mistral response text chunk".into(),
                            ))
                        }
                    },
                    Some("thinking") => {
                        let parts = object
                            .get("thinking")
                            .and_then(Value::as_array)
                            .ok_or_else(|| {
                                Error::Model("invalid Mistral thinking chunk".into())
                            })?;
                        for part in parts {
                            let part = part.as_object().ok_or_else(|| {
                                Error::Model("invalid Mistral thinking part".into())
                            })?;
                            if part
                                .get("type")
                                .is_some_and(|kind| kind.as_str() != Some("text"))
                            {
                                continue;
                            }
                            match part.get("text") {
                                None | Some(Value::Null) => {}
                                Some(Value::String(delta)) => thinking.push_str(delta),
                                Some(_) => {
                                    return Err(Error::Model(
                                        "invalid Mistral thinking text".into(),
                                    ))
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok((text, thinking))
        }
        _ => Err(Error::Model("invalid Mistral response content".into())),
    }
}

fn response_turn_inner(origin:Option<&ProviderOrigin>,v:&Value)->Result<AssistantTurn,Error> {
    if let Some(error)=v.get("error").filter(|error|!error.is_null()) {
        return Err(Error::Model(crate::errors::from_value(error,"Chat Completions error payload")));
    }
    let choices=v["choices"].as_array().filter(|c|c.len()==1).ok_or_else(||Error::Model("expected one Chat Completions choice".into()))?;
    let choice=&choices[0];
    if choice["index"].as_u64() != Some(0) {
        return Err(Error::Model("expected Chat Completions choice index zero".into()));
    }
    let response_id = match v.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        Some(_) => return Err(Error::Model("invalid Chat Completions response ID".into())),
    };
    let reported_model = match v.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        Some(_) => return Err(Error::Model("invalid Chat Completions response model".into())),
    };
    let is_mistral = origin.is_some_and(|origin| origin.api == Api::MistralConversations);
    let reason=match choice["finish_reason"].as_str() {
        Some("stop")=>"stop",Some("length")=>"length",Some("model_length") if is_mistral=>"length",Some("tool_calls")=>"toolUse",
        Some("content_filter")=>return Err(Error::Deny("Chat Completions content filtered".into())),
        _=>"",
    };
    let msg=&choice["message"];
    if msg["role"]!="assistant" {return Err(Error::Model("invalid Chat Completions response role".into()));}
    match msg.get("refusal") {
        None|Some(Value::Null)=>{},Some(Value::String(value)) if value.is_empty()=>{},
        Some(Value::String(_))=>return Err(Error::Deny("Chat Completions refusal".into())),
        Some(_)=>return Err(Error::Model("invalid Chat Completions refusal".into())),
    }
    let string=|v:&Value|->Result<String,Error> {match v {Value::Null=>Ok(String::new()),Value::String(s)=>Ok(s.clone()),_=>Err(Error::Model("invalid Chat Completions text field".into()))}};
    let (text, content_thinking) = if is_mistral {
        mistral_response_content(&msg["content"])?
    } else {
        (string(&msg["content"])?, String::new())
    };
    for field in ["reasoning_content","reasoning","reasoning_text"] {string(&msg[field])?;}
    let alias_reasoning=[
        (CompletionsReasoningField::ReasoningContent,"reasoning_content"),
        (CompletionsReasoningField::Reasoning,"reasoning"),
        (CompletionsReasoningField::ReasoningText,"reasoning_text")]
        .into_iter().find_map(|(field,name)|msg[name].as_str().filter(|text|!text.is_empty()).map(|text|(field,text)));
    if !content_thinking.is_empty() && alias_reasoning.is_some() {
        return Err(Error::Model("conflicting Mistral reasoning representations".into()));
    }
    let reasoning = if content_thinking.is_empty() {
        alias_reasoning.map(|(field, text)| (field, text.to_owned()))
    } else {
        Some((CompletionsReasoningField::ReasoningContent, content_thinking))
    };
    let router = origin.is_some_and(|origin| origin.provider == "openrouter");
    let details = msg["reasoning_details"].as_array().cloned().unwrap_or_default();
    let thinking=reasoning.as_ref().map(|(_, text)| text.clone()).unwrap_or_else(||
        details.iter().filter_map(super::openrouter::detail_text).collect());
    if !router && msg.get("reasoning_details").is_some_and(|details|!details.is_null()
        && !details.as_array().is_some_and(Vec::is_empty)) {
        return Err(Error::Model("structured Chat Completions reasoning requires a supported adapter".into()));
    }
    let mut ids=BTreeSet::new();
    let mut tool_calls = Vec::new();
    if reason!="length" && !msg["tool_calls"].is_null() {
        let arr=msg["tool_calls"].as_array().ok_or_else(||Error::Model("invalid Chat Completions tool list".into()))?;
        for c in arr {
            let id=c["id"].as_str().filter(|s|!s.is_empty()).ok_or_else(||Error::Model("missing tool ID".into()))?;
            let name=c["function"]["name"].as_str().filter(|s|!s.is_empty()).ok_or_else(||Error::Model("missing tool name".into()))?;
            let arguments=c["function"]["arguments"].as_str().ok_or_else(||Error::Model("missing tool arguments".into()))?;
            let args:Value=serde_json::from_str(arguments).map_err(|_|Error::Model("incomplete tool arguments".into()))?;
            if c["type"]!="function" || !ids.insert(id) || !args.is_object() {return Err(Error::Model("invalid or duplicate complete tool call".into()));}
            tool_calls.push(ToolCall {
                id:id.into(),name:name.into(),arguments:arguments.into(),
            });
        }
    }
    let reason = if reason.is_empty() { if tool_calls.is_empty() { "stop" } else { "toolUse" } } else { reason };
    if (reason=="toolUse") != !tool_calls.is_empty() {return Err(Error::Model("finish reason conflicts with tool calls".into()));}
    let provider_content=match (origin,reasoning.as_ref()) {
        (Some(origin), scalar) if router => {
            let (field, text) = scalar.map_or((CompletionsReasoningField::Reasoning, ""), |(field, text)| (*field, text.as_str()));
            Some(std::sync::Arc::new(ProviderContent::completions(origin.clone(), field, text)
                .map_err(|_| Error::Model("invalid Chat Completions reasoning continuity".into()))?.with_chat_details(details)))
        }
        (Some(origin),Some((field,text)))=>{
            let field=if origin.provider=="opencode-go" && *field==CompletionsReasoningField::Reasoning {
                CompletionsReasoningField::ReasoningContent
            }else{*field};
            Some(std::sync::Arc::new(ProviderContent::completions(origin.clone(),field,text.as_str())
            .map_err(|_|Error::Model("invalid Chat Completions reasoning continuity".into()))?))
        }
        _=>None,
    };
    let response_model=reported_model
        .filter(|reported|origin.is_none_or(|origin|reported!=&origin.model));
    Ok(AssistantTurn {
        cache_routing: None,
        provider_content,
        text,
        tool_calls,
        thinking,
        stop_reason:reason.into(),
        usage:crate::usage::Usage::openai(&v["usage"])?,
        response_id,
        response_model,
        service_tier: crate::types::observed_service_tier(v.get("service_tier"))?,
        raw_stop_reason:choice["finish_reason"].as_str().map(str::to_string),
        provider_usage:crate::usage::provider_usage(&v["usage"]),
    })
}

pub fn stream(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    mut on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let msgs: Vec<Value> = messages
        .iter()
        .map(|m| json!({"role": m.role, "content": m.text}))
        .collect();
    let resp = json_agent().post(&chat_completions_url(base))
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("Accept", "text/event-stream")
        .set("Content-Type", "application/json")
        .send_budgeted_json(text_stream_body(model,msgs))?;
    require_content_type(&resp, "text/event-stream", "Chat Completions stream")?;
    let origin=ProviderOrigin::new("legacy",model,Api::OpenaiCompletions);
    fold_completions_reader_policy(resp.into_reader(),&origin,false,None,&mut on)?;
    Ok(())
}
fn text_stream_body(model:&str,msgs:Vec<Value>)->Value {
    json!({"model": model, "messages": msgs, "stream": true,
        "stream_options": {"include_usage": true}})
}

#[derive(Default)]
struct PendingToolCall {
    index: Option<u64>,
    id: Option<String>,
    name: Option<String>,
    arguments: String,
    announced: bool,
    emitted_argument_bytes: usize,
}

#[derive(Clone, Copy)]
enum Said {
    Opening,
    Thinking,
    Answering,
}

pub struct CompletionsStreamFold {
    calls: BTreeMap<usize, PendingToolCall>,
    order: Vec<CompletionsOutputPart>,
    said: Said,
    held: String,
    in_text: bool,
    text: crate::budget::Text,
    thinking: crate::budget::Text,
    finish: Option<&'static str>,
    raw_finish: Option<String>,
    done: bool,
    usage_raw: Option<Value>,
    response_id: Option<String>,
    response_model: Option<String>,
    service_tier: Option<String>,
    reasoning_field: Option<CompletionsReasoningField>,
    openrouter: bool,
    reasoning_details: Vec<Value>,
    allow_tools: bool,
    mistral_content: bool,
    mistral_array_thinking: bool,
    alias_thinking: bool,
}

impl Default for CompletionsStreamFold {
    fn default() -> Self {
        Self::new()
    }
}

impl CompletionsStreamFold {
    pub fn new() -> Self {
        Self {
            calls: BTreeMap::new(),
            order: Vec::new(),
            said: Said::Opening,
            held: String::new(),
            in_text: false,
            text: crate::budget::Text::new(),
            thinking: crate::budget::Text::new(),
            finish: None,
            raw_finish: None,
            done: false,
            usage_raw: None,
            response_id: None,
            response_model: None,
            service_tier: None,
            reasoning_field: None,
            openrouter: false,
            reasoning_details: Vec::new(),
            allow_tools: true,
            mistral_content: false,
            mistral_array_thinking: false,
            alias_thinking: false,
        }
    }

    pub fn for_api(api: Api) -> Self {
        Self::with_policy(true, api == Api::MistralConversations)
    }

    fn with_policy(
        allow_tools: bool,
        mistral_content: bool,
    ) -> Self {
        Self {
            allow_tools,
            mistral_content,
            ..Self::new()
        }
    }

    pub fn terminal(&self) -> bool {
        self.done
    }

    fn invalid(message: &'static str) -> Error {
        Error::Model(message.into())
    }

    fn first_told(slot: &mut Option<String>, value: &Value) {
        if slot.is_none() {
            *slot = value.as_str().filter(|value| !value.is_empty()).map(str::to_owned);
        }
    }

    fn place(&mut self, index: Option<u64>, id: Option<&str>, name: Option<&str>) -> usize {
        let latest = |fits: &dyn Fn(&PendingToolCall) -> bool| self.calls.iter().rev().find(|(_, call)| fits(call));
        let same = |known: &Option<String>, told: Option<&str>| told.is_none_or(|told| known.as_deref().is_none_or(|known| known == told));
        let known = match (index, id) {
            (Some(_), _) => latest(&|call| call.index == index),
            (None, Some(_)) => latest(&|call| call.id.as_deref() == id),
            (None, None) => None,
        };
        let slot = known.filter(|(_, call)| name.is_none() || same(&call.name, name) && same(&call.id, id))
            .or_else(|| latest(&|_| true).filter(|_| index.is_none() && name.is_none()))
            .map(|(slot, _)| *slot);
        if let Some(slot) = slot {
            return slot;
        }
        let slot = self.calls.len();
        self.order.push(CompletionsOutputPart::ToolCall(slot));
        self.calls.insert(slot, PendingToolCall { index, ..PendingToolCall::default() });
        slot
    }

    fn push_tool(&mut self, value: &Value) -> Result<Vec<StreamEvent>, Error> {
        let name = value["function"]["name"]
            .as_str()
            .filter(|value| !value.is_empty());
        let derived_id;
        let mut id = value["id"]
            .as_str()
            .filter(|value| !value.is_empty() && *value != "null");
        let index = self.place(value["index"].as_u64(), id, name);
        if self.mistral_content && id.is_none() {
            derived_id = derive_mistral_tool_id(&format!("toolcall:{index}"), 0);
            id = Some(&derived_id);
        }
        if self.mistral_content && id.is_some_and(|id| !is_mistral_tool_id(id)) {
            return Err(Self::invalid("invalid Mistral stream tool call ID"));
        }
        let id = id.filter(|id| !self.calls.iter().any(|(slot, call)| *slot != index && call.id.as_deref() == Some(id)));
        let encoded_arguments;
        let arguments = match &value["function"]["arguments"] {
            Value::String(arguments) => arguments.as_str(),
            arguments @ Value::Object(_) => {
                encoded_arguments = arguments.to_string();
                encoded_arguments.as_str()
            }
            _ => "",
        };
        let call = self.calls.get_mut(&index).expect("inserted tool call");
        if call.id.is_none() {
            call.id = id.map(str::to_owned);
        }
        if call.name.is_none() {
            call.name = name.map(str::to_owned);
        }
        if !arguments.is_empty() {
            let next = call
                .arguments
                .len()
                .checked_add(arguments.len())
                .ok_or_else(|| Error::Limited("provider tool arguments overflow".into()))?;
            if call.arguments.capacity() < next {
                call.arguments
                    .try_reserve(next.saturating_sub(call.arguments.len()))
                    .map_err(|_| {
                        Error::Limited("provider tool arguments allocation unavailable".into())
                    })?;
            }
            call.arguments.push_str(arguments);
        }
        let mut events = Vec::new();
        if !call.announced && call.id.is_some() && call.name.is_some() {
            events.push(StreamEvent::ToolcallStart {
                id: call.id.clone().expect("checked tool ID"),
                name: call.name.clone().expect("checked tool name"),
            });
            call.announced = true;
            if !call.arguments.is_empty() {
                events.push(StreamEvent::ToolcallDelta {
                    id: call.id.clone().expect("checked tool ID"),
                    delta: call.arguments.clone(),
                });
                call.emitted_argument_bytes = call.arguments.len();
            }
        } else if call.announced && call.emitted_argument_bytes < call.arguments.len() {
            let delta = call.arguments[call.emitted_argument_bytes..].to_owned();
            events.push(StreamEvent::ToolcallDelta {
                id: call.id.clone().expect("announced tool ID"),
                delta,
            });
            call.emitted_argument_bytes = call.arguments.len();
        }
        Ok(events)
    }

    fn push_text_delta(
        &mut self,
        text: &str,
        events: &mut Vec<StreamEvent>,
    ) -> Result<(), Error> {
        if text.is_empty() {
            return Ok(());
        }
        if self.text.is_empty() {
            self.order.push(CompletionsOutputPart::Text);
        }
        self.text.push_str(text)?;
        events.push(StreamEvent::TextDelta(text.to_owned()));
        Ok(())
    }

    fn push_thinking_delta(
        &mut self,
        field: CompletionsReasoningField,
        text: &str,
        events: &mut Vec<StreamEvent>,
    ) -> Result<(), Error> {
        let text = text.strip_prefix(THINK).filter(|_| self.thinking.is_empty()).unwrap_or(text);
        if text.is_empty() {
            return Ok(());
        }
        if self.thinking.is_empty() {
            self.order.push(CompletionsOutputPart::Thinking);
        }
        self.thinking.push_str(text)?;
        self.reasoning_field.get_or_insert(field);
        events.push(StreamEvent::ThinkingDelta(text.to_owned()));
        Ok(())
    }

    fn push_said(&mut self, text: &str, events: &mut Vec<StreamEvent>) -> Result<(), Error> {
        self.held.push_str(text);
        loop {
            match self.said {
                Said::Opening => {
                    let opening = self.held.trim_start();
                    if let Some(thought) = opening.strip_prefix(THINK) {
                        self.held = thought.to_owned();
                        self.said = Said::Thinking;
                        self.in_text = true;
                    } else if THINK.starts_with(opening) {
                        return Ok(());
                    } else {
                        self.said = Said::Answering;
                        return self.settle(events);
                    }
                }
                Said::Thinking => {
                    let end = self.held.find(THOUGHT);
                    let rest = self.held.split_off(end.unwrap_or_else(|| thought_so_far(&self.held)));
                    self.settle(events)?;
                    self.held = rest;
                    if end.is_none() { return Ok(()); }
                    self.held.drain(..THOUGHT.len());
                    self.said = Said::Opening;
                }
                Said::Answering => return self.settle(events),
            }
        }
    }

    fn settle(&mut self, events: &mut Vec<StreamEvent>) -> Result<(), Error> {
        let held = std::mem::take(&mut self.held);
        match self.said {
            Said::Thinking => {
                let thought = if self.thinking.is_empty() { held.trim_start() } else { &held };
                self.push_thinking_delta(CompletionsReasoningField::ReasoningContent, thought.trim_end(), events)
            }
            _ if self.in_text && self.text.is_empty() => self.push_text_delta(held.trim_start(), events),
            _ => self.push_text_delta(&held, events),
        }
    }

    fn push_content(
        &mut self,
        content: Option<&Value>,
        events: &mut Vec<StreamEvent>,
    ) -> Result<bool, Error> {
        let Some(content) = content else {
            return Ok(false);
        };
        match content {
            Value::Null => Ok(false),
            Value::String(text) => {
                self.push_said(text, events)?;
                Ok(false)
            }
            Value::Array(items) => {
                let mut saw_thinking = false;
                for item in items {
                    let object = item.as_object().ok_or_else(|| {
                        Self::invalid("invalid Mistral stream content chunk")
                    })?;
                    match object.get("type").and_then(Value::as_str) {
                        Some("text") => match object.get("text") {
                            None | Some(Value::Null) => {}
                            Some(Value::String(text)) => self.push_text_delta(text, events)?,
                            Some(_) => {
                                return Err(Self::invalid("invalid Mistral stream text chunk"))
                            }
                        },
                        Some("thinking") => {
                            let parts = object
                                .get("thinking")
                                .and_then(Value::as_array)
                                .ok_or_else(|| {
                                    Self::invalid("invalid Mistral stream thinking chunk")
                                })?;
                            let mut delta = String::new();
                            for part in parts {
                                let part = part.as_object().ok_or_else(|| {
                                    Self::invalid("invalid Mistral stream thinking part")
                                })?;
                                if part
                                    .get("type")
                                    .is_some_and(|kind| kind.as_str() != Some("text"))
                                {
                                    continue;
                                }
                                match part.get("text") {
                                    None | Some(Value::Null) => {}
                                    Some(Value::String(text)) => delta.push_str(text),
                                    Some(_) => {
                                        return Err(Self::invalid(
                                            "invalid Mistral stream thinking text",
                                        ))
                                    }
                                }
                            }
                            if !delta.is_empty() && !self.alias_thinking {
                                saw_thinking = true;
                                self.mistral_array_thinking = true;
                                self.push_thinking_delta(
                                    CompletionsReasoningField::ReasoningContent,
                                    &delta,
                                    events,
                                )?;
                            }
                        }
                        _ => {}
                    }
                }
                Ok(saw_thinking)
            }
            _ => Err(Self::invalid("invalid Chat Completions text delta")),
        }
    }

    fn pending_terminal_events(&mut self) -> Result<Vec<StreamEvent>, Error> {
        if self.finish == Some("length") {
            self.calls.clear();
            self.order
                .retain(|part| !matches!(part, CompletionsOutputPart::ToolCall(_)));
            return Ok(Vec::new());
        }
        self.calls.retain(|_, call| call.name.is_some() || !call.arguments.is_empty());
        self.order.retain(|part| !matches!(part, CompletionsOutputPart::ToolCall(index) if !self.calls.contains_key(index)));
        self.finish = Some(if self.calls.is_empty() { "stop" } else { "toolUse" });
        for call in self.calls.values_mut() {
            if call.name.is_none() {
                return Err(Self::invalid("incomplete Chat Completions tool call identity"));
            }
            call.id.get_or_insert_with(|| format!("call_{}", uuid::Uuid::new_v4().simple()));
            call.arguments = crate::tool_arguments::object(&call.arguments);
        }
        let indices: Vec<usize> = self
            .order
            .iter()
            .filter_map(|part| match part {
                CompletionsOutputPart::ToolCall(index) => Some(*index),
                _ => None,
            })
            .collect();
        let mut events = Vec::new();
        for index in indices {
            let call = self.calls.get_mut(&index).expect("ordered tool call");
            if !call.announced {
                let id = call.id.clone().expect("validated tool ID");
                events.push(StreamEvent::ToolcallStart {
                    id: id.clone(),
                    name: call.name.clone().expect("validated tool name"),
                });
                if !call.arguments.is_empty() {
                    events.push(StreamEvent::ToolcallDelta {
                        id,
                        delta: call.arguments.clone(),
                    });
                }
                call.announced = true;
                call.emitted_argument_bytes = call.arguments.len();
            }
        }
        Ok(events)
    }

    pub fn push_data(&mut self, data: &str) -> Result<Vec<StreamEvent>, Error> {
        if self.done {
            return Ok(Vec::new());
        }
        if data == "[DONE]" {
            if self.finish.is_none() {
                let inferred = if self.calls.is_empty() { "stop" } else { "toolUse" };
                self.finish = Some(inferred);
            }
            let mut events = Vec::new();
            self.settle(&mut events)?;
            events.extend(self.pending_terminal_events()?);
            self.done = true;
            return Ok(events);
        }
        let chunk: Value = serde_json::from_str(data)
            .map_err(|_| Self::invalid("invalid Chat Completions stream JSON"))?;
        if !chunk.is_object() {
            return Err(Self::invalid("invalid Chat Completions stream chunk"));
        }
        if let Some(error) = chunk.get("error").filter(|error| !error.is_null()) {
            return Err(Error::Model(crate::errors::from_value(
                error,
                "Chat Completions stream error",
            )));
        }
        Self::first_told(&mut self.response_id, &chunk["id"]);
        Self::first_told(&mut self.response_model, &chunk["model"]);
        if let Ok(Some(tier)) = crate::types::observed_service_tier(chunk.get("service_tier")) {
            self.service_tier = Some(tier);
        }
        let choice = chunk["choices"].as_array().into_iter().flatten().find(|choice| choice["index"].as_u64().unwrap_or(0) == 0);
        let usage = std::iter::once(&chunk["usage"]).chain(choice.map(|choice| &choice["usage"]))
            .find(|usage| usage.is_object() && crate::usage::Usage::openai(usage).is_ok());
        if let Some(usage) = usage {
            self.usage_raw = Some(usage.clone());
        }
        let Some(choice) = choice.filter(|_| self.finish.is_none()) else {
            return Ok(Vec::new());
        };
        let delta = if choice["delta"].is_object() { &choice["delta"] } else { &choice["message"] };
        if delta["refusal"].as_str().is_some_and(|refusal| !refusal.is_empty()) {
            return Err(Error::Deny("Chat Completions stream refusal".into()));
        }
        if self.openrouter {
            for detail in delta["reasoning_details"].as_array().into_iter().flatten() {
                super::openrouter::push_detail(&mut self.reasoning_details, detail);
            }
        }
        if delta
            .get("function_call")
            .is_some_and(|value| !value.is_null())
        {
            return Err(Self::invalid(
                "legacy Chat Completions function call is unsupported",
            ));
        }

        let mut events = Vec::new();
        let content_has_thinking = self.push_content(delta.get("content"), &mut events)?;
        let reasoning = [
            (
                CompletionsReasoningField::ReasoningContent,
                "reasoning_content",
            ),
            (CompletionsReasoningField::Reasoning, "reasoning"),
            (CompletionsReasoningField::ReasoningText, "reasoning_text"),
        ]
        .into_iter()
        .find_map(|(field, name)| {
            delta[name]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(|text| (field, text))
        });
        if let Some((field, reasoning)) = reasoning.filter(|_| !content_has_thinking && !self.mistral_array_thinking) {
            self.alias_thinking = true;
            self.push_thinking_delta(field, reasoning, &mut events)?;
        }
        if let Some(calls) = delta["tool_calls"].as_array() {
            if !self.allow_tools && !calls.is_empty() {
                return Err(Self::invalid(
                    "unexpected tool in text-only Chat Completions stream",
                ));
            }
            if !calls.is_empty() {
                self.settle(&mut events)?;
            }
            for call in calls {
                events.extend(self.push_tool(call)?);
            }
        }
        if let Some(raw) = choice["finish_reason"].as_str() {
            let normalized = match raw {
                "stop" => "stop",
                "length" => "length",
                "model_length" if self.mistral_content => "length",
                "tool_calls" => "toolUse",
                "content_filter" => {
                    return Err(Error::Deny(
                        "Chat Completions stream content filtered".into(),
                    ))
                }
                _ => if self.calls.is_empty() { "stop" } else { "toolUse" },
            };
            self.finish = Some(normalized);
            self.raw_finish = Some(raw.to_owned());
        }
        Ok(events)
    }

    pub fn finish(self, origin: ProviderOrigin) -> Result<CompletionsStreamResult, Error> {
        if !self.done {
            return Err(Self::invalid(
                "Chat Completions stream ended before terminal marker",
            ));
        }
        let normalized_usage = self
            .usage_raw
            .as_ref()
            .map(crate::usage::Usage::openai)
            .transpose()?
            .flatten();
        let provider_usage = self.usage_raw.clone();
        let text = self.text.into_string()?;
        let mut thinking = self.thinking.into_string()?;
        let reasoning_field = match self.reasoning_field {
            Some(CompletionsReasoningField::Reasoning) if origin.provider == "opencode-go" => {
                Some(CompletionsReasoningField::ReasoningContent)
            }
            field => field,
        };
        let response_model = self
            .response_model
            .filter(|reported| reported != &origin.model);
        let provider_content = match (reasoning_field, thinking.is_empty()) {
            (field, _) if origin.provider == "openrouter" => {
                let content = ProviderContent::completions(origin, field.unwrap_or(CompletionsReasoningField::Reasoning), thinking.clone())
                    .map_err(|_| Self::invalid("invalid Chat Completions reasoning continuity"))?;
                if thinking.is_empty() {
                    thinking = self.reasoning_details.iter().filter_map(super::openrouter::detail_text).collect();
                }
                Some(std::sync::Arc::new(content.with_chat_details(self.reasoning_details)))
            }
            (Some(field), false) => Some(std::sync::Arc::new(
                ProviderContent::completions(origin, field, thinking.clone()).map_err(|_| {
                    Self::invalid("invalid Chat Completions reasoning continuity")
                })?.told_in_text(self.in_text),
            )),
            _ => None,
        };
        let mut calls = self.calls;
        let mut tool_calls = Vec::new();
        for part in &self.order {
            let CompletionsOutputPart::ToolCall(index) = part else {
                continue;
            };
            let call = calls.remove(index).expect("validated ordered tool call");
            tool_calls.push(ToolCall {
                id: call.id.expect("validated tool ID"),
                name: call.name.expect("validated tool name"),
                arguments: call.arguments,
            });
        }
        Ok(CompletionsStreamResult {
            turn: AssistantTurn {
                cache_routing: None,
                provider_content,
                text,
                tool_calls,
                thinking,
                stop_reason: self.finish.expect("terminal finish").into(),
                usage: normalized_usage,
                response_id: self.response_id,
                response_model,
                service_tier: self.service_tier,
                raw_stop_reason: self.raw_finish,
                provider_usage,
            },
            reasoning_alias: reasoning_field,
            content_order: self.order,
        })
    }
}

fn thought_so_far(text: &str) -> usize {
    let closing = (1..THOUGHT.len()).rev().find(|size| text.ends_with(&THOUGHT[..*size])).unwrap_or(0);
    text[..text.len() - closing].trim_end().len()
}

fn aborted() -> Error {
    Error::Deny("aborted".into())
}

pub fn fold_completions_data<L: AsRef<str>>(
    origin: ProviderOrigin,
    data: impl IntoIterator<Item = Result<L, Error>>,
    mut abort: impl FnMut() -> bool,
    mut on: impl FnMut(&StreamEvent),
) -> Result<CompletionsStreamResult, Error> {
    if abort() {
        return Err(aborted());
    }
    on(&StreamEvent::Start);
    if abort() {
        return Err(aborted());
    }
    let mut fold = CompletionsStreamFold::for_api(origin.api);
    fold.openrouter = origin.provider == "openrouter";
    for data in data {
        if abort() {
            return Err(aborted());
        }
        let data = data?;
        let events = fold.push_data(data.as_ref())?;
        if abort() {
            return Err(aborted());
        }
        for event in events {
            on(&event);
            if abort() {
                return Err(aborted());
            }
        }
        if fold.terminal() {
            break;
        }
    }
    if abort() {
        return Err(aborted());
    }
    let result = fold.finish(origin)?;
    if abort() {
        return Err(aborted());
    }
    on(&StreamEvent::Done {
        reason: result.turn.stop_reason.clone(),
        text: result.turn.text.clone(),
        thinking: result.turn.thinking.clone(),
        usage: result.turn.usage,
    });
    Ok(result)
}

fn emit_stream_event(
    on: &mut impl FnMut(&StreamEvent),
    event: StreamEvent,
    abort: Option<&AtomicBool>,
) -> Result<(), Error> {
    crate::check_abort(abort)?;
    on(&event);
    crate::check_abort(abort)
}

pub fn fold_completions_reader(
    reader: impl Read,
    origin: &ProviderOrigin,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<CompletionsStreamResult, Error> {
    fold_completions_reader_policy(reader, origin, true, abort, on)
}

fn fold_completions_reader_policy(
    mut reader: impl Read,
    origin: &ProviderOrigin,
    allow_tools: bool,
    abort: Option<&AtomicBool>,
    mut on: impl FnMut(&StreamEvent),
) -> Result<CompletionsStreamResult, Error> {
    crate::check_abort(abort)?;
    on(&StreamEvent::Start);
    crate::check_abort(abort)?;
    let mut decoder = crate::sse::Decoder::new();
    let mut fold = CompletionsStreamFold::with_policy(
        allow_tools,
        origin.api == Api::MistralConversations,
    );
    fold.openrouter = origin.provider == "openrouter";
    let mut chunk = [0_u8; 8192];
    loop {
        crate::check_abort(abort)?;
        let count = match reader.read(&mut chunk) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                crate::check_abort(abort)?;
                continue;
            }
            result => result.map_err(Error::from)?,
        };
        crate::check_abort(abort)?;
        decoder.push(if count == 0 { b"\n\n" } else { &chunk[..count] }, |data| {
            crate::check_abort(abort)?;
            for event in fold.push_data(data)? {
                emit_stream_event(&mut on, event, abort)?;
            }
            Ok(())
        })?;
        if count == 0 {
            if fold.finish.is_none() {
                return fold.finish(origin.clone());
            }
            for event in fold.push_data("[DONE]")? {
                emit_stream_event(&mut on, event, abort)?;
            }
        }
        if fold.terminal() {
            let result = fold.finish(origin.clone())?;
            crate::check_abort(abort)?;
            on(&StreamEvent::Done {
                reason: result.turn.stop_reason.clone(),
                text: result.turn.text.clone(),
                thinking: result.turn.thinking.clone(),
                usage: result.turn.usage,
            });
            return Ok(result);
        }
    }
}

pub fn stream_turn_result_with_options(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &CompletionsRequestOptions<'_, '_>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<CompletionsStreamResult, Error> {
    crate::check_abort(abort)?;
    let origin = current_origin(model, options);
    let body = build_completions_body(model, messages, tools, options)?;
    crate::check_abort(abort)?;
    let response = stream_agent()
        .post(&chat_completions_url(base))
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("Accept", "text/event-stream")
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    crate::check_abort(abort)?;
    require_content_type(&response, "text/event-stream", "Chat Completions stream")?;
    fold_completions_reader_policy(
        response.into_reader(),
        &origin,
        !tools.is_empty(),
        abort,
        on,
    )
}

pub fn stream_turn_with_options(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &CompletionsRequestOptions<'_, '_>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    stream_turn_result_with_options(
        base, bearer, model, messages, tools, options, abort, on,
    )
    .map(|result| result.turn)
}

fn fold_text_stream<L: AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    mut on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let mut fold = CompletionsStreamFold::new();
    on(&StreamEvent::Start);
    for line in lines {
        let line = line?;
        let Some(data) = parse_data_line(line.as_ref()) else {
            continue;
        };
        for event in fold.push_data(data)? {
            if matches!(&event, StreamEvent::ToolcallStart { .. } | StreamEvent::ToolcallDelta { .. }) {
                return Err(CompletionsStreamFold::invalid(
                    "unexpected tool in text-only Chat Completions stream",
                ));
            }
            on(&event);
        }
        if fold.terminal() {
            break;
        }
    }
    let result = fold.finish(
        ProviderOrigin::new("legacy", "legacy", Api::OpenaiCompletions),
    )?;
    if !result.turn.tool_calls.is_empty() {
        return Err(CompletionsStreamFold::invalid(
            "unexpected tool in text-only Chat Completions stream",
        ));
    }
    on(&StreamEvent::Done {
        reason: result.turn.stop_reason,
        text: result.turn.text,
        thinking: result.turn.thinking,
        usage: result.turn.usage,
    });
    Ok(())
}

pub fn stream_text(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    let mut text = String::new();
    let mut terminal=None;
    stream(base, bearer, model, messages, |ev| {
        if let StreamEvent::TextDelta(d) = ev {
            text.push_str(d);
        }
        if let StreamEvent::Done {reason,..}=ev {terminal=Some(reason.clone());}
    })?;
    if terminal.as_deref()!=Some("stop") {return Err(Error::Limited("Chat Completions text stream did not complete normally".into()));}
    Ok(text)
}

