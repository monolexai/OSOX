use crate::types::{
    Api, ChatMsg, ImageBlock, InputContentBlock, InputToolCall, LlmMsg, ProviderOrigin, ToolSpec,
};
use crate::Error;
use crate::models::ThinkingLevel;
use crate::thinking::ThinkingMapping;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Function {
    pub name: String,
    pub args: Value,
    pub wire_id: Option<String>,
}

pub(super) struct Parts {
    pub text: String,
    pub thinking: String,
    pub calls: Vec<Function>,
}

struct PendingFunction {
    name: String,
    wire_id: Option<String>,
}

fn name_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte))
}

pub(super) fn parse_parts(parts: &[Value], allow_calls: bool) -> Result<Parts, Error> {
    let mut result = Parts {
        text: String::new(),
        thinking: String::new(),
        calls: Vec::new(),
    };
    for part in parts {
        let thought = match part.get("thought") {
            None => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| Error::Model("invalid Google thought flag".into()))?,
        };
        if let Some(signature) = part.get("thoughtSignature") {
            signature
                .as_str()
                .ok_or_else(|| Error::Model("invalid Google thought signature".into()))?;
        }
        if let Some(call) = part.get("functionCall") {
            if !allow_calls {
                continue;
            }
            if thought || part.get("text").is_some() || !call.is_object() {
                return Err(Error::Model("invalid Google function part".into()));
            }
            let name = call["name"]
                .as_str()
                .filter(|name| name_valid(name))
                .ok_or_else(|| Error::Model("invalid Google function name".into()))?;
            let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Err(Error::Model(
                    "Google function args must be an object".into(),
                ));
            }
            let wire_id = call
                .get("id")
                .map(|value| {
                    value
                        .as_str()
                        .filter(|id| !id.trim().is_empty() && id.len() <= 128)
                        .map(str::to_string)
                        .ok_or_else(|| Error::Model("invalid Google function ID".into()))
                })
                .transpose()?;
            result.calls.push(Function {
                name: name.into(),
                args,
                wire_id,
            });
        } else {
            let Some(text) = part["text"].as_str() else {
                continue;
            };
            if thought {
                result.thinking.push_str(text);
            } else {
                result.text.push_str(text);
            }
        }
    }
    Ok(result)
}

fn gemini_major_version(model: &str) -> Option<u32> {
    let lowercase = model.to_ascii_lowercase();
    let version = lowercase
        .strip_prefix("gemini-live-")
        .or_else(|| lowercase.strip_prefix("gemini-"))?;
    let digits: String = version
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
}

fn requires_tool_call_id(model: &str) -> bool {
    model.starts_with("claude-")
        || model.starts_with("gpt-oss-")
        || gemini_major_version(model).is_some_and(|major| major >= 3)
}

fn supports_multimodal_function_response(model: &str) -> bool {
    gemini_major_version(model).map_or(true, |major| major >= 3)
}

fn is_gemini_3_pro(model: &str) -> bool {
    gemini_major_version(model) == Some(3) && model.to_ascii_lowercase().contains("-pro")
}

fn is_gemini_3_flash(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    (gemini_major_version(&model) == Some(3) && model.contains("-flash"))
        || matches!(
            model.as_str(),
            "gemini-flash-latest" | "gemini-flash-lite-latest"
        )
}

fn is_gemma_4(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    model.contains("gemma-4") || model.contains("gemma4")
}

fn thinks_by_budget(api: Api, model: &str) -> bool {
    gemini_major_version(model).is_some_and(|major| major < 3)
        || ["deep-research", "robotics-er-1"].iter().any(|name| model.contains(name))
        || (is_gemma_4(model) && api != Api::GoogleGenerativeAi)
}

fn resolved_google_level(
    model: &crate::models::ModelInfo,
    level: ThinkingLevel,
) -> ThinkingLevel {
    let level = crate::thinking::clamp_model_thinking(model, level);
    let mapped = match crate::thinking::thinking_mapping(model, level) {
        ThinkingMapping::Mapped(value) => ThinkingLevel::parse(&value.to_ascii_lowercase()).unwrap_or(level),
        ThinkingMapping::Missing | ThinkingMapping::Unsupported => level,
    };
    match mapped {
        ThinkingLevel::Off | ThinkingLevel::Minimal => ThinkingLevel::Minimal,
        ThinkingLevel::Max => ThinkingLevel::Xhigh,
        other => other,
    }
}

fn google_level_name(model: &str, level: ThinkingLevel) -> &'static str {
    if is_gemini_3_pro(model) {
        return match level {
            ThinkingLevel::Minimal | ThinkingLevel::Low => "LOW",
            _ => "HIGH",
        };
    }
    if is_gemma_4(model) {
        return match level {
            ThinkingLevel::Minimal | ThinkingLevel::Low => "MINIMAL",
            _ => "HIGH",
        };
    }
    match level {
        ThinkingLevel::Minimal => "MINIMAL",
        ThinkingLevel::Low => "LOW",
        ThinkingLevel::Medium => "MEDIUM",
        ThinkingLevel::Xhigh => "XHIGH",
        _ => "HIGH",
    }
}

fn google_thinking_budget(api: Api, model: &str, level: ThinkingLevel) -> i64 {
    let model = model.to_ascii_lowercase();
    let budgets = if model.contains("2.5-pro") {
        [128, 2048, 8192, 32768]
    } else if api == Api::GoogleGenerativeAi && model.contains("2.5-flash-lite") {
        [512, 2048, 8192, 24576]
    } else if model.contains("2.5-flash") {
        [128, 2048, 8192, 24576]
    } else {
        return -1;
    };
    budgets[match level {
        ThinkingLevel::Minimal => 0,
        ThinkingLevel::Low => 1,
        ThinkingLevel::Medium => 2,
        _ => 3,
    }]
}

fn google_thinking_config(
    origin: &ProviderOrigin,
    requested: Option<&str>,
) -> Result<Option<Value>, Error> {
    let Some(requested) = requested else {
        return Ok(None);
    };
    let normalized = requested.trim().to_ascii_lowercase();
    let Ok(level) = ThinkingLevel::parse(&normalized) else {
        return Ok(None);
    };
    let Some(model) = crate::providers::catalog::catalog_model(&origin.provider, &origin.model)? else {
        return Ok(None);
    };
    if level == ThinkingLevel::Off {
        if !model.reasoning {
            return Ok(None);
        }
        let config = if model.id.contains("2.5-pro") {
            json!({"thinkingBudget": 128})
        } else if thinks_by_budget(origin.api, &model.id) {
            json!({"thinkingBudget": 0})
        } else if is_gemini_3_flash(&model.id) || is_gemma_4(&model.id) {
            json!({"thinkingLevel": "MINIMAL"})
        } else {
            json!({"thinkingLevel": "LOW"})
        };
        return Ok(Some(config));
    }
    let level = resolved_google_level(&model, level);
    let config = if thinks_by_budget(origin.api, &model.id) {
        json!({
            "includeThoughts": true,
            "thinkingBudget": google_thinking_budget(origin.api, &model.id, level)
        })
    } else {
        json!({
            "includeThoughts": true,
            "thinkingLevel": google_level_name(&model.id, level)
        })
    };
    Ok(Some(config))
}

fn apply_google_thinking(
    origin: &ProviderOrigin,
    body: &mut Value,
    requested: Option<&str>,
) -> Result<(), Error> {
    let Some(config) = google_thinking_config(origin, requested)? else {
        return Ok(());
    };
    body["generationConfig"]["thinkingConfig"] = config;
    Ok(())
}

fn normalized_tool_call_id(id: &str) -> String {
    id.chars()
        .take(64)
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

fn image_part(image: &ImageBlock) -> Value {
    json!({
        "inlineData": {
            "mimeType": image.mime_type,
            "data": image.data
        }
    })
}

fn input_parts(blocks: &[InputContentBlock]) -> Vec<Value> {
    blocks
        .iter()
        .map(|block| match block {
            InputContentBlock::Text(text) => json!({"text": text}),
            InputContentBlock::Image(image) => image_part(image),
        })
        .collect()
}

fn normalized_call(call: &InputToolCall) -> Option<(String, String, Value)> {
    let id = call.id.as_str();
    let name = call.name.as_str();
    let arguments: Value = serde_json::from_str(call.arguments.as_str()).ok()?;
    Some((id.to_string(), name.to_string(), arguments))
}

fn replay_same_origin(
    origin: &ProviderOrigin,
    message: &LlmMsg,
    parts: &[Value],
    contents: &mut Vec<Value>,
    pending: &mut BTreeMap<String, PendingFunction>,
) -> bool {
    let Ok(parsed) = parse_parts(parts, true) else {
        return false;
    };
    let mut replay = parts.to_vec();
    let mut call_positions = replay
        .iter()
        .enumerate()
        .filter_map(|(index, part)| part.get("functionCall").is_some().then_some(index))
        .collect::<Vec<_>>()
        .into_iter();
    let mut replay_wire_ids = BTreeSet::new();
    for (call, normalized) in parsed.calls.into_iter().zip(&message.tool_calls) {
        let Some((id, name, _)) = normalized_call(normalized) else {
            return false;
        };
        let mut wire_id = call.wire_id;
        let duplicate_wire_id = wire_id
            .as_ref()
            .is_some_and(|wire_id| replay_wire_ids.contains(wire_id));
        if requires_tool_call_id(&origin.model) && (wire_id.is_none() || duplicate_wire_id) {
            let normalized = normalized_tool_call_id(&id);
            let position = call_positions
                .next()
                .expect("parsed call count matches replay positions");
            replay[position]["functionCall"]["id"] = json!(&normalized);
            wire_id = Some(normalized);
        } else {
            call_positions.next();
        }
        if let Some(wire_id) = &wire_id {
            replay_wire_ids.insert(wire_id.clone());
        }
        pending.insert(
            id,
            PendingFunction {
                name,
                wire_id,
            },
        );
    }
    contents.push(json!({"role": "model", "parts": replay}));
    true
}

fn rebuild_assistant(
    origin: &ProviderOrigin,
    message: &LlmMsg,
    blocks: &[InputContentBlock],
    contents: &mut Vec<Value>,
    pending: &mut BTreeMap<String, PendingFunction>,
) {
    let mut parts = Vec::new();
    if !message.thinking.trim().is_empty() {
        parts.push(json!({"text": message.thinking}));
    }
    for block in blocks {
        match block {
            InputContentBlock::Text(text) if text.trim().is_empty() => {}
            InputContentBlock::Text(text) => parts.push(json!({"text": text})),
            InputContentBlock::Image(image) => parts.push(image_part(image)),
        }
    }
    let include_id = requires_tool_call_id(&origin.model);
    for call in &message.tool_calls {
        let Some((id, name, arguments)) = normalized_call(call) else {
            continue;
        };
        let wire_id = include_id.then(|| normalized_tool_call_id(&id));
        let mut function_call = json!({"name": name, "args": arguments});
        if let Some(wire_id) = &wire_id {
            function_call["id"] = json!(wire_id);
        }
        parts.push(json!({"functionCall": function_call}));
        pending.insert(
            id,
            PendingFunction {
                name,
                wire_id,
            },
        );
    }
    if !parts.is_empty() {
        contents.push(json!({"role": "model", "parts": parts}));
    }
}

fn append_function_result(
    origin: &ProviderOrigin,
    call: PendingFunction,
    blocks: &[InputContentBlock],
    is_error: bool,
    contents: &mut Vec<Value>,
) -> Result<(), Error> {
    let text = blocks
        .iter()
        .filter_map(|block| match block {
            InputContentBlock::Text(text) => Some(text.as_str()),
            InputContentBlock::Image(_) => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let image_parts = blocks
        .iter()
        .filter_map(|block| match block {
            InputContentBlock::Text(_) => None,
            InputContentBlock::Image(image) => Some(image_part(image)),
        })
        .collect::<Vec<_>>();
    let response_value = if !text.is_empty() {
        text
    } else if !image_parts.is_empty() {
        "(see attached image)".into()
    } else {
        String::new()
    };
    let response_payload = if is_error {
        json!({"error": response_value})
    } else {
        json!({"output": response_value})
    };
    let mut response = json!({"name": call.name, "response": response_payload});
    if let Some(wire_id) = call.wire_id {
        response["id"] = json!(wire_id);
    }
    let nested_images = supports_multimodal_function_response(&origin.model);
    if nested_images && !image_parts.is_empty() {
        response["parts"] = Value::Array(image_parts.clone());
    }
    let part = json!({"functionResponse": response});
    if let Some(last) = contents.last_mut().filter(|content| {
        content["role"] == "user"
            && content["parts"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part.get("functionResponse").is_some()))
    }) {
        last["parts"].as_array_mut().expect("checked array").push(part);
    } else {
        contents.push(json!({"role": "user", "parts": [part]}));
    }
    if !nested_images && !image_parts.is_empty() {
        let mut parts = vec![json!({"text": "Tool result image:"})];
        parts.extend(image_parts);
        contents.push(json!({"role": "user", "parts": parts}));
    }
    Ok(())
}

pub(super) fn turn_body(
    origin: &ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    max_output_tokens: Option<u64>,
) -> Result<Value, Error> {
    let mut body = json!({});
    apply_google_thinking(origin, &mut body, thinking)?;
    if let Some(limit) = max_output_tokens {
        body["generationConfig"]["maxOutputTokens"] = json!(limit);
    }

    let mut contents = Vec::new();
    let mut system = Vec::new();
    let mut pending = BTreeMap::new();
    for message in messages {
        let blocks = message.input_content_blocks();
        match message.role.as_str() {
            "tool" => {
                let Some(call) = message
                    .tool_call_id
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                    .and_then(|id| pending.remove(id)) else {
                    continue;
                };
                append_function_result(
                    origin,
                    call,
                    &blocks,
                    message.tool_result_is_error,
                    &mut contents,
                )?;
            }
            "system" | "developer" => {
                for block in &blocks {
                    match block {
                        InputContentBlock::Text(text) => system.push(json!({"text": text})),
                        InputContentBlock::Image(_) => {}
                    }
                }
            }
            "user" => {
                let parts = input_parts(&blocks);
                if !parts.is_empty() {
                    contents.push(json!({"role": "user", "parts": parts}));
                }
            }
            "assistant" | "model" => {
                let mut replayed = false;
                if let Some(content) = &message.provider_content {
                    if let Some((Some(source), parts)) = content.as_google() {
                        if source.matches_exact(&origin.provider, &origin.model, origin.api) {
                            replayed = replay_same_origin(
                                origin,
                                message,
                                parts,
                                &mut contents,
                                &mut pending,
                            );
                        }
                    }
                }
                if !replayed {
                    rebuild_assistant(
                        origin,
                        message,
                        &blocks,
                        &mut contents,
                        &mut pending,
                    );
                }
            }
            _ => {}
        }
    }

    body["contents"] = Value::Array(contents);
    if !system.is_empty() {
        body["systemInstruction"] = json!({"parts": system});
    }
    let mut declarations = Vec::new();
    for tool in tools {
        declarations.push(json!({
            "name": tool.name,
            "description": tool.description,
            "parametersJsonSchema": tool.parameters
        }));
    }
    if !declarations.is_empty() {
        body["tools"] = json!([{"functionDeclarations": declarations}]);
    }
    Ok(body)
}

pub fn google_role(role: &str) -> &'static str {
    match role {
        "assistant" | "model" => "model",
        _ => "user",
    }
}

pub fn contents_from_messages(messages: &[ChatMsg]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| {
            json!({
                "role": google_role(&m.role),
                "parts": [{"text": m.text}]
            })
        })
        .collect()
}

pub fn extract_parts_text(v: &Value) -> Option<String> {
    let mut text = String::new();
    let parts = v["candidates"][0]["content"]["parts"].as_array()?;
    for p in parts {
        if let Some(t) = p["text"].as_str() {
            text.push_str(t);
        }
    }
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

