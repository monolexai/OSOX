use super::aws_eventstream::{self, FrameKind};
use super::aws_profile;
use super::bedrock_cache;
use super::sigv4::{now_unix, sign_post, uri_encode_path};
use crate::budget::BudgetRequest;
use crate::error::Error;
use crate::types::{
    Api, AssistantTurn, ChatMsg, ImageBlock, InputContentBlock, LlmMsg, ProviderContent,
    ProviderOrigin, StreamEvent, ToolCall, ToolSpec,
};
use monolex_auth::{
    AmbientAuthMaterial, AuthHeader, AuthScheme, BedrockAuthMaterial, RequestAuth, SecretString,
};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const EMPTY_TEXT_PLACEHOLDER: &str = "<empty>";
const REDACTED_THINKING_PLACEHOLDER: &str = "[Reasoning redacted]";
const MAX_RESPONSE_ID_BYTES: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BedrockCompat {
    pub reasoning_signatures: bool,
    pub strict_tools: bool,
    pub tool_result_status: bool,
    pub tool_result_images: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BedrockRequestOptions {
    pub origin: ProviderOrigin,
    pub max_output_tokens: Option<u64>,
    pub compat: BedrockCompat,
    pub additional_model_request_fields: Option<Value>,
}

impl BedrockRequestOptions {
    pub fn new(origin: ProviderOrigin) -> Self {
        Self {
            origin,
            max_output_tokens: None,
            compat: BedrockCompat::default(),
            additional_model_request_fields: None,
        }
    }
}

pub struct BedrockAuth {
    provider_id: String,
    material: BedrockAuthKind,
}

enum BedrockAuthKind {
    Bearer {
        authorization: SecretString,
    },
    SigV4 {
        access_key_id: SecretString,
        secret_access_key: SecretString,
        session_token: Option<SecretString>,
        region: Option<String>,
    },
}

impl BedrockAuth {
    pub fn bearer(
        provider_id: impl Into<String>,
        authorization: SecretString,
    ) -> Result<Self, Error> {
        let provider_id = provider_id.into();
        validate_provider_id(&provider_id)?;
        validate_bearer_header(authorization.expose())?;
        Ok(Self {
            provider_id,
            material: BedrockAuthKind::Bearer { authorization },
        })
    }

    pub fn sigv4(
        provider_id: impl Into<String>,
        access_key_id: SecretString,
        secret_access_key: SecretString,
        session_token: Option<SecretString>,
        region: Option<String>,
    ) -> Result<Self, Error> {
        let provider_id = provider_id.into();
        validate_provider_id(&provider_id)?;
        validate_secret(access_key_id.expose(), "AWS access key")?;
        validate_secret(secret_access_key.expose(), "AWS secret key")?;
        if let Some(token) = &session_token {
            validate_secret(token.expose(), "AWS session token")?;
        }
        if let Some(region) = region.as_deref() {
            validate_region(region)?;
        }
        Ok(Self {
            provider_id,
            material: BedrockAuthKind::SigV4 {
                access_key_id,
                secret_access_key,
                session_token,
                region,
            },
        })
    }

    pub fn from_request(request: &RequestAuth) -> Result<Self, Error> {
        if request.refresh_required {
            return Err(Error::Custody(
                "Bedrock authentication requires refresh before use".into(),
            ));
        }
        if request.base_url.is_some() {
            return Err(Error::Custody(
                "Bedrock authentication cannot override the resolved model endpoint".into(),
            ));
        }
        match (&request.scheme, &request.ambient) {
            (AuthScheme::Bearer, None) => {
                if request.headers.len() != 1 {
                    return Err(Error::Custody(
                        "Bedrock bearer authentication has unexpected headers".into(),
                    ));
                }
                let authorization = request
                    .headers
                    .get(&AuthHeader::Authorization)
                    .cloned()
                    .ok_or_else(|| {
                        Error::Custody("Bedrock bearer authorization is missing".into())
                    })?;
                let secret = request.secret.as_ref().ok_or_else(|| {
                    Error::Custody("Bedrock bearer secret is missing".into())
                })?;
                if authorization.expose().strip_prefix("Bearer ") != Some(secret.expose()) {
                    return Err(Error::Custody(
                        "Bedrock bearer header does not match its frozen secret".into(),
                    ));
                }
                Self::bearer(request.provider_id.clone(), authorization)
            }
            (
                AuthScheme::AwsSigV4,
                Some(AmbientAuthMaterial::Bedrock(BedrockAuthMaterial::Environment {
                    access_key_id,
                    secret_access_key,
                    session_token,
                    region,
                })),
            ) => {
                if !request.headers.is_empty() || request.secret.is_some() {
                    return Err(Error::Custody(
                        "Bedrock SigV4 authentication has conflicting secret material".into(),
                    ));
                }
                Self::sigv4(
                    request.provider_id.clone(),
                    access_key_id.clone(),
                    secret_access_key.clone(),
                    session_token.clone(),
                    region.clone(),
                )
            }
            (AuthScheme::AwsSigV4, Some(AmbientAuthMaterial::Bedrock(material))) => {
                let name = match material {
                    BedrockAuthMaterial::DefaultChain { .. } => "default credential chain",
                    BedrockAuthMaterial::Profile { .. } => "profile credential chain",
                    BedrockAuthMaterial::WebIdentity { .. } => "web identity credential chain",
                    BedrockAuthMaterial::ContainerRelative { .. }
                    | BedrockAuthMaterial::ContainerFull { .. } => {
                        "container credential chain"
                    }
                    BedrockAuthMaterial::Environment { .. } => unreachable!("matched above"),
                };
                Err(Error::Custody(format!(
                    "Bedrock {name} requires a resolved credential materializer"
                )))
            }
            _ => Err(Error::Custody(
                "authentication material is not valid for Bedrock".into(),
            )),
        }
    }

    fn require_provider(&self, provider: &str) -> Result<(), Error> {
        if self.provider_id == provider {
            Ok(())
        } else {
            Err(Error::Custody(
                "Bedrock authentication provider does not match the frozen route".into(),
            ))
        }
    }

    fn region(&self) -> Option<&str> {
        match &self.material {
            BedrockAuthKind::Bearer { .. } => None,
            BedrockAuthKind::SigV4 { region, .. } => region.as_deref(),
        }
    }
}

pub fn converse_url(region: &str, model: &str) -> String {
    format!(
        "{}/model/{}/converse",
        standard_base(region),
        encode_model_id(model)
    )
}

pub fn converse_stream_url(region: &str, model: &str) -> String {
    format!(
        "{}/model/{}/converse-stream",
        standard_base(region),
        encode_model_id(model)
    )
}

fn usage_error(message: impl Into<String>) -> Error {
    Error::Usage(message.into())
}

fn model_error(message: impl Into<String>) -> Error {
    Error::Model(crate::ModelMessage::new(message))
}

fn image_block(image: &ImageBlock) -> Result<Value, Error> {
    crate::image::validate(image).map_err(|error| usage_error(error.to_string()))?;
    let format = match image.mime_type.as_str() {
        "image/jpeg" => "jpeg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return Err(usage_error("unsupported image MIME type")),
    };
    Ok(json!({
        "image": {
            "format": format,
            "source": { "bytes": image.data.as_str() },
        }
    }))
}

fn user_content(message: &LlmMsg) -> Result<Vec<Value>, Error> {
    let blocks = message.input_content_blocks();
    let mut content = Vec::new();
    for block in blocks {
        match block {
            InputContentBlock::Text(text) if text.trim().is_empty() => {}
            InputContentBlock::Text(text) => content.push(json!({"text": text.as_str()})),
            InputContentBlock::Image(image) => content.push(image_block(&image)?),
        }
    }
    if content.is_empty() {
        content.push(json!({"text": EMPTY_TEXT_PLACEHOLDER}));
    }
    Ok(content)
}

fn tool_result_content(message: &LlmMsg) -> Result<Vec<Value>, Error> {
    let blocks = message.input_content_blocks();
    let mut content = Vec::new();
    for block in blocks {
        match block {
            InputContentBlock::Text(text) if text.trim().is_empty() => {}
            InputContentBlock::Text(text) => content.push(json!({"text": text.as_str()})),
            InputContentBlock::Image(image) => content.push(image_block(&image)?),
        }
    }
    if content.is_empty() {
        content.push(json!({"text": EMPTY_TEXT_PLACEHOLDER}));
    }
    Ok(content)
}

fn valid_tool_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':')
        })
}

fn valid_tool_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn normalize_tool_id(value: &str) -> Result<String, Error> {
    let mut normalized = String::new();
    normalized
        .try_reserve_exact(value.len().min(64))
        .map_err(|_| Error::Limited("Bedrock tool ID allocation unavailable".into()))?;
    for character in value.chars() {
        if normalized.len() == 64 {
            break;
        }
        normalized.push(if character.is_ascii_alphanumeric()
            || matches!(character, '_' | '-' | '.' | ':')
        {
            character
        } else {
            '_'
        });
    }
    Ok(normalized)
}

#[derive(Default)]
struct ToolIds {
    forward: HashMap<String, String>,
}

impl ToolIds {
    fn remember(&mut self, original: &str, wire: String) -> String {
        self.forward.insert(original.to_owned(), wire.clone());
        wire
    }

    fn resolve(&self, original: &str) -> Option<&str> {
        self.forward
            .get(original)
            .map(String::as_str)
    }
}

fn parsed_tool_calls(message: &LlmMsg) -> Result<Vec<(String, String, Value)>, Error> {
    message
        .tool_calls
        .iter()
        .map(|call| {
            let arguments: Value = serde_json::from_str(call.arguments.as_str())
                .map_err(|_| usage_error("Bedrock assistant tool arguments are invalid JSON"))?;
            let arguments = sanitize_document(&arguments);
            Ok((
                call.id.as_str().to_owned(),
                call.name.as_str().to_owned(),
                arguments,
            ))
        })
        .collect()
}

fn normalized_assistant_content(
    message: &LlmMsg,
    calls: &[(String, String, Value)],
    ids: &mut ToolIds,
) -> Result<Vec<Value>, Error> {
    let mut content = Vec::new();
    if !message.thinking.trim().is_empty() {
        content.push(json!({"text": message.thinking.as_str()}));
    }
    if !message.text.trim().is_empty() {
        content.push(json!({"text": message.text.as_str()}));
    }
    for (id, name, arguments) in calls {
        let wire = ids.remember(id, normalize_tool_id(id)?);
        content.push(json!({
            "toolUse": {"toolUseId": wire, "name": name, "input": arguments}
        }));
    }
    Ok(content)
}

fn sanitize_document(value: &Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(values.iter().map(sanitize_document).collect()),
        Value::Object(values) => {
            let mut sanitized = Map::new();
            for (key, value) in values {
                if !key.is_empty() {
                    sanitized.insert(key.clone(), sanitize_document(value));
                }
            }
            Value::Object(sanitized)
        }
        value => value.clone(),
    }
}

fn canonical_redacted(encoded: &str) -> Result<String, Error> {
    let mut decoded = Vec::new();
    append_base64(&mut decoded, encoded)?;
    encode_base64(&decoded)
}

fn provider_redacted(encoded: &str) -> Result<String, Error> {
    match canonical_redacted(encoded) {
        Ok(encoded) => Ok(encoded),
        Err(Error::Usage(_)) => Err(model_error("invalid Bedrock redacted reasoning")),
        Err(error) => Err(error),
    }
}

fn replay_reasoning(raw: &Value, options: &BedrockRequestOptions) -> Result<Option<Value>, Error> {
    let Some(reasoning) = raw.as_object() else {
        return Ok(None);
    };
    if let Some(reasoning_text) = reasoning.get("reasoningText") {
        let Some(reasoning_text) = reasoning_text.as_object() else {
            return Ok(None);
        };
        let Some(text) = reasoning_text.get("text").and_then(Value::as_str) else {
            return Ok(None);
        };
        let signature = match reasoning_text.get("signature") {
            None => None,
            Some(Value::String(signature)) => Some(signature.as_str()),
            Some(_) => return Ok(None),
        };
        if options.compat.reasoning_signatures {
            return match signature {
                Some(signature) => Ok(Some(json!({
                    "reasoningContent": {
                        "reasoningText": {"text": text, "signature": signature}
                    }
                }))),
                None => Ok(Some(json!({"text": text}))),
            };
        }
        return Ok(Some(json!({
            "reasoningContent": {"reasoningText": {"text": text}}
        })));
    }
    if let Some(encoded) = reasoning.get("redactedContent") {
        let Some(encoded) = encoded.as_str() else {
            return Ok(None);
        };
        return Ok(Some(json!({
            "reasoningContent": {"redactedContent": canonical_redacted(encoded)?}
        })));
    }
    Ok(None)
}

fn retained_assistant_content(
    message: &LlmMsg,
    retained: &ProviderContent,
    calls: &[(String, String, Value)],
    options: &BedrockRequestOptions,
    ids: &mut ToolIds,
) -> Result<Vec<Value>, Error> {
    let Some((source, blocks)) = retained.as_bedrock() else {
        return normalized_assistant_content(message, calls, ids);
    };
    if !source.matches_exact(
        &options.origin.provider,
        &options.origin.model,
        Api::BedrockConverseStream,
    ) {
        return normalized_assistant_content(message, calls, ids);
    }
    let mut content = Vec::new();
    let mut call_index = 0usize;
    for block in blocks {
        let Some(object) = block.as_object() else {
            return normalized_assistant_content(message, calls, ids);
        };
        if let Some(text) = object.get("text") {
            let Some(text) = text.as_str() else {
                return normalized_assistant_content(message, calls, ids);
            };
            content.push(json!({"text": text}));
            continue;
        }
        if let Some(reasoning) = object.get("reasoningContent") {
            let Some(replayed) = replay_reasoning(reasoning, options)? else {
                return normalized_assistant_content(message, calls, ids);
            };
            content.push(replayed);
            continue;
        }
        if let Some(tool) = object.get("toolUse") {
            let Some(tool) = tool.as_object() else {
                return normalized_assistant_content(message, calls, ids);
            };
            let Some(raw_id) = tool.get("toolUseId").and_then(Value::as_str) else {
                return normalized_assistant_content(message, calls, ids);
            };
            let Some(raw_name) = tool.get("name").and_then(Value::as_str) else {
                return normalized_assistant_content(message, calls, ids);
            };
            let Some(raw_input) = tool.get("input") else {
                return normalized_assistant_content(message, calls, ids);
            };
            if tool.get("type").is_some() {
                return Err(usage_error(
                    "Bedrock server tool calls are not owned by the local tool executor",
                ));
            }
            let raw_input = sanitize_document(raw_input);
            let Some((expected_id, ..)) = calls.get(call_index) else {
                return normalized_assistant_content(message, calls, ids);
            };
            call_index += 1;
            ids.remember(expected_id, raw_id.to_owned());
            content.push(json!({
                "toolUse": {
                    "toolUseId": raw_id,
                    "name": raw_name,
                    "input": raw_input,
                }
            }));
        }
    }
    Ok(content)
}

fn assistant_content(
    message: &LlmMsg,
    options: &BedrockRequestOptions,
    ids: &mut ToolIds,
) -> Result<Vec<Value>, Error> {
    let calls = parsed_tool_calls(message)?;
    match &message.provider_content {
        Some(retained) => retained_assistant_content(message, retained, &calls, options, ids),
        None => normalized_assistant_content(message, &calls, ids),
    }
}

fn project_messages(
    messages: &[LlmMsg],
    options: &BedrockRequestOptions,
) -> Result<(Vec<Value>, Vec<Value>), Error> {
    let mut system = Vec::new();
    let mut projected = Vec::new();
    let mut ids = ToolIds::default();
    let mut previous_tool_result = false;
    for message in messages {
        match message.role.as_str() {
            "system" => {
                if !message.text.trim().is_empty() {
                    system.push(json!({"text": message.text.as_str()}));
                }
                previous_tool_result = false;
            }
            "user" => {
                projected.push(json!({
                    "role": "user",
                    "content": user_content(message)?,
                }));
                previous_tool_result = false;
            }
            "assistant" => {
                let content = assistant_content(message, options, &mut ids)?;
                if !content.is_empty() {
                    projected.push(json!({"role": "assistant", "content": content}));
                }
                previous_tool_result = false;
            }
            "tool" | "toolResult" => {
                let Some(wire) = message
                    .tool_call_id
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                    .and_then(|original| ids.resolve(original)) else {
                    continue;
                };
                let mut content = tool_result_content(message)?;
                if message.tool_result_is_error && !options.compat.tool_result_status {
                    content.insert(0, json!({"text":"[Tool result error]"}));
                }
                let mut tool_result = json!({
                    "toolUseId": wire,
                    "content": content,
                });
                if options.compat.tool_result_status {
                    tool_result["status"] = json!(if message.tool_result_is_error {
                        "error"
                    } else {
                        "success"
                    });
                }
                let result = json!({"toolResult": tool_result});
                if previous_tool_result {
                    projected
                        .last_mut()
                        .and_then(|message| message.get_mut("content"))
                        .and_then(Value::as_array_mut)
                        .expect("previous Bedrock tool result owns an array")
                        .push(result);
                } else {
                    projected.push(json!({"role": "user", "content": [result]}));
                }
                previous_tool_result = true;
            }
            _ => {}
        }
    }
    Ok((system, projected))
}

pub fn build_request(
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &BedrockRequestOptions,
) -> Result<Value, Error> {
    let (system, messages) = project_messages(messages, options)?;
    let mut body = json!({"messages": messages});
    if !system.is_empty() {
        body["system"] = Value::Array(system);
    }
    if let Some(maximum) = options.max_output_tokens {
        body["inferenceConfig"] = json!({"maxTokens": maximum});
    }
    let mut definitions = Vec::new();
    for tool in tools {
        let mut specification = json!({
            "name": tool.name,
            "inputSchema": {"json": tool.parameters},
        });
        if !tool.description.is_empty() {
            specification["description"] = json!(tool.description);
        }
        if options.compat.strict_tools {
            specification["strict"] = json!(true);
        }
        definitions.push(json!({"toolSpec": specification}));
    }
    if !definitions.is_empty() {
        body["toolConfig"] = json!({"tools": definitions});
    }
    if let Some(fields) = &options.additional_model_request_fields {
        if !fields.as_object().is_some_and(|fields| fields.is_empty()) {
            body["additionalModelRequestFields"] = fields.clone();
        }
    }
    bedrock_cache::mark(&mut body, &options.origin.model);
    Ok(body)
}

fn provider_error(value: &Value, fallback: &str) -> Option<Error> {
    crate::errors::from_in_band(value, fallback).map(Error::Model)
}

fn normalized_stop_reason(raw: &str) -> Result<&'static str, Error> {
    match raw {
        "end_turn" | "stop_sequence" => Ok("stop"),
        "max_tokens" | "model_context_window_exceeded" => Ok("length"),
        "tool_use" => Ok("toolUse"),
        "guardrail_intervened" | "content_filtered" => {
            Err(Error::Deny("Bedrock response blocked".into()))
        }
        _ => Ok("stop"),
    }
}

fn parse_reasoning_output(raw: &Value) -> Result<Option<(Value, String)>, Error> {
    let reasoning = raw
        .as_object()
        .ok_or_else(|| model_error("invalid Bedrock reasoning block"))?;
    if let Some(reasoning_text) = reasoning.get("reasoningText") {
        let reasoning_text = reasoning_text
            .as_object()
            .ok_or_else(|| model_error("invalid Bedrock reasoning text"))?;
        let text = reasoning_text
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| model_error("empty Bedrock reasoning text"))?;
        let signature = match reasoning_text.get("signature") {
            None => None,
            Some(Value::String(signature)) => Some(signature.as_str()),
            Some(_) => return Err(model_error("invalid Bedrock reasoning signature")),
        };
        let retained = match signature {
            Some(signature) => json!({
                "reasoningContent": {
                    "reasoningText": {"text": text, "signature": signature}
                }
            }),
            None => json!({
                "reasoningContent": {"reasoningText": {"text": text}}
            }),
        };
        return Ok(Some((retained, text.to_owned())));
    }
    if let Some(redacted) = reasoning.get("redactedContent") {
        let redacted = redacted
            .as_str()
            .ok_or_else(|| model_error("invalid Bedrock redacted reasoning"))?;
        let retained = json!({
            "reasoningContent": {"redactedContent": provider_redacted(redacted)?}
        });
        return Ok(Some((retained, REDACTED_THINKING_PLACEHOLDER.into())));
    }
    Ok(None)
}

fn parse_tool_output(raw: &Value) -> Result<(Value, ToolCall), Error> {
    let tool = raw
        .as_object()
        .ok_or_else(|| model_error("invalid Bedrock tool call"))?;
    let id = tool
        .get("toolUseId")
        .and_then(Value::as_str)
        .filter(|id| valid_tool_id(id))
        .ok_or_else(|| model_error("invalid Bedrock tool call ID"))?;
    let name = tool
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| valid_tool_name(name))
        .ok_or_else(|| model_error("invalid Bedrock tool call name"))?;
    let arguments = tool
        .get("input")
        .filter(|input| input.is_object())
        .ok_or_else(|| model_error("Bedrock tool arguments must be an object"))?;
    if tool.get("type").is_some() {
        return Err(model_error(
            "Bedrock server tool calls are not owned by the local tool executor",
        ));
    }
    let arguments = sanitize_document(arguments);
    let retained = json!({
        "toolUse": {"toolUseId": id, "name": name, "input": arguments}
    });
    Ok((
        retained,
        ToolCall {
            id: id.to_owned(),
            name: name.to_owned(),
            arguments: arguments.to_string(),
        },
    ))
}

fn turn_from_blocks(
    blocks: Vec<Value>,
    raw_reason: &str,
    raw_usage: Value,
    response_id: Option<String>,
    options: &BedrockRequestOptions,
) -> Result<AssistantTurn, Error> {
    let reason = normalized_stop_reason(raw_reason)?;
    crate::validate_bedrock(&options.origin, &blocks)
        .map_err(|error| Error::Limited(format!("Bedrock provider content: {error}")))?;
    let mut text = crate::budget::Text::new();
    let mut thinking = crate::budget::Text::new();
    let mut tool_calls = Vec::new();
    let mut tool_ids = HashSet::new();
    let mut retained = Vec::new();
    for block in blocks {
        let object = block
            .as_object()
            .ok_or_else(|| model_error("invalid Bedrock content block"))?;
        if let Some(value) = object.get("text") {
            let value = value
                .as_str()
                .ok_or_else(|| model_error("invalid Bedrock text block"))?;
            text.push_str(value)?;
            retained.push(json!({"text": value}));
            continue;
        }
        if let Some(value) = object.get("reasoningContent") {
            if let Some((kept, visible)) = parse_reasoning_output(value)? {
                thinking.push_str(&visible)?;
                retained.push(kept);
            }
            continue;
        }
        if let Some(value) = object.get("toolUse") {
            let (kept, call) = parse_tool_output(value)?;
            if !tool_ids.insert(call.id.clone()) {
                return Err(model_error("duplicate Bedrock tool call ID"));
            }
            retained.push(kept);
            tool_calls.push(call);
        }
    }
    if (reason == "toolUse") != !tool_calls.is_empty() {
        return Err(model_error(
            "Bedrock stop reason conflicts with tool calls",
        ));
    }
    if !raw_usage.is_null() && !raw_usage.is_object() {
        return Err(model_error("invalid Bedrock usage object"));
    }
    let usage = if raw_usage.is_null() {
        None
    } else {
        crate::usage::Usage::bedrock(&raw_usage)?
    };
    let provider_usage = crate::usage::provider_usage(&raw_usage);
    let provider_content = ProviderContent::bedrock(options.origin.clone(), retained)
        .map_err(|error| Error::Limited(format!("Bedrock provider content: {error}")))?;
    Ok(AssistantTurn {
        cache_routing: None,
        provider_content: Some(Arc::new(provider_content)),
        text: text.into_string()?,
        tool_calls,
        thinking: thinking.into_string()?,
        stop_reason: reason.into(),
        usage,
        response_id,
        response_model: Some(options.origin.model.clone()),
        service_tier: None,
        raw_stop_reason: Some(raw_reason.to_owned()),
        provider_usage,
    })
}

pub fn response_turn_with_options(
    value: &Value,
    response_id: Option<String>,
    options: &BedrockRequestOptions,
) -> Result<AssistantTurn, Error> {
    if let Some(error) = provider_error(value, "Bedrock provider response error") {
        return Err(error);
    }
    if value.pointer("/output/message/role").and_then(Value::as_str) != Some("assistant") {
        return Err(model_error("invalid Bedrock response role"));
    }
    let raw_reason = value
        .get("stopReason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let blocks = value
        .pointer("/output/message/content")
        .and_then(Value::as_array)
        .ok_or_else(|| model_error("Bedrock content must be an array"))?;
    crate::validate_bedrock(&options.origin, blocks)
        .map_err(|error| Error::Limited(format!("Bedrock provider content: {error}")))?;
    let blocks = blocks.clone();
    let usage = value.get("usage").cloned().unwrap_or(Value::Null);
    turn_from_blocks(blocks, raw_reason, usage, response_id, options)
}

#[derive(Clone, Copy)]
enum ReasoningMode {
    Text,
    Redacted,
}

struct OpenReasoning {
    text: crate::budget::Text,
    signature: crate::budget::Text,
    redacted: Vec<u8>,
    mode: Option<ReasoningMode>,
    placeholder_emitted: bool,
}

enum OpenKind {
    Text(crate::budget::Text),
    Reasoning(OpenReasoning),
    Tool {
        id: String,
        name: String,
        partial: crate::budget::Text,
    },
}

struct OpenBlock {
    index: u64,
    kind: OpenKind,
}

fn stream_index(value: &Value) -> Result<u64, Error> {
    value
        .get("contentBlockIndex")
        .and_then(Value::as_u64)
        .ok_or_else(|| model_error("invalid Bedrock content block index"))
}

fn open_tool(value: &Value, next_index: u64) -> Result<OpenBlock, Error> {
    let index = stream_index(value)?;
    if index != next_index {
        return Err(model_error("out-of-order Bedrock content block"));
    }
    let start = value
        .get("start")
        .and_then(Value::as_object)
        .and_then(|object| object.get("toolUse"))
        .and_then(Value::as_object)
        .ok_or_else(|| model_error("invalid Bedrock content block start"))?;
    let id = start
        .get("toolUseId")
        .and_then(Value::as_str)
        .filter(|id| valid_tool_id(id))
        .ok_or_else(|| model_error("invalid Bedrock tool call ID"))?;
    let name = start
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| valid_tool_name(name))
        .ok_or_else(|| model_error("invalid Bedrock tool call name"))?;
    if start.get("type").is_some() {
        return Err(model_error(
            "Bedrock server tool calls are not owned by the local tool executor",
        ));
    }
    Ok(OpenBlock {
        index,
        kind: OpenKind::Tool {
            id: id.to_owned(),
            name: name.to_owned(),
            partial: crate::budget::Text::growing(),
        },
    })
}

fn empty_reasoning() -> OpenReasoning {
    OpenReasoning {
        text: crate::budget::Text::new(),
        signature: crate::budget::Text::new(),
        redacted: Vec::new(),
        mode: None,
        placeholder_emitted: false,
    }
}

fn emit(
    abort: Option<&AtomicBool>,
    on: &mut impl FnMut(&StreamEvent),
    event: StreamEvent,
) -> Result<(), Error> {
    crate::check_abort(abort)?;
    on(&event);
    crate::check_abort(abort)
}

fn emit_done(
    abort: Option<&AtomicBool>,
    on: &mut impl FnMut(&StreamEvent),
    event: StreamEvent,
) -> Result<(), Error> {
    crate::check_abort(abort)?;
    on(&event);
    Ok(())
}

fn apply_delta(
    value: &Value,
    next_index: u64,
    open: &mut Option<OpenBlock>,
    abort: Option<&AtomicBool>,
    on: &mut impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let index = stream_index(value)?;
    if index != open.as_ref().map_or(next_index, |block| block.index) {
        return Err(model_error("out-of-order Bedrock content block delta"));
    }
    let delta = value
        .get("delta")
        .and_then(Value::as_object)
        .filter(|object| object.len() == 1)
        .ok_or_else(|| model_error("invalid Bedrock content block delta"))?;
    if open.is_none() {
        let kind = if delta.contains_key("text") {
            OpenKind::Text(crate::budget::Text::new())
        } else if delta.contains_key("reasoningContent") {
            OpenKind::Reasoning(empty_reasoning())
        } else {
            return Err(model_error("Bedrock tool delta has no block start"));
        };
        *open = Some(OpenBlock { index, kind });
    }
    let block = open.as_mut().expect("opened above");
    match (&mut block.kind, delta.iter().next().expect("one delta")) {
        (OpenKind::Text(text), (kind, value)) if kind == "text" => {
            let value = value
                .as_str()
                .ok_or_else(|| model_error("invalid Bedrock text delta"))?;
            text.push_str(value)?;
            if !value.is_empty() {
                emit(abort, on, StreamEvent::TextDelta(value.to_owned()))?;
            }
        }
        (OpenKind::Tool { id, partial, .. }, (kind, value)) if kind == "toolUse" => {
            let input = value
                .as_object()
                .and_then(|object| object.get("input"))
                .and_then(Value::as_str)
                .ok_or_else(|| model_error("invalid Bedrock tool input delta"))?;
            partial.push_str(input)?;
            if !input.is_empty() {
                emit(
                    abort,
                    on,
                    StreamEvent::ToolcallDelta {
                        id: id.clone(),
                        delta: input.to_owned(),
                    },
                )?;
            }
        }
        (OpenKind::Reasoning(reasoning), (kind, value)) if kind == "reasoningContent" => {
            let content = value
                .as_object()
                .filter(|object| object.len() == 1)
                .ok_or_else(|| model_error("invalid Bedrock reasoning delta"))?;
            let (field, value) = content.iter().next().expect("one reasoning delta");
            match field.as_str() {
                "text" => {
                    if matches!(reasoning.mode, Some(ReasoningMode::Redacted)) {
                        return Err(model_error(
                            "Bedrock reasoning mixes text and redacted content",
                        ));
                    }
                    reasoning.mode = Some(ReasoningMode::Text);
                    let value = value
                        .as_str()
                        .ok_or_else(|| model_error("invalid Bedrock reasoning text delta"))?;
                    reasoning.text.push_str(value)?;
                    if !value.is_empty() {
                        emit(abort, on, StreamEvent::ThinkingDelta(value.to_owned()))?;
                    }
                }
                "signature" => {
                    if matches!(reasoning.mode, Some(ReasoningMode::Redacted)) {
                        return Err(model_error(
                            "Bedrock reasoning mixes signature and redacted content",
                        ));
                    }
                    reasoning.mode = Some(ReasoningMode::Text);
                    let value = value
                        .as_str()
                        .ok_or_else(|| model_error("invalid Bedrock signature delta"))?;
                    reasoning.signature.push_str(value)?;
                }
                "redactedContent" => {
                    if matches!(reasoning.mode, Some(ReasoningMode::Text)) {
                        return Err(model_error(
                            "Bedrock reasoning mixes redacted and signed content",
                        ));
                    }
                    reasoning.mode = Some(ReasoningMode::Redacted);
                    let value = value
                        .as_str()
                        .ok_or_else(|| model_error("invalid Bedrock redacted delta"))?;
                    let before = reasoning.redacted.len();
                    if let Err(error) = append_base64(&mut reasoning.redacted, value) {
                        return Err(match error {
                            Error::Usage(_) => model_error("invalid Bedrock redacted delta"),
                            error => error,
                        });
                    }
                    if reasoning.redacted.len() > before && !reasoning.placeholder_emitted {
                        reasoning.placeholder_emitted = true;
                        emit(
                            abort,
                            on,
                            StreamEvent::ThinkingDelta(REDACTED_THINKING_PLACEHOLDER.into()),
                        )?;
                    }
                }
                _ => {}
            }
        }
        _ => return Err(model_error("Bedrock delta does not match its open block")),
    }
    Ok(())
}

fn finish_open(block: OpenBlock) -> Result<Option<Value>, Error> {
    match block.kind {
        OpenKind::Text(text) => Ok(Some(json!({"text": text.into_string()?}))),
        OpenKind::Tool {
            id,
            name,
            partial,
        } => {
            let raw = partial.as_str();
            let arguments: Value =
                serde_json::from_str(if raw.trim().is_empty() { "{}" } else { raw })
                    .map_err(|_| model_error("invalid Bedrock tool input JSON"))?;
            if !arguments.is_object() {
                return Err(model_error("Bedrock tool arguments must be an object"));
            }
            let arguments = sanitize_document(&arguments);
            Ok(Some(json!({
                "toolUse": {"toolUseId": id, "name": name, "input": arguments}
            })))
        }
        OpenKind::Reasoning(reasoning) => match reasoning.mode {
            Some(ReasoningMode::Text) => {
                let text = reasoning.text.into_string()?;
                let signature = reasoning.signature.into_string()?;
                if signature.is_empty() {
                    Ok(Some(json!({
                        "reasoningContent": {"reasoningText": {"text": text}}
                    })))
                } else {
                    Ok(Some(json!({
                        "reasoningContent": {
                            "reasoningText": {"text": text, "signature": signature}
                        }
                    })))
                }
            }
            Some(ReasoningMode::Redacted) => {
                Ok(Some(json!({
                    "reasoningContent": {
                        "redactedContent": encode_base64(&reasoning.redacted)?
                    }
                })))
            }
            None => Ok(None),
        },
    }
}

fn classified_stream_failure(
    kind: &str,
    header_message: Option<&str>,
    payload: &[u8],
) -> crate::ModelMessage {
    let payload = String::from_utf8_lossy(payload);
    let detail = match header_message {
        Some(message) => format!("type={kind}\nmessage={message}\npayload={payload}"),
        None => format!("type={kind}\npayload={payload}"),
    };
    crate::errors::from_payload(&detail, "Bedrock provider stream error")
}

pub fn fold_turn_stream<P: AsRef<[u8]>>(
    events: impl IntoIterator<Item = Result<aws_eventstream::Event<P>, Error>>,
    response_id: Option<String>,
    options: &BedrockRequestOptions,
    abort: Option<&AtomicBool>,
    mut on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    emit(abort, &mut on, StreamEvent::Start)?;
    let mut started = false;
    let mut raw_reason = None::<String>;
    let mut raw_usage = Value::Null;
    let mut metadata = false;
    let mut next_index = 0u64;
    let mut open = None::<OpenBlock>;
    let mut blocks = Vec::new();
    for event in events {
        crate::check_abort(abort)?;
        let event = event?;
        match &event.kind {
            FrameKind::Exception(name) => {
                let message = classified_stream_failure(name, None, event.payload.as_ref());
                emit(abort, &mut on, StreamEvent::Error(message.to_string()))?;
                return Err(Error::Model(message));
            }
            FrameKind::Error(metadata) => {
                let message = classified_stream_failure(
                    metadata.code(),
                    Some(metadata.message()),
                    event.payload.as_ref(),
                );
                emit(abort, &mut on, StreamEvent::Error(message.to_string()))?;
                return Err(Error::Model(message));
            }
            FrameKind::Other => {}
            FrameKind::Event(kind) => {
                let value: Value = serde_json::from_slice(event.payload.as_ref())
                    .map_err(|_| model_error("invalid Bedrock event payload"))?;
                if !value.is_object() {
                    return Err(model_error("invalid Bedrock event payload"));
                }
                match kind.as_str() {
                    "messageStart"
                        if !started && raw_reason.is_none() && !metadata && open.is_none() =>
                    {
                        if value.get("role").and_then(Value::as_str) != Some("assistant") {
                            return Err(model_error("invalid Bedrock message start role"));
                        }
                        started = true;
                    }
                    "contentBlockStart"
                        if started && raw_reason.is_none() && !metadata && open.is_none() =>
                    {
                        let block = open_tool(&value, next_index)?;
                        if let OpenKind::Tool { id, name, .. } = &block.kind {
                            emit(
                                abort,
                                &mut on,
                                StreamEvent::ToolcallStart {
                                    id: id.clone(),
                                    name: name.clone(),
                                },
                            )?;
                        }
                        open = Some(block);
                    }
                    "contentBlockDelta" if started && raw_reason.is_none() && !metadata => {
                        apply_delta(
                            &value,
                            next_index,
                            &mut open,
                            abort,
                            &mut on,
                        )?;
                    }
                    "contentBlockStop"
                        if started && raw_reason.is_none() && !metadata && open.is_some() =>
                    {
                        let index = stream_index(&value)?;
                        let block = open.take().expect("guarded open block");
                        if index != block.index || index != next_index {
                            return Err(model_error("out-of-order Bedrock content block stop"));
                        }
                        blocks.extend(finish_open(block)?);
                        next_index = next_index
                            .checked_add(1)
                            .ok_or_else(|| model_error("Bedrock content block index overflow"))?;
                    }
                    "messageStop" if started && raw_reason.is_none() && !metadata => {
                        if let Some(block) = open.take() {
                            if block.index != next_index {
                                return Err(model_error("out-of-order Bedrock content block"));
                            }
                            blocks.extend(finish_open(block)?);
                            next_index = next_index.checked_add(1).ok_or_else(|| {
                                model_error("Bedrock content block index overflow")
                            })?;
                        }
                        let reason = value
                            .get("stopReason")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        normalized_stop_reason(reason)?;
                        raw_reason = Some(reason.to_owned());
                    }
                    "metadata" if started && raw_reason.is_some() && !metadata => {
                        raw_usage = value.get("usage").cloned().unwrap_or(Value::Null);
                        metadata = true;
                    }
                    _ => return Err(model_error("invalid Bedrock stream lifecycle")),
                }
            }
        }
        crate::check_abort(abort)?;
    }
    crate::check_abort(abort)?;
    let raw_reason = raw_reason
        .as_deref()
        .ok_or_else(|| model_error("Bedrock stream ended before messageStop"))?;
    let turn = turn_from_blocks(blocks, raw_reason, raw_usage, response_id, options)?;
    emit_done(
        abort,
        &mut on,
        StreamEvent::Done {
            reason: turn.stop_reason.clone(),
            text: turn.text.clone(),
            thinking: turn.thinking.clone(),
            usage: turn.usage,
        },
    )?;
    Ok(turn)
}

struct Route {
    url: String,
    path: String,
    host: String,
    region: String,
}

fn request_route(
    base: &str,
    model: &str,
    auth_region: Option<&str>,
    stream: bool,
) -> Result<Route, Error> {
    let normalized_base = validate_base(base)?;
    let endpoint_region = standard_endpoint_region(&normalized_base);
    let region = arn_region(model)
        .or_else(|| auth_region.map(ToOwned::to_owned))
        .or(endpoint_region)
        .unwrap_or_else(|| "us-east-1".into());
    validate_region(&region)?;
    let base = if normalized_base.is_empty() {
        standard_base(&region)
    } else if standard_endpoint_region(&normalized_base).is_some() {
        standard_base_like(&normalized_base, &region)
    } else {
        normalized_base
    };
    let suffix = if stream { "converse-stream" } else { "converse" };
    let operation_path = format!("/model/{}/{suffix}", encode_model_id(model));
    let url = format!("{base}{operation_path}");
    let path = path_from_url(&url)?;
    let host = host_from_base(&base)?;
    Ok(Route {
        url,
        path,
        host,
        region,
    })
}

fn signed_request(
    route: &Route,
    auth: &BedrockAuth,
    raw: &[u8],
    stream: bool,
) -> Result<ureq::Request, Error> {
    let agent = crate::request_settings::agent_builder().build();
    let mut request = agent
        .post(&route.url)
        .set("Content-Type", "application/json");
    if stream {
        request = request.set("Accept", "application/vnd.amazon.eventstream");
    }
    match &auth.material {
        BedrockAuthKind::Bearer { authorization } => {
            request = request.set("Authorization", authorization.expose());
        }
        BedrockAuthKind::SigV4 {
            access_key_id,
            secret_access_key,
            session_token,
            ..
        } => {
            let signed = sign_post(
                &route.host,
                &route.path,
                &route.region,
                "bedrock",
                access_key_id.expose(),
                secret_access_key.expose(),
                session_token.as_ref().map(SecretString::expose),
                raw,
                now_unix(),
            )
            .map_err(|_| model_error("could not sign Bedrock request"))?;
            request = request
                .set("X-Amz-Date", &signed.amz_date)
                .set("Authorization", &signed.authorization);
            if let Some(token) = session_token {
                request = request.set("X-Amz-Security-Token", token.expose());
            }
        }
    }
    Ok(request)
}

fn send_turn(
    base: &str,
    auth: &BedrockAuth,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &BedrockRequestOptions,
    stream: bool,
    abort: Option<&AtomicBool>,
) -> Result<ureq::Response, Error> {
    crate::check_abort(abort)?;
    let mut body = build_request(messages, tools, options)?;
    let provider = &options.origin.provider;
    auth.require_provider(provider)?;
    let mut route = None;
    loop {
        crate::check_abort(abort)?;
        let send_auth = crate::sync_auth::resolve_bedrock_for_send(provider)?;
        let refreshed = send_auth.as_ref().map(|send_auth| BedrockAuth::from_request(&send_auth.auth)).transpose()?;
        let signing_auth = refreshed.as_ref().unwrap_or(auth);
        let target = match &mut route {
            Some(target) => target,
            slot @ None => {
                let initial = request_route(base, &options.origin.model, signing_auth.region(), stream)?;
                bedrock_cache::apply_observed(&mut body, &initial.url);
                slot.insert(initial)
            }
        };
        let raw = crate::budget::encode_provider_request(&body)?;
        let request = signed_request(target, signing_auth, &raw, stream)?;
        let response = match send_auth {
            Some(send_auth) => crate::budget::send_bytes_with_admission(request, &raw, || send_auth.admit()),
            None => request.send_budgeted_bytes(&raw),
        };
        match response {
            Err(error) if bedrock_cache::recover(&mut body, &target.url, &error) => continue,
            result => return result,
        }
    }
}

fn response_request_id(response: &ureq::Response) -> Option<String> {
    ["x-amzn-requestid", "x-amz-request-id"]
        .into_iter()
        .find_map(|name| response.header(name))
        .and_then(|value| {
            let value = value.trim();
            (!value.is_empty()
                && value.len() <= MAX_RESPONSE_ID_BYTES
                && !value.bytes().any(|byte| byte.is_ascii_control()))
            .then(|| value.to_owned())
        })
}

pub fn complete_llm_turn(
    base: &str,
    auth: &BedrockAuth,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &BedrockRequestOptions,
    abort: Option<&AtomicBool>,
) -> Result<AssistantTurn, Error> {
    let response = send_turn(base, auth, messages, tools, options, false, abort)?;
    crate::check_abort(abort)?;
    let response_id = response_request_id(&response);
    let value: Value = crate::budget::read_json(response)?;
    crate::check_abort(abort)?;
    response_turn_with_options(&value, response_id, options)
}

pub fn stream_turn(
    base: &str,
    auth: &BedrockAuth,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &BedrockRequestOptions,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    let response = send_turn(base, auth, messages, tools, options, true, abort)?;
    crate::check_abort(abort)?;
    let response_id = response_request_id(&response);
    let events = aws_eventstream::provider_events_with_abort(response.into_reader(), || {
        crate::check_abort(abort)
    });
    fold_turn_stream(events, response_id, options, abort, on)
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

fn legacy_options(model: &str) -> BedrockRequestOptions {
    let origin = ProviderOrigin::new(
        "amazon-bedrock",
        model,
        Api::BedrockConverseStream,
    );
    BedrockRequestOptions::new(origin)
}

fn legacy_auth(bearer: &str) -> Result<BedrockAuth, Error> {
    if let Some(token) = real_bearer(bearer)
        .or_else(|| env_nonempty("AWS_BEARER_TOKEN_BEDROCK"))
    {
        return BedrockAuth::bearer(
            "amazon-bedrock",
            SecretString::new(format!("Bearer {token}")),
        );
    }
    let keys = aws_profile::keys_from_env_or_profile()?;
    BedrockAuth::sigv4(
        "amazon-bedrock",
        SecretString::new(keys.access),
        SecretString::new(keys.secret),
        keys.token.map(SecretString::new),
        keys.region,
    )
}

pub fn complete(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    let turn = complete_turn(base, bearer, model, messages)?;
    if turn.stop_reason != "stop" || turn.text.is_empty() {
        return Err(Error::Limited(
            "Bedrock text response did not complete".into(),
        ));
    }
    Ok(turn.text)
}

pub fn complete_turn(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<AssistantTurn, Error> {
    let auth = legacy_auth(bearer)?;
    let options = legacy_options(model);
    complete_llm_turn(base, &auth, &chats(messages), &[], &options, None)
}

pub fn stream(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let auth = legacy_auth(bearer)?;
    let options = legacy_options(model);
    stream_turn(base, &auth, &chats(messages), &[], &options, None, on).map(|_| ())
}

fn encode_model_id(model: &str) -> String {
    uri_encode_path(model).replace('/', "%2F")
}

fn standard_base(region: &str) -> String {
    let suffix = if region.starts_with("cn-") {
        "amazonaws.com.cn"
    } else {
        "amazonaws.com"
    };
    format!("https://bedrock-runtime.{region}.{suffix}")
}

fn standard_base_like(base: &str, region: &str) -> String {
    let fips = host_from_base(base)
        .ok()
        .is_some_and(|host| host.to_ascii_lowercase().starts_with("bedrock-runtime-fips."));
    let suffix = if region.starts_with("cn-") {
        "amazonaws.com.cn"
    } else {
        "amazonaws.com"
    };
    if fips {
        format!("https://bedrock-runtime-fips.{region}.{suffix}")
    } else {
        format!("https://bedrock-runtime.{region}.{suffix}")
    }
}

fn validate_region(region: &str) -> Result<(), Error> {
    if region.is_empty()
        || region.len() > 32
        || !region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(usage_error("invalid Bedrock AWS region"));
    }
    Ok(())
}

fn validate_base(base: &str) -> Result<String, Error> {
    if base.is_empty() {
        return Ok(String::new());
    }
    let base = base.trim_end_matches('/');
    let (remainder, insecure) = if let Some(remainder) = base.strip_prefix("https://") {
        (remainder, false)
    } else if let Some(remainder) = base.strip_prefix("http://") {
        (remainder, true)
    } else {
        return Err(usage_error("Bedrock base URL must be HTTP(S)"));
    };
    let authority = remainder.split('/').next().unwrap_or_default();
    if authority.is_empty()
        || authority.contains('@')
        || base.contains('?')
        || base.contains('#')
        || base.bytes().any(|byte| byte.is_ascii_control() || byte == b' ')
    {
        return Err(usage_error("invalid Bedrock base URL"));
    }
    if insecure && !is_loopback_authority(authority) {
        return Err(usage_error(
            "unencrypted Bedrock endpoints are restricted to loopback",
        ));
    }
    Ok(base.to_owned())
}

fn is_loopback_authority(authority: &str) -> bool {
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(end) = bracketed.find(']') else {
            return false;
        };
        let suffix = &bracketed[end + 1..];
        if !suffix.is_empty()
            && !(suffix.starts_with(':')
                && !suffix[1..].is_empty()
                && suffix[1..].bytes().all(|byte| byte.is_ascii_digit()))
        {
            return false;
        }
        &bracketed[..end]
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
        host
    } else {
        authority
    };
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn host_from_base(base: &str) -> Result<String, Error> {
    let remainder = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))
        .ok_or_else(|| usage_error("Bedrock base URL must be HTTP(S)"))?;
    let host = remainder.split('/').next().unwrap_or_default();
    if host.is_empty() {
        Err(usage_error("Bedrock base URL has no host"))
    } else {
        Ok(host.to_owned())
    }
}

fn path_from_url(url: &str) -> Result<String, Error> {
    let remainder = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| usage_error("Bedrock URL must be HTTP(S)"))?;
    let path = remainder
        .find('/')
        .map(|index| &remainder[index..])
        .unwrap_or("/");
    Ok(path.to_owned())
}

fn standard_endpoint_region(base: &str) -> Option<String> {
    let host = host_from_base(base).ok()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    let middle = host
        .strip_suffix(".amazonaws.com.cn")
        .or_else(|| host.strip_suffix(".amazonaws.com"))?;
    middle
        .strip_prefix("bedrock-runtime.")
        .or_else(|| middle.strip_prefix("bedrock-runtime-fips."))
        .filter(|region| !region.is_empty())
        .map(ToOwned::to_owned)
}

fn arn_region(model: &str) -> Option<String> {
    let rest = model.strip_prefix("arn:")?;
    let mut parts = rest.split(':');
    let _partition = parts.next()?;
    if parts.next()? != "bedrock" {
        return None;
    }
    parts
        .next()
        .filter(|region| !region.is_empty())
        .map(ToOwned::to_owned)
}

fn validate_bearer_header(value: &str) -> Result<(), Error> {
    let token = value
        .strip_prefix("Bearer ")
        .filter(|token| !token.is_empty() && token.trim() == *token)
        .ok_or_else(|| Error::Custody("invalid Bedrock bearer authorization".into()))?;
    validate_secret(token, "Bedrock bearer token")
}

fn validate_provider_id(value: &str) -> Result<(), Error> {
    if value.is_empty()
        || value.trim() != value
        || value.bytes().any(|byte| byte.is_ascii_control())
    {
        Err(Error::Custody("invalid Bedrock auth provider ID".into()))
    } else {
        Ok(())
    }
}

fn validate_secret(value: &str, label: &str) -> Result<(), Error> {
    if value.is_empty()
        || value.trim() != value
        || value.bytes().any(|byte| byte.is_ascii_control())
    {
        Err(Error::Custody(format!("invalid {label}")))
    } else {
        Ok(())
    }
}

fn real_bearer(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || (value.starts_with('<') && value.ends_with('>')) {
        None
    } else {
        Some(value.to_owned())
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn append_base64(output: &mut Vec<u8>, encoded: &str) -> Result<(), Error> {
    if encoded.is_empty() {
        return Ok(());
    }
    let bytes = encoded.as_bytes();
    if bytes.len() % 4 != 0 {
        return Err(usage_error("invalid Bedrock redacted base64 length"));
    }
    let padding = bytes.iter().rev().take_while(|byte| **byte == b'=').count();
    if padding > 2 || bytes[..bytes.len() - padding].contains(&b'=') {
        return Err(usage_error("invalid Bedrock redacted base64 padding"));
    }
    let decoded_len = bytes
        .len()
        .checked_div(4)
        .and_then(|groups| groups.checked_mul(3))
        .and_then(|length| length.checked_sub(padding))
        .ok_or_else(|| usage_error("Bedrock redacted base64 length overflow"))?;
    let next = output
        .len()
        .checked_add(decoded_len)
        .filter(|length| *length <= crate::BEDROCK_PROVIDER_CONTENT_MAX_BYTES)
        .ok_or_else(|| Error::Limited("Bedrock redacted reasoning byte limit".into()))?;
    output
        .try_reserve_exact(next - output.len())
        .map_err(|_| Error::Limited("Bedrock redacted reasoning allocation unavailable".into()))?;
    for group in bytes.chunks_exact(4) {
        let a = base64_value(group[0])
            .ok_or_else(|| usage_error("invalid Bedrock redacted base64"))?;
        let b = base64_value(group[1])
            .ok_or_else(|| usage_error("invalid Bedrock redacted base64"))?;
        output.push((a << 2) | (b >> 4));
        if group[2] == b'=' {
            continue;
        }
        let c = base64_value(group[2])
            .ok_or_else(|| usage_error("invalid Bedrock redacted base64"))?;
        output.push((b << 4) | (c >> 2));
        if group[3] == b'=' {
            continue;
        }
        let d = base64_value(group[3])
            .ok_or_else(|| usage_error("invalid Bedrock redacted base64"))?;
        output.push((c << 6) | d);
    }
    Ok(())
}

fn encode_base64(bytes: &[u8]) -> Result<String, Error> {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let length = bytes
        .len()
        .checked_add(2)
        .and_then(|length| length.checked_div(3))
        .and_then(|groups| groups.checked_mul(4))
        .ok_or_else(|| Error::Limited("Bedrock redacted base64 length overflow".into()))?;
    let mut output = String::new();
    output
        .try_reserve_exact(length)
        .map_err(|_| Error::Limited("Bedrock redacted base64 allocation unavailable".into()))?;
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied();
        let c = chunk.get(2).copied();
        output.push(TABLE[(a >> 2) as usize] as char);
        output.push(TABLE[((a & 0x03) << 4 | b.unwrap_or(0) >> 4) as usize] as char);
        match b {
            Some(b) => output.push(
                TABLE[((b & 0x0f) << 2 | c.unwrap_or(0) >> 6) as usize] as char,
            ),
            None => output.push('='),
        }
        match c {
            Some(c) => output.push(TABLE[(c & 0x3f) as usize] as char),
            None => output.push('='),
        }
    }
    Ok(output)
}

