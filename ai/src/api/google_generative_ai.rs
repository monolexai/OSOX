use crate::budget::BudgetRequest;
use crate::error::Error;
use crate::types::{
    Api, AssistantTurn, ChatMsg, LlmMsg, ProviderOrigin, StreamEvent, ToolCall, ToolSpec,
};
use monolex_auth::{AuthHeader, AuthScheme, RequestAuth};
use serde_json::Value;
use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const STREAM_READ_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn json_agent() -> ureq::Agent {
    let builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_write(Duration::from_secs(30));
    match crate::request_settings::read_timeout(Some(Duration::from_secs(30))) {
        Some(timeout) => builder.timeout_read(timeout),
        None => builder,
    }.build()
}

pub(super) fn stream_agent() -> ureq::Agent {
    let builder = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_write(Duration::from_secs(30));
    match crate::request_settings::read_timeout(Some(STREAM_READ_TIMEOUT)) {
        Some(timeout) => builder.timeout_read(timeout),
        None => builder,
    }.build()
}

pub(super) fn require_content_type(
    response: &ureq::Response,
    expected: &str,
    family: &str,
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

pub fn generate_content_url(base: &str, model: &str) -> String {
    format!(
        "{}/models/{}:generateContent",
        base.trim_end_matches('/'),
        model
    )
}

pub fn complete(base: &str, key: &str, model: &str, messages: &[ChatMsg]) -> Result<String, Error> {
    complete_turn(
        base,
        key,
        model,
        &messages
            .iter()
            .map(|m| LlmMsg {
                provider_content: None,
                role: m.role.clone(),
                text: m.text.clone().into(),
                thinking: "".into(),
                tool_call_id: None,
                tool_calls: vec![],
                images: vec![],
                ordered_content: None,
                tool_result_is_error: false,
            })
            .collect::<Vec<_>>(),
        &[],
        None,
    )
    .and_then(complete_text)
}

fn complete_text(turn: AssistantTurn) -> Result<String, Error> {
    if turn.stop_reason != "stop" {
        return Err(Error::Limited("Google text response did not complete".into()));
    }
    Ok(turn.text)
}

pub fn stream_content_url(base: &str, model: &str) -> String {
    format!("{}/models/{model}:streamGenerateContent?alt=sse", base.trim_end_matches('/'))
}

pub fn stream(
    base: &str,
    key: &str,
    model: &str,
    messages: &[ChatMsg],
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let messages = chat_messages(messages);
    stream_turn(base, key, model, &messages, &[], None, None, on).map(|_| ())
}

pub fn complete_turn(
    base: &str,
    key: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    complete_turn_for("google", base, key, model, messages, tools, thinking)
}

pub(crate) fn complete_turn_for(
    provider: &str,
    base: &str,
    key: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let origin = origin(provider, model, Api::GoogleGenerativeAi)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, None)?;
    validate_api_key(key)?;
    let resp = json_agent()
        .post(&generate_content_url(base, model))
        .set("x-goog-api-key", key)
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    require_content_type(&resp, "application/json", "Google response")?;
    let v: Value = crate::budget::read_json(resp)?;
    response_turn_for(&origin, &v)
}

pub(crate) fn complete_turn_with_auth(
    provider: &str,
    base: &str,
    auth: &RequestAuth,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let origin = origin(provider, model, Api::GoogleGenerativeAi)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, None)?;
    let request = authenticated_request(
        json_agent().post(&generate_content_url(base, model)),
        provider,
        base,
        auth,
        None,
    )?;
    let response = request
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    require_content_type(&response, "application/json", "Google response")?;
    let value = crate::budget::read_json(response)?;
    response_turn_for(&origin, &value)
}

pub(super) fn response_turn(v: &Value) -> Result<AssistantTurn, Error> {
    response_turn_inner(None, v)
}

pub(super) fn response_turn_for(
    origin: &ProviderOrigin,
    v: &Value,
) -> Result<AssistantTurn, Error> {
    response_turn_inner(Some(origin), v)
}

fn response_turn_inner(
    origin: Option<&ProviderOrigin>,
    v: &Value,
) -> Result<AssistantTurn, Error> {
    validate_envelope_errors(v)?;
    if let Some(origin) = origin {
        prevalidate_retained_parts(origin, v, false)?;
    } else {
        prevalidate_legacy_parts(v)?;
    }
    let mut fold = GoogleFold::new(origin.cloned());
    fold.push(v.clone(), None, &mut |_| {})?;
    fold.finish()
}

pub fn stream_turn(
    base: &str,
    key: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    stream_turn_for(
        "google", base, key, model, messages, tools, thinking, abort, on,
    )
}

pub(crate) fn stream_turn_for(
    provider: &str,
    base: &str,
    key: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    let origin = origin(provider, model, Api::GoogleGenerativeAi)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, None)?;
    validate_api_key(key)?;
    crate::check_abort(abort)?;
    let response = stream_agent()
        .post(&stream_content_url(base, model))
        .set("x-goog-api-key", key)
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    require_content_type(&response, "text/event-stream", "Google stream")?;
    fold_sse_reader(response.into_reader(), &origin, abort, on)
}

pub(crate) fn stream_turn_with_auth(
    provider: &str,
    base: &str,
    auth: &RequestAuth,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    max_output_tokens: Option<u64>,
    session: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    let origin = origin(provider, model, Api::GoogleGenerativeAi)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, max_output_tokens)?;
    let request = authenticated_request(
        stream_agent().post(&stream_content_url(base, model)),
        provider,
        base,
        auth,
        session,
    )?;
    crate::check_abort(abort)?;
    let response = request
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    require_content_type(&response, "text/event-stream", "Google stream")?;
    fold_sse_reader(response.into_reader(), &origin, abort, on)
}

fn chat_messages(messages: &[ChatMsg]) -> Vec<LlmMsg> {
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

fn origin(provider: &str, model: &str, api: Api) -> Result<ProviderOrigin, Error> {
    if !valid_model_segment(model) {
        return Err(Error::Usage("invalid Google model identifier".into()));
    }
    Ok(ProviderOrigin::new(provider, model, api))
}

fn valid_model_segment(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= crate::PROVIDER_ORIGIN_MAX_MODEL_BYTES
        && !matches!(model, "." | "..")
        && model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn validate_api_key(key: &str) -> Result<(), Error> {
    if key.is_empty()
        || key.trim() != key
        || key.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(Error::Custody("invalid Google API key material".into()));
    }
    Ok(())
}

fn authenticated_request(
    mut request: ureq::Request,
    provider: &str,
    base: &str,
    auth: &RequestAuth,
    session: Option<&str>,
) -> Result<ureq::Request, Error> {
    if provider != auth.provider_id
        || auth.refresh_required
        || auth.ambient.is_some()
        || auth.headers.len() != 1
    {
        return Err(Error::Custody(
            "invalid resolved Google authentication".into(),
        ));
    }
    if auth
        .base_url
        .as_ref()
        .is_some_and(|selected| selected.as_str().trim_end_matches('/') != base.trim_end_matches('/'))
    {
        return Err(Error::Custody(
            "Google auth base URL does not match the request".into(),
        ));
    }
    let required = match auth.scheme {
        AuthScheme::Bearer => AuthHeader::Authorization,
        AuthScheme::Header(header) => header,
        AuthScheme::GoogleApplicationDefault | AuthScheme::AwsSigV4 => {
            return Err(Error::Custody(
                "unsupported resolved Google authentication scheme".into(),
            ));
        }
    };
    let secret = auth
        .secret
        .as_ref()
        .map(|secret| secret.expose())
        .filter(|secret| !secret.is_empty())
        .ok_or_else(|| Error::Custody("resolved Google secret is missing".into()))?;
    if !matches!(
        auth.kind,
        monolex_auth::CredentialKind::ApiKey | monolex_auth::CredentialKind::OAuth
    ) {
        return Err(Error::Custody(
            "invalid resolved Google credential kind".into(),
        ));
    }
    let actual = auth
        .headers
        .get(&required)
        .map(|value| value.expose());
    let consistent = match auth.scheme {
        AuthScheme::Bearer => actual.and_then(|value| value.strip_prefix("Bearer ")) == Some(secret),
        AuthScheme::Header(_) => actual == Some(secret),
        AuthScheme::GoogleApplicationDefault | AuthScheme::AwsSigV4 => unreachable!(),
    };
    if !consistent {
        return Err(Error::Custody(
            "resolved Google authentication header is inconsistent".into(),
        ));
    }
    for (name, value) in auth.exposed_headers() {
        validate_header_value(value)?;
        request = request.set(name, value);
    }
    if let Some(key) = super::anthropic_messages::key_header(auth) { request = request.set("x-goog-api-key", key); }
    if matches!(provider, "opencode" | "opencode-go") { request = request.set("x-opencode-session", session.unwrap_or("ox")); }
    Ok(request)
}

fn validate_header_value(value: &str) -> Result<(), Error> {
    if value.is_empty()
        || value.trim() != value
        || value.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(Error::Custody(
            "invalid resolved Google authentication header".into(),
        ));
    }
    Ok(())
}

fn provider_content_error(error: crate::ProviderContentError) -> Error {
    use crate::ProviderContentError::EncodedBytesExceeded;
    if matches!(&error, EncodedBytesExceeded { .. }) {
        Error::Limited(error.to_string())
    } else {
        Error::Model(error.to_string().into())
    }
}

fn borrowed_parts(value: &Value) -> Option<&[Value]> {
    value
        .get("candidates")?
        .as_array()?
        .first()?
        .pointer("/content/parts")?
        .as_array()
        .map(Vec::as_slice)
}

fn part_requires_retention(part: &Value) -> bool {
    part.get("functionCall").is_some() || part.get("thoughtSignature").is_some()
}

fn prevalidate_retained_parts(
    origin: &ProviderOrigin,
    value: &Value,
    already_retaining: bool,
) -> Result<(), Error> {
    let Some(parts) = borrowed_parts(value) else {
        return Ok(());
    };
    if already_retaining || parts.iter().any(part_requires_retention) {
        crate::provider_content::validate_google(origin, parts)
            .map_err(provider_content_error)?;
    }
    Ok(())
}

fn prevalidate_legacy_parts(value: &Value) -> Result<(), Error> {
    let Some(parts) = borrowed_parts(value) else {
        return Ok(());
    };
    if parts.iter().any(part_requires_retention) {
        crate::provider_content::validate_google_legacy(parts)
            .map_err(provider_content_error)?;
    }
    Ok(())
}

fn validate_envelope_errors(value: &Value) -> Result<(), Error> {
    if !value.is_object() {
        return Err(Error::Model("Google response must be an object".into()));
    }
    if let Some(message) =
        crate::errors::from_in_band(value, "Google returned an error response")
    {
        return Err(Error::Model(message));
    }
    validate_prompt_feedback(value)
}

struct GoogleFold {
    origin: Option<ProviderOrigin>,
    text: crate::budget::Text,
    thinking: crate::budget::Text,
    tool_calls: Vec<ToolCall>,
    raw_parts: Vec<Value>,
    parts_seen: usize,
    retain_provider_content: bool,
    deferred_events: Vec<StreamEvent>,
    defer_events: bool,
    terminal: Option<String>,
    usage: Option<crate::usage::Usage>,
    provider_usage: Option<Value>,
    response_id: Option<String>,
    response_model: Option<String>,
}

impl GoogleFold {
    fn new(origin: Option<ProviderOrigin>) -> Self {
        Self {
            origin,
            text: crate::budget::Text::new(),
            thinking: crate::budget::Text::new(),
            tool_calls: Vec::new(),
            raw_parts: Vec::new(),
            parts_seen: 0,
            retain_provider_content: false,
            deferred_events: Vec::new(),
            defer_events: false,
            terminal: None,
            usage: None,
            provider_usage: None,
            response_id: None,
            response_model: None,
        }
    }

    fn push(
        &mut self,
        mut value: Value,
        abort: Option<&AtomicBool>,
        on: &mut impl FnMut(&StreamEvent),
    ) -> Result<(), Error> {
        crate::check_abort(abort)?;
        validate_envelope_errors(&value)?;
        if let Some(origin) = &self.origin {
            prevalidate_retained_parts(origin, &value, self.retain_provider_content)?;
        } else {
            prevalidate_legacy_parts(&value)?;
        }
        observe_identity(&value, "responseId", "response ID", &mut self.response_id)?;
        observe_identity(
            &value,
            "modelVersion",
            "response model",
            &mut self.response_model,
        )?;

        if let Some(raw) = value.get("usageMetadata") {
            if !raw.is_null() {
                if !raw.is_object() {
                    return Err(Error::Model(
                        "Google usage metadata must be an object".into(),
                    ));
                }
                let usage = crate::usage::Usage::google(raw)?;
                if usage.is_some() || self.usage.is_none() {
                    self.usage = usage;
                    self.provider_usage = crate::usage::provider_usage(raw);
                }
            }
        }

        let candidates_value = value
            .as_object_mut()
            .expect("checked Google response object")
            .remove("candidates");
        let Some(candidates_value) = candidates_value else {
            return Ok(());
        };
        if self.terminal.is_some() {
            return Ok(());
        }
        let mut candidates = match candidates_value {
            Value::Array(candidates) if candidates.len() == 1 => candidates,
            _ => {
                return Err(Error::Model(
                    "Google response requires exactly one candidate".into(),
                ));
            }
        };
        let mut candidate = match candidates.pop().expect("checked one Google candidate") {
            Value::Object(candidate) => candidate,
            _ => return Err(Error::Model("Google candidate must be an object".into())),
        };
        if let Some(index) = candidate.get("index") {
            if index.as_u64() != Some(0) {
                return Err(Error::Model("unexpected Google candidate index".into()));
            }
        }
        let mut content = match candidate.remove("content") {
            None => None,
            Some(Value::Object(content)) => Some(content),
            Some(_) => {
                return Err(Error::Model(
                    "Google candidate content must be an object".into(),
                ));
            }
        };
        if let Some(role) = content.as_ref().and_then(|content| content.get("role")) {
            if role.as_str() != Some("model") {
                return Err(Error::Model("unexpected Google candidate role".into()));
            }
        }

        let raw_reason = match candidate.get("finishReason") {
            None => None,
            Some(value) => {
                let reason = value.as_str().ok_or_else(|| {
                    Error::Model("Google finish reason must be a string".into())
                })?;
                match reason {
                    "FINISH_REASON_UNSPECIFIED" => None,
                    "STOP" | "MAX_TOKENS" => Some(reason),
                    "SAFETY"
                    | "RECITATION"
                    | "BLOCKLIST"
                    | "PROHIBITED_CONTENT"
                    | "SPII"
                    | "IMAGE_SAFETY"
                    | "MODEL_ARMOR"
                    | "IMAGE_PROHIBITED_CONTENT"
                    | "IMAGE_RECITATION"
                    | "LANGUAGE" => {
                        return Err(Error::Deny("Google blocked the candidate".into()));
                    }
                    _ => Some(reason),
                }
            }
        };
        let allow_calls = raw_reason != Some("MAX_TOKENS");
        let parts = match content.as_mut().and_then(|content| content.remove("parts")) {
            None => Vec::new(),
            Some(Value::Array(parts)) => parts,
            Some(_) => return Err(Error::Model("Google parts must be an array".into())),
        };
        self.parts_seen = self
            .parts_seen
            .checked_add(parts.len())
            .ok_or_else(|| Error::Limited("Google response part count overflow".into()))?;
        for part in parts {
            self.retain_provider_content |= part.get("thoughtSignature").is_some()
                || (allow_calls && part.get("functionCall").is_some());
            let parsed =
                super::google_shared::parse_parts(std::slice::from_ref(&part), allow_calls)?;
            self.raw_parts.push(part);
            if !parsed.thinking.is_empty() {
                self.thinking.push_str(&parsed.thinking)?;
                self.emit_event(
                    StreamEvent::ThinkingDelta(parsed.thinking),
                    abort,
                    on,
                )?;
            }
            if !parsed.text.is_empty() {
                self.text.push_str(&parsed.text)?;
                self.emit_event(StreamEvent::TextDelta(parsed.text), abort, on)?;
            }
            for call in parsed.calls {
                let id = format!("google_{}", uuid::Uuid::new_v4());
                let arguments = call.args.to_string();
                self.defer_events = true;
                self.tool_calls.push(ToolCall {
                    id: id.clone(),
                    name: call.name.clone(),
                    arguments: arguments.clone(),
                });
                self.emit_event(
                    StreamEvent::ToolcallStart {
                        id: id.clone(),
                        name: call.name,
                    },
                    abort,
                    on,
                )?;
                self.emit_event(
                    StreamEvent::ToolcallDelta {
                        id,
                        delta: arguments,
                    },
                    abort,
                    on,
                )?;
            }
        }
        if let Some(reason) = raw_reason {
            if reason == "MAX_TOKENS" {
                self.deferred_events.retain(|event| {
                    !matches!(
                        event,
                        StreamEvent::ToolcallStart { .. } | StreamEvent::ToolcallDelta { .. }
                    )
                });
            }
            self.flush_deferred(abort, on)?;
            self.terminal = Some(reason.to_owned());
        }
        Ok(())
    }

    fn emit_event(
        &mut self,
        event: StreamEvent,
        abort: Option<&AtomicBool>,
        on: &mut impl FnMut(&StreamEvent),
    ) -> Result<(), Error> {
        if self.defer_events {
            crate::check_abort(abort)?;
            self.deferred_events.push(event);
            Ok(())
        } else {
            emit(on, event, abort)
        }
    }

    fn flush_deferred(
        &mut self,
        abort: Option<&AtomicBool>,
        on: &mut impl FnMut(&StreamEvent),
    ) -> Result<(), Error> {
        self.defer_events = false;
        for event in std::mem::take(&mut self.deferred_events) {
            emit(on, event, abort)?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<AssistantTurn, Error> {
        let raw_stop_reason = self.terminal.take().ok_or_else(|| {
            Error::Model("Google stream ended without terminal finish reason".into())
        })?;
        let stop_reason = if raw_stop_reason == "MAX_TOKENS" {
            self.tool_calls.clear();
            "length"
        } else if self.tool_calls.is_empty() {
            "stop"
        } else {
            "toolUse"
        };
        let retain = raw_stop_reason == "STOP" && self.retain_provider_content;
        let provider_content = match (retain, self.origin) {
            (true, Some(origin)) => Some(std::sync::Arc::new(
                crate::ProviderContent::google_for(origin, self.raw_parts)
                    .map_err(provider_content_error)?,
            )),
            _ => None,
        };
        Ok(AssistantTurn {
            cache_routing: None,
            provider_content,
            text: self.text.into_string()?,
            tool_calls: self.tool_calls,
            thinking: self.thinking.into_string()?,
            stop_reason: stop_reason.into(),
            usage: self.usage,
            response_id: self.response_id,
            response_model: self.response_model,
            service_tier: None,
            raw_stop_reason: Some(raw_stop_reason),
            provider_usage: self.provider_usage,
        })
    }
}

fn validate_prompt_feedback(value: &Value) -> Result<(), Error> {
    let Some(feedback) = value.get("promptFeedback") else {
        return Ok(());
    };
    let feedback = feedback
        .as_object()
        .ok_or_else(|| Error::Model("Google prompt feedback must be an object".into()))?;
    let Some(reason) = feedback.get("blockReason") else {
        return Ok(());
    };
    let reason = reason
        .as_str()
        .filter(|reason| !reason.is_empty())
        .ok_or_else(|| Error::Model("Google prompt block reason must be a string".into()))?;
    if reason != "BLOCK_REASON_UNSPECIFIED" {
        return Err(Error::Deny("Google blocked the prompt".into()));
    }
    Ok(())
}

fn observe_identity(
    value: &Value,
    key: &str,
    label: &str,
    current: &mut Option<String>,
) -> Result<(), Error> {
    let Some(value) = value.get(key) else {
        return Ok(());
    };
    let value = value
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::Model(format!("invalid Google {label}").into()))?;
    if current.as_deref().is_some_and(|first| first != value) {
        return Err(Error::Model(format!("conflicting Google {label}").into()));
    }
    if current.is_none() {
        *current = Some(value.to_owned());
    }
    Ok(())
}

fn emit(
    on: &mut impl FnMut(&StreamEvent),
    event: StreamEvent,
    abort: Option<&AtomicBool>,
) -> Result<(), Error> {
    crate::check_abort(abort)?;
    on(&event);
    crate::check_abort(abort)
}

pub(super) fn fold_sse_reader(
    mut reader: impl Read,
    origin: &ProviderOrigin,
    abort: Option<&AtomicBool>,
    mut on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    on(&StreamEvent::Start);
    crate::check_abort(abort)?;
    let mut decoder = crate::sse::Decoder::new();
    let mut fold = GoogleFold::new(Some(origin.clone()));
    let mut chunk = [0_u8; 8192];
    loop {
        crate::check_abort(abort)?;
        let count = match reader.read(&mut chunk) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                crate::check_abort(abort)?;
                continue;
            }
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
        if count == 0 {
            break;
        }
        decoder.push(&chunk[..count], |data| {
            crate::check_abort(abort)?;
            let value: Value = serde_json::from_str(data)
                .map_err(|_| Error::Model("invalid Google SSE JSON".into()))?;
            fold.push(value, abort, &mut on)
        })?;
    }
    decoder.finish()?;
    let turn = fold.finish()?;
    crate::check_abort(abort)?;
    on(&StreamEvent::Done {
        reason: turn.stop_reason.clone(),
        text: turn.text.clone(),
        thinking: turn.thinking.clone(),
        usage: turn.usage,
    });
    Ok(turn)
}

pub(super) fn fold_stream_lines<L: AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    origin: &ProviderOrigin,
    abort: Option<&AtomicBool>,
    mut on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    on(&StreamEvent::Start);
    crate::check_abort(abort)?;
    let mut fold = GoogleFold::new(Some(origin.clone()));
    for line in lines {
        crate::check_abort(abort)?;
        let line = line?;
        let Some(data) = crate::utils::event_stream::parse_data_line(line.as_ref()) else {
            continue;
        };
        let value: Value = serde_json::from_str(data)
            .map_err(|_| Error::Model("invalid Google SSE JSON".into()))?;
        fold.push(value, abort, &mut on)?;
    }
    let turn = fold.finish()?;
    crate::check_abort(abort)?;
    on(&StreamEvent::Done {
        reason: turn.stop_reason.clone(),
        text: turn.text.clone(),
        thinking: turn.thinking.clone(),
        usage: turn.usage,
    });
    Ok(turn)
}

