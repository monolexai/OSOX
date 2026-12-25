use crate::types::ChatMsg;
use std::collections::BTreeMap;

pub fn infer_copilot_initiator(messages: &[ChatMsg]) -> &'static str {
    match messages.last() {
        Some(m) if m.role != "user" => "agent",
        _ => "user",
    }
}

pub fn build_copilot_dynamic_headers(
    messages: &[ChatMsg],
    has_images: bool,
) -> BTreeMap<&'static str, &'static str> {
    let mut h = BTreeMap::new();
    h.insert("X-Initiator", infer_copilot_initiator(messages));
    h.insert("Openai-Intent", "conversation-edits");
    if has_images {
        h.insert("Copilot-Vision-Request", "true");
    }
    h
}

