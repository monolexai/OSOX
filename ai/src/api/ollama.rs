use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Cursor, Read};

pub const LEAST_WINDOW: u64 = 32_768;

pub fn root(base: &str) -> &str {
    let base = base.trim_end_matches('/');
    base.strip_suffix("/v1").unwrap_or(base)
}

pub fn chat_url(base: &str) -> String {
    format!("{}/api/chat", root(base))
}

pub fn body(mut chat: Value, window: Option<u64>) -> Value {
    let mut options = json!({});
    if let Some(window) = window.filter(|window| *window > 0) { options["num_ctx"] = json!(window); }
    if let Some(limit) = chat["max_tokens"].as_u64().or_else(|| chat["max_completion_tokens"].as_u64()) { options["num_predict"] = json!(limit); }
    let mut names = BTreeMap::new();
    let messages: Vec<Value> = match chat["messages"].take() {
        Value::Array(messages) => messages.into_iter().map(|message| said(message, &mut names)).collect(),
        _ => Vec::new(),
    };
    let mut body = json!({"model":chat["model"],"messages":messages,"stream":true,"options":options});
    if chat["tools"].is_array() { body["tools"] = chat["tools"].take(); }
    match chat["reasoning_effort"].as_str() {
        Some("none") => body["think"] = json!(false),
        Some(level) => body["think"] = json!(level),
        None => {}
    }
    body
}

fn said(mut message: Value, names: &mut BTreeMap<String, String>) -> Value {
    let role = match message["role"].as_str() { Some("developer") => "system", Some(role) => role, None => "user" }.to_owned();
    let mut images = Vec::new();
    let text = match message["content"].take() {
        Value::String(text) => text,
        Value::Array(parts) => parts.iter().filter_map(|part| {
            if let Some((_, data)) = part["image_url"]["url"].as_str().and_then(|url| url.split_once(";base64,")) { images.push(json!(data)); }
            part["text"].as_str()
        }).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    let mut wire = json!({"role":role,"content":text});
    if !images.is_empty() { wire["images"] = Value::Array(images); }
    if let Some(thought) = ["reasoning", "reasoning_content", "reasoning_text"].iter().find_map(|field| message[*field].as_str()) {
        wire["thinking"] = json!(thought);
    }
    if let Value::Array(calls) = message["tool_calls"].take() {
        wire["tool_calls"] = calls.into_iter().map(|call| {
            let (id, name) = (call["id"].as_str().unwrap_or_default(), call["function"]["name"].as_str().unwrap_or_default());
            names.insert(id.to_owned(), name.to_owned());
            let arguments = call["function"]["arguments"].as_str().and_then(|text| serde_json::from_str::<Value>(text).ok())
                .filter(Value::is_object).unwrap_or_else(|| json!({}));
            json!({"id":id,"function":{"name":name,"arguments":arguments}})
        }).collect();
    }
    if let Some(id) = message["tool_call_id"].as_str() {
        wire["tool_call_id"] = json!(id);
        if let Some(name) = names.get(id) { wire["tool_name"] = json!(name); }
    }
    wire
}

pub struct Events<R> {
    lines: BufReader<R>,
    ready: Cursor<Vec<u8>>,
}

impl<R: Read> Events<R> {
    pub fn new(input: R) -> Self {
        Self { lines: BufReader::new(input), ready: Cursor::new(Vec::new()) }
    }
}

fn event(line: &[u8]) -> Vec<u8> {
    let Ok(answer) = serde_json::from_slice::<Value>(line) else { return Vec::new() };
    if let Some(error) = answer["error"].as_str() {
        return format!("data: {}\n\n", json!({"error":{"message":error,"type":"server_error"}})).into_bytes();
    }
    let mut delta = json!({"role":"assistant"});
    for (from, to) in [("content", "content"), ("thinking", "reasoning")] {
        if let Some(text) = answer["message"][from].as_str().filter(|text| !text.is_empty()) { delta[to] = json!(text); }
    }
    if let Some(calls) = answer["message"]["tool_calls"].as_array() {
        delta["tool_calls"] = calls.iter().map(|call| json!({"id":call["id"],"function":call["function"]})).collect();
    }
    let done = answer["done"] == true;
    let finish = done.then(|| if answer["done_reason"] == "length" { "length" } else { "stop" });
    let mut chunk = json!({"object":"chat.completion.chunk","model":answer["model"],
        "choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
    if !done { return format!("data: {chunk}\n\n").into_bytes(); }
    let (read, written) = (answer["prompt_eval_count"].as_u64().unwrap_or(0), answer["eval_count"].as_u64().unwrap_or(0));
    chunk["usage"] = json!({"prompt_tokens":read,"completion_tokens":written,"total_tokens":read.saturating_add(written),
        "prompt_tokens_details":{"cached_tokens":answer["prompt_eval_cached_count"].as_u64().unwrap_or(0).min(read)}});
    format!("data: {chunk}\n\ndata: [DONE]\n\n").into_bytes()
}

impl<R: Read> Read for Events<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.ready.read(output)?;
            if count > 0 { return Ok(count); }
            let mut line = Vec::new();
            if self.lines.read_until(b'\n', &mut line)? == 0 { return Ok(0); }
            self.ready = Cursor::new(event(&line));
        }
    }
}
