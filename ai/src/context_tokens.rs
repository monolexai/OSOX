use crate::{InputContentBlock, LlmMsg, ToolSpec};
use serde::Serialize;
use std::io::{self, Write};

fn chars(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

#[derive(Default)]
struct JsonChars(u64);
impl Write for JsonChars {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for byte in bytes {
            if *byte < 0x80 || *byte >= 0xc0 {
                self.0 = self.0.saturating_add(if *byte >= 0xf0 { 2 } else { 1 });
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn json_chars(value: &impl Serialize) -> u64 {
    let mut count = JsonChars::default();
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

fn block_chars(block: &serde_json::Value) -> u64 {
    let text = |key| block.get(key).and_then(serde_json::Value::as_str).map_or(0, chars);
    match block.get("type").and_then(serde_json::Value::as_str) {
        Some("text") => text("text"),
        Some("thinking") => text("thinking"),
        Some("image") => 4_800,
        Some("toolCall") => text("name").saturating_add(
            block.get("arguments").map_or(4, json_chars)),
        _ => 0,
    }
}

pub fn canonical_request(messages: &[serde_json::Value], tools: &[serde_json::Value]) -> u64 {
    let prompt = messages.iter().fold(0u64, |total, message| {
        let content = &message["content"];
        let visible = match content.as_str() {
            Some(text) => chars(text),
            None => content.as_array().into_iter().flatten().map(block_chars)
                .fold(0u64, u64::saturating_add),
        };
        total.saturating_add(visible.div_ceil(4))
    });
    tools.iter().fold(prompt, |total, tool| total.saturating_add(json_chars(tool).div_ceil(4)))
}

pub fn message(message: &LlmMsg) -> u64 {
    let visible = match &message.ordered_content {
        Some(content) => content.iter().fold(0u64, |total, block| {
            total.saturating_add(match block {
                InputContentBlock::Text(text) => chars(text),
                InputContentBlock::Image(_) => 4_800,
            })
        }),
        None => chars(&message.text).saturating_add((message.images.len() as u64).saturating_mul(4_800)),
    };
    let calls = message.tool_calls.iter().fold(0u64, |total, call| {
        total.saturating_add(chars(&call.name)).saturating_add(chars(&call.arguments))
    });
    visible.saturating_add(chars(&message.thinking)).saturating_add(calls).div_ceil(4)
}

pub fn request(messages: &[LlmMsg], tools: &[ToolSpec]) -> u64 {
    #[derive(Serialize)]
    struct Tool<'a> { name: &'a str, description: &'a str, parameters: &'a serde_json::Value }
    let prompt = messages.iter().map(message).fold(0u64, u64::saturating_add);
    tools.iter().fold(prompt, |total, tool| {
        let count = json_chars(&Tool {
            name: &tool.name, description: &tool.description, parameters: &tool.parameters,
        });
        total.saturating_add(count.div_ceil(4))
    })
}

