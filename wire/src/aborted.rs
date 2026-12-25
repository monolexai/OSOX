use serde_json::{json, Value};

pub const ERROR_MESSAGE: &str = "Request was aborted";

pub const SETTLED_ERROR: &str = "aborted";

#[must_use]
pub fn is_abort(error: &str) -> bool {
    error == SETTLED_ERROR
}

#[must_use]
pub fn message(text: &str, thinking: &str, timestamp_ms: i64) -> Value {
    let mut content = Vec::new();
    if !thinking.is_empty() {
        content.push(json!({"type":"thinking","thinking":thinking}));
    }
    if !text.is_empty() {
        content.push(json!({"type":"text","text":text}));
    }
    json!({"role":"assistant","content":content,"stopReason":"aborted",
        "errorMessage":ERROR_MESSAGE,"timestamp":timestamp_ms,"usage":empty_usage()})
}

fn empty_usage() -> Value {
    json!({"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,
        "cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}})
}

#[must_use]
pub fn message_end() -> Value {
    json!({"type":"message_end","message":{"role":"assistant","content":[],
        "stopReason":"aborted","errorMessage":ERROR_MESSAGE}})
}

#[must_use]
pub fn excluded(role: &str, stop_reason: Option<&str>) -> bool {
    role == "assistant" && matches!(stop_reason, Some("aborted" | "error"))
}

#[must_use]
pub fn excluded_from_context(message: &Value) -> bool {
    excluded(message["role"].as_str().unwrap_or_default(), message["stopReason"].as_str())
}

