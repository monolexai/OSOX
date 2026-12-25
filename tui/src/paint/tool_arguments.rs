use super::Transcript;
use serde_json::Value;

const ANCHOR: &str = "__arguments_";

#[derive(Debug, Default)]
pub(super) struct Call {
    id: String,
    name: String,
    raw: String,
    writing: bool,
    pending: bool,
    gap: bool,
}

#[derive(Debug, Default)]
pub(super) struct ToolArguments {
    calls: Vec<Call>,
}

impl ToolArguments {
    pub(super) fn receive(&mut self, event: &Value) -> bool {
        let Some(id) = event["tool_call_id"].as_str().filter(|id| !id.is_empty()) else { return false; };
        let offset = event["offset"].as_u64().unwrap_or(0) as usize;
        let at = match self.calls.iter().position(|call| call.id == id) {
            Some(at) => at,
            None if offset == 0 => {
                self.calls.push(Call { id: id.to_owned(), ..Call::default() });
                self.calls.len() - 1
            }
            None => return false,
        };
        if offset == 0 {
            self.calls[at].name = event["tool_name"].as_str().unwrap_or("").to_owned();
            self.calls[at].raw.clear();
        }
        if self.calls[at].raw.len() != offset { return false; }
        self.calls[at].raw.push_str(event["delta"].as_str().unwrap_or(""));
        for (index, call) in self.calls.iter_mut().enumerate() {
            let writing = index == at;
            call.pending |= writing || call.writing;
            call.writing = writing;
        }
        true
    }

    pub(super) fn pending(&self) -> bool {
        self.calls.iter().any(|call| call.pending)
    }
}

impl Call {
    fn lines(&self, cwd: &str) -> Option<Vec<String>> {
        if matches!(self.name.as_str(), "read" | "ls" | "grep" | "find") { return None; }
        let (path, text) = written(&self.raw);
        let path = path.map(|path: String| std::path::Path::new(&path).strip_prefix(cwd)
            .map_or_else(|_| crate::sidebar::model::tilde(&path), |path| path.display().to_string()));
        let title = match self.name.as_str() {
            "write" => format!("Writing {}", path.as_deref().unwrap_or("file")),
            "edit" => format!("Editing {}", path.as_deref().unwrap_or("file")),
            "bash" | "powershell" => "Writing command".to_owned(),
            "mcp_call" => format!("Preparing {}", server_call(&self.raw).unwrap_or_else(|| "a call".into())),
            name => format!("Preparing {name}"),
        };
        let waiting = if self.writing { String::new() } else { format!("{}waiting", crate::glyphs::separator()) };
        let mut lines = vec![format!("{}{waiting}", super::safe_output(&title))];
        lines.extend(super::safe_output(&text.unwrap_or_default()).lines().map(str::to_owned));
        Some(lines)
    }
}

fn server_call(raw: &str) -> Option<String> {
    let word = |key: &str| {
        let mut parts = raw.split_once(&format!("\"{key}\""))?.1.split('"').skip(1);
        parts.next().filter(|_| parts.next().is_some())
    };
    Some(format!("{}.{}", word("server")?, word("tool")?))
}

fn written(raw: &str) -> (Option<String>, Option<String>) {
    let bytes = raw.as_bytes();
    let (mut path, mut text) = (None, None);
    let mut objects = Vec::new();
    let mut key_expected = false;
    let mut key = None::<String>;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let end = string_end(bytes, at);
                let string = &raw[at..end.unwrap_or(raw.len())];
                if key_expected {
                    key = end.and_then(|_| serde_json::from_str(string).ok());
                    key_expected = false;
                } else {
                    match key.as_deref() {
                        Some("path" | "file_path") if end.is_some() && objects.len() == 1 => path = serde_json::from_str(string).ok(),
                        Some("content" | "command" | "newText" | "new_text" | "replacement" | "insert" | "code" | "patch"
                            | "task" | "prompt" | "text") => text = Some(string),
                        _ => {}
                    }
                }
                at += string.len();
                continue;
            }
            opening @ (b'{' | b'[') => { objects.push(opening == b'{'); key_expected = opening == b'{'; key = None; }
            b'}' | b']' => { objects.pop(); key_expected = false; key = None; }
            b',' => { key_expected = objects.last() == Some(&true); key = None; }
            _ => {}
        }
        at += 1;
    }
    (path, text.and_then(unfinished_string))
}

fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

fn unfinished_string(raw: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str(raw) { return Some(value); }
    let mut end = raw.len();
    for _ in 0..=12 {
        if let Ok(value) = serde_json::from_str(&format!("{}\"", &raw[..end])) { return Some(value); }
        end = raw[..end].char_indices().next_back().filter(|(start, _)| *start > 0)?.0;
    }
    None
}

impl Transcript {
    pub(super) fn paint_tool_arguments(&mut self) {
        for at in 0..self.tool_arguments.calls.len() {
            let call = &mut self.tool_arguments.calls[at];
            if !std::mem::take(&mut call.pending) { continue; }
            let Some(full) = call.lines(&self.cwd) else { continue; };
            let anchor = format!("{ANCHOR}{}", call.id);
            let lines = self.tool_layout(&anchor, &full);
            let (known, end) = (self.tool_spans.get(&anchor).copied(), self.lines.len());
            let mut span = known;
            self.replace_layout_span(&mut span, lines);
            if let Some(span) = span {
                if known.is_none() { self.tool_arguments.calls[at].gap = span.0 > end; }
                self.tool_spans.insert(anchor.clone(), span);
            }
            self.tool_full.insert(anchor, full);
        }
    }

    pub(super) fn tool_argument_lines(&self, id: &str, full: &[String]) -> Option<Vec<crate::ui::layout::Line>> {
        if !id.starts_with(ANCHOR) { return None; }
        let (header, body) = full.split_first()?;
        let (verb, subject) = header.split_once(' ')?;
        let badge = crate::ui::execution::badge(true, false, Some(verb), crate::ui::execution::color());
        let row_limit = crate::ui::execution::output_row_limit(self.card_expanded(id), self.tool_output_rows(), false);
        Some(crate::ui::blocks::folded_card(subject.to_owned(), body, Some(badge), crate::ui::blocks::Body::Result, row_limit)
            .into_iter().map(|line| line.padded(self.output_pad)).collect())
    }

    pub(super) fn start_tool_arguments(&mut self, id: &str) {
        if !self.tool_arguments.calls.iter().any(|call| call.id == id) { return; }
        let mut calls = self.clear_tool_arguments();
        calls.retain_mut(|call| {
            call.writing = false;
            call.pending = true;
            call.id != id
        });
        self.tool_arguments.calls = calls;
    }

    pub(super) fn clear_tool_arguments(&mut self) -> Vec<Call> {
        let calls = std::mem::take(&mut self.tool_arguments.calls);
        for call in calls.iter().rev() {
            let anchor = format!("{ANCHOR}{}", call.id);
            self.tool_full.remove(&anchor);
            self.tool_sources.remove(&anchor);
            let Some((start, end)) = self.tool_spans.remove(&anchor) else { continue; };
            self.clear_span(&mut Some((start - usize::from(call.gap), end)));
        }
        calls
    }
}
