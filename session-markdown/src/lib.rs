use chrono::{DateTime, Local, Utc};
use ox_protocol::canonical::message::{CanonicalMessageAuthorshipV1, CanonicalMessageBodyV1};
use ox_protocol::canonical::{legacy_message, message_body};
use ox_protocol::canonical::types::{Block, Message, OpenSessionMeta, Runtime, SessionId, TokenUsage, ToolCall};
use serde_json::{json, Value};
use std::fmt::Write;

pub struct Header<'a> {
    pub id: &'a str,
    pub provider: &'a str,
    pub title: Option<&'a str>,
    pub model: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub started_at: Option<&'a str>,
}

pub enum Scope<'a> {
    Session,
    Turn(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Document,
    Body,
}

const PREVIEW: usize = 800;

pub fn document(header: &Header<'_>, entries: &[Value], scope: &Scope<'_>, form: Form) -> Result<String, String> {
    let messages: Vec<&Value> = entries.iter().filter(|entry| role(entry).is_some()).collect();
    let shown = match scope {
        Scope::Session => &messages[..],
        Scope::Turn(id) => {
            let at = messages
                .iter()
                .position(|entry| entry["id"].as_str() == Some(*id))
                .ok_or_else(|| "its message is not in this conversation".to_owned())?;
            let start = messages[..=at].iter().rposition(|entry| prompt(entry)).unwrap_or(0);
            let end = messages[start + 1..]
                .iter()
                .position(|entry| prompt(entry))
                .map_or(messages.len(), |next| start + 1 + next);
            &messages[start..end]
        }
    };
    let mut out = String::new();
    if form == Form::Document {
        front_matter(&mut out, header, entries, shown.len());
        let title = header
            .title
            .filter(|title| !title.is_empty())
            .map_or_else(|| format!("Session {}", short_id(header)), str::to_owned);
        let _ = write!(out, "# {title}\n\n");
    }
    for entry in shown {
        message(&mut out, entry);
    }
    Ok(out)
}

pub fn conversation(header: &Header<'_>, entries: &[Value]) -> Value {
    let started = header.started_at.and_then(parse);
    let last = entries.iter().filter_map(|entry| entry["timestamp"].as_str().and_then(parse)).chain(started).max();
    let runtime = if header.provider == "oxv1" { Runtime::OxV1 } else { Runtime::Ox };
    let mut messages = Vec::new();
    let mut time_recorded = Vec::new();
    let mut authorship = Vec::new();
    for entry in entries.iter().filter(|entry| role(entry).is_some()) {
        let Ok(mut body) = message_body(&entry["message"]) else { continue };
        for block in &mut body.content {
            if let Block::ToolUse { call, native, .. } = block {
                if let ToolCall::Unknown { provider, .. } = call {
                    *provider = runtime.into();
                }
                if let Some(native) = native {
                    native.provider = runtime.into();
                }
            }
        }
        let at = entry["timestamp"].as_str().and_then(parse);
        time_recorded.push(at.is_some());
        authorship.push(body.authorship);
        messages.push(Message {
            role: body.role,
            ts: at.or(started).unwrap_or_default(),
            content: body.content,
            model: body.model,
            native_id: entry["id"].as_str().map(str::to_owned),
            parent_native_id: entry["parentId"].as_str().map(str::to_owned),
            request_id: None,
            usage: body.usage,
        });
    }
    let meta = OpenSessionMeta {
        id: SessionId::from_parts(runtime.into(), header.id),
        started_at: started.or(last).unwrap_or_default(),
        last_at: last.unwrap_or_default(),
        cwd: header.cwd.filter(|cwd| !cwd.is_empty()).map(Into::into),
        model: header.model.filter(|model| !model.is_empty()).map(str::to_owned),
        title: header.title.filter(|title| !title.is_empty()).map(str::to_owned),
        slug: None,
        parent: None,
        forks: Vec::new(),
        msg_count: messages.len(),
        git_branch: None,
        git_commit: None,
        git_repo: None,
        session_created_at: None,
        agent_id: None,
        is_sidechain: false,
        originator: None,
        cli_version: None,
        tokens: TokenUsage::default(),
        cost_usd: None,
        canonical_source: None,
    };
    json!({"meta": meta, "messages": messages, "record_ids": [], "time_recorded": time_recorded, "authorship": authorship})
}

pub fn entries(conversation: &Value) -> Vec<Value> {
    let Some(messages) = conversation["messages"].as_array() else { return Vec::new() };
    messages
        .iter()
        .enumerate()
        .filter_map(|(index, message)| {
            let role = serde_json::from_value(message["role"].clone()).ok()?;
            let content: Vec<Block> = message["content"]
                .as_array()
                .map(|blocks| blocks.iter().filter_map(|block| serde_json::from_value(block.clone()).ok()).collect())
                .unwrap_or_default();
            let authorship = serde_json::from_value(conversation["authorship"][index].clone()).ok().flatten();
            let result = content.iter().find_map(|block| match block {
                Block::ToolResult { native_id, is_error, .. } => Some((native_id.clone(), *is_error)),
                _ => None,
            });
            let mut value = legacy_message(&CanonicalMessageBodyV1 {
                role,
                content,
                phase: None,
                attribution: None,
                model: message["model"].as_str().map(str::to_owned),
                usage: serde_json::from_value(message["usage"].clone()).ok(),
                authorship,
                facts: None,
            });
            if let Some((id, error)) = result {
                value["toolCallId"] = json!(id);
                value["isError"] = json!(error);
            }
            if authorship == Some(CanonicalMessageAuthorshipV1::MachineContext) {
                value["authorship"] = json!("machine_context");
            }
            let recorded = conversation["time_recorded"][index].as_bool().unwrap_or(false);
            Some(json!({
                "type": "message",
                "id": message["native_id"],
                "parentId": message["parent_native_id"],
                "timestamp": if recorded { message["ts"].clone() } else { Value::Null },
                "message": value,
            }))
        })
        .collect()
}

fn front_matter(out: &mut String, header: &Header<'_>, entries: &[Value], count: usize) {
    let started = header.started_at.and_then(parse);
    let last = entries.iter().filter_map(|entry| entry["timestamp"].as_str().and_then(parse)).chain(started).max();
    out.push_str("---\n");
    let _ = writeln!(out, "session_id: {}", short_id(header));
    if let Some(title) = header.title.filter(|title| !title.is_empty()) {
        let _ = writeln!(out, "title: {title}");
    }
    let _ = writeln!(out, "provider: {}", header.provider);
    if let Some(at) = started {
        let _ = writeln!(out, "started_at: {}", local(at));
    }
    if let Some(at) = last {
        let _ = writeln!(out, "last_at: {}", local(at));
    }
    let _ = writeln!(out, "msg_count: {count}");
    if let Some(model) = header.model.filter(|model| !model.is_empty()) {
        let _ = writeln!(out, "model: {model}");
    }
    if let Some(cwd) = header.cwd.filter(|cwd| !cwd.is_empty()) {
        let _ = writeln!(out, "cwd: {cwd}");
    }
    let _ = writeln!(out, "exported_at: {}", Utc::now().to_rfc3339());
    out.push_str("---\n\n");
}

fn short_id(header: &Header<'_>) -> String {
    format!("{}/{}", header.provider, header.id.chars().take(8).collect::<String>())
}

fn role(entry: &Value) -> Option<&'static str> {
    if entry["type"] != "message" {
        return None;
    }
    match entry["message"]["role"].as_str()? {
        "user" if entry["message"]["authorship"] == "machine_context" => Some("USER · machine context"),
        "user" => Some("USER"),
        "assistant" => Some("ASSISTANT"),
        "system" => Some("SYSTEM"),
        "toolResult" | "tool" => Some("TOOL"),
        "bashExecution" => Some("USER · machine context"),
        _ => None,
    }
}

fn prompt(entry: &Value) -> bool {
    role(entry) == Some("USER")
}

fn parse(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text).ok().map(|at| at.with_timezone(&Utc))
}

fn local(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string()
}

fn message(out: &mut String, entry: &Value) {
    let Some(role) = role(entry) else { return };
    match entry["timestamp"].as_str().and_then(parse) {
        Some(at) => {
            let _ = write!(out, "**{role}** ({})\n\n", local(at));
        }
        None => {
            let _ = write!(out, "**{role}**\n\n");
        }
    }
    let message = &entry["message"];
    if message["role"] == "bashExecution" {
        let _ = writeln!(out, "```bash\n{}\n```", message["command"].as_str().unwrap_or_default());
        if let Some(output) = message["output"].as_str().filter(|output| !output.is_empty()) {
            let _ = writeln!(out, "> {}", preview(output).replace('\n', "\n> "));
        }
        out.push_str("\n---\n\n");
        return;
    }
    let blocks: Vec<&Value> = match &message["content"] {
        Value::Array(blocks) => blocks.iter().collect(),
        Value::Null => Vec::new(),
        content => vec![content],
    };
    if role == "TOOL" {
        if let Some(call) = message["toolCallId"].as_str() {
            let mark = if message["isError"].as_bool().unwrap_or(false) { "ERROR" } else { "OK" };
            let text: Vec<&str> = blocks.iter().filter_map(|block| text(block)).collect();
            let _ = writeln!(out, "> [{mark}] tool_result {call}\n> {}", preview(&text.join("\n")).replace('\n', "\n> "));
            out.push_str("\n---\n\n");
            return;
        }
    }
    for block in blocks {
        if let Some(rendered) = render(block) {
            out.push_str(&rendered);
            out.push('\n');
        }
    }
    out.push_str("\n---\n\n");
}

fn text(block: &Value) -> Option<&str> {
    block.as_str().or_else(|| (block["type"] == "text").then(|| block["text"].as_str()).flatten())
}

fn render(block: &Value) -> Option<String> {
    if let Some(text) = text(block) {
        return Some(text.to_owned());
    }
    match block["type"].as_str()? {
        "thinking" => block["thinking"].as_str().map(|thinking| format!("<thinking>\n{thinking}\n</thinking>")),
        "toolCall" => {
            let name = block["name"].as_str().unwrap_or("tool");
            let arguments = serde_json::to_string_pretty(&block["arguments"]).unwrap_or_default();
            Some(format!("```tool: {name}\n{arguments}\n```"))
        }
        "image" => block["mimeType"].as_str().map(|mime| format!("[image {mime}]")),
        _ => None,
    }
}

fn preview(text: &str) -> String {
    if text.chars().count() <= PREVIEW {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(PREVIEW).collect();
    cut.push_str("\n[... truncated]");
    cut
}
