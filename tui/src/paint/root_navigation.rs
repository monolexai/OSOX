use lib_ui_package::NodeStatus;
use serde_json::Value;

const LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RootNavigationKind { Prompt, Run, Tool }

#[derive(Clone, Debug)]
pub(crate) struct RootNavigationEntry {
    pub id: String,
    pub parent: Option<String>,
    pub kind: RootNavigationKind,
    pub origin: Option<String>,
    pub label: String,
    pub preview: Option<String>,
    pub status: Option<NodeStatus>,
    pub line: Option<usize>,
}

#[derive(Debug, Default)]
pub(super) struct RootNavigation {
    entries: Vec<RootNavigationEntry>,
    current_prompt: Option<String>,
    active_run: Option<String>,
    pub revision: u64,
    pub partial: bool,
}

fn clean(value: &str, limit: usize) -> String {
    let clean: String = value.chars().filter(|c| !c.is_control()
        && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let end = clean.char_indices().map(|(i,_)| i).chain(std::iter::once(clean.len()))
        .take_while(|i| *i <= limit).last().unwrap_or(0);
    clean[..end].to_owned()
}

pub(super) fn verified(event: &Value, session: &str) -> bool {
    !session.is_empty() && event["canonical"]["sessionId"].as_str().is_none_or(|id| id == session)
}

fn short_path(path: &str) -> String {
    let trimmed = path.trim();
    let mut parts = trimmed.rsplit('/');
    match (parts.next(), parts.next()) {
        (Some(file), Some(dir)) if !file.is_empty() && !dir.is_empty() => format!("{dir}/{file}"),
        (Some(file), _) if !file.is_empty() => file.to_owned(),
        _ => trimmed.to_owned(),
    }
}

pub(crate) fn format_tool_label(name: &str, args: &Value) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let pick_str = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| args.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
    };
    let (verb, target) = match lower.as_str() {
        "read" | "read_file" | "view_file" | "cat" => (
            "read",
            pick_str(&["path", "file_path", "filePath", "filename", "target"]).map(short_path),
        ),
        "edit" | "edit_file" | "str_replace" | "replace_file_content" | "multi_replace_file_content" | "patch" | "apply_patch" => (
            "edit",
            pick_str(&["path", "file_path", "filePath", "targetFile", "TargetFile"]).map(short_path),
        ),
        "write" | "write_file" | "write_to_file" | "create_file" => (
            "write",
            pick_str(&["path", "file_path", "filePath", "TargetFile"]).map(short_path),
        ),
        "grep" | "grep_search" | "search" | "rg" | "ripgrep" => (
            "grep",
            pick_str(&["pattern", "query", "Query", "regex", "text"]).map(str::to_owned),
        ),
        "find" | "glob" | "find_by_name" | "list_dir" | "ls" => (
            if lower == "ls" || lower == "list_dir" { "ls" } else { "find" },
            pick_str(&["pattern", "Pattern", "path", "Path", "DirectoryPath", "SearchDirectory"]).map(short_path),
        ),
        "bash" | "shell" | "run_command" | "exec_command" | "terminal" => (
            "bash",
            pick_str(&["command", "CommandLine", "cmd", "script"]).map(|s| s.lines().next().unwrap_or(s).trim().to_owned()),
        ),
        "web_search" | "search_web" | "fetch" | "web_fetch" | "browser" => (
            "web",
            pick_str(&["query", "url", "Url"]).map(str::to_owned),
        ),
        "task" | "agent" | "spawn_agent" | "invoke_subagent" | "subagent" => (
            "agent",
            pick_str(&["role", "Role", "description", "subagent_type", "prompt", "Prompt"]).map(str::to_owned),
        ),
        _ => (
            name.trim(),
            pick_str(&["path", "file_path", "command", "query", "pattern", "url", "description"]).map(str::to_owned),
        ),
    };
    let combined = match target {
        Some(target) if !target.is_empty() => format!("{verb} {target}"),
        _ => verb.to_owned(),
    };
    let out = clean(&combined, 128);
    if out.is_empty() { "tool".into() } else { out }
}

pub(crate) fn format_tool_preview(args: &Value) -> Option<String> {
    let redacted = super::redact(args);
    let Some(map) = redacted.as_object() else {
        let s = clean(&redacted.to_string(), 512);
        return (!s.is_empty() && s != "null").then_some(s);
    };
    let mut lines = Vec::new();
    for (label, keys) in [
        ("path", &["path", "file_path", "filePath", "TargetFile", "DirectoryPath"][..]),
        ("cmd", &["command", "CommandLine", "cmd"][..]),
        ("pat", &["pattern", "query", "Query", "regex"][..]),
        ("url", &["url", "Url"][..]),
        ("task", &["role", "Role", "description", "Prompt", "prompt"][..]),
    ] {
        if let Some(val) = keys.iter().find_map(|k| map.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())) {
            let line = clean(val.lines().next().unwrap_or(val), 200);
            if !line.is_empty() {
                lines.push(format!("{label} {line}"));
            }
        }
    }
    if lines.is_empty() {
        for (k, v) in map.iter().take(4) {
            let val = match v {
                Value::String(s) => clean(s.lines().next().unwrap_or(s), 160),
                Value::Null => continue,
                other => clean(&other.to_string(), 160),
            };
            if !val.is_empty() {
                lines.push(format!("{k} {val}"));
            }
        }
    }
    (!lines.is_empty()).then(|| clean(&lines.join("\n"), 512))
}

impl RootNavigation {
    fn insert(&mut self, entry: RootNavigationEntry) {
        if self.entries.iter().any(|old| old.id == entry.id) { return; }
        let mut required = vec![entry.id.clone()];
        let mut parent = entry.parent.as_ref();
        while let Some(id) = parent {
            required.push(id.clone());
            parent = self.entries.iter().find(|held| &held.id == id).and_then(|held| held.parent.as_ref());
        }
        self.entries.push(entry);
        while self.entries.len() > LIMIT {
            let Some(at) = self.entries.iter().position(|held| !required.contains(&held.id)
                && !self.entries.iter().any(|child| child.parent.as_ref() == Some(&held.id))) else {
                self.entries.pop(); self.partial = true; return;
            };
            let mut parent = self.entries.remove(at).parent;
            self.partial = true;
            while let Some(id) = parent {
                if required.contains(&id) || self.entries.iter().any(|child| child.parent.as_ref() == Some(&id)) { break; }
                let Some(at) = self.entries.iter().position(|held| held.id == id) else { break; };
                parent = self.entries.remove(at).parent;
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn user(&mut self, id: &str, line: usize, text: &str) {
        let key = format!("p:{id}");
        if self.entries.iter().any(|entry| entry.id == key) { return; }
        self.current_prompt = Some(key.clone());
        self.active_run = None;
        let label = clean(text, 128);
        self.insert(RootNavigationEntry { id: key, parent: None, kind: RootNavigationKind::Prompt,
            origin: Some(format!("root-user:{id}")), label: if label.is_empty() { "prompt".into() } else { label },
            preview: Some(clean(text, 512)), status: None, line: Some(line) });
    }

    pub(super) fn run(&mut self, id: &str) {
        let key = format!("r:{id}");
        if self.entries.iter().any(|entry| entry.id == key) { self.active_run = Some(key); return; }
        let parent = self.current_prompt.clone().filter(|id| self.entries.iter().any(|entry| &entry.id == id));
        let origin = parent.as_ref().and_then(|id| self.entries.iter().find(|entry| &entry.id == id)).and_then(|entry| entry.origin.clone());
        self.insert(RootNavigationEntry { id: key.clone(), parent, kind: RootNavigationKind::Run,
            origin, label: "run".into(), preview: None, status: None, line: None });
        self.active_run = Some(key);
    }

    pub(super) fn message_run(&mut self, id: &str) {
        if self.active_run.is_none() { self.run(&format!("message:{id}")); }
    }

    pub(super) fn user_at(&self, line: usize) -> Option<&str> {
        self.entries.iter().find(|entry| entry.kind == RootNavigationKind::Prompt && entry.line == Some(line))
            .and_then(|entry| entry.id.strip_prefix("p:"))
    }

    pub(super) fn end_run(&mut self, id: &str) {
        if self.active_run.as_deref() == Some(format!("r:{id}").as_str()) { self.active_run = None; }
    }

    pub(super) fn tool(&mut self, id: &str, name: &str, args: &Value) {
        let parent = self.current_prompt.clone().or_else(|| self.active_run.clone())
            .filter(|id| self.entries.iter().any(|entry| &entry.id == id));
        let label = format_tool_label(name, args);
        let preview = format_tool_preview(args);
        self.insert(RootNavigationEntry { id: format!("t:{id}"), parent, kind: RootNavigationKind::Tool,
            origin: Some(format!("root-tool:{id}")), label,
            preview, status: Some(NodeStatus::Running), line: None });
    }

    pub(super) fn finish_tool(&mut self, id: &str, event: &Value) {
        let key = format!("t:{id}");
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == key) else { return; };
        use ox_protocol::ui::ToolCardState;
        let explicit = event.get("cardState").or_else(|| event.get("result").and_then(|r| r.get("cardState")));
        let state = explicit.and_then(|state| serde_json::from_value::<ToolCardState>(state.clone()).ok());
        let status = match state {
            Some(ToolCardState::Success) => NodeStatus::Succeeded,
            Some(ToolCardState::Error | ToolCardState::TimedOut) => NodeStatus::Failed,
            Some(ToolCardState::Cancelled | ToolCardState::Interrupted) => NodeStatus::Cancelled,
            Some(ToolCardState::Pending | ToolCardState::Background) => NodeStatus::Running,
            Some(ToolCardState::SettledUnknown) => NodeStatus::Unavailable,
            None if explicit.is_some() => NodeStatus::Unavailable,
            None if event["isError"] == true || event["result"]["isError"] == true => NodeStatus::Failed,
            None => NodeStatus::Succeeded,
        };
        if entry.status != Some(status) { entry.status = Some(status); self.revision = self.revision.wrapping_add(1); }
    }

    pub(super) fn remove_replaced(&mut self, start: usize, end: usize, new_len: usize) {
        let mut removed: Vec<String> = self.entries.iter().filter(|entry| entry.kind == RootNavigationKind::Prompt
            && entry.line.is_some_and(|line| line >= start && line < end && (line != start || new_len == 0)))
            .map(|entry| entry.id.clone()).collect();
        if removed.is_empty() { return; }
        loop {
            let descendants: Vec<_> = self.entries.iter().filter(|entry| !removed.contains(&entry.id)
                && entry.parent.as_ref().is_some_and(|parent| removed.contains(parent)))
                .map(|entry| entry.id.clone()).collect();
            if descendants.is_empty() { break; }
            removed.extend(descendants);
        }
        self.entries.retain(|entry| !removed.contains(&entry.id));
        if self.current_prompt.as_ref().is_some_and(|id| removed.contains(id)) { self.current_prompt = None; }
        if self.active_run.as_ref().is_some_and(|id| removed.contains(id)) { self.active_run = None; }
        self.partial = true; self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn nudge(&mut self, from: usize, delta: i32) {
        for entry in &mut self.entries {
            if let Some(line) = entry.line.as_mut().filter(|line| **line >= from) { *line = super::add_delta(*line, delta); }
        }
    }

    pub(super) fn entries(&self) -> &[RootNavigationEntry] { &self.entries }
}

impl super::Transcript {
    pub(crate) fn root_navigation_revision(&self) -> u64 { self.root_navigation.revision }
    pub(crate) fn root_navigation_entries(&self) -> &[RootNavigationEntry] { self.root_navigation.entries() }

    pub(crate) fn root_navigation_line(&self, origin: &str) -> Option<usize> {
        if let Some(id) = origin.strip_prefix("root-user:") {
            return self.root_navigation.entries().iter().find(|entry|
                entry.kind == RootNavigationKind::Prompt && entry.id == format!("p:{id}"))
                .and_then(|entry| entry.line).filter(|line| *line < self.lines.len());
        }
        let id = origin.strip_prefix("root-tool:")?;
        if self.hide_tool_activity { return None; }
        let anchor = if self.tool_spans.contains_key(id) { Some(id) }
            else if self.exploration.contains(id) { self.exploration.anchor_id() }
            else { self.closed_explorations.iter().find(|(_, group)| group.contains(id)).map(|(anchor, _)| anchor.as_str()) };
        anchor.and_then(|anchor| self.tool_spans.get(anchor)).map(|span| span.0)
            .filter(|line| *line < self.lines.len())
    }
}

