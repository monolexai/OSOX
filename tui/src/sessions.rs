use crate::selector::Item;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

pub fn native_resume_items(rows: Vec<ox_protocol::ui::SessionListEntry>) -> Vec<Item> {
    let mut items: Vec<Item> = rows.into_iter().map(|row| {
        let name = row.name.filter(|name| !name.is_empty()).unwrap_or_default();
        let first = row.first_message.filter(|first| !first.is_empty());
        let label = if name.is_empty() {
            first.clone().unwrap_or_else(|| "(no messages)".into())
        } else {
            name.clone()
        };
        Item {
            value: row.id.clone(),
            label,
            description: row.id,
            help: name,
            copy: row.cwd,
            modified: row.updated_at.as_deref().and_then(native_millis).unwrap_or(0),
            messages: row.message_count.unwrap_or(0),
            search: first.unwrap_or_default(),
            status: if row.current { "current".into() } else { String::new() },
            parent: row.parent_session.unwrap_or_default(),
            ..Default::default()
        }
    }).collect();
    items.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.value.cmp(&b.value)));
    items
}

fn native_millis(raw: &str) -> Option<u64> {
    let digits = raw.trim();
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return digits.parse().ok();
    }
    parse_iso_millis(raw)
}

pub fn list_resume_items() -> Vec<Item> {
    let root = sessions_root();
    let mut files = Vec::new();
    collect_jsonl(&root, &root, 0, &mut files);
    files_to_items(files, &[])
}

pub fn list_current_resume_items(cwd: &Path, known: &[Item]) -> Vec<Item> {
    let cwd = resolve_path(cwd);
    let dir = current_session_dir(&cwd);
    let default_dir = default_session_dir_path(&cwd);
    let mut files = Vec::new();
    collect_jsonl_dir(&dir, &dir, &mut files);
    let mut items = files_to_items(files, known);
    if dir != default_dir {
        items.retain(|item| session_cwd_matches(&item.copy, &cwd));
    }
    items
}

pub fn list_all_resume_items() -> Vec<Item> {
    files_to_items(all_resume_files(), &[])
}

pub(crate) fn all_resume_files() -> Vec<(PathBuf, SystemTime, String)> {
    let cwd = resolved_cwd();
    let mut files = Vec::new();
    if uses_default_session_dir(&cwd) {
        let root = get_sessions_dir();
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect_jsonl_dir(&path, &root, &mut files);
                }
            }
        }
    } else {
        let dir = current_session_dir(&cwd);
        collect_jsonl_dir(&dir, &dir, &mut files);
    }
    files
}

pub(crate) fn agent_dir() -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    ox_protocol::paths::ox_root(&crate::home::directory().unwrap_or_else(|| ".".into()))
}

#[must_use]
pub fn format_resume_command(session_id: &str, session_file: &str, tty: bool) -> Option<String> {
    if !tty || session_id.is_empty() || session_file.is_empty() {
        return None;
    }
    if !Path::new(session_file).is_file() {
        return None;
    }
    let mut args = vec!["ox".to_string()];
    if let Ok(dir) = env::var("OX_CODING_AGENT_SESSION_DIR") {
        if !dir.is_empty() {
            args.push("--session-dir".into());
            args.push(quote_if_needed(&dir));
        }
    }
    args.push("--session".into());
    args.push(session_id.to_string());
    Some(args.join(" "))
}

pub fn take_session_flags(
    args: &[String],
) -> Result<(Option<String>, Option<String>, bool, Vec<String>), String> {
    let mut session = None;
    let mut session_dir = None;
    let mut new = false;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--session" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "--session needs a session id".to_string())?;
                session = Some(value.clone());
                i += 2;
            }
            "--session-dir" => {
                let value = args
                    .get(i + 1)
                    .ok_or_else(|| "--session-dir needs a directory".to_string())?;
                session_dir = Some(value.clone());
                i += 2;
            }
            "--new" => {
                new = true;
                i += 1;
            }
            _ => {
                rest.push(args[i].clone());
                i += 1;
            }
        }
    }
    Ok((session, session_dir, new, rest))
}

pub(crate) fn take_start_flags(mut args: Vec<String>) -> Result<(Vec<String>, Vec<String>), String> {
    let mut start = Vec::new();
    while args.first().is_some_and(|flag| matches!(flag.as_str(), "--model" | "--thinking")) {
        if args.len() < 2 {
            return Err(format!("{} needs a value", args[0]));
        }
        start.extend(args.drain(..2));
    }
    Ok((start, args))
}

fn quote_if_needed(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|ch| matches!(ch, 'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' | '.' | '/' | '~' | ':' | '@'))
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', r"'\''"))
}

pub(crate) fn sessions_root() -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_SESSION_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(dir) = env::var("OX_CODING_AGENT_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("sessions");
        }
    }
    get_sessions_dir()
}

pub(crate) fn holding_conversation(value: &str) -> Option<PathBuf> {
    let child = format!("child_{value}.jsonl");
    let root = sessions_root();
    std::iter::once(root.clone())
        .chain(fs::read_dir(&root).into_iter().flatten().flatten().map(|entry| entry.path()))
        .flat_map(|folder| fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("agents") && path.join(&child).is_file())
        .map(|agents| agents.with_extension("jsonl"))
        .find(|journal| journal.is_file())
}

fn files_to_items(files: Vec<(PathBuf, SystemTime, String)>, known: &[Item]) -> Vec<Item> {
    let mut items: Vec<Item> = files
        .into_iter()
        .map(|(path, modified, rel)| {
            let value = path.to_string_lossy().into_owned();
            if let Some(item) = known.iter().find(|item| item.value == value) {
                return Item { description: rel, ..item.clone() };
            }
            let text = fs::read_to_string(&path).unwrap_or_default();
            let name = session_display_name(&text);
            let cwd = session_header_cwd(&text).unwrap_or_default();
            let preview = session_preview(&text);
            let first = if preview.first.is_empty() {
                "(no messages)".to_string()
            } else {
                preview.first
            };
            let file_ms = modified
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            let modified_ms = if preview.activity > 0 {
                preview.activity
            } else if preview.header_time > 0 {
                preview.header_time
            } else {
                file_ms
            };
            Item {
                value,
                label: name.clone().filter(|n| !n.is_empty()).unwrap_or(first),
                description: rel,
                help: name.unwrap_or_default(),
                copy: cwd,
                parent: session_header_parent(&text).unwrap_or_default(),
                modified: modified_ms,
                messages: preview.messages,
                search: preview.search,
                ..Default::default()
            }
        })
        .collect();
    items.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.value.cmp(&b.value)));
    items
}

pub fn live_item_with_occupancy(
    socket: &Path,
    session_file: &str,
    cwd: &str,
    session_id: &str,
    attached: bool,
) -> Item {
    let path = Path::new(session_file);
    let preview = if path.is_file() {
        live_preview(path)
    } else {
        LivePreview::default()
    };
    item_from(preview, socket, cwd, session_id, attached)
}

pub(crate) fn history_item(session_file: &str) -> Item {
    let preview = live_preview(Path::new(session_file));
    let cwd = preview.cwd.clone();
    let parent = preview.parent.clone();
    let mut item = item_from(preview, Path::new(""), &cwd, session_file, false);
    item.value = session_file.to_owned();
    item.parent = parent;
    item.status = "history".into();
    item
}

fn item_from(
    preview: LivePreview,
    socket: &Path,
    cwd: &str,
    session_id: &str,
    attached: bool,
) -> Item {
    let first = preview.first;
    let named = preview.name.filter(|name| !name.is_empty());
    let label = named
        .clone()
        .or_else(|| (!first.is_empty()).then_some(first.clone()))
        .unwrap_or_else(|| {
            if cwd.is_empty() {
                session_id.to_string()
            } else {
                cwd.to_string()
            }
        });
    let modified = if preview.activity > 0 {
        preview.activity
    } else {
        preview.header_time
    };
    Item {
        value: socket.to_string_lossy().into_owned(),
        label,
        description: first,
        help: named.unwrap_or_default(),
        copy: cwd.to_string(),
        last: preview.last,
        prefix: preview.provider,
        messages: preview.messages,
        modified,
        model: preview.model,
        status: if attached {
            "attached".into()
        } else {
            preview.status
        },
        ..Default::default()
    }
}

#[derive(Clone, Default)]
struct LivePreview {
    name: Option<String>,
    first: String,
    last: String,
    messages: u32,
    activity: u64,
    header_time: u64,
    provider: String,
    model: String,
    status: String,
    cwd: String,
    parent: String,
}

fn live_preview(path: &Path) -> LivePreview {
    let mut preview = LivePreview::default();
    let before = fs::metadata(path).ok();
    let Ok(text) = fs::read_to_string(path) else {
        return preview;
    };
    let after = fs::metadata(path).ok();
    let grew = match (before.as_ref(), after.as_ref()) {
        (Some(before), Some(after)) => {
            before.len() != after.len()
                || before.modified().ok() != after.modified().ok()
        }
        _ => false,
    };
    let incomplete = !text.is_empty() && !text.ends_with('\n');
    let mut fold = Fold::default();
    for line in text.lines() {
        fold.line(&mut preview, line);
    }
    preview.status = journal_status(grew, incomplete, fold.open, &fold.last_role);
    preview
}

#[derive(Default)]
struct Fold {
    open: bool,
    last_role: String,
}

fn journal_status(grew: bool, incomplete: bool, open: bool, last_role: &str) -> String {
    if grew || incomplete || open {
        "working".into()
    } else if last_role == "user" {
        "waiting".into()
    } else {
        String::new()
    }
}

impl Fold {
    fn line(&mut self, preview: &mut LivePreview, line: &str) {
        let (open, last_role) = (&mut self.open, &mut self.last_role);
        if let Ok(raw) = serde_json::from_str::<serde_json::Value>(line) {
            note_live_turn(&raw, open);
        }
        let Some(value) = ox_protocol::canonical::inspect_line(line) else {
            return;
        };
        let typ = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if typ == "session" {
            if let Some(ms) = json_timestamp_ms(value.get("timestamp")) {
                preview.header_time = ms;
            }
            if preview.cwd.is_empty() {
                preview.cwd = value.get("cwd").and_then(|v| v.as_str()).unwrap_or("").to_string();
            }
            if preview.parent.is_empty() {
                preview.parent = value.get("parentSession").and_then(|v| v.as_str()).unwrap_or("").to_string();
            }
            return;
        }
        if typ == "session_info" || typ == "sessionInfo" {
            if let Some(name) = value
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                preview.name = Some(name.to_string());
            }
            return;
        }
        if typ == "model_change" {
            if let Some(provider) = value.get("provider").and_then(|v| v.as_str()) {
                if !provider.is_empty() {
                    preview.provider = provider.to_string();
                }
            }
            if let Some(model) = value.get("modelId").and_then(|v| v.as_str()) {
                if !model.is_empty() {
                    preview.model = model.to_string();
                }
            }
            return;
        }
        if typ != "message" {
            return;
        }
        preview.messages = preview.messages.saturating_add(1);
        let Some(message) = value.get("message") else {
            return;
        };
        if let Some(ms) = message_activity_ms(&value, message) {
            preview.activity = preview.activity.max(ms);
        }
        let role = message.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if role == "user" || role == "assistant" {
            *last_role = role.to_string();
        }
        if role == "assistant" {
            if let Some(provider) = message.get("provider").and_then(|v| v.as_str()) {
                if !provider.is_empty() {
                    preview.provider = provider.to_string();
                }
            }
            if let Some(model) = message.get("model").and_then(|v| v.as_str()) {
                if !model.is_empty() {
                    preview.model = model.to_string();
                }
            }
        }
        let Some(text) = message_text(message) else {
            return;
        };
        if role == "user" && preview.first.is_empty() {
            preview.first = preview_snip(&text, 1);
        } else if role == "assistant" {
            preview.last = preview_snip(&text, 3);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct JournalTail {
    pub(crate) messages: u32,
    pub(crate) status: String,
}

#[derive(Default)]
pub(crate) struct Journals {
    seen: std::collections::HashMap<PathBuf, Read>,
}

struct Read {
    stamp: (Option<SystemTime>, u64),
    offset: u64,
    preview: LivePreview,
    fold: Fold,
    incomplete: bool,
    grew: bool,
}

impl Journals {
    pub(crate) fn tail(&mut self, session_file: &str) -> JournalTail {
        let preview = self.preview(session_file);
        JournalTail { messages: preview.messages, status: preview.status }
    }

    fn preview(&mut self, session_file: &str) -> LivePreview {
        let path = Path::new(session_file);
        let Ok(meta) = fs::metadata(path) else {
            self.seen.remove(path);
            return LivePreview::default();
        };
        if !meta.is_file() {
            return LivePreview::default();
        }
        let stamp = (meta.modified().ok(), meta.len());
        if let Some(read) = self.seen.get(path) {
            if read.stamp == stamp {
                return read.finished();
            }
        }
        let mut read = match self.seen.remove(path) {
            Some(read) if meta.len() >= read.offset => read,
            _ => Read {
                stamp,
                offset: 0,
                preview: LivePreview::default(),
                fold: Fold::default(),
                incomplete: false,
                grew: false,
            },
        };
        read.stamp = stamp;
        let chunk = read_from(path, read.offset).unwrap_or_default();
        let after = fs::metadata(path).ok();
        read.grew = after.as_ref().is_none_or(|after| {
            after.len() != meta.len() || after.modified().ok() != meta.modified().ok()
        });
        let folded = chunk.rfind('\n').map_or(0, |index| index + 1);
        for line in chunk[..folded].lines() {
            read.fold.line(&mut read.preview, line);
        }
        read.offset += u64::try_from(folded).unwrap_or(0);
        read.incomplete = folded < chunk.len();
        let preview = read.finished();
        self.seen.insert(path.to_path_buf(), read);
        preview
    }
}

impl Read {
    fn finished(&self) -> LivePreview {
        let mut preview = self.preview.clone();
        preview.status =
            journal_status(self.grew, self.incomplete, self.fold.open, &self.fold.last_role);
        preview
    }
}

#[derive(Default)]
pub(crate) struct JournalTails {
    readers: std::collections::HashMap<PathBuf, TailReader>,
}

struct TailReader {
    ask: std::sync::mpsc::Sender<()>,
    answers: std::sync::mpsc::Receiver<JournalTail>,
    tail: JournalTail,
    asked: bool,
    moved: bool,
}

impl JournalTails {
    pub(crate) fn unchanged(&mut self, session_file: &str) -> bool {
        !self.reader(session_file).moved
    }

    pub(crate) fn tail(&mut self, session_file: &str) -> JournalTail {
        let reader = self.reader(session_file);
        reader.moved = false;
        reader.tail.clone()
    }

    pub(crate) fn keep<'a>(&mut self, session_files: impl Iterator<Item = &'a str>) {
        let kept: Vec<&Path> = session_files.map(Path::new).collect();
        self.readers.retain(|path, _| kept.contains(&path.as_path()));
    }

    fn reader(&mut self, session_file: &str) -> &mut TailReader {
        let reader = self
            .readers
            .entry(PathBuf::from(session_file))
            .or_insert_with(|| TailReader::start(session_file));
        for tail in reader.answers.try_iter() {
            reader.asked = false;
            if tail != reader.tail {
                reader.tail = tail;
                reader.moved = true;
            }
        }
        if !reader.asked {
            reader.asked = reader.ask.send(()).is_ok();
        }
        reader
    }
}

impl TailReader {
    fn start(session_file: &str) -> Self {
        let (ask, asks) = std::sync::mpsc::channel();
        let (answer, answers) = std::sync::mpsc::channel();
        let session_file = session_file.to_owned();
        let _ = std::thread::Builder::new().name("journal-tail".into()).spawn(move || {
            let mut journals = Journals::default();
            while asks.recv().is_ok() {
                if answer.send(journals.tail(&session_file)).is_err() {
                    return;
                }
            }
        });
        Self { ask, answers, tail: JournalTail::default(), asked: false, moved: false }
    }
}

fn read_from(path: &Path, offset: u64) -> Option<String> {
    use std::io::{Read as _, Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).ok()?;
    }
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    Some(text)
}

fn note_live_turn(raw: &serde_json::Value, open: &mut bool) {
    if raw.get("schema").and_then(|value| value.as_str()) != Some(ox_protocol::canonical::journal::SCHEMA) {
        return;
    }
    let body = &raw["body"];
    match body.get("kind").and_then(|value| value.as_str()) {
        Some("message_started" | "block_delta" | "tool_admitted" | "tool_started") => {
            *open = true;
        }
        Some("message_completed" | "message_interrupted") => {
            *open = false;
        }
        Some("lifecycle") => match body.get("name").and_then(|value| value.as_str()) {
            Some("output_turn_started" | "agent_start" | "tool_started" | "tool_output") => {
                *open = true;
            }
            Some("output_turn_completed" | "agent_settled") => {
                *open = false;
            }
            _ => {}
        },
        _ => {}
    }
}

fn preview_snip(text: &str, lines: usize) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(lines)
        .map(|line| {
            const MAX: usize = 160;
            if line.chars().count() <= MAX {
                return line.to_string();
            }
            let mut out: String = line.chars().take(MAX.saturating_sub(1)).collect();
            out.push('…');
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn get_sessions_dir() -> PathBuf {
    let home = crate::home::directory().unwrap_or_else(|| ".".into());
    let agent = env::var("OX_CODING_AGENT_DIR")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    ox_protocol::paths::sessions_root(&home, agent.as_deref())
}

fn current_session_dir(cwd: &Path) -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_SESSION_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    default_session_dir_path(cwd)
}

fn uses_default_session_dir(cwd: &Path) -> bool {
    current_session_dir(cwd) == default_session_dir_path(cwd)
}

fn default_session_dir_path(cwd: &Path) -> PathBuf {
    get_sessions_dir().join(encoded_cwd_name(cwd))
}

fn encoded_cwd_name(cwd: &Path) -> String {
    let resolved = resolve_path(cwd);
    ox_protocol::paths::encoded_cwd(&resolved)
}

fn resolved_cwd() -> PathBuf {
    resolve_path(&env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn resolve_path(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn session_cwd_matches(session_cwd: &str, resolved_cwd: &Path) -> bool {
    if session_cwd.is_empty() {
        return false;
    }
    resolve_path(Path::new(session_cwd)) == resolved_cwd
}

fn session_display_name(text: &str) -> Option<String> {
    for line in text.lines().rev().take(40).chain(text.lines().take(40)) {
        let Some(value) = ox_protocol::canonical::inspect_line(line) else {
            continue;
        };
        let typ = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if typ == "session_info" || typ == "sessionInfo" {
            if let Some(name) = value.get("name").and_then(|v| v.as_str()) {
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

struct SessionPreview {
    first: String,
    messages: u32,
    search: String,
    activity: u64,
    header_time: u64,
}

fn session_preview(text: &str) -> SessionPreview {
    let mut preview = SessionPreview {
        first: String::new(),
        messages: 0,
        search: String::new(),
        activity: 0,
        header_time: 0,
    };
    for line in text.lines() {
        let Some(value) = ox_protocol::canonical::inspect_line(line) else {
            continue;
        };
        match value.get("type").and_then(|v| v.as_str()) {
            Some("session") => {
                if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                    if !id.is_empty() {
                        preview.search.push_str(id);
                        preview.search.push(' ');
                    }
                }
                if let Some(ms) = json_timestamp_ms(value.get("timestamp")) {
                    preview.header_time = ms;
                }
            }
            Some("message") => {
                preview.messages = preview.messages.saturating_add(1);
                let Some(message) = value.get("message") else {
                    continue;
                };
                if let Some(ms) = message_activity_ms(&value, message) {
                    preview.activity = preview.activity.max(ms);
                }
                let Some(text) = message_text(message) else {
                    continue;
                };
                if !preview.search.is_empty() && !preview.search.ends_with(' ') {
                    preview.search.push(' ');
                }
                preview.search.push_str(&text);
                let role = message.get("role").and_then(|v| v.as_str()).unwrap_or("");
                if preview.first.is_empty() && role == "user" {
                    preview.first = text;
                }
            }
            _ => {}
        }
    }
    preview
}

fn message_text(message: &serde_json::Value) -> Option<String> {
    let role = message.get("role").and_then(|v| v.as_str())?;
    if role != "user" && role != "assistant" {
        return None;
    }
    let content = message.get("content")?;
    if let Some(text) = content.as_str() {
        let trimmed = text.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_string());
    }
    let mut out = String::new();
    if let Some(parts) = content.as_array() {
        for part in parts {
            if part.get("type").and_then(|v| v.as_str()) != Some("text") {
                continue;
            }
            if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(text);
            }
        }
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn message_activity_ms(entry: &serde_json::Value, message: &serde_json::Value) -> Option<u64> {
    let role = message.get("role").and_then(|v| v.as_str())?;
    if role != "user" && role != "assistant" {
        return None;
    }
    json_timestamp_ms(message.get("timestamp"))
        .or_else(|| json_timestamp_ms(entry.get("timestamp")))
}

pub(crate) fn json_timestamp_ms(value: Option<&serde_json::Value>) -> Option<u64> {
    let value = value?;
    if let Some(n) = value.as_u64() {
        return Some(normalize_epoch_ms(n));
    }
    if let Some(n) = value.as_i64() {
        return Some(normalize_epoch_ms(u64::try_from(n).ok()?));
    }
    if let Some(n) = value.as_f64() {
        if n.is_finite() && n >= 0.0 {
            return Some(normalize_epoch_ms(n as u64));
        }
    }
    parse_iso_millis(value.as_str()?)
}

fn normalize_epoch_ms(n: u64) -> u64 {
    if n < 1_000_000_000_000 {
        n.saturating_mul(1000)
    } else {
        n
    }
}

fn parse_iso_millis(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let raw = raw.strip_suffix('Z').unwrap_or(raw);
    let (date, time) = raw.split_once('T')?;
    let mut dates = date.split('-');
    let year: i32 = dates.next()?.parse().ok()?;
    let month: u32 = dates.next()?.parse().ok()?;
    let day: u32 = dates.next()?.parse().ok()?;
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut times = hms.split(':');
    let hour: u32 = times.next()?.parse().ok()?;
    let min: u32 = times.next()?.parse().ok()?;
    let sec: u32 = times.next()?.parse().ok()?;
    let mut millis: u32 = 0;
    for (i, ch) in frac.chars().take(3).enumerate() {
        let digit = ch.to_digit(10)?;
        millis += digit * 10u32.pow(2 - i as u32);
    }
    unix_millis_from_civil(year, month, day, hour, min, sec, millis)
}

fn unix_millis_from_civil(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
    millis: u32,
) -> Option<u64> {
    if !(1..=12).contains(&month) || hour > 23 || min > 59 || sec > 60 || millis > 999 {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = u32::try_from(y - era * 400).ok()?;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = i64::from(era) * 146097 + i64::from(doe) - 719468;
    let secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec);
    u64::try_from(secs.checked_mul(1000)? + i64::from(millis)).ok()
}

pub(crate) fn session_header_id(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let file = fs::File::open(path).ok()?;
    std::io::BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| ox_protocol::canonical::inspect_line(&line))
        .find(|value| value["type"] == "session")?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

fn session_header_parent(text: &str) -> Option<String> {
    for line in text.lines().take(40) {
        let Some(value) = ox_protocol::canonical::inspect_line(line) else {
            continue;
        };
        if value.get("type").and_then(|v| v.as_str()) != Some("session") {
            continue;
        }
        let parent = value
            .get("parentSession")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if parent.is_empty() {
            return None;
        }
        return Some(parent.to_string());
    }
    None
}

fn session_header_cwd(text: &str) -> Option<String> {
    for line in text.lines().take(40) {
        let Some(value) = ox_protocol::canonical::inspect_line(line) else {
            continue;
        };
        if value.get("type").and_then(|v| v.as_str()) != Some("session") {
            continue;
        }
        let cwd = value.get("cwd").and_then(|v| v.as_str()).unwrap_or("");
        if cwd.is_empty() {
            return None;
        }
        return Some(cwd.to_string());
    }
    None
}

fn collect_jsonl_dir(dir: &Path, root: &Path, out: &mut Vec<(PathBuf, SystemTime, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let rel = path
            .strip_prefix(root)
            .map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
        out.push((path, modified, rel));
    }
}

fn collect_jsonl(
    root: &Path,
    dir: &Path,
    depth: u32,
    out: &mut Vec<(PathBuf, SystemTime, String)>,
) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_jsonl(root, &path, depth + 1, out);
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let rel = path
            .strip_prefix(root)
            .map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
        out.push((path, modified, rel));
    }
}

