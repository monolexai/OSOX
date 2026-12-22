#![forbid(unsafe_code)]

use crate as ox_tui;
use ox_tui::sidebar::{Edit, Group, Mark, Node, Session, SessionId, SidebarSource, Tree};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const PROVIDER: &str = "ox";
const V1_PROVIDER: &str = "oxv1";
const CONVERSATION: &str = "ox-cli";
const CHILD: &str = "ox-child";
const V1_CONVERSATION: &str = "oxv1-cli";
const V1_CHILD: &str = "oxv1-child";
const HEAD_RECORDS: usize = 64;
const TITLE_CHARS: usize = 80;

pub fn configured_source() -> impl FnOnce() -> Box<dyn SidebarSource> + Send + 'static {
    || -> Box<dyn SidebarSource> {
        let root = ox_protocol::paths::home_directory()
            .map(|home| ox_protocol::paths::sessions_root(&home, None))
            .unwrap_or_default();
        let v1_root = ox_tui::sidebar::source::oxv1_sessions_dir();
        Box::new(Journals { root, v1_root, seen: None, scans: Scans::default() })
    }
}

struct Journals {
    root: PathBuf,
    v1_root: Option<PathBuf>,
    seen: Option<Vec<(PathBuf, Option<SystemTime>)>>,
    scans: Scans,
}

#[derive(Default)]
struct Scans {
    kept: BTreeMap<PathBuf, Scan>,
    read: BTreeMap<PathBuf, Scan>,
}

#[derive(Default)]
struct Scan {
    read: u64,
    records: usize,
    id: Option<String>,
    cwd: String,
    parent: Option<String>,
    started: String,
    first_user: String,
    custom_name: String,
    agents: Vec<Value>,
    active: u64,
}

impl SidebarSource for Journals {
    fn management_query(&mut self, _: &crate::management::Query) -> Result<crate::management::Snapshot, String> {
        Ok(crate::sidebar::source::history_scope())
    }

    fn changed(&mut self) -> bool {
        let mut now = stamps(&self.root);
        if let Some(v1_root) = &self.v1_root {
            now.extend(ox_tui::sidebar::source::oxv1_stamps(v1_root));
            now.sort();
        }
        let changed = self.seen.as_ref() != Some(&now);
        self.seen = Some(now);
        changed
    }

    fn read(&mut self) -> Result<Tree, String> {
        Ok(tree(&self.root, self.v1_root.as_deref(), &mut self.scans))
    }

    fn apply(&mut self, _: &Edit) -> Result<(), String> {
        Err(ox_tui::sidebar::source::READ_ONLY.into())
    }

    fn history(&mut self, _: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn read_only(&self) -> bool {
        true
    }
}

struct Head {
    id: String,
    cwd: String,
    parent: Option<String>,
    started: String,
    title: String,
    named: bool,
    active: u64,
}

#[derive(Default)]
struct ChildMeta {
    label: String,
    mark: Mark,
}

struct Conversation {
    head: Head,
    modified: Option<SystemTime>,
    children: Vec<Head>,
    meta: BTreeMap<String, ChildMeta>,
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.filter_map(|entry| entry.ok().map(|entry| entry.path())).collect())
        .unwrap_or_default()
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

fn journal(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()) == Some("jsonl")
}

fn stamps(root: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mut stamps = Vec::new();
    for project in entries(root) {
        stamps.push((project.clone(), modified(&project)));
        for path in entries(&project) {
            stamps.push((path.clone(), modified(&path)));
        }
    }
    stamps.sort();
    stamps
}

fn text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["value"].as_str().or_else(|| part["text"].as_str()))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TITLE_CHARS).collect()
}

fn record_agent_event(
    event: &Value,
    requests: &mut BTreeMap<String, String>,
    meta: &mut BTreeMap<String, ChildMeta>,
) {
    let Some(kind) = event["event"].as_str() else { return };
    match kind {
        "spawn_requested" => {
            if let Some(req) = event["request_id"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                let label = event["spec"]["label"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(req);
                requests.insert(req.to_owned(), line(label));
            }
        }
        "spawned" => {
            if let Some(child_id) = event["child_id"].as_str() {
                let entry = meta.entry(child_id.to_owned()).or_default();
                if let Some(req) = event["request_id"].as_str() {
                    if let Some(label) = requests.get(req) {
                        entry.label.clone_from(label);
                    } else if !req.trim().is_empty() {
                        entry.label = line(req);
                    }
                }
                if entry.mark == Mark::Unknown {
                    entry.mark = Mark::Working;
                }
            }
        }
        "completed" => {
            if let Some(child_id) = event["child_id"].as_str() {
                meta.entry(child_id.to_owned()).or_default().mark = Mark::Ended;
            }
        }
        "failed" | "interrupted" => {
            if let Some(child_id) = event["child_id"].as_str() {
                meta.entry(child_id.to_owned()).or_default().mark = Mark::Interrupted;
            }
        }
        "cancelled" => {
            if let Some(child_id) = event["child_id"].as_str() {
                meta.entry(child_id.to_owned()).or_default().mark = Mark::Gone;
            }
        }
        _ => {}
    }
}

fn scan(path: &Path, scans: &mut Scans, meta: &mut BTreeMap<String, ChildMeta>) -> Option<Head> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut scan = scans.kept.remove(path).unwrap_or_default();
    if file.metadata().is_ok_and(|metadata| metadata.len() < scan.read) {
        scan = Scan::default();
    }
    if file.seek(SeekFrom::Start(scan.read)).is_ok() {
        let mut reader = BufReader::new(file);
        let mut raw = String::new();
        loop {
            raw.clear();
            match reader.read_line(&mut raw) {
                Ok(read) if raw.ends_with('\n') => scan.read += read as u64,
                _ => break,
            }
            let in_head = scan.records < HEAD_RECORDS;
            scan.records += 1;
            let has_name = raw.contains("session_info");
            let has_agent = raw.contains("\"agent\"");
            let has_message = raw.contains("\"message_recorded\"");
            if !in_head && !has_name && !has_agent && !has_message {
                continue;
            }
            let Ok(record) = serde_json::from_str::<Value>(&raw) else { continue };
            let body = &record["body"];
            if in_head {
                if scan.id.is_none() {
                    scan.id = record["session_id"].as_str().map(str::to_owned);
                }
                if body["kind"] == "state_recorded" && body["name"] == "session" {
                    if let Some(found) = body["value"]["cwd"].as_str() {
                        scan.cwd = found.to_owned();
                    }
                    scan.parent = body["value"]["agentParent"].as_str().map(str::to_owned).or(scan.parent.take());
                    if let Some(found) = body["value"]["timestamp"].as_str() {
                        scan.started = found.to_owned();
                    }
                    if let Some(ms) = ox_tui::sessions::json_timestamp_ms(Some(&body["value"]["timestamp"])) {
                        scan.active = scan.active.max(ms);
                    }
                }
                if scan.first_user.is_empty() && body["kind"] == "message_recorded" && body["message"]["role"] == "user" {
                    scan.first_user = line(&text(&body["message"]["content"]));
                }
            }
            if has_message
                && body["kind"] == "message_recorded"
                && matches!(body["message"]["role"].as_str(), Some("user" | "assistant"))
            {
                if let Some(ms) = ox_tui::sessions::json_timestamp_ms(Some(&body["timestamp"])) {
                    scan.active = scan.active.max(ms);
                }
            }
            if has_name && body["kind"] == "state_recorded" && body["name"] == "session_info" {
                if let Some(found) = body["value"]["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    scan.custom_name = line(found);
                }
            }
            if has_agent && body["kind"] == "agent" {
                scan.agents.push(body["record"]["event"].clone());
            }
        }
    }
    let mut requests = BTreeMap::new();
    for event in &scan.agents {
        record_agent_event(event, &mut requests, meta);
    }
    let named = !scan.custom_name.is_empty();
    let title = if named { scan.custom_name.clone() } else { scan.first_user.clone() };
    let head = scan.id.clone().map(|id| Head {
        id,
        cwd: scan.cwd.clone(),
        parent: scan.parent.clone(),
        started: scan.started.clone(),
        title,
        named,
        active: scan.active,
    });
    scans.read.insert(path.to_owned(), scan);
    head
}

fn children(dir: &Path, scans: &mut Scans, meta: &mut BTreeMap<String, ChildMeta>) -> Vec<Head> {
    let mut children: Vec<Head> = entries(dir)
        .into_iter()
        .filter(|path| journal(path))
        .filter_map(|path| scan(&path, scans, meta))
        .collect();
    children.sort_by(|a, b| a.started.cmp(&b.started));
    children
}

fn basename(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(cwd)
        .to_owned()
}

fn disambiguated_label(cwd: &str, collided: bool) -> String {
    let base = basename(cwd);
    if !collided {
        return base;
    }
    let parent = Path::new(cwd)
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty());
    match parent {
        Some(parent) => format!("{parent}/{base}"),
        None => base,
    }
}

fn is_temp_cwd(cwd: &str) -> bool {
    cwd.starts_with("/tmp") || cwd.starts_with("/private/tmp") || cwd.starts_with("/var/folders")
}

fn push_children_dfs(
    parent_id: &str,
    by_parent: &BTreeMap<String, Vec<&Head>>,
    meta: &BTreeMap<String, ChildMeta>,
    cwd: &str,
    group: &mut Group,
    tree: &mut Tree,
    seen: &mut BTreeSet<String>,
) {
    let Some(list) = by_parent.get(parent_id) else { return };
    for child in list {
        if !seen.insert(child.id.clone()) {
            continue;
        }
        let child_id = SessionId::new(PROVIDER, CHILD, &child.id);
        let child_meta = meta.get(&child.id);
        let title = if child.named {
            child.title.clone()
        } else if let Some(label) = child_meta.map(|m| m.label.as_str()).filter(|s| !s.is_empty()) {
            label.to_owned()
        } else {
            child.title.clone()
        };
        let mark = child_meta.map_or(Mark::Unknown, |m| m.mark);
        group.nodes.push(Node {
            id: child.id.clone(),
            session: child_id.clone(),
            parent: Some(parent_id.to_owned()),
        });
        tree.sessions.insert(
            child_id.clone(),
            Session {
                id: child_id,
                title,
                path: cwd.to_owned(),
                mark,
                named: child.named,
                ..Session::default()
            },
        );
        if by_parent.contains_key(&child.id) {
            tree.folds.nodes.push((group.id.clone(), child.id.clone()));
            push_children_dfs(&child.id, by_parent, meta, cwd, group, tree, seen);
        }
    }
}

enum ProjectItem<'a> {
    V0(Conversation),
    V1(&'a ox_tui::sidebar::source::OxV1Record),
}

impl ProjectItem<'_> {
    fn modified(&self) -> Option<SystemTime> {
        match self {
            Self::V0(conversation) => conversation.modified,
            Self::V1(record) => record.modified,
        }
    }
}

fn push_v1_children_dfs(
    parent_id: &str,
    by_parent: &BTreeMap<String, Vec<&ox_tui::sidebar::source::OxV1Record>>,
    cwd: &str,
    group: &mut Group,
    tree: &mut Tree,
    seen: &mut BTreeSet<String>,
) {
    let Some(list) = by_parent.get(parent_id) else { return };
    for child in list {
        if !seen.insert(child.id.clone()) {
            continue;
        }
        let child_id = SessionId::new(V1_PROVIDER, V1_CHILD, &child.id);
        group.nodes.push(Node {
            id: child.id.clone(),
            session: child_id.clone(),
            parent: Some(parent_id.to_owned()),
        });
        tree.sessions.insert(
            child_id.clone(),
            Session {
                id: child_id,
                title: child.title.clone(),
                path: if child.cwd.is_empty() { cwd.to_owned() } else { child.cwd.clone() },
                ..Session::default()
            },
        );
        if by_parent.contains_key(&child.id) {
            tree.folds.nodes.push((group.id.clone(), child.id.clone()));
            push_v1_children_dfs(&child.id, by_parent, cwd, group, tree, seen);
        }
    }
}

fn tree(root: &Path, v1_root: Option<&Path>, scans: &mut Scans) -> Tree {
    let v1_records = v1_root.map(ox_tui::sidebar::source::oxv1_records).unwrap_or_default();
    let mut v1_by_parent: BTreeMap<String, Vec<&ox_tui::sidebar::source::OxV1Record>> = BTreeMap::new();
    let runs_v1 = ox_tui::live::runs_v1();
    let mut projects: BTreeMap<(bool, String), Vec<ProjectItem<'_>>> = BTreeMap::new();
    for project in entries(root) {
        for path in entries(&project).into_iter().filter(|path| journal(path)) {
            let mut meta = BTreeMap::new();
            let Some(head) = scan(&path, scans, &mut meta) else { continue };
            if head.parent.is_some() {
                continue;
            }
            if !head.named && head.title.is_empty() {
                continue;
            }
            let children = children(&path.with_extension("agents"), scans, &mut meta);
            let active = (head.active > 0)
                .then(|| SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(head.active))
                .or_else(|| modified(&path));
            projects
                .entry((runs_v1, head.cwd.clone()))
                .or_default()
                .push(ProjectItem::V0(Conversation { modified: active, head, children, meta }));
        }
    }
    scans.kept = std::mem::take(&mut scans.read);
    for record in &v1_records {
        if let Some(parent) = &record.parent {
            v1_by_parent.entry(parent.clone()).or_default().push(record);
        } else if !record.title.is_empty() && !record.cwd.is_empty() {
            projects.entry((!runs_v1, record.cwd.clone())).or_default().push(ProjectItem::V1(record));
        }
    }
    for list in v1_by_parent.values_mut() {
        list.sort_by(|a, b| a.started.cmp(&b.started));
    }
    let mut ordered: Vec<((bool, String), Vec<ProjectItem<'_>>)> = projects.into_iter().collect();
    for (_, items) in &mut ordered {
        items.sort_by(|a, b| b.modified().cmp(&a.modified()));
    }
    ordered.sort_by(|a, b| {
        a.0.0
            .cmp(&b.0.0)
            .then_with(|| is_temp_cwd(&a.0.1).cmp(&is_temp_cwd(&b.0.1)))
            .then_with(|| b.1.first().and_then(ProjectItem::modified).cmp(&a.1.first().and_then(ProjectItem::modified)))
    });
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for cwd in ordered.iter().map(|((_, cwd), _)| cwd).collect::<BTreeSet<_>>() {
        *counts.entry(basename(cwd)).or_default() += 1;
    }
    let section = if runs_v1 { "v0" } else { "net" };
    let mut tree = Tree::default();
    for ((other, cwd), items) in ordered {
        let collided = counts.get(&basename(&cwd)).copied().unwrap_or(0) > 1;
        let id = if other { format!("{section}:{cwd}") } else { cwd.clone() };
        if other {
            tree.group_sections.insert(id.clone(), section.to_owned());
        }
        let mut group = Group { id, label: disambiguated_label(&cwd, collided), ..Group::default() };
        for item in items {
            match item {
                ProjectItem::V0(conversation) => {
                    let id = SessionId::new(PROVIDER, CONVERSATION, &conversation.head.id);
                    if !conversation.children.is_empty() {
                        tree.folds.nodes.push((group.id.clone(), conversation.head.id.clone()));
                    }
                    group.nodes.push(Node { id: conversation.head.id.clone(), session: id.clone(), parent: None });
                    tree.sessions.insert(
                        id.clone(),
                        Session {
                            id,
                            title: conversation.head.title,
                            path: cwd.clone(),
                            named: conversation.head.named,
                            ..Session::default()
                        },
                    );
                    let mut by_parent: BTreeMap<String, Vec<&Head>> = BTreeMap::new();
                    let known_ids: BTreeSet<&str> = std::iter::once(conversation.head.id.as_str())
                        .chain(conversation.children.iter().map(|c| c.id.as_str()))
                        .collect();
                    for child in &conversation.children {
                        let parent_key = child
                            .parent
                            .as_deref()
                            .filter(|p| known_ids.contains(p))
                            .unwrap_or(&conversation.head.id);
                        by_parent.entry(parent_key.to_owned()).or_default().push(child);
                    }
                    let mut seen = BTreeSet::new();
                    seen.insert(conversation.head.id.clone());
                    push_children_dfs(&conversation.head.id, &by_parent, &conversation.meta, &cwd, &mut group, &mut tree, &mut seen);
                }
                ProjectItem::V1(record) => {
                    let id = SessionId::new(V1_PROVIDER, V1_CONVERSATION, &record.id);
                    if v1_by_parent.contains_key(&record.id) {
                        tree.folds.nodes.push((group.id.clone(), record.id.clone()));
                    }
                    group.nodes.push(Node { id: record.id.clone(), session: id.clone(), parent: None });
                    tree.sessions.insert(
                        id.clone(),
                        Session {
                            id,
                            title: record.title.clone(),
                            path: cwd.clone(),
                            ..Session::default()
                        },
                    );
                    let mut seen = BTreeSet::new();
                    seen.insert(record.id.clone());
                    push_v1_children_dfs(&record.id, &v1_by_parent, &cwd, &mut group, &mut tree, &mut seen);
                }
            }
        }
        tree.groups.push(group);
    }
    tree
}
