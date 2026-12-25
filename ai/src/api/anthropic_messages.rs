use crate::budget::BudgetRequest;
use crate::error::Error;
use crate::types::{
    Api, AssistantTurn, ChatMsg, InputContentBlock, LlmMsg, ProviderContent, ProviderOrigin,
    StreamEvent, ToolCall, ToolSpec,
};
use crate::utils::event_stream::parse_data_line;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub const DEFAULT_MAX_OUTPUT_TOKENS: u64 = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnthropicThinking {
    Disabled,
    Adaptive,
    AdaptiveWithEffort { effort: String },
    Fixed { budget_tokens: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnthropicCompat {
    pub thinking: AnthropicThinking,
    pub allow_empty_signature: bool,
}

impl Default for AnthropicCompat {
    fn default() -> Self {
        Self {
            thinking: AnthropicThinking::Disabled,
            allow_empty_signature: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnthropicRequestOptions {
    pub origin: ProviderOrigin,
    pub max_output_tokens: Option<u64>,
    pub cache_enabled: bool,
    pub compat: AnthropicCompat,
}

impl AnthropicRequestOptions {
    pub fn new(origin: ProviderOrigin) -> Self {
        Self {
            origin,
            max_output_tokens: None,
            cache_enabled: true,
            compat: AnthropicCompat::default(),
        }
    }
}

pub fn key_header(auth: &monolex_auth::RequestAuth) -> Option<&str> {
    matches!(auth.provider_id.as_str(), "opencode" | "opencode-go" | "minimax" | "minimax-cn")
        .then(|| auth.secret.as_ref().map(|key| key.expose()))?
}

pub fn messages_url(base: &str) -> String {
    format!("{}/v1/messages", base.trim_end_matches('/'))
}

fn usage_error(message: impl Into<String>) -> Error {
    Error::Usage(message.into())
}

fn model_error(message: impl Into<String>) -> Error {
    Error::Model(crate::ModelMessage::new(message))
}

fn apply_thinking(body: &mut Value, thinking: &AnthropicThinking) {
    match thinking {
        AnthropicThinking::Disabled => {}
        AnthropicThinking::Adaptive => body["thinking"] = json!({"type":"adaptive"}),
        AnthropicThinking::AdaptiveWithEffort { effort } => {
            body["thinking"] = json!({"type":"adaptive"});
            body["output_config"] = json!({"effort":effort});
        }
        AnthropicThinking::Fixed { budget_tokens } => {
            body["thinking"] = json!({"type":"enabled","budget_tokens":budget_tokens})
        }
    }
}

fn image_block(image: &crate::ImageBlock) -> Value {
    json!({
        "type":"image",
        "source":{
            "type":"base64",
            "media_type":image.mime_type,
            "data":image.data.as_str(),
        }
    })
}

fn user_content(message: &LlmMsg) -> Vec<Value> {
    let blocks = message.input_content_blocks();
    blocks
        .iter()
        .filter_map(|block| match block {
            InputContentBlock::Text(text) if text.trim().is_empty() => None,
            InputContentBlock::Text(text) => {
                Some(json!({"type":"text","text":text.as_str()}))
            }
            InputContentBlock::Image(image) => Some(image_block(image)),
        })
        .collect()
}

fn tool_result_content(message: &LlmMsg) -> Value {
    let blocks = message.input_content_blocks();
    let texts = blocks
        .iter()
        .filter_map(|block| match block {
            InputContentBlock::Text(text) => Some(text.as_str()),
            InputContentBlock::Image(_) => None,
        })
        .collect::<Vec<_>>();
    let images = blocks
        .iter()
        .filter_map(|block| match block {
            InputContentBlock::Image(image) => Some(image.clone()),
            InputContentBlock::Text(_) => None,
        })
        .collect::<Vec<_>>();
    let joined = texts.join("\n");
    if images.is_empty() {
        return Value::String(joined);
    }
    Value::Array(
        blocks
            .iter()
            .map(|block| match block {
                InputContentBlock::Text(text) => {
                    json!({"type":"text","text":text.as_str()})
                }
                InputContentBlock::Image(image) => image_block(image),
            })
            .collect(),
    )
}

fn parsed_tool_calls(message: &LlmMsg) -> Result<Vec<(String, String, Value)>, Error> {
    message
        .tool_calls
        .iter()
        .map(|call| {
            let arguments: Value = serde_json::from_str(call.arguments.as_str())
                .map_err(|_| usage_error("Anthropic assistant tool arguments are invalid JSON"))?;
            Ok((
                call.id.as_str().to_owned(),
                call.name.as_str().to_owned(),
                arguments,
            ))
        })
        .collect()
}

fn normalize_tool_id(id: &str) -> String {
    id.encode_utf16()
        .take(64)
        .map(|unit| {
            if unit <= 127
                && ((unit as u8).is_ascii_alphanumeric() || matches!(unit as u8, b'_' | b'-'))
            {
                char::from(unit as u8)
            } else {
                '_'
            }
        })
        .collect()
}

fn remember_tool_id(
    original: &str,
    projected: String,
    ids: &mut HashMap<String, String>,
) -> String {
    ids.insert(original.to_owned(), projected.clone());
    projected
}

fn normalized_assistant_content(
    message: &LlmMsg,
    same_origin: bool,
    ids: &mut HashMap<String, String>,
) -> Result<Vec<Value>, Error> {
    let calls = parsed_tool_calls(message)?;
    let mut output = Vec::new();
    if !message.text.trim().is_empty() {
        output.push(json!({"type":"text","text":message.text.as_str()}));
    }
    for (id, name, input) in calls {
        let projected = if same_origin {
            id.clone()
        } else {
            normalize_tool_id(&id)
        };
        let projected = remember_tool_id(&id, projected, ids);
        output.push(json!({"type":"tool_use","id":projected,"name":name,"input":input}));
    }
    Ok(output)
}

fn retained_assistant_content(
    message: &LlmMsg,
    retained: &ProviderContent,
    options: &AnthropicRequestOptions,
    ids: &mut HashMap<String, String>,
) -> Result<Vec<Value>, Error> {
    let Some((origin, blocks)) = retained.as_anthropic() else {
        return normalized_assistant_content(message, false, ids);
    };
    let same = origin.matches_exact(
        &options.origin.provider,
        &options.origin.model,
        Api::AnthropicMessages,
    );
    let mut output = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                let text = block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !text.trim().is_empty() {
                    output.push(json!({"type":"text","text":text}));
                }
            }
            Some("thinking") => {
                let thinking = block
                    .get("thinking")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let signature = block.get("signature").and_then(Value::as_str);
                if same && (signature.is_some() || options.compat.allow_empty_signature) {
                    output.push(json!({
                        "type":"thinking",
                        "thinking":thinking,
                        "signature":signature.unwrap_or(""),
                    }));
                } else if !thinking.trim().is_empty() {
                    output.push(json!({"type":"text","text":thinking}));
                }
            }
            Some("redacted_thinking") => {
                let Some(data) = block
                    .get("data")
                    .and_then(Value::as_str)
                    .filter(|data| !data.trim().is_empty())
                else {
                    continue;
                };
                if same {
                    output.push(json!({"type":"redacted_thinking","data":data}));
                }
            }
            Some("tool_use") => {
                let raw_id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let raw_name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let raw_input = block.get("input");
                let projected = if same {
                    raw_id.to_owned()
                } else {
                    normalize_tool_id(raw_id)
                };
                let projected = remember_tool_id(raw_id, projected, ids);
                output.push(json!({
                    "type":"tool_use",
                    "id":projected,
                    "name":raw_name,
                    "input":raw_input,
                }));
            }
            _ => {}
        }
    }
    Ok(output)
}

fn assistant_content(
    message: &LlmMsg,
    options: &AnthropicRequestOptions,
    ids: &mut HashMap<String, String>,
) -> Result<Vec<Value>, Error> {
    if let Some(retained) = &message.provider_content {
        retained_assistant_content(message, retained, options, ids)
    } else {
        normalized_assistant_content(message, false, ids)
    }
}

fn cache(body: &mut Value) {
    if let Some(system) = body.get_mut("system").and_then(Value::as_array_mut) {
        for block in system {
            block["cache_control"] = json!({"type":"ephemeral"});
        }
    }
    if let Some(last) = body
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .and_then(|messages| messages.last_mut())
        .filter(|message| message.get("role") == Some(&json!("user")))
    {
        if let Some(block) = last
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .and_then(|blocks| blocks.last_mut())
        {
            block["cache_control"] = json!({"type":"ephemeral"});
        }
    }
    if let Some(tool) = body
        .get_mut("tools")
        .and_then(Value::as_array_mut)
        .and_then(|tools| tools.last_mut())
    {
        tool["cache_control"] = json!({"type":"ephemeral"});
    }
}

pub fn disable_cache(body: &mut Value) {
    for field in ["system", "tools"] {
        for block in body
            .get_mut(field)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(block) = block.as_object_mut() {
                block.remove("cache_control");
            }
        }
    }
    for message in body
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for block in message
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(block) = block.as_object_mut() {
                block.remove("cache_control");
            }
        }
    }
}

pub fn build_request(
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &AnthropicRequestOptions,
    stream: bool,
) -> Result<Value, Error> {
    let maximum = options
        .max_output_tokens
        .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS);
    let mut system = Vec::new();
    let mut projected = Vec::new();
    let mut ids = HashMap::<String, String>::new();
    let mut previous_tool_result = false;
    for message in messages {
        match message.role.as_str() {
            "system" => {
                system.push(json!({"type":"text","text":message.text.as_str()}));
                previous_tool_result = false;
            }
            "user" => {
                let content = user_content(message);
                projected.push(json!({"role":"user","content":content}));
                previous_tool_result = false;
            }
            "assistant" => {
                let content = assistant_content(message, options, &mut ids)?;
                if !content.is_empty() {
                    projected.push(json!({"role":"assistant","content":content}));
                }
                previous_tool_result = false;
            }
            "tool" | "toolResult" => {
                let original = message
                    .tool_call_id
                    .as_deref()
                    .unwrap_or_default();
                let id = ids.get(original).map(String::as_str).unwrap_or(original);
                let result = json!({
                    "type":"tool_result",
                    "tool_use_id":id,
                    "is_error":message.tool_result_is_error,
                    "content":tool_result_content(message),
                });
                if previous_tool_result {
                    projected
                        .last_mut()
                        .and_then(|message| message.get_mut("content"))
                        .and_then(Value::as_array_mut)
                        .expect("previous tool result owns an array")
                        .push(result);
                } else {
                    projected.push(json!({"role":"user","content":[result]}));
                }
                previous_tool_result = true;
            }
            _ => {}
        }
    }

    let mut definitions = Vec::new();
    for tool in tools {
        let mut definition = json!({
            "name":tool.name,
            "description":tool.description,
            "input_schema":tool.parameters,
        });
        if stream && options.origin.provider == "anthropic" {
            definition["eager_input_streaming"] = json!(true);
        }
        definitions.push(definition);
    }

    let mut body = json!({
        "model":options.origin.model,
        "max_tokens":maximum,
        "messages":projected,
        "stream":stream,
    });
    if !system.is_empty() {
        body["system"] = Value::Array(system);
    }
    if !definitions.is_empty() {
        body["tools"] = Value::Array(definitions);
    }
    apply_thinking(&mut body, &options.compat.thinking);
    cache(&mut body);
    if !options.cache_enabled {
        disable_cache(&mut body);
    }
    Ok(body)
}

fn legacy_compat(thinking: Option<&str>) -> AnthropicCompat {
    let fixed = match crate::thinking::effort(thinking) {
        None => None,
        Some("low") => Some(2048),
        Some("medium") => Some(8192),
        Some("high") => Some(16384),
        Some("xhigh") => Some(32768),
        _ => None,
    };
    AnthropicCompat {
        thinking: fixed.map_or(AnthropicThinking::Disabled, |budget_tokens| {
            AnthropicThinking::Fixed { budget_tokens }
        }),
        allow_empty_signature: false,
    }
}

fn legacy_options(model: &str, thinking: Option<&str>) -> AnthropicRequestOptions {
    let origin = ProviderOrigin::new("anthropic", model, Api::AnthropicMessages);
    AnthropicRequestOptions {
        origin,
        max_output_tokens: None,
        cache_enabled: true,
        compat: legacy_compat(thinking),
    }
}

fn chats(messages: &[ChatMsg]) -> Vec<LlmMsg> {
    messages
        .iter()
        .map(|message| LlmMsg {
            provider_content: None,
            role: message.role.clone(),
            text: message.text.clone().into(),
            thinking: "".into(),
            tool_call_id: None,
            tool_calls: Vec::new(),
            images: Vec::new(),
            ordered_content: None,
            tool_result_is_error: false,
        })
        .collect()
}

pub fn complete(
    base: &str,
    key: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    let messages = chats(messages);
    let options = legacy_options(model, None);
    let turn = complete_turn_with_options(base, key, &messages, &[], &options)?;
    if turn.stop_reason != "stop" {
        return Err(Error::Limited(
            "Anthropic text response did not complete normally".into(),
        ));
    }
    Ok(turn.text)
}

pub fn complete_turn(
    base: &str,
    key: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let options = legacy_options(model, thinking);
    complete_turn_with_options(base, key, messages, tools, &options)
}

pub fn complete_turn_with_options(
    base: &str,
    key: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &AnthropicRequestOptions,
) -> Result<AssistantTurn, Error> {
    let body = build_request(messages, tools, options, false)?;
    let response = crate::request_settings::agent_builder().build().post(&messages_url(base))
        .set("x-api-key", key)
        .set("anthropic-version", "2023-06-01")
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    let value: Value = crate::budget::read_json(response)?;
    response_turn_with_options(&value, options)
}

fn provider_error(value: &Value, fallback: &str) -> Error {
    Error::Model(crate::errors::from_value(value, fallback))
}

fn normalized_stop_reason(raw: &str) -> Result<&'static str, Error> {
    match raw {
        "end_turn" | "stop_sequence" | "pause_turn" => Ok("stop"),
        "max_tokens" | "model_context_window_exceeded" => Ok("length"),
        "tool_use" => Ok("toolUse"),
        "refusal" => Err(Error::Deny("Anthropic refused the response".into())),
        _ => Ok("stop"),
    }
}

fn signature<'a>(
    block: &'a Value,
    allow_empty: bool,
) -> Result<Option<&'a str>, Error> {
    match block.get("signature") {
        None => Ok(None),
        Some(Value::String(value))
            if !value.trim().is_empty() || (value.is_empty() && allow_empty) =>
        {
            Ok(Some(value))
        }
        Some(Value::String(_)) => Err(model_error(
            "empty Anthropic thinking signature is not allowed",
        )),
        Some(_) => Err(model_error("invalid Anthropic thinking signature")),
    }
}

fn turn_from_blocks(
    blocks: Vec<Value>,
    raw_reason: &str,
    origin: &ProviderOrigin,
    allow_empty_signature: bool,
    raw_usage: Value,
    response_id: Option<String>,
    response_model: Option<String>,
) -> Result<AssistantTurn, Error> {
    let reason = normalized_stop_reason(raw_reason)?;
    let mut text = String::new();
    let mut thinking = String::new();
    let mut tool_calls = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    let mut retained = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                let value = block
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                text.push_str(value);
                retained.push(json!({"type":"text","text":value}));
            }
            Some("thinking") => {
                let value = block
                    .get("thinking")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let signed = signature(&block, allow_empty_signature)?;
                thinking.push_str(value);
                let mut kept = json!({"type":"thinking","thinking":value});
                if let Some(signature) = signed {
                    kept["signature"] = json!(signature);
                }
                retained.push(kept);
            }
            Some("redacted_thinking") => {
                let Some(data) = block
                    .get("data")
                    .and_then(Value::as_str)
                    .filter(|data| !data.trim().is_empty())
                else {
                    continue;
                };
                thinking.push_str("[Reasoning redacted]");
                retained.push(json!({"type":"redacted_thinking","data":data}));
            }
            Some("tool_use") if reason == "length" => {}
            Some("tool_use") => {
                let Some(id) = block
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                else {
                    continue;
                };
                let Some(name) = block
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                else {
                    continue;
                };
                let input = block
                    .get("input")
                    .filter(|input| input.is_object())
                    .ok_or_else(|| model_error("invalid Anthropic tool input"))?;
                if !ids.insert(id.to_owned()) {
                    return Err(model_error("duplicate Anthropic tool call"));
                }
                tool_calls.push(ToolCall {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    arguments: input.to_string(),
                });
                retained.push(json!({"type":"tool_use","id":id,"name":name,"input":input}));
            }
            _ => {}
        }
    }
    if (reason == "toolUse") != !tool_calls.is_empty() {
        return Err(model_error(
            "Anthropic stop reason conflicts with tool calls",
        ));
    }
    let content = ProviderContent::anthropic(origin.clone(), retained)
        .map_err(|error| Error::Limited(format!("Anthropic provider content: {error}")))?;
    Ok(AssistantTurn {
        cache_routing: None,
        provider_content: Some(Arc::new(content)),
        text,
        tool_calls,
        thinking,
        stop_reason: reason.into(),
        usage: crate::usage::Usage::anthropic(&raw_usage, None)?,
        response_id,
        response_model,
        service_tier: crate::types::observed_service_tier(raw_usage.get("service_tier"))?,
        raw_stop_reason: Some(raw_reason.to_owned()),
        provider_usage: crate::usage::provider_usage(&raw_usage),
    })
}

pub fn response_turn_with_options(
    value: &Value,
    options: &AnthropicRequestOptions,
) -> Result<AssistantTurn, Error> {
    if value.get("type").and_then(Value::as_str) == Some("error")
        || value.get("error").is_some_and(|error| !error.is_null())
    {
        return Err(provider_error(
            value.get("error").unwrap_or(value),
            "Anthropic provider response error",
        ));
    }
    let raw_reason = value
        .get("stop_reason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let blocks = value
        .get("content")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let raw_usage = value.get("usage").cloned().unwrap_or(Value::Null);
    turn_from_blocks(
        blocks,
        raw_reason,
        &options.origin,
        options.compat.allow_empty_signature,
        raw_usage,
        value
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        value
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned),
    )
}

struct StreamBlock {
    index: u64,
    value: Value,
    partial: crate::budget::Text,
    closed: bool,
}

fn stream_index(event: &Value) -> Result<u64, Error> {
    event
        .get("index")
        .and_then(Value::as_u64)
        .ok_or_else(|| model_error("invalid Anthropic block index"))
}

fn append_field(value: &mut Value, field: &str, delta: &str) {
    if let Some(Value::String(text)) = value.get_mut(field) {
        text.push_str(delta);
    }
}

pub fn fold_turn_stream<L: AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    options: &AnthropicRequestOptions,
    mut on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    let mut started = false;
    let mut response_id = None;
    let mut response_model = None;
    let mut blocks: Vec<StreamBlock> = Vec::new();
    let mut active: Option<usize> = None;
    let mut next_index = 0u64;
    let mut start_usage = Value::Null;
    let mut merged_usage = Value::Null;
    let mut raw_reason: Option<String> = None;
    let mut terminal: Option<AssistantTurn> = None;
    on(&StreamEvent::Start);
    for line in lines {
        let line = line?;
        let Some(data) = parse_data_line(line.as_ref()) else {
            continue;
        };
        if terminal.is_some() {
            return Err(model_error("event after Anthropic message_stop"));
        }
        let event: Value = serde_json::from_str(data)
            .map_err(|_| model_error("invalid Anthropic event JSON"))?;
        match event.get("type").and_then(Value::as_str) {
            Some("ping") => {}
            Some("error") => {
                return Err(provider_error(
                    event.get("error").unwrap_or(&event),
                    "Anthropic provider stream error",
                ))
            }
            Some("message_start") if !started => {
                let message = event
                    .get("message")
                    .ok_or_else(|| model_error("invalid Anthropic message_start"))?;
                if message.get("role") != Some(&json!("assistant"))
                    || message
                        .get("content")
                        .and_then(Value::as_array)
                        .is_none_or(|content| !content.is_empty())
                {
                    return Err(model_error("invalid Anthropic message_start"));
                }
                response_id = message["id"].as_str().map(str::to_owned);
                response_model = message["model"].as_str().map(str::to_owned);
                start_usage = message.get("usage").cloned().unwrap_or(Value::Null);
                crate::usage::Usage::anthropic(&start_usage, None)?;
                merged_usage = start_usage.clone();
                started = true;
            }
            Some("message_start") => {
                return Err(model_error("duplicate Anthropic message_start"))
            }
            Some("content_block_start")
                if started && raw_reason.is_none() && active.is_none() =>
            {
                let index = stream_index(&event)?;
                if index != next_index {
                    return Err(model_error("non-contiguous Anthropic block index"));
                }
                next_index += 1;
                let source = event
                    .get("content_block")
                    .ok_or_else(|| model_error("invalid Anthropic content block start"))?;
                let value = match source.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let text = source
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !text.is_empty() {
                            on(&StreamEvent::TextDelta(text.to_owned()));
                        }
                        json!({"type":"text","text":text})
                    }
                    Some("thinking") => {
                        let thinking = source
                            .get("thinking")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !thinking.is_empty() {
                            on(&StreamEvent::ThinkingDelta(thinking.to_owned()));
                        }
                        let mut value = json!({"type":"thinking","thinking":thinking});
                        match source.get("signature") {
                            None => {}
                            Some(Value::String(signature)) => {
                                value["signature"] = json!(signature)
                            }
                            Some(_) => {
                                return Err(model_error(
                                    "invalid Anthropic thinking signature",
                                ))
                            }
                        }
                        value
                    }
                    Some("redacted_thinking") => {
                        let data = source
                            .get("data")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        on(&StreamEvent::ThinkingDelta("[Reasoning redacted]".into()));
                        json!({"type":"redacted_thinking","data":data})
                    }
                    Some("tool_use") => {
                        let id = source["id"].as_str().unwrap_or_default();
                        let name = source["name"].as_str().unwrap_or_default();
                        let input = source
                            .get("input")
                            .filter(|input| input.is_object())
                            .ok_or_else(|| model_error("invalid Anthropic tool input"))?;
                        if blocks.iter().any(|block| block.value.get("id") == Some(&json!(id))) {
                            return Err(model_error("duplicate Anthropic tool call"));
                        }
                        on(&StreamEvent::ToolcallStart {
                            id: id.to_owned(),
                            name: name.to_owned(),
                        });
                        json!({"type":"tool_use","id":id,"name":name,"input":input})
                    }
                    _ => source.clone(),
                };
                blocks.push(StreamBlock {
                    index,
                    value,
                    partial: crate::budget::Text::growing(),
                    closed: false,
                });
                active = Some(blocks.len() - 1);
            }
            Some("content_block_delta") if started && raw_reason.is_none() => {
                let index = stream_index(&event)?;
                let block = active
                    .and_then(|active| blocks.get_mut(active))
                    .filter(|block| block.index == index && !block.closed)
                    .ok_or_else(|| model_error("delta for inactive Anthropic block"))?;
                let Some(delta) = event.get("delta") else {
                    continue;
                };
                let block_type = block
                    .value
                    .get("type")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                match (block_type.as_deref(), delta.get("type").and_then(Value::as_str)) {
                    (Some("text"), Some("text_delta")) => {
                        let text = delta
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        append_field(&mut block.value, "text", text);
                        on(&StreamEvent::TextDelta(text.to_owned()));
                    }
                    (Some("thinking"), Some("thinking_delta")) => {
                        let thinking = delta
                            .get("thinking")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        append_field(&mut block.value, "thinking", thinking);
                        on(&StreamEvent::ThinkingDelta(thinking.to_owned()));
                    }
                    (Some("thinking"), Some("signature_delta")) => {
                        let signature = delta
                            .get("signature")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if block.value.get("signature").is_none() {
                            block.value["signature"] = json!("");
                        }
                        append_field(&mut block.value, "signature", signature);
                    }
                    (Some("tool_use"), Some("input_json_delta")) => {
                        let partial = delta
                            .get("partial_json")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        block.partial.push_str(partial)?;
                        on(&StreamEvent::ToolcallDelta {
                            id: block.value["id"]
                                .as_str()
                                .expect("validated tool ID")
                                .to_owned(),
                            delta: partial.to_owned(),
                        });
                    }
                    _ => {}
                }
            }
            Some("content_block_stop") if started && raw_reason.is_none() => {
                let index = stream_index(&event)?;
                let active_index = active
                    .take()
                    .ok_or_else(|| model_error("stop for inactive Anthropic block"))?;
                let block = blocks
                    .get_mut(active_index)
                    .filter(|block| block.index == index && !block.closed)
                    .ok_or_else(|| model_error("stop for inactive Anthropic block"))?;
                if block.value.get("type") == Some(&json!("tool_use"))
                    && !block.partial.is_empty()
                {
                    let arguments: Value = serde_json::from_str(block.partial.as_str())
                        .unwrap_or_else(|_| json!({"INVALID_JSON":block.partial.as_str()}));
                    if !arguments.is_object() {
                        return Err(model_error(
                            "Anthropic tool arguments must be an object",
                        ));
                    }
                    block.value["input"] = arguments;
                }
                block.closed = true;
            }
            Some("message_delta") if started && active.is_none() => {
                let update = event.get("usage").cloned().unwrap_or(Value::Null);
                crate::usage::merge(&mut merged_usage, &update)?;
                if let Some(reason) = event
                    .pointer("/delta/stop_reason")
                    .filter(|reason| !reason.is_null())
                {
                    if raw_reason.is_some() {
                        return Err(model_error("duplicate Anthropic stop reason"));
                    }
                    let reason = reason.as_str().unwrap_or("");
                    normalized_stop_reason(reason)?;
                    raw_reason = Some(reason.to_owned());
                }
            }
            Some("message_stop") if started && active.is_none() => {
                let reason = raw_reason.as_deref().unwrap_or("");
                if blocks.iter().any(|block| !block.closed) {
                    return Err(model_error("incomplete Anthropic message_stop"));
                }
                let raw_blocks = std::mem::take(&mut blocks)
                    .into_iter()
                    .map(|block| block.value)
                    .collect();
                let turn = turn_from_blocks(
                    raw_blocks,
                    reason,
                    &options.origin,
                    options.compat.allow_empty_signature,
                    merged_usage.clone(),
                    response_id.clone(),
                    response_model.clone(),
                )?;
                terminal = Some(turn);
            }
            Some(kind)
                if !matches!(
                    kind,
                    "error"
                        | "message_start"
                        | "content_block_start"
                        | "content_block_delta"
                        | "content_block_stop"
                        | "message_delta"
                        | "message_stop"
                ) => {}
            _ => return Err(model_error("invalid Anthropic stream lifecycle")),
        }
    }
    let turn = terminal.ok_or_else(|| model_error("Anthropic stream ended before message_stop"))?;
    on(&StreamEvent::Done {
        reason: turn.stop_reason.clone(),
        text: turn.text.clone(),
        thinking: turn.thinking.clone(),
        usage: turn.usage,
    });
    Ok(turn)
}

pub fn stream_turn_with_options(
    base: &str,
    key: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &AnthropicRequestOptions,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    let body = build_request(messages, tools, options, true)?;
    let response = crate::request_settings::agent_builder().build().post(&messages_url(base))
        .set("x-api-key", key)
        .set("anthropic-version", "2023-06-01")
        .set("Accept", "text/event-stream")
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    fold_turn_stream(
        crate::budget::provider_lines(response.into_reader()),
        options,
        on,
    )
}

pub fn stream(
    base: &str,
    key: &str,
    model: &str,
    messages: &[ChatMsg],
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let messages = chats(messages);
    let options = legacy_options(model, None);
    stream_turn_with_options(base, key, &messages, &[], &options, on).map(|_| ())
}

