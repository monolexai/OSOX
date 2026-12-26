use crate::error::ModelMessage;
use crate::overflow;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub const BODY_CAP: usize = 64 * 1024;

static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)GoUsageLimitError|FreeUsageLimitError|Monthly usage limit reached|available balance|insufficient_quota|out of budget|quota exceeded|billing|non-retryable provider limit|retry classification unavailable|context_length_exceeded|context_window_exceeded|maximum context length|prompt (?:is )?too long"
).expect("constant provider limit pattern")
});
static TRANSIENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)overloaded|rate.?limit|too many requests|\b(?:429|500|502|503|504|520|524)\b|service.?unavailable|server.?error|internal.?error|provider.?returned.?error|exceeded request buffer limit while retrying upstream|network.?error|connection.?error|connection.?refused|connection.?lost|other side closed|fetch failed|getaddrinfo|ENOTFOUND|EAI_AGAIN|upstream.?connect|reset before headers|socket hang up|socket connection was closed|timed? out|timeout|terminated|websocket.?closed|websocket.?error|ended without|(?:stream|SSE|websocket) ended before|http2 request did not get a response|retry delay|you can retry your request|try your request again|please retry your request|resource[_\s-]?exhausted|retryable provider error|provider stream closed without terminal marker"
).expect("constant transient error pattern")
});
static REFUSED_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)api.?key.?(?:not.?valid|invalid)|(?:incorrect|invalid).?api.?key").expect("constant refused key pattern")
});

pub fn refuses_key(status: u16, body: &str) -> bool {
    status == 401 || status == 400 && REFUSED_KEY.is_match(body)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Overflow,
    Limit,
    Transient,
    Model,
}

pub fn classify_kind(message: &str) -> Kind {
    if overflow::is_context_error(message) || overflow::raw_context_error(message) {
        Kind::Overflow
    } else if LIMIT.is_match(message) {
        Kind::Limit
    } else if TRANSIENT.is_match(message) {
        Kind::Transient
    } else {
        Kind::Model
    }
}

pub fn retryable(message: &str) -> bool {
    classify_kind(&unquoted(message)) == Kind::Transient
}

pub fn unquoted(message: &str) -> String {
    match message.split_once('“').and_then(|(before, rest)| Some((before, rest.rsplit_once('”')?.1))) {
        Some((before, after)) => format!("{before}{after}"),
        None => message.to_owned(),
    }
}

pub(crate) fn words(body: &str, key: Option<&str>) -> Option<String> {
    let said = match serde_json::from_str::<Value>(body) {
        Ok(Value::String(said)) => said,
        Ok(told) => ["/error/message", "/message", "/error", "/detail", "/errors/0/message", "/error/0/message"].iter()
            .find_map(|at| told.pointer(at)?.as_str())?.to_owned(),
        Err(_) if body.trim_start().starts_with('<') => return None,
        Err(_) => body.to_owned(),
    };
    let said = match key.filter(|key| !key.is_empty()) { Some(key) => said.replace(key, "…"), None => said };
    let line: String = said.lines().map(str::trim).find(|line| !line.is_empty())?.chars()
        .map(|letter| if letter.is_control() || matches!(letter, '“' | '”') { ' ' } else { letter }).take(300).collect();
    Some(line.trim().to_owned()).filter(|line| !line.is_empty())
}

pub fn classify(body: &str, fallback: &str) -> String {
    match classify_kind(body) {
        Kind::Overflow => format!("{fallback} ({})", overflow::MARKER),
        Kind::Limit => format!("{fallback} (non-retryable provider limit)"),
        Kind::Transient => format!("{fallback} (retryable provider error)"),
        Kind::Model => fallback.into(),
    }
}

pub fn classifies_body(status: u16) -> bool {
    matches!(
        status,
        400 | 413 | 422 | 429 | 500 | 502 | 503 | 504 | 520 | 524
    )
}

pub fn from_payload(payload: &str, fallback: &str) -> ModelMessage {
    let payload = cap(payload);
    ModelMessage::with_detail(classify(payload, fallback), payload)
}

pub fn from_value(value: &Value, fallback: &str) -> ModelMessage {
    from_payload(&value.to_string(), fallback)
}

pub fn from_in_band(value: &Value, fallback: &str) -> Option<ModelMessage> {
    let payload = in_band_payload(value)?;
    Some(from_value(payload, fallback))
}

fn in_band_payload(value: &Value) -> Option<&Value> {
    if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
        return Some(error);
    }
    if let Some(error) = value
        .pointer("/response/error")
        .filter(|error| !error.is_null())
    {
        return Some(error);
    }
    if value.get("type").and_then(Value::as_str).is_some_and(|kind| {
        matches!(kind, "error" | "response.failed" | "response.cancelled")
    }) {
        return Some(value);
    }
    None
}

pub fn from_status(status: u16, body: &str) -> ModelMessage {
    let fallback = format!("provider HTTP status {status}");
    let body = cap(body);
    if !classifies_body(status) {
        return if body.is_empty() { ModelMessage::new(fallback) } else { ModelMessage::with_detail(fallback, body) }.with_http_status(status);
    }
    if matches!(status, 400 | 413 | 422) && !overflow::raw_context_error(body) {
        return ModelMessage::with_detail(fallback, body).with_http_status(status);
    }
    ModelMessage::with_detail(classify(body, &fallback), body).with_http_status(status)
}

pub fn unreadable_body(status: u16) -> ModelMessage {
    ModelMessage::new(format!(
        "provider HTTP status {status} (retry classification unavailable: error body unavailable)"
    )).with_http_status(status)
}

fn cap(body: &str) -> &str {
    if body.len() <= BODY_CAP {
        return body;
    }
    let mut end = BODY_CAP;
    while end > 0 && !body.is_char_boundary(end) {
        end -= 1;
    }
    &body[..end]
}

