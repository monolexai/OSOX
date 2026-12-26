use crate::Error;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Placement {
    Tools,
    System,
    Messages,
}

const PLACEMENTS: [Placement; 3] = [Placement::Tools, Placement::System, Placement::Messages];

fn placements(model: &str) -> &'static [Placement] {
    let id = model.rsplit('/').next().unwrap_or(model);
    let family = id.split('.').next();
    let id = if matches!(family, Some("global" | "us" | "eu" | "apac" | "au" | "jp" | "ca" | "sa")) {
        id.split_once('.').map_or(id, |(_, name)| name)
    } else {
        id
    };
    if id.starts_with("anthropic.claude-") {
        &PLACEMENTS
    } else if matches!(id, "amazon.nova-2-lite-v1:0" | "amazon.nova-pro-v1:0"
        | "amazon.nova-lite-v1:0" | "amazon.nova-micro-v1:0") {
        &[Placement::System, Placement::Messages]
    } else if id == "amazon.ergo-1.0" {
        &[Placement::Tools, Placement::System]
    } else {
        &[]
    }
}

pub(super) fn mark(body: &mut Value, model: &str) {
    for place in placements(model) {
        let blocks = match place {
            Placement::Tools => body.pointer_mut("/toolConfig/tools"),
            Placement::System => body.get_mut("system"),
            Placement::Messages => body.get_mut("messages").and_then(Value::as_array_mut)
                .and_then(|messages| {
                    let index = messages.len().saturating_sub(2);
                    messages.get_mut(index)?.get_mut("content")
                }),
        };
        if let Some(blocks) = blocks.and_then(Value::as_array_mut).filter(|v| !v.is_empty()) {
            blocks.push(json!({"cachePoint":{"type":"default"}}));
        }
    }
}

fn remove_blocks(blocks: Option<&mut Value>) -> bool {
    let Some(blocks) = blocks.and_then(Value::as_array_mut) else { return false };
    let before = blocks.len();
    blocks.retain(|block| block.get("cachePoint").is_none());
    blocks.len() != before
}

fn remove(body: &mut Value, place: Placement) -> bool {
    match place {
        Placement::Tools => remove_blocks(body.pointer_mut("/toolConfig/tools")),
        Placement::System => remove_blocks(body.get_mut("system")),
        Placement::Messages => {
            let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else { return false };
            messages.iter_mut().fold(false, |removed, message| remove_blocks(message.get_mut("content")) || removed)
        }
    }
}

fn observed() -> &'static Mutex<HashMap<String, HashSet<Placement>>> {
    static REJECTIONS: OnceLock<Mutex<HashMap<String, HashSet<Placement>>>> = OnceLock::new();
    REJECTIONS.get_or_init(Default::default)
}

pub(super) fn apply_observed(body: &mut Value, endpoint: &str) {
    if let Some(places) = observed().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(endpoint) {
        for &place in places {
            remove(body, place);
        }
    }
}

pub(super) fn recover(body: &mut Value, endpoint: &str, error: &Error) -> bool {
    if error.http_status() != Some(400) { return false; }
    let Some(detail) = error.detail() else { return false };
    let Ok(document) = serde_json::from_str::<Value>(detail) else { return false };
    let Some(message) = document.get("message").or_else(|| document.get("Message")).and_then(Value::as_str)
        else { return false };
    let message = message.to_ascii_lowercase();
    if !(message.contains("cachepoint") || message.contains("cache point") || message.contains("prompt caching"))
        || !["extraneous", "not permitted", "not supported", "does not support", "not allowed",
            "unsupported", "unknown field", "unrecognized field"]
            .iter().any(|reason| message.contains(reason)) {
        return false;
    }
    let location = message.split_once("#/").map(|(_, path)| path.split(|c: char| c.is_whitespace() || c == ']').next().unwrap_or(path))
        .unwrap_or(&message);
    let named = if location.contains("toolconfig") || location.starts_with("tools") {
        Some(Placement::Tools)
    } else if location.starts_with("system") || location.contains(" field 'system'") {
        Some(Placement::System)
    } else if location.starts_with("messages") || location.contains(" field 'messages'") {
        Some(Placement::Messages)
    } else {
        None
    };
    let removed: Vec<_> = PLACEMENTS.into_iter()
        .filter(|place| named.is_none_or(|named| named == *place) && remove(body, *place)).collect();
    if removed.is_empty() { return false; }
    observed().lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(endpoint.to_owned()).or_default().extend(removed);
    true
}
