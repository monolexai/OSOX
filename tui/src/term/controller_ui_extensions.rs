use super::*;
use crate::palette::{self, Style};
use crate::sidebar::Mark;
use crate::ui_extensions::{self as api, ContributionKey, FoldMode, UiExtensionUpdate};
use lib_terminal_io::event::KeyModifiers;
use lib_ui_package::{Capability, CanonicalFact, CanonicalSnapshot, FactKind, NodeStatus, Presentation, SurfaceNode, ViewScope};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[path = "controller_ui_extensions/child_preview.rs"]
mod child_preview;

pub(super) const RIGHT_FOLD_CELLS: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ActiveView {
    #[default]
    DefaultSlot,
    Slot(ContributionKey),
    Agents,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum HeaderTarget {
    Slot(ContributionKey),
    Agents,
    AllTasks,
}

#[derive(Clone, Debug)]
enum SlotTarget {
    CanonicalOrigin(String),
    Session(crate::sidebar::SessionId),
}

#[derive(Clone, Debug)]
enum PaintedRow {
    Header,
    Divider,
    Info,
    Node {
        key: ContributionKey,
        id: String,
    },
    Child {
        task_id: String,
        target: Option<crate::sidebar::SessionId>,
        label: String,
        journal: Option<std::path::PathBuf>,
        preview: String,
    },
    Earlier(crate::sidebar::SessionId),
    Family {
        native_id: String,
        target: Option<crate::sidebar::SessionId>,
        unavailable: Option<String>,
        preview: String,
    },
}

#[derive(Clone, Debug)]
pub(super) enum AgentEntry {
    Conversation(crate::sidebar::SessionId, String),
    Agent { row: crate::work::zone::ChildRow, mark: Mark, depth: usize },
    Earlier { conversation: crate::sidebar::SessionId, count: usize, open: bool },
}

#[derive(Clone)]
struct PluginSlot {
    key: ContributionKey,
    label: String,
    capabilities: BTreeSet<Capability>,
    snapshot: Option<CanonicalSnapshot>,
    origins: BTreeMap<String, SlotTarget>,
    painted_origins: BTreeMap<String, SlotTarget>,
    in_flight: bool,
    selector: String,
    view_epoch: u64,
    revision: u64,
    seen: Option<(String, u64)>,
}

impl PluginSlot {
    fn is_canonical_navigation(&self) -> bool {
        self.capabilities.contains(&Capability::CanonicalNavigation)
    }

    fn tab_label(&self) -> &str {
        if self.is_canonical_navigation() && self.label.eq_ignore_ascii_case("navigation") {
            "Stream"
        } else {
            &self.label
        }
    }

    fn reset_scope(&mut self, selector: String) {
        self.selector = selector;
        self.view_epoch = self.view_epoch.wrapping_add(1).max(1);
        self.in_flight = false;
        self.snapshot = None;
        self.seen = None;
        self.origins.clear();
        self.painted_origins.clear();
    }
}

#[derive(Clone, Debug)]
struct ActivityEvent {
    seq: u64,
    session: crate::sidebar::SessionId,
    provider_mark: String,
    title: String,
    status: NodeStatus,
    verb: &'static str,
    at: std::time::Instant,
    path: String,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) host: Option<Box<dyn api::UiExtensionHost>>,
    enabled: bool,
    pub(super) open: bool,
    pub(super) rail: Option<super::super::navigation_rail::Rail>,
    expand_requested: bool,
    chrome_owned: bool,
    slots: Vec<PluginSlot>,
    view: ActiveView,
    surfaces: api::SurfaceApi,
    overlays: api::OverlayApi,
    slice: Option<SliceId>,
    width: Option<usize>,
    painted: Option<(ContributionKey, String, u64, u64, (u16, u16), Vec<String>, u64)>,
    hover: Option<String>,
    height: usize,
    rail_scroll: usize,
    pub(super) focus_requested: bool,
    unavailable: Option<&'static str>,
    catalog: Option<usize>,
    agent_cursor: usize,
    agent_scroll: usize,
    agent_rows: Vec<PaintedRow>,
    pub(super) child_preview: Option<child_preview::Preview>,
    header_hits: Vec<(HeaderTarget, usize, usize)>,
    row_map: Vec<PaintedRow>,
    activity_marks: BTreeMap<crate::sidebar::SessionId, Mark>,
    activity_events: VecDeque<ActivityEvent>,
    activity_seq: u64,
    activity_seeded: bool,
    activity_started: Option<std::time::Instant>,
}

impl State {
    pub(super) fn invalidate_paint(&mut self) {
        self.painted = None;
        self.rail = None;
        self.hover = None;
        for slot in &self.slots {
            self.overlays.close(&slot.key);
        }
    }

    pub(super) fn apply_settings(&mut self) {
        self.width = None;
        let mode = FoldMode::parse(&crate::settings::right_sidebar_mode());
        let keys: Vec<ContributionKey> = self.slots.iter()
            .filter(|slot| slot.is_canonical_navigation())
            .map(|slot| slot.key.clone())
            .collect();
        for key in keys {
            if let Some(surface) = self.surfaces.surface_mut(&key) {
                surface.set_fold_mode(mode);
            }
        }
        self.invalidate_paint();
    }

    pub(super) fn owns_slice(&self, id: SliceId) -> bool { self.slice == Some(id) }

    pub(super) fn release_view(&mut self) {
        self.invalidate_paint();
        self.slice = None;
        for slot in &mut self.slots {
            if slot.is_canonical_navigation() {
                slot.snapshot = None;
                slot.seen = None;
                slot.in_flight = false;
                slot.origins.clear();
                slot.painted_origins.clear();
                slot.view_epoch = slot.view_epoch.wrapping_add(1).max(1);
            }
        }
        self.unavailable = None;
        self.row_map.clear();
        self.header_hits.clear();
        self.agent_cursor = 0;
        self.agent_scroll = 0;
        self.child_preview = None;
    }

    fn slot_index(&self, key: &ContributionKey) -> Option<usize> {
        self.slots.iter().position(|slot| &slot.key == key)
    }

    fn nav_slot_index(&self) -> Option<usize> {
        self.slots.iter().position(PluginSlot::is_canonical_navigation)
    }

    fn active_slot_index(&self) -> Option<usize> {
        match &self.view {
            ActiveView::Agents => None,
            ActiveView::Slot(key) => self.slot_index(key)
                .or_else(|| self.nav_slot_index())
                .or_else(|| (!self.slots.is_empty()).then_some(0)),
            ActiveView::DefaultSlot => self.nav_slot_index()
                .or_else(|| (!self.slots.is_empty()).then_some(0)),
        }
    }

    fn sort_slots(&mut self) {
        self.slots.sort_by(|a, b| {
            (!a.is_canonical_navigation(), &a.key.package, &a.key.local_id)
                .cmp(&(!b.is_canonical_navigation(), &b.key.package, &b.key.local_id))
        });
    }
}

fn identity(prefix: &str, value: &str) -> String { format!("{prefix}:{:x}", Sha256::digest(value.as_bytes())) }

fn text(value: &str, max: usize) -> String {
    let clean: String = value.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let end = clean.char_indices().map(|(i, _)| i).chain(std::iter::once(clean.len())).take_while(|i| *i <= max).last().unwrap_or(0);
    clean[..end].to_owned()
}

fn preview_text(value: &str, max: usize) -> String {
    let clean: String = value.chars().filter(|c| (!c.is_control() || *c == '\n') && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    let end = clean.char_indices().map(|(i, _)| i).chain(std::iter::once(clean.len())).take_while(|i| *i <= max).last().unwrap_or(0);
    clean[..end].to_owned()
}

fn words(message: &serde_json::Value) -> String {
    if let Some(s) = message["content"].as_str() { return text(s, 512); }
    message["content"].as_array().into_iter().flatten().filter_map(|v| v["text"].as_str()).collect::<Vec<_>>().join(" ")
}

fn mark_status(mark: Mark) -> (NodeStatus, &'static str, u8) {
    match mark {
        Mark::Blocked => (NodeStatus::Failed, "needs you", 0),
        Mark::Working => (NodeStatus::Running, "working", 1),
        Mark::Interrupted => (NodeStatus::Cancelled, "interrupted", 2),
        Mark::Ended => (NodeStatus::Succeeded, "done", 3),
        Mark::This => (NodeStatus::Running, "current", 4),
        Mark::Idle => (NodeStatus::Pending, "idle", 5),
        Mark::Gone => (NodeStatus::Unavailable, "gone", 6),
        Mark::Unknown => (NodeStatus::Unavailable, "unknown", 7),
    }
}

fn elapsed_short(since: std::time::Instant) -> String {
    let secs = since.elapsed().as_secs();
    if secs < 5 { "now".into() }
    else if secs < 60 { format!("{secs}s") }
    else if secs < 3600 { format!("{}m", secs / 60) }
    else { format!("{}h", secs / 3600) }
}

fn tool_evidence(value: &serde_json::Value, finished: bool) -> (NodeStatus, Option<String>) {
    use ox_protocol::ui::ToolCardState;
    let field = |key: &str| value.get(key).or_else(|| value.get("result").and_then(|result| result.get(key)));
    let explicit = field("cardState");
    let state = explicit.and_then(|state| serde_json::from_value::<ToolCardState>(state.clone()).ok());
    let (status, reason) = match state {
        Some(ToolCardState::Pending) => (NodeStatus::Pending, None),
        Some(ToolCardState::Background) => (NodeStatus::Running, Some("background")),
        Some(ToolCardState::SettledUnknown) => (NodeStatus::Unavailable, Some("settled unknown")),
        Some(ToolCardState::TimedOut) => (NodeStatus::Failed, Some("timed out")),
        Some(ToolCardState::Error) => (NodeStatus::Failed, None),
        Some(ToolCardState::Cancelled) => (NodeStatus::Cancelled, Some("cancelled")),
        Some(ToolCardState::Interrupted) => (NodeStatus::Cancelled, Some("interrupted")),
        Some(ToolCardState::Success) => (NodeStatus::Succeeded, None),
        None if explicit.is_some() => (NodeStatus::Unavailable, Some("unknown state")),
        None if value["isError"].as_bool().unwrap_or(false) || value["result"]["isError"].as_bool().unwrap_or(false) => (NodeStatus::Failed, None),
        None if finished => (NodeStatus::Succeeded, None),
        None => (NodeStatus::Running, None),
    };
    let mut detail: Vec<&str> = reason.into_iter().collect();
    for key in ["cardStateReason", "cardCompleteness", "cardCompletenessReason"] {
        if let Some(value) = field(key).and_then(serde_json::Value::as_str).filter(|v| !v.is_empty() && *v != "complete") {
            if !detail.contains(&value) { detail.push(value); }
        }
    }
    let detail = (!detail.is_empty()).then(|| text(&detail.join(" · "), 512));
    (status, detail)
}

#[derive(Clone)]
struct ProjectedFact {
    fact: CanonicalFact,
    raw_origin: String,
    explore_verb: Option<&'static str>,
}

fn explore_verb(label: &str) -> Option<&'static str> {
    let first = label.split_whitespace().next()?;
    match first {
        "read" => Some("read"),
        "grep" => Some("grep"),
        "find" => Some("find"),
        "ls" => Some("ls"),
        _ => None,
    }
}

fn collapse_explorations(items: Vec<ProjectedFact>) -> Vec<ProjectedFact> {
    let mut out: Vec<ProjectedFact> = Vec::with_capacity(items.len());
    let mut i = 0;
    while i < items.len() {
        if items[i].fact.kind == FactKind::Tool && items[i].explore_verb.is_some() {
            let parent = items[i].fact.parent_id.clone();
            let mut j = i + 1;
            while j < items.len()
                && items[j].fact.kind == FactKind::Tool
                && items[j].explore_verb.is_some()
                && items[j].fact.parent_id == parent
            {
                j += 1;
            }
            if j - i >= 2 {
                let mut counts = [0usize; 4];
                let mut any_failed = false;
                let mut any_running = false;
                let mut preview_lines = Vec::new();
                for item in &items[i..j] {
                    match item.explore_verb {
                        Some("read") => counts[0] += 1,
                        Some("grep") => counts[1] += 1,
                        Some("find") => counts[2] += 1,
                        Some("ls") => counts[3] += 1,
                        _ => {}
                    }
                    if matches!(item.fact.status, Some(NodeStatus::Failed | NodeStatus::Cancelled)) { any_failed = true; }
                    if matches!(item.fact.status, Some(NodeStatus::Running | NodeStatus::Pending)) { any_running = true; }
                    if preview_lines.len() < 6 {
                        preview_lines.push(item.fact.label.clone());
                    }
                }
                if j - i > preview_lines.len() {
                    preview_lines.push(format!("+{} more", (j - i) - preview_lines.len()));
                }
                let mut parts = Vec::new();
                for (name, count) in [("read", counts[0]), ("grep", counts[1]), ("find", counts[2]), ("ls", counts[3])] {
                    if count > 0 { parts.push(format!("{name} ×{count}")); }
                }
                let status = if any_failed { NodeStatus::Failed } else if any_running { NodeStatus::Running } else { NodeStatus::Succeeded };
                let mut grouped = items[i].clone();
                grouped.fact.label = text(&parts.join(" · "), 128);
                grouped.fact.status = Some(status);
                grouped.fact.detail = any_failed.then(|| "failed in group".into());
                grouped.fact.preview = Some(text(&preview_lines.join("\n"), 512));
                out.push(grouped);
                i = j;
                continue;
            }
        }
        out.push(items[i].clone());
        i += 1;
    }
    out
}

fn retain_latest(facts: &mut Vec<ProjectedFact>, node: ProjectedFact, context: [Option<&ProjectedFact>; 1]) -> bool {
    let mut required = vec![node.fact.id.clone()];
    let mut ancestors = Vec::new();
    let mut parent = node.fact.parent_id.as_ref();
    while let Some(id) = parent {
        required.push(id.clone());
        let Some(ancestor) = context.iter().flatten().find(|ancestor| &ancestor.fact.id == id).copied() else { break; };
        ancestors.push(ancestor.clone());
        parent = ancestor.fact.parent_id.as_ref();
    }
    for ancestor in ancestors.into_iter().rev() {
        if !facts.iter().any(|held| held.fact.id == ancestor.fact.id) { facts.push(ancestor); }
    }
    facts.push(node);
    debug_assert!(facts.len() <= 259);
    let mut evicted = false;
    while facts.len() > 256 {
        let oldest = facts.iter().position(|held| !required.contains(&held.fact.id)
            && !facts.iter().any(|child| child.fact.parent_id.as_ref() == Some(&held.fact.id)))
            .expect("a bounded forest has an older leaf outside the newest ancestor closure");
        let mut parent = facts.remove(oldest).fact.parent_id;
        evicted = true;
        while let Some(id) = parent {
            if required.contains(&id) || facts.iter().any(|child| child.fact.parent_id.as_ref() == Some(&id)) { break; }
            let Some(at) = facts.iter().position(|held| held.fact.id == id) else { break; };
            parent = facts.remove(at).fact.parent_id;
        }
    }
    evicted
}

fn project(steps: &[crate::display::Step], allowed: &BTreeSet<String>) -> (Vec<CanonicalFact>, BTreeMap<String, SlotTarget>, bool) {
    let mut selected: Vec<ProjectedFact> = Vec::new();
    let mut prompt = None::<ProjectedFact>;
    let mut truncated = false;
    for (step_index, step) in steps.iter().enumerate() {
        if !allowed.contains(&step.origin) { continue; }
        let origin = identity("origin", &step.origin);
        let value = match &step.input { crate::display::Input::Entry(v) | crate::display::Input::Signal(v) => v };
        if value["type"] == "tool_execution_end" {
            if let Some(fact) = value["toolCallId"].as_str().and_then(|id| {
                let id = identity("tool", id);
                selected.iter_mut().find(|held| held.fact.id == id)
            }) {
                let (status, detail) = tool_evidence(value, true);
                fact.fact.status = Some(status);
                fact.fact.detail = detail;
            }
            continue;
        }
        let message = &value["message"];
        let (kind, id, parent, label, preview, verb) = if message["role"] == "user" {
            let id = identity("prompt", &step.origin);
            let words = words(message);
            (FactKind::Prompt, id, None, text(&words, 128), Some(text(&words, 512)), None)
        } else if value["type"] == "tool_execution_start" {
            let Some(call) = value["toolCallId"].as_str() else { continue; };
            if steps[..step_index].iter().any(|earlier| allowed.contains(&earlier.origin) && {
                let earlier = match &earlier.input { crate::display::Input::Entry(v) | crate::display::Input::Signal(v) => v };
                earlier["type"] == "tool_execution_start" && earlier["toolCallId"].as_str() == Some(call)
            }) { continue; }
            let id = identity("tool", call);
            let raw_name = value["toolName"].as_str().or_else(|| value["name"].as_str()).unwrap_or("tool");
            let formatted = crate::paint::format_tool_label(raw_name, &value["args"]);
            let verb = explore_verb(&formatted);
            let preview = crate::paint::format_tool_preview(&value["args"]);
            (FactKind::Tool, id, prompt.as_ref().map(|held| held.fact.id.clone()), formatted, preview, verb)
        } else { continue; };
        if selected.iter().any(|held| held.fact.id == id) { continue; }
        let (status, detail) = if matches!(kind, FactKind::Tool) {
            let (status, detail) = tool_evidence(value, false);
            (Some(status), detail)
        } else { (None, None) };
        let node = ProjectedFact {
            fact: CanonicalFact {
                id,
                parent_id: parent,
                kind,
                origin: Some(origin),
                label: if label.is_empty() { "item".into() } else { label },
                detail,
                status,
                preview,
            },
            raw_origin: step.origin.clone(),
            explore_verb: verb,
        };
        truncated |= retain_latest(&mut selected, node.clone(), [prompt.as_ref()]);
        if matches!(kind, FactKind::Prompt) { prompt = Some(node); }
    }
    let grouped = collapse_explorations(selected);
    let mut origins = BTreeMap::new();
    let facts = grouped.into_iter().map(|held| {
        if let Some(origin) = held.fact.origin.as_ref() {
            origins.insert(origin.clone(), SlotTarget::CanonicalOrigin(held.raw_origin));
        }
        held.fact
    }).collect();
    (facts, origins, truncated)
}

fn projection_complete(source_complete: bool, origin_count: usize, truncated: bool) -> bool {
    source_complete && origin_count <= 256 && !truncated
}

fn project_root(transcript: &Transcript) -> (Vec<CanonicalFact>, BTreeMap<String, SlotTarget>) {
    use crate::paint::RootNavigationKind;
    let mut selected = Vec::new();
    for entry in transcript.root_navigation_entries() {
        if entry.kind == RootNavigationKind::Run { continue; }
        let origin = entry.origin.as_ref().filter(|raw| transcript.root_navigation_line(raw).is_some())
            .map(|raw| (identity("origin", raw), raw.clone()));
        let parent = entry.parent.as_ref().and_then(|pid| {
            let target = transcript.root_navigation_entries().iter().find(|e| &e.id == pid)?;
            if target.kind == RootNavigationKind::Run {
                target.parent.as_ref().map(|gp| identity("root", gp))
            } else {
                Some(identity("root", pid))
            }
        });
        let kind = match entry.kind {
            RootNavigationKind::Prompt => FactKind::Prompt,
            RootNavigationKind::Run => FactKind::Run,
            RootNavigationKind::Tool => FactKind::Tool,
        };
        let verb = (kind == FactKind::Tool).then(|| explore_verb(&entry.label)).flatten();
        selected.push(ProjectedFact {
            fact: CanonicalFact {
                id: identity("root", &entry.id),
                parent_id: parent,
                kind,
                origin: origin.as_ref().map(|(o, _)| o.clone()),
                label: entry.label.clone(),
                detail: None,
                status: entry.status,
                preview: entry.preview.clone(),
            },
            raw_origin: origin.map_or_else(String::new, |(_, raw)| raw),
            explore_verb: verb,
        });
    }
    let grouped = collapse_explorations(selected);
    let mut origins = BTreeMap::new();
    let facts = grouped.into_iter().map(|held| {
        if let Some(origin) = held.fact.origin.as_ref() {
            if !held.raw_origin.is_empty() {
                origins.insert(origin.clone(), SlotTarget::CanonicalOrigin(held.raw_origin));
            }
        }
        held.fact
    }).collect();
    (facts, origins)
}

fn stabilize_facts(facts: &mut [CanonicalFact], previous: &CanonicalSnapshot) -> bool {
    let ids: BTreeSet<_> = facts.iter().map(|f| f.id.clone()).collect();
    let mut boundary = false;
    for fact in facts {
        let Some(old) = previous.facts.iter().find(|old| old.id == fact.id) else { continue; };
        if old.parent_id.as_ref().is_some_and(|parent| !ids.contains(parent)) || old.origin != fact.origin {
            boundary = true;
            continue;
        }
        fact.parent_id = old.parent_id.clone();
        fact.kind = old.kind;
    }
    boundary
}

fn fit_snapshot(snapshot: &mut CanonicalSnapshot) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(&lib_ui_package::HostMessage::Snapshot(snapshot.clone()))
        .map_err(|error| error.to_string())?.len();
    for previews in [true, false] {
        if bytes < lib_ui_package::MAX_FRAME_BYTES { break; }
        for fact in &mut snapshot.facts {
            if bytes < lib_ui_package::MAX_FRAME_BYTES { break; }
            let field = if previews { &mut fact.preview } else { &mut fact.detail };
            let Some(content) = field.as_ref() else { continue; };
            let length = serde_json::to_vec(content).map_err(|error| error.to_string())?.len();
            if length > 4 { *field = None; bytes -= length - 4; }
        }
    }
    snapshot.validate()
}

fn tool_icon(label: &str) -> &'static str {
    let lower = label.trim().to_ascii_lowercase();
    if lower.starts_with("read ×") || lower.starts_with("grep ×") || lower.starts_with("find ×") || lower.starts_with("ls ×") {
        return crate::glyphs::pick("⌕", "\u{ea70}", "/");
    }
    let first = lower.split_whitespace().next().unwrap_or("");
    match first {
        "read" | "view_file" | "read_file" => crate::glyphs::pick("·", "\u{ea7b}", "r"),
        "grep" | "find" | "ls" | "glob" | "search" => crate::glyphs::pick("⌕", "\u{eb01}", "?"),
        "edit" | "write" | "patch" | "apply_patch" => crate::glyphs::pick("✎", "\u{ea73}", "~"),
        "bash" | "shell" | "run_command" | "terminal" => crate::glyphs::pick("❯", "\u{ebca}", "$"),
        "web" | "fetch" | "browser" => crate::glyphs::pick("⇄", "\u{eaae}", "@"),
        "agent" | "task" | "subagent" => crate::glyphs::pick("◆", "\u{f4a0}", "@"),
        other if other.starts_with("mcp") => crate::glyphs::pick("⇄", "\u{eb2d}", "@"),
        _ => crate::glyphs::pick("•", "\u{ea74}", "*"),
    }
}

fn status_mark(status: Option<NodeStatus>) -> (&'static str, Style) {
    use crate::status_style::Role;
    match status {
        Some(NodeStatus::Running | NodeStatus::Pending) => (crate::glyphs::pick("◐", "\u{ea77}", "~"), Style::Status(Role::Working)),
        Some(NodeStatus::Failed) => (crate::glyphs::pick("×", "\u{ead7}", "!"), Style::Status(Role::Interrupted)),
        Some(NodeStatus::Cancelled) => (crate::glyphs::pick("–", "\u{eacc}", "-"), Style::Status(Role::Attention)),
        Some(NodeStatus::Succeeded) => (crate::glyphs::pick("✓", "\u{eab2}", "+"), Style::Status(Role::Complete)),
        Some(NodeStatus::Unavailable) => (crate::glyphs::pick("·", "·", "."), Style::Status(Role::Unavailable)),
        None => (" ", Style::Normal),
    }
}

fn surface_status_dot(status: Option<NodeStatus>) -> (&'static str, Style) {
    use crate::status_style::Role;
    match status {
        Some(NodeStatus::Failed) => (crate::glyphs::pick("●", "●", "!"), Style::Status(Role::Interrupted)),
        Some(NodeStatus::Running) => (crate::glyphs::pick("◐", "\u{ea77}", "~"), Style::Status(Role::Working)),
        Some(NodeStatus::Succeeded) => (crate::glyphs::pick("✓", "\u{eab2}", "+"), Style::Status(Role::Complete)),
        Some(NodeStatus::Pending) => (crate::glyphs::pick("○", "○", "o"), Style::Status(Role::Ready)),
        Some(NodeStatus::Cancelled) => (crate::glyphs::pick("–", "\u{eacc}", "-"), Style::Status(Role::Attention)),
        Some(NodeStatus::Unavailable) | None => (crate::glyphs::pick("·", "·", "."), Style::Status(Role::Unavailable)),
    }
}

fn status_word(status: Option<NodeStatus>) -> &'static str {
    match status {
        Some(NodeStatus::Running) => "running",
        Some(NodeStatus::Pending) => "idle",
        Some(NodeStatus::Failed) => "needs attention",
        Some(NodeStatus::Cancelled) => "interrupted",
        Some(NodeStatus::Succeeded) => "done",
        Some(NodeStatus::Unavailable) => "unavailable",
        None => "",
    }
}

fn told_mark(row: &crate::work::zone::ChildRow, at_work: bool) -> Mark {
    if row.needs_attention { Mark::Blocked }
    else if row.failed { Mark::Interrupted }
    else if row.running { Mark::Working }
    else if at_work { Mark::Ended }
    else { Mark::Unknown }
}

fn agent_row(agent: &crate::sidebar::Session, told: &[crate::work::zone::ChildRow], now: u64) -> crate::work::zone::ChildRow {
    let known = told.iter().find(|row| row.key.task_id == agent.id.native_id);
    crate::work::zone::ChildRow {
        key: crate::work::zone::ChildKey { task_id: agent.id.native_id.clone(), attempt_id: None },
        text: String::new(),
        target: Some(agent.id.clone()),
        journal: known.and_then(|row| row.journal.clone()),
        label: crate::sidebar::title_of(agent),
        status: if crate::sidebar::model::waiting(agent) { "waiting".to_owned() } else { agent.status.clone() },
        running: agent.mark == Mark::Working,
        completed: agent.mark == Mark::Ended,
        failed: agent.mark == Mark::Interrupted,
        needs_attention: agent.mark == Mark::Blocked,
        model: known.and_then(|row| row.model.clone()),
        tokens: known.and_then(|row| row.tokens),
        age_ms: agent.started.map(|at| agent.ended.unwrap_or(now).saturating_sub(at)),
        activity: known.and_then(|row| row.activity.clone()).or_else(|| agent.machine.as_ref().map(|machine| format!("on {machine}"))),
    }
}

fn agent_dot(mark: Mark) -> (&'static str, Style) {
    let dot = if mark == Mark::Unknown { " " } else { crate::activity::native_icon(mark, false) };
    (dot, Style::Status(crate::status_style::native(mark)))
}

fn format_age(ms: Option<u64>) -> String {
    let Some(ms) = ms else { return String::new(); };
    let secs = ms / 1000;
    if secs < 60 { format!("{secs}s") } else { format!("{}m", secs / 60) }
}

fn scrollbar_cell(offset: usize, viewport: usize, total: usize, first: usize) -> Option<String> {
    if total <= viewport || viewport == 0 { return None; }
    let thumb = (viewport * viewport / total).clamp(1, viewport);
    let max_first = total.saturating_sub(viewport).max(1);
    let max_top = viewport.saturating_sub(thumb);
    let top = (first.min(max_first) * max_top) / max_first;
    Some(palette::scrollbar_cell(offset >= top && offset < top + thumb))
}

fn is_boundary_node(node: &SurfaceNode) -> bool {
    node.source_origin.is_none()
        && (node.label.eq_ignore_ascii_case("visible window")
            || node.label.starts_with('↑')
            || node.label.eq_ignore_ascii_case("earlier history"))
}

fn fit_row(left_pad: usize, body: String, width: usize, bar: Option<String>, selected: bool) -> String {
    let (bar_cells, bar_gap, bar_text) = match bar {
        Some(text) => (2, " ", text),
        None => (usize::from(left_pad > 0), if left_pad > 0 { " " } else { "" }, String::new()),
    };
    let inner = width.saturating_sub(left_pad + bar_cells);
    let clipped = crate::paint::truncate_cells(&body, inner);
    let pad_cells = inner.saturating_sub(crate::paint::cells(&clipped));
    let lead = " ".repeat(left_pad);
    let trail = " ".repeat(pad_cells);
    if selected {
        format!("{lead}{clipped}{}{bar_gap}{bar_text}", palette::on_selection(&trail, Style::Dim))
    } else {
        format!("{lead}{clipped}{trail}{bar_gap}{bar_text}")
    }
}

impl UiLoop {
    pub(super) fn shutdown_ui_extensions(&mut self) {
        if let Some(mut host) = self.ui_extensions.host.take() {
            if let Err(reason) = host.shutdown() { eprintln!("UI extension shutdown: {}", text(&reason, 512)); }
        }
    }

    pub(super) fn poll_ui_extensions(&mut self) {
        if let Some(preview) = self.ui_extensions.child_preview.as_mut() {
            self.dirty |= preview.poll();
        }
        if self.ui_extensions.host.is_none() {
            self.ui_extensions.host = self.terminals.take_ui_extension_host();
            if let Some(host) = self.ui_extensions.host.as_mut() {
                self.ui_extensions.enabled = host.enabled();
                if let Some(wake) = self.loop_wake.as_ref() { host.set_wake(wake.clone()); }
            }
        }
        for _ in 0..64 {
            let Some(update) = self.ui_extensions.host.as_mut().and_then(|host| host.poll()) else { break; };
            match update {
                UiExtensionUpdate::Mount { package, instance_epoch, contribution_id, label, capabilities } => {
                    if !self.ui_extensions.enabled { continue; }
                    let capabilities: BTreeSet<_> = capabilities.into_iter().collect();
                    if !capabilities.contains(&Capability::Surface) {
                        continue;
                    }
                    let key = ContributionKey { package: package.clone(), instance_epoch: instance_epoch.clone(), local_id: contribution_id.clone() };
                    let s = &mut self.ui_extensions;
                    let replaced: Vec<ContributionKey> = s.slots.iter()
                        .filter(|slot| slot.key.package == package && slot.key.local_id == contribution_id)
                        .map(|slot| slot.key.clone())
                        .collect();
                    for old in &replaced {
                        s.surfaces.unmount(old);
                        s.overlays.close(old);
                        if matches!(&s.view, ActiveView::Slot(active) if active == old) {
                            s.view = ActiveView::Slot(key.clone());
                        }
                    }
                    s.slots.retain(|slot| !(slot.key.package == package && slot.key.local_id == contribution_id));
                    let is_nav = capabilities.contains(&Capability::CanonicalNavigation);
                    if is_nav {
                        s.surfaces.mount_with_mode(key.clone(), FoldMode::parse(&crate::settings::right_sidebar_mode()), false);
                    } else {
                        s.surfaces.mount_with_mode(key.clone(), FoldMode::Expanded, true);
                    }
                    s.slots.push(PluginSlot {
                        key,
                        label,
                        capabilities,
                        snapshot: None,
                        origins: BTreeMap::new(),
                        painted_origins: BTreeMap::new(),
                        in_flight: false,
                        selector: String::new(),
                        view_epoch: 1,
                        revision: 0,
                        seen: None,
                    });
                    s.sort_slots();
                    s.painted = None;
                }
                UiExtensionUpdate::Model { package, model } => {
                    let s = &mut self.ui_extensions;
                    if !s.enabled { continue; }
                    let idx = s.slots.iter().position(|slot| {
                        slot.key.package == package
                            && slot.key.instance_epoch == model.instance_epoch
                            && slot.key.local_id == model.contribution_id
                    });
                    if let Some(idx) = idx {
                        if s.slots[idx].snapshot.is_some() {
                            let key = s.slots[idx].key.clone();
                            if s.surfaces.publish_model(&key, model).is_ok() {
                                s.slots[idx].in_flight = false;
                                s.slots[idx].painted_origins = s.slots[idx].origins.clone();
                                if s.active_slot_index() == Some(idx) && (s.open || s.slots[idx].is_canonical_navigation()) {
                                    s.painted = None;
                                    s.overlays.close(&key);
                                    s.hover = None;
                                    self.dirty = true;
                                }
                            }
                        }
                    }
                    continue;
                }
                UiExtensionUpdate::Disconnected { package, instance_epoch, reason } => {
                    let s = &mut self.ui_extensions;
                    let removed: Vec<ContributionKey> = s.slots.iter()
                        .filter(|slot| slot.key.package == package && slot.key.instance_epoch == instance_epoch)
                        .map(|slot| slot.key.clone())
                        .collect();
                    if !removed.is_empty() {
                        for key in &removed {
                            s.surfaces.unmount(key);
                            s.overlays.close(key);
                            if matches!(&s.view, ActiveView::Slot(active) if active == key) {
                                s.view = ActiveView::DefaultSlot;
                            }
                        }
                        s.slots.retain(|slot| !(slot.key.package == package && slot.key.instance_epoch == instance_epoch));
                        s.surfaces.dispose_instance(&package, &instance_epoch);
                        s.overlays.dispose_instance(&package, &instance_epoch);
                        s.painted = None;
                        s.hover = None;
                        if !reason.is_empty() && reason != "UI panels disabled" {
                            self.transcript.show_warning(&format!("UI panel {package}: {}", text(&reason, 512)));
                        }
                    }
                }
                UiExtensionUpdate::Status { reason } => {
                    self.transcript.show_status(&format!("UI panels: {}", text(&reason, 512)));
                }
                UiExtensionUpdate::Catalog { packages } => {
                    self.ui_extensions.catalog = Some(packages);
                    self.ui_extensions.painted = None;
                }
            }
            self.dirty = true;
        }
        self.observe_workspace_activity();
        self.publish_ui_snapshots();
    }

    fn observe_workspace_activity(&mut self) {
        let Some(panel) = self.sidebar.as_ref() else { return; };
        let tree = panel.tree();
        let reached = crate::sidebar::model::reachable(tree);
        let s = &mut self.ui_extensions;
        let now = std::time::Instant::now();
        s.activity_started.get_or_insert(now);
        let mut present = BTreeSet::new();
        for session in &reached {
            present.insert(session.id.clone());
            let prev = s.activity_marks.get(&session.id).copied();
            let changed = prev != Some(session.mark);
            if changed {
                let should_log = if s.activity_seeded {
                    true
                } else {
                    matches!(session.mark, Mark::Blocked | Mark::Working | Mark::Ended | Mark::Interrupted)
                };
                if should_log {
                    s.activity_seq = s.activity_seq.wrapping_add(1).max(1);
                    let (status, verb, _) = mark_status(session.mark);
                    let mark_str = panel.provider_mark(&session.id.provider);
                    s.activity_events.push_front(ActivityEvent {
                        seq: s.activity_seq,
                        session: session.id.clone(),
                        provider_mark: mark_str,
                        title: text(&crate::sidebar::model::title_of(session), 96),
                        status,
                        verb,
                        at: now,
                        path: text(&crate::sidebar::model::path_of(session), 128),
                    });
                    while s.activity_events.len() > 40 {
                        s.activity_events.pop_back();
                    }
                }
                s.activity_marks.insert(session.id.clone(), session.mark);
            }
        }
        s.activity_marks.retain(|id, _| present.contains(id));
        s.activity_seeded = true;
    }

    fn workspace_activity_stamp(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mix = |h: &mut u64, bytes: &[u8]| {
            for &b in bytes {
                *h ^= u64::from(b);
                *h = h.wrapping_mul(0x100000001b3);
            }
        };
        mix(&mut h, &self.ui_extensions.activity_seq.to_le_bytes());
        let bucket = self.ui_extensions.activity_started.map_or(0, |t| t.elapsed().as_secs() / 5);
        mix(&mut h, &bucket.to_le_bytes());
        if let Some(panel) = self.sidebar.as_ref() {
            let tree = panel.tree();
            for session in crate::sidebar::model::reachable(tree) {
                mix(&mut h, session.id.selector().as_bytes());
                mix(&mut h, session.mark.word().as_bytes());
                mix(&mut h, crate::sidebar::model::title_of(session).as_bytes());
            }
        }
        if let Some(bound) = self.bound_row() {
            mix(&mut h, bound.selector().as_bytes());
        }
        h
    }

    fn project_workspace_activity(&self) -> (Vec<CanonicalFact>, BTreeMap<String, SlotTarget>) {
        let mut facts = Vec::new();
        let mut origins = BTreeMap::new();
        let current_bound = self.bound_row();
        if let Some(panel) = self.sidebar.as_ref() {
            let tree = panel.tree();
            let mut sessions = crate::sidebar::model::reachable(tree);
            sessions.sort_by_key(|session| {
                let (_, _, rank) = mark_status(session.mark);
                let is_cur = current_bound.as_ref() == Some(&session.id);
                (rank, !is_cur, crate::sidebar::model::title_of(session))
            });
            if !sessions.is_empty() {
                facts.push(CanonicalFact {
                    id: "group:live".into(),
                    parent_id: None,
                    kind: FactKind::Prompt,
                    origin: None,
                    label: "Live".into(),
                    detail: None,
                    status: None,
                    preview: Some(format!("{} chats in workspace", sessions.len())),
                });
                for session in sessions.into_iter().take(48) {
                    let selector = session.id.selector();
                    let origin = identity("session", &selector);
                    origins.insert(origin.clone(), SlotTarget::Session(session.id.clone()));
                    let mark_str = panel.provider_mark(&session.id.provider);
                    let title = text(&crate::sidebar::model::title_of(session), 96);
                    let path = text(&crate::sidebar::model::path_of(session), 128);
                    let is_cur = current_bound.as_ref() == Some(&session.id);
                    let (status, word, _) = mark_status(session.mark);
                    let detail = if is_cur && session.mark == Mark::Idle {
                        "open".to_owned()
                    } else {
                        word.to_owned()
                    };
                    let mut preview_parts = Vec::new();
                    if !path.is_empty() { preview_parts.push(format!("path {path}")); }
                    preview_parts.push(format!("provider {}/{}", session.id.provider, session.id.flavor));
                    preview_parts.push("Enter opens session".to_owned());
                    let preview = preview_text(&preview_parts.join("\n"), 512);
                    let raw_label = text(&format!("{mark_str} {title}"), 128);
                    let label = if raw_label.trim().is_empty() { "session".to_owned() } else { raw_label };
                    facts.push(CanonicalFact {
                        id: identity("live", &selector),
                        parent_id: Some("group:live".into()),
                        kind: FactKind::Tool,
                        origin: Some(origin),
                        label,
                        detail: Some(detail),
                        status: Some(status),
                        preview: Some(preview),
                    });
                }
            }
        }
        if !self.ui_extensions.activity_events.is_empty() {
            facts.push(CanonicalFact {
                id: "group:recent".into(),
                parent_id: None,
                kind: FactKind::Prompt,
                origin: None,
                label: "Recent".into(),
                detail: None,
                status: None,
                preview: Some("Recent multi-chat state transitions".into()),
            });
            for ev in self.ui_extensions.activity_events.iter().take(32) {
                let selector = ev.session.selector();
                let origin = identity("session", &selector);
                origins.entry(origin.clone()).or_insert_with(|| SlotTarget::Session(ev.session.clone()));
                let age = elapsed_short(ev.at);
                let mut preview_parts = Vec::new();
                if !ev.path.is_empty() { preview_parts.push(format!("path {}", ev.path)); }
                preview_parts.push("Enter opens session".to_owned());
                let preview = preview_text(&preview_parts.join("\n"), 512);
                let raw_label = text(&format!("{} {} · {}", ev.provider_mark, ev.title, ev.verb), 128);
                let label = if raw_label.trim().is_empty() { "activity".to_owned() } else { raw_label };
                facts.push(CanonicalFact {
                    id: format!("ev:{}", ev.seq),
                    parent_id: Some("group:recent".into()),
                    kind: FactKind::Tool,
                    origin: Some(origin),
                    label,
                    detail: Some(age),
                    status: Some(ev.status),
                    preview: Some(preview),
                });
            }
        }
        (facts, origins)
    }

    fn publish_ui_snapshots(&mut self) {
        if !self.ui_extensions.enabled || self.ui_extensions.slots.is_empty() { return; }
        let nav_indices: Vec<usize> = self.ui_extensions.slots.iter().enumerate()
            .filter(|(_, slot)| slot.is_canonical_navigation())
            .map(|(i, _)| i)
            .collect();
        let surface_indices: Vec<usize> = self.ui_extensions.slots.iter().enumerate()
            .filter(|(_, slot)| !slot.is_canonical_navigation())
            .map(|(i, _)| i)
            .collect();
        for idx in nav_indices {
            self.publish_canonical_slot(idx);
        }
        if !surface_indices.is_empty() {
            let stamp = self.workspace_activity_stamp();
            let selector = "workspace:activity".to_owned();
            let mut facts_cache: Option<(Vec<CanonicalFact>, BTreeMap<String, SlotTarget>)> = None;
            for idx in surface_indices {
                let (key, needs_send) = {
                    let slot = &self.ui_extensions.slots[idx];
                    (slot.key.clone(), !slot.in_flight && slot.seen.as_ref() != Some(&(selector.clone(), stamp)))
                };
                if !needs_send { continue; }
                let (facts, origins) = facts_cache.get_or_insert_with(|| self.project_workspace_activity()).clone();
                let s = &mut self.ui_extensions;
                let slot = &mut s.slots[idx];
                if slot.selector != selector {
                    slot.reset_scope(selector.clone());
                    s.surfaces.unmount(&key);
                    s.surfaces.mount_with_mode(key.clone(), FoldMode::Expanded, true);
                    s.overlays.close(&key);
                }
                let mut facts = facts;
                slot.revision = slot.revision.wrapping_add(1).max(1);
                let boundary = slot.snapshot.as_ref().is_some_and(|previous| stabilize_facts(&mut facts, previous));
                let view_epoch = if boundary { slot.view_epoch.wrapping_add(1).max(1) } else { slot.view_epoch };
                let mut snapshot = CanonicalSnapshot {
                    instance_epoch: key.instance_epoch.clone(),
                    scope: ViewScope { logical_session: identity("view", &selector), view_epoch },
                    revision: slot.revision,
                    complete: true,
                    facts,
                };
                if let Err(reason) = fit_snapshot(&mut snapshot) {
                    slot.seen = Some((selector.clone(), stamp));
                    self.transcript.show_warning(&format!("UI activity snapshot unavailable: {reason}"));
                    continue;
                }
                if let Some(host) = s.host.as_mut() {
                    if let Err(reason) = host.publish_snapshot(snapshot.clone()) {
                        slot.seen = Some((selector.clone(), stamp));
                        self.transcript.show_warning(&format!("UI panels: {}", text(&reason, 512)));
                        continue;
                    }
                }
                if boundary {
                    slot.view_epoch = view_epoch;
                    s.painted = None;
                    s.hover = None;
                    s.overlays.close(&key);
                }
                let notify_dirty = s.open && s.active_slot_index() == Some(idx);
                let slot = &mut s.slots[idx];
                slot.snapshot = Some(snapshot);
                slot.origins = origins;
                slot.seen = Some((selector.clone(), stamp));
                slot.in_flight = true;
                if notify_dirty {
                    self.dirty = true;
                }
            }
        }
    }

    fn publish_canonical_slot(&mut self, idx: usize) {
        if self.bound.is_none() && self.root_ui_selector().is_some() {
            self.publish_root_ui_snapshot(idx);
            return;
        }
        let selector = self.bound_ui_selector();
        let conversation = self.conversation.as_ref().filter(|_| matches!(self.device, device::Device::Sticky { .. }));
        let Some((selector, conversation)) = selector.zip(conversation) else {
            let key = self.ui_extensions.slots[idx].key.clone();
            if self.ui_extensions.slots[idx].snapshot.is_some() {
                let slot = &mut self.ui_extensions.slots[idx];
                slot.snapshot = None;
                slot.seen = None;
                slot.in_flight = false;
                slot.view_epoch = slot.view_epoch.wrapping_add(1).max(1);
                self.ui_extensions.painted = None;
                self.ui_extensions.overlays.close(&key);
            }
            return;
        };
        let stamp = conversation.stamp();
        let key = self.ui_extensions.slots[idx].key.clone();
        if self.ui_extensions.slots[idx].seen.as_ref() == Some(&(selector.clone(), stamp)) { return; }
        if self.ui_extensions.slots[idx].selector != selector {
            let s = &mut self.ui_extensions;
            s.expand_requested |= s.open && s.surfaces.surface(&key).is_some_and(|surface| surface.presentation == Presentation::Expanded);
            s.slots[idx].reset_scope(selector.clone());
            s.surfaces.unmount(&key);
            s.surfaces.mount_with_mode(key.clone(), FoldMode::parse(&crate::settings::right_sidebar_mode()), false);
            s.painted = None;
            s.hover = None;
            s.overlays.close(&key);
            s.agent_cursor = 0;
            s.agent_scroll = 0;
        }
        if self.ui_extensions.slots[idx].in_flight { return; }
        let window = self.display.as_ref().and_then(crate::display::DisplaySession::accepted_window);
        let all: BTreeSet<String> = window.map(|window| window.blocks.iter().chain(window.audit.iter().flat_map(|audit| audit.blocks.iter())).map(|block| block.id.as_str().to_owned()).collect()).unwrap_or_default();
        let mut allowed = BTreeSet::new();
        for step in conversation.navigation_steps().iter().rev() {
            if all.contains(&step.origin) && allowed.len() < 256 { allowed.insert(step.origin.clone()); }
        }
        let (mut facts, origins, truncated) = project(conversation.navigation_steps(), &allowed);
        let complete = projection_complete(window.is_some_and(|window| window.range.start_index == 0 && window.audit.as_ref().is_none_or(|audit| audit.total == audit.blocks.len() as u64)), all.len(), truncated);
        let s = &mut self.ui_extensions;
        let slot = &mut s.slots[idx];
        slot.revision = slot.revision.wrapping_add(1).max(1);
        let boundary = slot.snapshot.as_ref().is_some_and(|previous| stabilize_facts(&mut facts, previous));
        let view_epoch = if boundary { slot.view_epoch.wrapping_add(1).max(1) } else { slot.view_epoch };
        let mut snapshot = CanonicalSnapshot { instance_epoch: key.instance_epoch.clone(), scope: ViewScope { logical_session: identity("view", &selector), view_epoch }, revision: slot.revision, complete, facts };
        if let Err(reason) = fit_snapshot(&mut snapshot) {
            slot.seen = Some((selector, stamp));
            self.transcript.show_warning(&format!("UI navigation snapshot unavailable: {reason}"));
            return;
        }
        if let Some(host) = s.host.as_mut() {
            if let Err(reason) = host.publish_snapshot(snapshot.clone()) {
                slot.seen = Some((selector, stamp));
                self.transcript.show_warning(&format!("UI navigation: {}", text(&reason, 512)));
                return;
            }
        }
        if boundary { slot.view_epoch = view_epoch; s.painted = None; s.hover = None; s.overlays.close(&key); }
        slot.snapshot = Some(snapshot);
        slot.origins = origins;
        slot.seen = Some((selector, stamp));
        slot.in_flight = true;
        self.dirty = true;
    }

    fn bound_ui_selector(&self) -> Option<String> {
        let bound = self.bound.as_ref()?;
        if self.native.is_none() { return Some(bound.session.selector()); }
        let link = bound.link.as_ref().filter(|link| link.has_chat())?;
        let display = self.display.as_ref()?;
        if display.accepted_window().is_none() { return None; }
        let expected = display.expected();
        let selector = if let Some(selector) = link.selector.as_deref() {
            if !bound_controller::shows(display, selector) { return None; }
            selector.to_owned()
        } else {
            if link.provider.as_deref() != Some(expected.provider.as_str()) || link.native_id.as_deref() != Some(expected.native_id.as_str()) { return None; }
            crate::sidebar::SessionId::new(expected.provider.as_str(), expected.flavor.as_str(), &expected.native_id).selector()
        };
        Some(format!("tty:{}:{}", bound.session.selector(), selector))
    }

    fn root_ui_selector(&self) -> Option<String> {
        if self.bound.is_some() || self.native.is_some() || self.client.is_unattached()
            || !matches!(self.device, device::Device::Sticky { .. }) || self.profile.session.id.is_empty()
            || self.transcript.session_id != self.profile.session.id { return None; }
        Some(format!("root:{:?}:{}:{}", self.draft_key(), self.client.auth_owner_epoch(), self.transcript.view_generation()))
    }

    fn publish_root_ui_snapshot(&mut self, idx: usize) {
        let Some(selector) = self.root_ui_selector() else { return; };
        let stamp = self.transcript.root_navigation_revision();
        let (mut facts, origins) = project_root(&self.transcript);
        let key = self.ui_extensions.slots[idx].key.clone();
        let s = &mut self.ui_extensions;
        if s.slots[idx].selector != selector {
            s.expand_requested |= s.open && s.surfaces.surface(&key).is_some_and(|surface| surface.presentation == Presentation::Expanded);
            s.slots[idx].reset_scope(selector.clone());
            s.surfaces.unmount(&key);
            s.surfaces.mount_with_mode(key.clone(), FoldMode::parse(&crate::settings::right_sidebar_mode()), false);
            s.painted = None;
            s.hover = None;
            s.overlays.close(&key);
            s.agent_cursor = 0;
            s.agent_scroll = 0;
        }
        if facts.is_empty() {
            let slot = &mut s.slots[idx];
            if slot.snapshot.take().is_some() {
                slot.seen = None;
                slot.in_flight = false;
                slot.origins.clear();
                slot.painted_origins.clear();
                s.painted = None;
                s.surfaces.unmount(&key);
                s.surfaces.mount_with_mode(key.clone(), FoldMode::parse(&crate::settings::right_sidebar_mode()), false);
                s.overlays.close(&key);
            }
            return;
        }
        let slot = &mut s.slots[idx];
        if slot.seen.as_ref() == Some(&(selector.clone(), stamp)) || slot.in_flight { return; }
        s.unavailable = None;
        slot.revision = slot.revision.wrapping_add(1).max(1);
        let boundary = slot.snapshot.as_ref().is_some_and(|previous| stabilize_facts(&mut facts, previous));
        let view_epoch = if boundary { slot.view_epoch.wrapping_add(1).max(1) } else { slot.view_epoch };
        let mut snapshot = CanonicalSnapshot { instance_epoch: key.instance_epoch.clone(), scope: ViewScope { logical_session: identity("view", &selector), view_epoch }, revision: slot.revision, complete: false, facts };
        if let Err(reason) = fit_snapshot(&mut snapshot) {
            slot.seen = Some((selector, stamp));
            self.transcript.show_warning(&format!("UI navigation snapshot unavailable: {reason}"));
            return;
        }
        if let Some(host) = s.host.as_mut() {
            if let Err(reason) = host.publish_snapshot(snapshot.clone()) {
                slot.seen = Some((selector, stamp));
                self.transcript.show_warning(&format!("UI navigation: {}", text(&reason, 512)));
                return;
            }
        }
        if boundary { slot.view_epoch = view_epoch; s.painted = None; s.hover = None; s.overlays.close(&key); }
        slot.snapshot = Some(snapshot);
        slot.origins = origins;
        slot.seen = Some((selector, stamp));
        slot.in_flight = true;
        self.dirty = true;
    }

    pub(super) fn agent_entries(&self) -> Vec<AgentEntry> {
        let scene = self.conversation.as_ref().filter(|_| self.bound.is_some()).map(|view| view.transcript()).unwrap_or(&self.transcript);
        let told = scene.task_child_rows();
        let Some((panel, conversation)) = self.sidebar.as_ref().and_then(|panel| Some((panel, panel.conversation_on_screen()?))) else {
            let at_work = told.iter().any(|row| row.running || row.needs_attention);
            return told.iter().map(|row| AgentEntry::Agent { mark: told_mark(row, at_work), depth: 0, row: row.clone() }).collect();
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX));
        let mut entries = Vec::new();
        if panel.on_screen().as_ref() != Some(&conversation) {
            entries.push(AgentEntry::Conversation(conversation.clone(), panel.session_title(&conversation).unwrap_or_default()));
        }
        for row in panel.agent_rows(&conversation) {
            match row {
                crate::sidebar::Row::Session { session, depth, .. } => if let Some(agent) = panel.tree().session(&session) {
                    entries.push(AgentEntry::Agent { row: agent_row(agent, told, now), mark: panel.agent_mark(&session), depth: depth.saturating_sub(1) });
                },
                crate::sidebar::Row::Agents { conversation, count, collapsed, .. } => {
                    entries.push(AgentEntry::Earlier { conversation, count, open: !collapsed });
                }
                _ => {}
            }
        }
        entries
    }

    fn agent_total(&self, entries: &[AgentEntry]) -> usize {
        self.sidebar.as_ref().and_then(|panel| Some(panel.agents(&panel.conversation_on_screen()?).len())).unwrap_or(entries.len())
    }

    pub(super) fn open_agent(&mut self, session: &crate::sidebar::SessionId) {
        self.ui_extensions.focus_requested = false;
        self.dirty = true;
        if self.sidebar.as_ref().is_none_or(|panel| panel.tree().session(session).is_none()) {
            self.sidebar_verb("open-session", &session.selector());
            return;
        }
        let terminals = &self.terminals;
        let request = self.sidebar.as_mut().and_then(|panel|
            panel.request_open(session, &mut self.sides, &mut self.transcript, &|id| terminals.owns(id)));
        self.send_window_edits();
        if let Err(error) = self.sidebar_request(request) {
            self.transcript.show_warning(&error);
        }
    }

    fn active_family_rows(&self) -> Vec<crate::terminal_source::FamilyRow> {
        self.family.rows_for(self.active_session().as_ref())
            .into_iter()
            .filter(|row| row.relation != crate::terminal_source::FamilyRelation::Current)
            .cloned()
            .collect()
    }

    fn compute_active_turn(&self) -> Option<String> {
        let s = &self.ui_extensions;
        let idx = s.nav_slot_index()?;
        let slot = &s.slots[idx];
        let surface = s.surfaces.surface(&slot.key)?;
        let model = surface.model()?;
        let snapshot = slot.snapshot.as_ref()?;
        let prompts: Vec<(&str, Option<usize>)> = model.nodes.iter()
            .filter(|node| snapshot.facts.iter().any(|f| f.id == node.id && f.kind == FactKind::Prompt))
            .map(|node| {
                let line = node.source_origin.as_deref()
                    .and_then(|origin| slot.painted_origins.get(origin))
                    .and_then(|target| match target {
                        SlotTarget::CanonicalOrigin(raw) => {
                            if self.native.is_some() { None }
                            else if let Some(conversation) = self.conversation.as_ref() {
                                let t = conversation.transcript();
                                (0..t.lines().len()).find(|line| t.origin_at(*line).is_some_and(|(start, id)| start == *line && id == raw))
                            } else {
                                self.transcript.root_navigation_line(raw)
                            }
                        }
                        SlotTarget::Session(_) => None,
                    });
                (node.id.as_str(), line)
            })
            .collect();
        if prompts.is_empty() { return None; }
        if self.scroll == 0 {
            return prompts.last().map(|(id, _)| (*id).to_owned());
        }
        let text_ref = self.conversation.as_ref().filter(|_| self.bound.is_some()).map(|c| c.transcript()).unwrap_or(&self.transcript);
        let source = self.content_geometry.as_ref().and_then(|geometry| {
            geometry.line_sources.as_ref().and_then(|s| s.iter().flatten().next().copied())
                .or_else(|| geometry.source_row(geometry.top).map(|row| text_ref.line_at_row(row, geometry.width)))
        });
        source.and_then(|line| {
            prompts.iter().filter(|(_, start)| start.is_some_and(|s| s <= line)).map(|(id, _)| (*id).to_owned()).last()
        }).or_else(|| prompts.last().map(|(id, _)| (*id).to_owned()))
    }

    fn sync_workzone_compaction(&mut self, compact: bool) {
        self.transcript.set_compact_children(compact);
        if let Some(view) = self.conversation.as_mut() {
            view.transcript_mut().set_compact_children(compact);
        }
    }

    fn cycle_views(&mut self, forward: bool) {
        let agent_count = self.agent_entries().len() + self.active_family_rows().len();
        let s = &mut self.ui_extensions;
        let mut views: Vec<ActiveView> = s.slots.iter().map(|slot| ActiveView::Slot(slot.key.clone())).collect();
        if agent_count > 0 || s.view == ActiveView::Agents {
            views.push(ActiveView::Agents);
        }
        if views.is_empty() { return; }
        let current = match &s.view {
            ActiveView::DefaultSlot => s.active_slot_index().and_then(|i| views.iter().position(|v| *v == ActiveView::Slot(s.slots[i].key.clone()))),
            other => views.iter().position(|v| v == other),
        };
        let next = match current {
            Some(current) if forward => (current + 1) % views.len(),
            Some(current) => (current + views.len() - 1) % views.len(),
            None => 0,
        };
        s.view = views[next].clone();
        s.invalidate_paint();
        self.dirty = true;
    }

    pub(super) fn right_panel_room(&self) -> usize {
        use super::side_zone::{ZoneWidths, MAIN_MIN_WITH_ZONES, RIGHT_GUTTER, RIGHT_ZONE};
        if self.narrow() { return 0; }
        let zones = ZoneWidths { right: 0, cover: None, ..self.sides.widths() };
        let room = self.device.viewport(zones).map_or(0, |view| {
            usize::from(view.cols).saturating_sub(
                view.side.left + RIGHT_GUTTER + view.side.right.saturating_sub(RIGHT_ZONE) + MAIN_MIN_WITH_ZONES)
        });
        if room >= crate::settings::RIGHT_SIDEBAR_WIDTH_MIN { room } else { 0 }
    }

    pub(super) fn right_panel_focused(&self) -> bool {
        self.sides.focused().is_some_and(|id| self.ui_extensions.owns_slice(id))
    }

    fn right_panel_width(&self) -> usize {
        self.ui_extensions.width.unwrap_or_else(crate::settings::right_sidebar_width)
    }

    pub(super) fn set_right_panel_width(&mut self, width: usize) {
        use crate::settings::{RIGHT_SIDEBAR_WIDTH_MAX, RIGHT_SIDEBAR_WIDTH_MIN};
        let width = width.clamp(RIGHT_SIDEBAR_WIDTH_MIN, RIGHT_SIDEBAR_WIDTH_MAX);
        self.ui_extensions.width = Some(width);
        let room = self.right_panel_room();
        if let Some(id) = self.ui_extensions.slice.filter(|_| room > 0) {
            self.sides.resize_owned_width(id, width.min(room));
        }
        self.dirty = true;
    }

    pub(super) fn step_right_panel_width(&mut self, delta: isize) {
        let widest = match self.right_panel_room() {
            0 => crate::settings::RIGHT_SIDEBAR_WIDTH_MAX,
            room => room,
        };
        let shown = self.right_panel_width().min(widest);
        self.set_right_panel_width(shown.saturating_add_signed(delta).min(widest));
        self.keep_right_panel_width("kept in settings");
    }

    pub(super) fn keep_right_panel_width(&mut self, kept: &str) {
        let Some(width) = self.ui_extensions.width else { return };
        match crate::settings::set_right_sidebar_width(width) {
            Ok(()) => {
                self.ui_extensions.width = None;
                self.transcript.show_status(&format!("Right sidebar width {width} · {kept}"));
            }
            Err(error) => self.transcript.show_warning(&format!("Right sidebar width not kept: {error}")),
        }
        self.dirty = true;
    }

    pub(super) fn layout_ui_extension(&mut self) {
        let native_loading = if self.native.is_some() {
            Some(if self.bound.as_ref().and_then(|bound| bound.link.as_ref()).is_some_and(|link| link.has_chat()) {
                "Loading conversation"
            } else {
                "No conversation linked"
            })
        } else { None };
        let entries = self.agent_entries();
        let family = self.active_family_rows();
        let agent_count = self.agent_total(&entries) + family.len();
        let active_turn = self.compute_active_turn();
        if !self.ui_extensions.open {
            if let Some(id) = self.ui_extensions.slice.take() { self.sides.close_slice(id); }
            if self.ui_extensions.chrome_owned { self.sides.set_chrome(Side::Right, None); self.ui_extensions.chrome_owned = false; }
            self.ui_extensions.painted = None;
            self.ui_extensions.row_map.clear();
            self.ui_extensions.header_hits.clear();
            self.sync_workzone_compaction(false);
            return;
        }
        let covering = self.covers(Menu::Panel);
        let width = if covering {
            if self.sides.widths().cover.is_some() { usize::from(self.view.cols) } else { 0 }
        } else {
            self.right_panel_width().min(self.right_panel_room())
        };
        if width == 0 {
            if covering && self.sides.focused_on(Side::Right) { self.ui_extensions.focus_requested = true; }
            if let Some(id) = self.ui_extensions.slice.take() { self.sides.close_slice(id); }
            if self.ui_extensions.chrome_owned { self.sides.set_chrome(Side::Right, None); self.ui_extensions.chrome_owned = false; }
            self.ui_extensions.painted = None;
            self.ui_extensions.row_map.clear();
            self.sync_workzone_compaction(false);
            return;
        }
        self.sync_workzone_compaction(!covering);

        let height = usize::from(self.view.rows).saturating_sub(1).min(super::sides::SLICE_MAX);
        let id = *self.ui_extensions.slice.get_or_insert_with(|| self.sides.open_owned_slice(Side::Right, width, height));
        if self.ui_extensions.focus_requested {
            self.sides.focus(Some(id));
            self.ui_extensions.focus_requested = false;
        }
        self.sides.resize_owned_width(id, width);
        self.sides.resize_slice(id, height);
        if let Some(preview) = self.ui_extensions.child_preview.as_ref() {
            let rendered = preview.overlay.view(width.saturating_sub(2), height);
            for (index, slot) in self.sides.slice_slots(id).iter_mut().enumerate() {
                let line = rendered.lines.get(index).map(String::as_str).unwrap_or_default();
                slot.set(&fit_row(1, line.to_owned(), width, None, false));
            }
            self.ui_extensions.row_map.clear();
            self.ui_extensions.header_hits.clear();
            self.sides.set_chrome(Side::Right, Some(&palette::styled("Agents", Style::Dim)));
            self.ui_extensions.chrome_owned = true;
            return;
        }
        let focused = self.sides.focused() == Some(id);
        let agents: Vec<(&crate::work::zone::ChildRow, Mark)> = entries.iter().filter_map(|entry| match entry {
            AgentEntry::Agent { row, mark, .. } => Some((row, *mark)),
            _ => None,
        }).collect();
        let count = |of: Mark| entries.iter().filter(|entry| matches!(entry, AgentEntry::Agent { mark, depth: 0, .. } if *mark == of)).count();
        let (attention_count, working) = (count(Mark::Blocked), count(Mark::Working));
        let switching = self.sidebar.as_ref().is_some_and(|panel| panel.on_screen().is_none());

        let s = &mut self.ui_extensions;
        if s.expand_requested {
            for slot in &s.slots {
                if slot.is_canonical_navigation() {
                    if let Some(surface) = s.surfaces.surface_mut(&slot.key) {
                        surface.set_fold_mode(FoldMode::parse(&crate::settings::right_sidebar_mode()));
                    }
                }
            }
            s.expand_requested = false;
        }
        if agent_count == 0 && !switching && s.view == ActiveView::Agents && !s.slots.is_empty() {
            s.view = ActiveView::DefaultSlot;
        }
        let active_idx = s.active_slot_index();
        let active_is_nav = active_idx.is_some_and(|i| s.slots[i].is_canonical_navigation());
        let active_surface_ready = active_idx.is_some_and(|i| {
            let slot = &s.slots[i];
            let nav_ok = !slot.is_canonical_navigation() || matches!(self.device, device::Device::Sticky { .. });
            nav_ok && s.enabled && slot.snapshot.is_some()
                && s.surfaces.surface(&slot.key).is_some_and(|v| {
                    v.visible && v.model().is_some_and(|m| slot.snapshot.as_ref().is_some_and(|snap| m.scope == snap.scope))
                })
        });

        let total_tabs = s.slots.len() + usize::from(agent_count > 0 || s.view == ActiveView::Agents);
        let chrome_text = if s.view == ActiveView::Agents {
            "» ⏎ open · [ prev · A all"
        } else if active_is_nav && self.native.is_some() {
            "» Stream → Chat · ] next"
        } else if total_tabs > 1 {
            "» ←→ fold · ] next · A all"
        } else {
            "» ←→ fold · e mode · A all"
        };
        self.sides.set_chrome(Side::Right, Some(&palette::styled(chrome_text, Style::Dim)));
        s.chrome_owned = true;
        s.height = self.sides.allocation(id, usize::from(self.view.rows)).map_or(0, |(_, _, h)| h);
        let body_height = s.height.saturating_sub(2);
        s.header_hits.clear();
        s.row_map.clear();

        if active_surface_ready {
            let slot = &s.slots[active_idx.unwrap()];
            let surface = s.surfaces.surface_mut(&slot.key).unwrap();
            surface.set_compact_layout(false);
            if slot.is_canonical_navigation() {
                surface.set_active_turn(active_turn);
            }
            surface.set_viewport(body_height.max(1));
        }

        let header_row = {
            let all_label = crate::glyphs::pick("All↗", "All↗", "All");
            let all_w = crate::paint::cells(all_label);
            let mut tab_specs: Vec<(HeaderTarget, bool, String, usize)> = Vec::new();
            for (idx, slot) in s.slots.iter().enumerate() {
                let is_active = s.view != ActiveView::Agents && active_idx == Some(idx);
                let label = slot.tab_label();
                let styled = if is_active {
                    palette::active_tab(label)
                } else {
                    palette::styled(&format!(" {label} "), Style::Dim)
                };
                let w = crate::paint::cells(&styled);
                tab_specs.push((HeaderTarget::Slot(slot.key.clone()), is_active, styled, w));
            }
            if agent_count > 0 || s.view == ActiveView::Agents {
                let is_active = s.view == ActiveView::Agents;
                let ag_icon = crate::glyphs::pick("◆", "\u{f0c0}", "@");
                let ag_text = format!("{ag_icon} {agent_count}");
                let styled = if is_active {
                    palette::active_tab(&ag_text)
                } else if attention_count > 0 {
                    palette::styled(&format!(" {ag_text} "), Style::Stopped)
                } else {
                    palette::styled(&format!(" {ag_text} "), Style::Dim)
                };
                let w = crate::paint::cells(&styled);
                tab_specs.push((HeaderTarget::Agents, is_active, styled, w));
            }
            let inner = width.saturating_sub(1);
            let tab_budget = inner.saturating_sub(all_w + 1);
            let mut out = String::new();
            let mut cursor_col = 1usize;
            if tab_specs.is_empty() {
                let fallback = palette::styled(" Right ", Style::Dim);
                cursor_col += crate::paint::cells(&fallback);
                out.push_str(&fallback);
            } else {
                let full_w: usize = tab_specs.iter().map(|(_, _, _, w)| *w).sum::<usize>()
                    + tab_specs.len().saturating_sub(1);
                let (start, end) = if full_w <= tab_budget {
                    (0, tab_specs.len())
                } else {
                    let act = tab_specs.iter().position(|(_, a, _, _)| *a).unwrap_or(0);
                    let mut st = act;
                    let mut en = act + 1;
                    let mut used = tab_specs[act].3;
                    let scroll_budget = tab_budget.saturating_sub(4);
                    loop {
                        let mut grew = false;
                        if en < tab_specs.len() && used + 1 + tab_specs[en].3 <= scroll_budget {
                            used += 1 + tab_specs[en].3;
                            en += 1;
                            grew = true;
                        }
                        if st > 0 && used + 1 + tab_specs[st - 1].3 <= scroll_budget {
                            used += 1 + tab_specs[st - 1].3;
                            st -= 1;
                            grew = true;
                        }
                        if !grew { break; }
                    }
                    (st, en)
                };
                if start > 0 {
                    let left_arr = format!("{} ", crate::glyphs::pick("‹", "‹", "<"));
                    cursor_col += crate::paint::cells(&left_arr);
                    out.push_str(&palette::styled(&left_arr, Style::Metadata));
                }
                for (pos, (target, _, styled, w)) in tab_specs[start..end].iter().enumerate() {
                    if pos > 0 {
                        out.push(' ');
                        cursor_col += 1;
                    }
                    s.header_hits.push((target.clone(), cursor_col, cursor_col + *w));
                    out.push_str(styled);
                    cursor_col += *w;
                }
                if end < tab_specs.len() {
                    let right_arr = format!(" {}", crate::glyphs::pick("›", "›", ">"));
                    cursor_col += crate::paint::cells(&right_arr);
                    out.push_str(&palette::styled(&right_arr, Style::Metadata));
                }
            }
            if cursor_col + all_w + 1 <= width {
                let gap = width.saturating_sub(cursor_col + all_w);
                out.push_str(&" ".repeat(gap));
                let start = cursor_col + gap;
                s.header_hits.push((HeaderTarget::AllTasks, start, start + all_w));
                out.push_str(&palette::styled(all_label, Style::Metadata));
            }
            fit_row(1, out, width, None, false)
        };
        let divider_char = crate::glyphs::pick("─", "─", "-");
        let divider_row = fit_row(0, palette::styled(&divider_char.repeat(width), Style::Border), width, None, false);

        let mut rendered_rows: Vec<(String, PaintedRow)> = Vec::with_capacity(s.height);
        if s.height >= 1 { rendered_rows.push((header_row, PaintedRow::Header)); }
        if s.height >= 2 { rendered_rows.push((divider_row, PaintedRow::Divider)); }

        if s.view == ActiveView::Agents {
            let mut agent_items: Vec<(String, PaintedRow, bool)> = Vec::new();
            let dot = |mark: Mark| { let (dot, style) = agent_dot(mark); palette::styled(dot, style) };
            if !agents.is_empty() || !family.is_empty() {
                let sep = crate::glyphs::separator();
                let rollup = if attention_count > 0 {
                    format!("{} {attention_count} needs you{sep}{} {working} working", dot(Mark::Blocked), dot(Mark::Working))
                } else if working > 0 {
                    format!("{} {working} working{sep}{agent_count} total", dot(Mark::Working))
                } else {
                    palette::styled(&format!("{agent_count} agents · settled"), Style::Dim)
                };
                agent_items.push((rollup, PaintedRow::Info, false));
            }

            let mut selectable_positions = Vec::new();
            for entry in &entries {
                let is_sel = focused && selectable_positions.len() == s.agent_cursor;
                selectable_positions.push(agent_items.len());
                let inner = width.saturating_sub(3);
                let aside = |dot: &str, text: &str, style: Style| if is_sel {
                    format!("{}{}",
                        palette::on_selection(&format!("{}{dot} ", crate::glyphs::pick("›", "›", ">")), Style::Accent),
                        palette::styled(&crate::paint::truncate_cells(text, inner.saturating_sub(3)), Style::Selected))
                } else {
                    format!(" {} {}", palette::styled(dot, Style::Dim), palette::styled(&crate::paint::truncate_cells(text, inner.saturating_sub(3)), style))
                };
                let (child, mark, depth) = match entry {
                    AgentEntry::Conversation(session, title) => {
                        agent_items.push((aside(crate::glyphs::pick("↑", "↑", "^"), title, Style::Normal), PaintedRow::Child {
                            task_id: session.native_id.clone(), target: Some(session.clone()), label: title.clone(), journal: None, preview: title.clone(),
                        }, is_sel));
                        continue;
                    }
                    AgentEntry::Earlier { conversation, count, open } => {
                        let fold = if *open { crate::glyphs::pick("▾", "▾", "v") } else { crate::glyphs::pick("▸", "▸", ">") };
                        agent_items.push((aside(fold, &format!("{count} earlier"), Style::Dim), PaintedRow::Earlier(conversation.clone()), is_sel));
                        continue;
                    }
                    AgentEntry::Agent { row, mark, depth } => (row, *mark, 2 * depth),
                };
                let (dot, dot_style) = agent_dot(mark);
                let age = format_age(child.age_ms);
                let right_tag = if child.needs_attention {
                    crate::sidebar::BLOCKED_WORDS.to_owned()
                } else if !age.is_empty() {
                    age
                } else {
                    child.status.clone()
                };
                let tag_w = crate::paint::cells(&right_tag);
                let lead_w = 3;
                let room = inner.saturating_sub(lead_w + tag_w + 1);
                let others = agents.iter().map(|(agent, _)| agent.label.as_str());
                let name = format!("{}{}", " ".repeat(depth), crate::sidebar::model::cut_apart(&child.label, others, room.saturating_sub(depth)));
                let pad = inner.saturating_sub(lead_w + crate::paint::cells(&name) + tag_w);
                let cursor_mark = if is_sel { crate::glyphs::pick("›", "›", ">") } else { " " };
                let colour = palette::thread_colour(&child.key.task_id);
                let line = if is_sel {
                    format!("{}{}{}{}{}",
                        palette::on_selection(cursor_mark, Style::Accent),
                        palette::on_selection(&format!("{dot} "), dot_style),
                        palette::styled(&name, Style::Selected),
                        palette::styled(&" ".repeat(pad), Style::Selected),
                        palette::on_selection(&right_tag, if child.needs_attention || child.failed { Style::Stopped } else { Style::Dim }))
                } else {
                    format!(" {} {}{}{}",
                        palette::styled(dot, dot_style),
                        palette::colour_text(&name, colour),
                        " ".repeat(pad),
                        palette::styled(&right_tag, if child.needs_attention || child.failed { Style::Stopped } else { Style::Dim }))
                };
                let mut preview_lines = vec![format!("{} {} · {}", crate::glyphs::pick("◆", "\u{f4a0}", "@"), child.label, child.status)];
                if let Some(model) = &child.model { preview_lines.push(format!("model {model}")); }
                if let Some((inp, out)) = child.tokens { preview_lines.push(format!("tok {inp} in · {out} out")); }
                if let Some(act) = &child.activity { preview_lines.push(act.clone()); }
                if child.target.is_some() { preview_lines.push("Enter open · p read".into()); }
                let painted_row = PaintedRow::Child {
                    task_id: child.key.task_id.clone(),
                    target: child.target.clone(),
                    label: child.label.clone(),
                    journal: child.journal.clone(),
                    preview: preview_lines.join("\n"),
                };
                agent_items.push((line, painted_row, is_sel));

                let sub_detail = child.activity.clone().or_else(|| {
                    match (child.model.as_deref().filter(|model| *model != "configured"), child.tokens) {
                        (Some(m), Some((i, o))) => Some(format!("{m} · {i}/{o}")),
                        (Some(m), None) => Some(m.to_owned()),
                        (None, Some((i, o))) => Some(format!("{i} in · {o} out")),
                        _ => None,
                    }
                });
                if let Some(detail) = sub_detail {
                    if child.running || child.failed || child.needs_attention || is_sel {
                        let branch = crate::glyphs::pick("  ╰ ", "  ╰ ", "  ` ");
                        let sub = format!("{}{}",
                            palette::styled(branch, Style::Border),
                            palette::styled(&crate::paint::truncate_cells(&detail, inner.saturating_sub(4)), Style::Dim));
                        agent_items.push((sub, PaintedRow::Info, false));
                    }
                }
            }

            if !family.is_empty() {
                if !agents.is_empty() {
                    agent_items.push((palette::styled("─ Family", Style::Metadata), PaintedRow::Info, false));
                }
                for row in &family {
                    selectable_positions.push(agent_items.len());
                    let is_sel = focused && selectable_positions.len() - 1 == s.agent_cursor;
                    let rel_glyph = match row.relation {
                        crate::terminal_source::FamilyRelation::Parent => crate::glyphs::pick("↑", "↑", "^"),
                        _ => crate::glyphs::pick("↳", "↳", ">"),
                    };
                    let label = row.label.as_deref().filter(|l| !l.trim().is_empty()).unwrap_or(&row.native_id);
                    let inner = width.saturating_sub(3);
                    let name = crate::paint::truncate_cells(label, inner.saturating_sub(4));
                    let colour = palette::thread_colour(&row.native_id);
                    let line = if is_sel {
                        format!("{}{}",
                            palette::on_selection(&format!("{}{rel_glyph} ", crate::glyphs::pick("›", "›", ">")), Style::Accent),
                            palette::styled(&name, Style::Selected))
                    } else {
                        format!(" {} {}",
                            palette::styled(rel_glyph, Style::Dim),
                            if row.session.is_some() { palette::colour_text(&name, colour) } else { palette::styled(&name, Style::Dim) })
                    };
                    let mut preview_lines = vec![format!("{rel_glyph} {label}")];
                    preview_lines.push(format!("id {}", row.native_id));
                    if let Some(err) = &row.unavailable { preview_lines.push(format!("err {err}")); }
                    else if row.session.is_some() { preview_lines.push("Enter open · p read".into()); }
                    agent_items.push((line, PaintedRow::Family {
                        native_id: row.native_id.clone(),
                        target: row.session.clone(),
                        unavailable: row.unavailable.clone(),
                        preview: preview_lines.join("\n"),
                    }, is_sel));
                }
            }

            if agent_items.is_empty() {
                agent_items.push((palette::styled("No child agents", Style::Dim), PaintedRow::Info, false));
                agent_items.push((palette::styled("A opens /tasks center", Style::Metadata), PaintedRow::Info, false));
            }
            if !selectable_positions.is_empty() {
                s.agent_cursor = s.agent_cursor.min(selectable_positions.len() - 1);
                let sel_row = selectable_positions[s.agent_cursor];
                if sel_row < s.agent_scroll { s.agent_scroll = sel_row; }
                if body_height > 0 && sel_row >= s.agent_scroll + body_height {
                    s.agent_scroll = sel_row + 1 - body_height;
                }
            }
            s.agent_rows = selectable_positions.iter().map(|at| agent_items[*at].1.clone()).collect();
            let total = agent_items.len();
            if focused && !selectable_positions.is_empty() {
                let hint = if width >= 24 { "Enter open · p read" } else { "p read" };
                if let Some(header) = rendered_rows.get_mut(1) {
                    header.0 = fit_row(1, palette::styled(hint, Style::Dim), width, None, false);
                }
            }
            s.agent_scroll = s.agent_scroll.min(total.saturating_sub(body_height));
            for (offset, (line, meta, is_sel)) in agent_items.into_iter().skip(s.agent_scroll).take(body_height).enumerate() {
                let bar = scrollbar_cell(offset, body_height, total, s.agent_scroll);
                rendered_rows.push((fit_row(1, line, width, bar, is_sel), meta));
            }
        } else if !active_surface_ready {
            s.painted = None;
            let message = if s.host.is_none() || (s.slots.is_empty() && s.catalog == Some(0)) { "No UI plugins available" }
                else if s.slots.is_empty() { "Loading UI plugins…" }
                else if active_is_nav {
                    if let Some(reason) = native_loading { reason }
                    else if self.transcript.has_conversation() { "Navigation unavailable" }
                    else { "Waiting for conversation" }
                } else {
                    "Loading panel…"
                };
            if body_height >= 1 {
                rendered_rows.push((fit_row(1, palette::styled(message, Style::Dim), width, None, false), PaintedRow::Info));
            }
        } else {
            let slot = &s.slots[active_idx.unwrap()];
            let key = slot.key.clone();
            let is_nav = slot.is_canonical_navigation();
            let surface = s.surfaces.surface(&key).unwrap();
            let rows = surface.rows();
            let inline_children = if is_nav { agents.as_slice() } else { &[] };
            let total = rows.len() + inline_children.len();
            let has_bar = total > body_height;
            let inner = width.saturating_sub(1 + if has_bar { 2 } else { 1 });
            let active_turn_id = is_nav.then(|| surface.active_turn().map(str::to_owned)).flatten();

            let mut stream_items: Vec<(String, PaintedRow, bool)> = Vec::with_capacity(total);
            for (idx, node) in rows.iter().enumerate() {
                let selected = focused && surface.selected().is_some_and(|sel| sel.id == node.id);
                let depth = surface.depth_of(node);
                let line = if is_nav {
                    if is_boundary_node(node) {
                        let sym = crate::glyphs::pick("↑", "↑", "^");
                        let txt = format!("{sym} earlier history");
                        if selected { palette::styled(&txt, Style::Selected) } else { palette::styled(&txt, Style::Metadata) }
                    } else if depth == 0 {
                        let has_kids = surface.has_children(&node.id);
                        let folded = has_kids && surface.is_folded(&node.id);
                        let chevron = if has_kids {
                            if folded { crate::glyphs::pick("▸", "▸", ">") } else { crate::glyphs::pick("▾", "▾", "v") }
                        } else {
                            crate::glyphs::pick("·", "·", ".")
                        };
                        let is_active = active_turn_id.as_deref() == Some(node.id.as_str());
                        let (failed, running) = surface.turn_activity(&node.id);
                        let mut right_plain = String::new();
                        let mut right_styled = String::new();
                        if failed {
                            let err = format!(" {}", crate::glyphs::pick("×", "\u{ead7}", "!"));
                            right_plain.push_str(&err);
                            right_styled.push_str(&if selected { palette::on_selection(&err, Style::Stopped) } else { palette::styled(&err, Style::Stopped) });
                        } else if running {
                            let run = format!(" {}", crate::glyphs::pick("◐", "\u{ea77}", "~"));
                            right_plain.push_str(&run);
                            right_styled.push_str(&if selected { palette::on_selection(&run, Style::Status(crate::status_style::Role::Working)) } else { palette::styled(&run, Style::Status(crate::status_style::Role::Working)) });
                        } else if is_active {
                            let cur = format!(" {}", crate::glyphs::pick("◉", "\u{ea9c}", "*"));
                            right_plain.push_str(&cur);
                            right_styled.push_str(&if selected { palette::on_selection(&cur, Style::Status(crate::status_style::Role::Current)) } else { palette::styled(&cur, Style::Status(crate::status_style::Role::Current)) });
                        }
                        let right_w = crate::paint::cells(&right_plain);
                        let prefix_w = 2;
                        let room = inner.saturating_sub(prefix_w + right_w);
                        let label = crate::paint::truncate_cells(&node.label, room);
                        let pad = inner.saturating_sub(prefix_w + crate::paint::cells(&label) + right_w);
                        if selected {
                            format!("{}{}{}",
                                palette::on_selection(&format!("{chevron} "), Style::Accent),
                                palette::styled(&format!("{label}{}", " ".repeat(pad)), Style::Selected),
                                right_styled)
                        } else {
                            let title_style = if is_active { Style::Key } else { Style::Normal };
                            format!("{}{}{}{}",
                                palette::styled(&format!("{chevron} "), if is_active { Style::Accent } else { Style::Dim }),
                                palette::styled(&label, title_style),
                                " ".repeat(pad),
                                right_styled)
                        }
                    } else {
                        let is_last = surface.is_last_sibling(node, &rows, idx) && !(inline_children.len() > 0 && idx + 1 == rows.len());
                        let indent = "  ".repeat(depth.saturating_sub(1).min(3));
                        let branch = if is_last { crate::glyphs::pick("╰ ", "╰ ", "` ") } else { crate::glyphs::pick("├ ", "├ ", "| ") };
                        let icon = tool_icon(&node.label);
                        let (mark, mark_style) = status_mark(node.status);
                        let show_mark = matches!(node.status, Some(NodeStatus::Failed | NodeStatus::Cancelled | NodeStatus::Running | NodeStatus::Pending | NodeStatus::Succeeded));
                        let right_w = if show_mark { 2 } else { 0 };
                        let prefix_w = crate::paint::cells(&indent) + 2 + crate::paint::cells(icon) + 1;
                        let room = inner.saturating_sub(prefix_w + right_w);
                        let label = crate::paint::truncate_cells(&node.label, room);
                        let pad = inner.saturating_sub(prefix_w + crate::paint::cells(&label) + right_w);
                        let icon_style = match node.status {
                            Some(NodeStatus::Failed) => Style::Status(crate::status_style::Role::Interrupted),
                            Some(NodeStatus::Running | NodeStatus::Pending) => Style::Status(crate::status_style::Role::Working),
                            _ => Style::Dim,
                        };
                        let label_style = match node.status {
                            Some(NodeStatus::Failed) => Style::Stopped,
                            Some(NodeStatus::Running | NodeStatus::Pending) => Style::Normal,
                            _ => Style::Dim,
                        };
                        if selected {
                            format!("{}{}{}{}",
                                palette::on_selection(&format!("{indent}{branch}"), Style::Border),
                                palette::on_selection(&format!("{icon} "), icon_style),
                                palette::styled(&format!("{label}{}", " ".repeat(pad)), Style::Selected),
                                if show_mark { palette::on_selection(&format!(" {mark}"), mark_style) } else { String::new() })
                        } else {
                            format!("{}{}{}{}{}",
                                palette::styled(&format!("{indent}{branch}"), Style::Border),
                                palette::styled(&format!("{icon} "), icon_style),
                                palette::styled(&label, label_style),
                                " ".repeat(pad),
                                if show_mark { palette::styled(&format!(" {mark}"), mark_style) } else { String::new() })
                        }
                    }
                } else if depth == 0 {
                    let has_kids = surface.has_children(&node.id);
                    let folded = has_kids && surface.is_folded(&node.id);
                    let chevron = if has_kids {
                        if folded { crate::glyphs::pick("▸", "▸", ">") } else { crate::glyphs::pick("▾", "▾", "v") }
                    } else {
                        crate::glyphs::pick("·", "·", ".")
                    };
                    let room = inner.saturating_sub(2);
                    let label = crate::paint::truncate_cells(&node.label, room);
                    let pad = inner.saturating_sub(2 + crate::paint::cells(&label));
                    if selected {
                        format!("{}{}",
                            palette::on_selection(&format!("{chevron} "), Style::Accent),
                            palette::styled(&format!("{label}{}", " ".repeat(pad)), Style::Selected))
                    } else {
                        format!("{}{}{}",
                            palette::styled(&format!("{chevron} "), Style::Dim),
                            palette::styled(&label, Style::Metadata),
                            " ".repeat(pad))
                    }
                } else {
                    let is_last = surface.is_last_sibling(node, &rows, idx);
                    let indent = "  ".repeat(depth.saturating_sub(1).min(3));
                    let branch = if is_last { crate::glyphs::pick("╰ ", "╰ ", "` ") } else { crate::glyphs::pick("├ ", "├ ", "| ") };
                    let (dot, dot_style) = surface_status_dot(node.status);
                    let detail = node.detail.as_deref().filter(|d| !d.trim().is_empty()).unwrap_or("");
                    let right_text = if detail.is_empty() { String::new() } else { format!(" {}", crate::paint::truncate_cells(detail, 8)) };
                    let right_w = crate::paint::cells(&right_text);
                    let prefix_w = crate::paint::cells(&indent) + 2 + crate::paint::cells(dot) + 1;
                    let room = inner.saturating_sub(prefix_w + right_w);
                    let right_style = match node.status {
                        Some(NodeStatus::Failed) => Style::Status(crate::status_style::Role::Interrupted),
                        Some(NodeStatus::Running) => Style::Status(crate::status_style::Role::Working),
                        Some(NodeStatus::Succeeded) => Style::Status(crate::status_style::Role::Complete),
                        Some(NodeStatus::Cancelled) => Style::Status(crate::status_style::Role::Attention),
                        _ => Style::Metadata,
                    };
                    let label_style = match node.status {
                        Some(NodeStatus::Failed) => Style::Status(crate::status_style::Role::Interrupted),
                        Some(NodeStatus::Running | NodeStatus::Succeeded) => Style::Normal,
                        _ => Style::Dim,
                    };
                    let badge_session = node.source_origin.as_deref()
                        .and_then(|origin| slot.painted_origins.get(origin))
                        .and_then(|target| match target {
                            SlotTarget::Session(session) => Some(session),
                            SlotTarget::CanonicalOrigin(_) => None,
                        });
                    let badge_split = badge_session.and_then(|session| {
                        let (mark, rest) = node.label.split_once(' ')?;
                        let mark_w = crate::paint::cells(mark);
                        (!mark.is_empty() && mark_w <= 3 && room > mark_w + 1).then_some((session, mark, mark_w, rest))
                    });
                    if let Some((session, mark, mark_w, rest)) = badge_split {
                        let rest_trunc = crate::paint::truncate_cells(rest, room.saturating_sub(mark_w + 1));
                        let pad = inner.saturating_sub(prefix_w + mark_w + 1 + crate::paint::cells(&rest_trunc) + right_w);
                        let badge = palette::provider_badge_text(&session.provider, &session.flavor, mark, crate::theme::Colour::Default, selected);
                        if selected {
                            format!("{}{}{}{}{}",
                                palette::on_selection(&format!("{indent}{branch}"), Style::Border),
                                palette::on_selection(&format!("{dot} "), dot_style),
                                badge,
                                palette::styled(&format!(" {rest_trunc}{}", " ".repeat(pad)), Style::Selected),
                                if right_text.is_empty() { String::new() } else { palette::on_selection(&right_text, right_style) })
                        } else {
                            format!("{}{}{}{}{}{}",
                                palette::styled(&format!("{indent}{branch}"), Style::Border),
                                palette::styled(&format!("{dot} "), dot_style),
                                badge,
                                palette::styled(&format!(" {rest_trunc}"), label_style),
                                " ".repeat(pad),
                                if right_text.is_empty() { String::new() } else { palette::styled(&right_text, right_style) })
                        }
                    } else {
                        let label = crate::paint::truncate_cells(&node.label, room);
                        let pad = inner.saturating_sub(prefix_w + crate::paint::cells(&label) + right_w);
                        if selected {
                            format!("{}{}{}{}",
                                palette::on_selection(&format!("{indent}{branch}"), Style::Border),
                                palette::on_selection(&format!("{dot} "), dot_style),
                                palette::styled(&format!("{label}{}", " ".repeat(pad)), Style::Selected),
                                if right_text.is_empty() { String::new() } else { palette::on_selection(&right_text, right_style) })
                        } else {
                            format!("{}{}{}{}{}",
                                palette::styled(&format!("{indent}{branch}"), Style::Border),
                                palette::styled(&format!("{dot} "), dot_style),
                                palette::styled(&label, label_style),
                                " ".repeat(pad),
                                if right_text.is_empty() { String::new() } else { palette::styled(&right_text, right_style) })
                        }
                    }
                };
                stream_items.push((line, PaintedRow::Node { key: key.clone(), id: node.id.clone() }, selected));
            }

            for (c_idx, (child, mark)) in inline_children.iter().enumerate() {
                let is_last = c_idx + 1 == inline_children.len();
                let branch = if is_last { crate::glyphs::pick("╰ ", "╰ ", "` ") } else { crate::glyphs::pick("├ ", "├ ", "| ") };
                let icon = crate::glyphs::pick("◆", "\u{f4a0}", "@");
                let (mark, mark_style) = agent_dot(*mark);
                let spaced = |text: &str| if text.trim().is_empty() { String::new() } else { format!(" {text}") };
                let (age, mark) = (spaced(&format_age(child.age_ms)), spaced(mark));
                let suffix_w = crate::paint::cells(&age) + crate::paint::cells(&mark);
                let prefix_w = 2 + crate::paint::cells(icon) + 1;
                let room = inner.saturating_sub(prefix_w + suffix_w);
                let others = inline_children.iter().map(|(agent, _)| agent.label.as_str());
                let name = crate::sidebar::model::cut_apart(&child.label, others, room);
                let pad = inner.saturating_sub(prefix_w + crate::paint::cells(&name) + suffix_w);
                let colour = palette::thread_colour(&child.key.task_id);
                let line = format!("{}{}{}{}{}{}",
                    palette::styled(branch, Style::Border),
                    palette::colour_text(&format!("{icon} "), colour),
                    palette::colour_text(&name, colour),
                    " ".repeat(pad),
                    palette::styled(&age, Style::Metadata),
                    palette::styled(&mark, mark_style));
                let preview = format!("{} {} · {}\nClick opens it", icon, child.label, child.status);
                stream_items.push((line, PaintedRow::Child { task_id: child.key.task_id.clone(), target: child.target.clone(),
                    label: child.label.clone(), journal: child.journal.clone(), preview }, false));
            }

            let first = surface.first().min(stream_items.len().saturating_sub(body_height));
            for (offset, (line, meta, is_sel)) in stream_items.into_iter().skip(first).take(body_height).enumerate() {
                let bar = scrollbar_cell(offset, body_height, total, first);
                rendered_rows.push((fit_row(1, line, width, bar, is_sel), meta));
            }
        }

        let mut slots = self.sides.slice_slots(id);
        for (at, slot) in slots.iter_mut().enumerate() {
            if let Some((line, meta)) = rendered_rows.get(at) {
                slot.set(line);
                s.row_map.push(meta.clone());
            } else {
                slot.set("");
                s.row_map.push(PaintedRow::Info);
            }
        }
    }

    pub(super) fn prepare_navigation_rail(&mut self) {
        use super::super::navigation_rail::{Prompt, Rail};
        let s = &self.ui_extensions;
        let old_hover = s.rail.as_ref().and_then(|r| r.hover);
        let nav_slot = s.nav_slot_index().map(|i| &s.slots[i]);
        let surface = nav_slot.and_then(|slot| s.surfaces.surface(&slot.key));
        let model = surface.and_then(|v| v.model());
        let admitted = s.enabled && nav_slot.zip(model).is_some_and(|(slot, model)| {
            slot.snapshot.as_ref().is_some_and(|snap| snap.scope == model.scope)
                && (self.bound_ui_selector().as_ref() == Some(&slot.selector) || self.root_ui_selector().as_ref() == Some(&slot.selector))
        }) && surface.is_some_and(|v| v.visible);
        let expanded = s.open && self.view.right_zone().width > 0;
        if (!s.open && self.view.right_zone().width > 0) || (!admitted && !expanded) {
            self.ui_extensions.rail = None;
            if self.ui_extensions.hover.as_deref().is_some_and(|h| h.starts_with("rail:")) {
                self.ui_extensions.hover = None;
                for slot in &self.ui_extensions.slots { self.ui_extensions.overlays.close(&slot.key); }
            }
            return;
        }
        let prompts = if admitted {
            let slot = nav_slot.unwrap();
            let snap = slot.snapshot.as_ref().unwrap();
            model.unwrap().nodes.iter().filter(|node|
                snap.facts.iter().any(|f| f.id == node.id && f.kind == FactKind::Prompt))
                .filter_map(|node| {
                    let origin = node.source_origin.as_ref()?;
                    let SlotTarget::CanonicalOrigin(raw) = slot.painted_origins.get(origin)? else { return None; };
                    let line = if self.native.is_some() { None }
                        else if let Some(conversation) = self.conversation.as_ref() {
                            let t = conversation.transcript();
                            (0..t.lines().len()).find(|line| t.origin_at(*line).is_some_and(|(start, id)| start == *line && id == raw))
                        } else { self.transcript.root_navigation_line(raw) };
                    Some(Prompt { id: node.id.clone(), origin: origin.clone(), label: node.label.clone(), preview: node.preview.clone(), line })
                }).collect()
        } else { Vec::new() };
        self.ui_extensions.rail = Some(Rail { expanded, prompts, hover: old_hover, ..Rail::default() });
    }

    pub(super) fn navigation_rail_mouse(&mut self, mouse: &lib_terminal_io::event::MouseEvent) -> bool {
        if !matches!(self.view.hit(mouse.column, mouse.row), Hit::Rail { .. }) {
            if let Some(rail) = self.ui_extensions.rail.as_mut() { if rail.hover.take().is_some() { self.dirty = true; } }
            return false;
        }
        let Some(rail) = self.ui_extensions.rail.as_ref() else { return false; };
        if !rail.visible() || self.view.cols <= 2 { return false; }
        if !self.ui_hits_current() || self.ui_extensions.rail_scroll != self.scroll { return true; }
        let target = rail.target(usize::from(mouse.row));
        match mouse.kind {
            MouseEventKind::Moved => {
                let hover = target;
                if self.ui_extensions.rail.as_ref().unwrap().hover != hover {
                    self.ui_extensions.rail.as_mut().unwrap().hover = hover;
                    self.dirty = true;
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let destination = target.and_then(|t| self.ui_extensions.rail.as_ref()?.destination(t));
                let prompt = destination.and_then(|i| self.ui_extensions.rail.as_ref()?.prompts.get(i)).cloned();
                if let Some(prompt) = prompt {
                    if let Some(idx) = self.ui_extensions.nav_slot_index() {
                        let key = self.ui_extensions.slots[idx].key.clone();
                        if let Some(surface) = self.ui_extensions.surfaces.surface_mut(&key) { surface.select(&prompt.id); }
                        self.activate_slot_origin(&key, &prompt.origin);
                    }
                }
                if self.ui_extensions.hover.as_deref().is_some_and(|h| h.starts_with("rail:")) {
                    self.ui_extensions.hover = None;
                    for slot in &self.ui_extensions.slots { self.ui_extensions.overlays.close(&slot.key); }
                }
                self.spend_the_release(MouseButton::Left);
                self.dirty = true;
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                if self.ui_extensions.hover.as_deref().is_some_and(|h| h.starts_with("rail:")) {
                    self.ui_extensions.hover = None;
                    for slot in &self.ui_extensions.slots { self.ui_extensions.overlays.close(&slot.key); }
                }
                if self.native.is_some() { self.tty_rail_mouse(mouse.row, mouse.kind); }
                else {
                    self.scroll = if matches!(mouse.kind, MouseEventKind::ScrollUp) { self.scroll.saturating_add(1) } else { self.scroll.saturating_sub(1) };
                    self.dirty = true;
                }
            }
            _ => {}
        }
        true
    }

    pub(super) fn ui_extension_painted(&mut self) {
        let s = &mut self.ui_extensions;
        s.rail_scroll = self.scroll;
        let Some(idx) = s.active_slot_index().or_else(|| s.nav_slot_index()) else { s.painted = None; return; };
        let key = s.slots[idx].key.clone();
        let Some(surface) = s.surfaces.surface(&key) else { return; };
        if (!s.open && s.rail.is_none()) || (s.open && self.view.right_zone().width == 0) { s.painted = None; return; }
        if let (Some(snapshot), Some(model)) = (&s.slots[idx].snapshot, surface.model()) {
            let body_height = s.height.saturating_sub(2);
            s.painted = Some((
                key,
                snapshot.scope.logical_session.clone(),
                model.snapshot_revision,
                model.revision,
                (self.view.cols, self.view.rows),
                surface.rows().iter().skip(surface.first()).take(body_height).map(|n| n.id.clone()).collect(),
                self.sides.generation(),
            ));
        }
    }

    pub(super) fn ui_extension_sides_moved(&mut self, from: u64, to: u64) {
        if let Some(painted) = self.ui_extensions.painted.as_mut() {
            if painted.6 == from { painted.6 = to; }
        }
    }

    pub(super) fn ui_extension_allocation_notice(&mut self) {
        let s = &mut self.ui_extensions;
        if !s.open || s.slice.is_none() { return; }
        let reason = "UI panel unavailable: terminal too narrow";
        if self.view.right_zone().width == 0 {
            if self.sides.focused() == s.slice { self.sides.focus(None); s.focus_requested = true; }
            s.invalidate_paint();
            if s.unavailable != Some(reason) { s.unavailable = Some(reason); self.transcript.show_status(reason); self.dirty = true; }
        } else if s.unavailable == Some(reason) {
            s.unavailable = None;
            self.transcript.show_status("UI panel available");
            self.dirty = true;
        }
    }

    pub(super) fn ui_hits_current(&self) -> bool {
        let s = &self.ui_extensions;
        let Some((key, scope, revision, model_revision, size, _, generation)) = s.painted.as_ref() else { return false; };
        let Some(idx) = s.slot_index(key) else { return false; };
        let slot = &s.slots[idx];
        let current = s.surfaces.surface(key).and_then(|v| v.model());
        let selector_ok = if slot.is_canonical_navigation() {
            self.bound_ui_selector().as_ref() == Some(&slot.selector) || self.root_ui_selector().as_ref() == Some(&slot.selector)
        } else {
            true
        };
        (s.open || s.rail.is_some()) && s.enabled && *generation == self.sides.generation() && *size == (self.view.cols, self.view.rows)
            && current.is_some_and(|m| m.revision == *model_revision && m.snapshot_revision == *revision && &m.scope.logical_session == scope && m.scope.view_epoch == slot.view_epoch)
            && selector_ok
    }

    fn activate_slot_origin(&mut self, key: &ContributionKey, origin: &str) {
        let target = self.ui_extensions.slot_index(key)
            .and_then(|i| self.ui_extensions.slots[i].painted_origins.get(origin).cloned());
        match target {
            Some(SlotTarget::CanonicalOrigin(raw)) => self.reveal_raw_origin(&raw),
            Some(SlotTarget::Session(session)) => {
                self.ui_extensions.focus_requested = false;
                self.sidebar_verb("open-session", &session.selector());
            }
            None => {}
        }
    }

    fn reveal_raw_origin(&mut self, raw: &str) {
        if self.native.is_some() {
            if self.bound_ui_selector().is_none() { self.transcript.show_status("Navigation source changed"); return; }
            if self.preview_available() { self.transcript.show_status("Open Chat to navigate to this item"); return; }
            self.press_bound_button();
            if self.native.is_some() || self.preview_only() {
                self.transcript.show_status("Open Chat to navigate to this item");
                return;
            }
        }
        if self.bound.is_none() {
            let Some(line) = self.transcript.root_navigation_line(raw) else { self.transcript.show_status("UI navigation anchor unavailable"); return; };
            let mut scroll = self.scroll;
            let frame = compose::compose_paint_mode(&self.transcript, self.input.as_str(), self.input.cursor, None, self.palette.as_ref(), &mut scroll, self.view, crate::settings::autocomplete_max_visible(), "hidden", &self.footer_chrome());
            self.scroll = frame.scroll_for_line(&self.transcript, line);
            self.dirty = true;
            return;
        }
        let Some(conversation) = self.conversation.as_ref() else { return; };
        let transcript = conversation.transcript();
        let line = (0..transcript.lines().len()).find(|line| transcript.origin_at(*line).is_some_and(|(start, id)| start == *line && id == raw));
        let Some(line) = line else { self.transcript.show_status("UI navigation anchor unavailable"); return; };
        let mut scroll = self.scroll;
        let frame = compose::compose_paint_content(&self.transcript, self.input.as_str(), self.input.cursor, None, self.palette.as_ref(), &mut scroll, self.view, crate::settings::autocomplete_max_visible(), &self.footer_chrome(), compose::ContentView::Conversation(transcript, conversation.stamp()), "hidden");
        self.scroll = frame.scroll_for_line(transcript, line);
        self.dirty = true;
    }

    pub(super) fn ui_extension_owns_key(&self, key: KeyEvent) -> bool {
        if key.modifiers.intersects(lib_terminal_io::event::KeyModifiers::CONTROL | lib_terminal_io::event::KeyModifiers::ALT | lib_terminal_io::event::KeyModifiers::SUPER) {
            return false;
        }
        (self.ui_extensions.view == ActiveView::Agents && key.code == KeyCode::Char('p')) || matches!(
            key.code,
            KeyCode::Esc
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Enter
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::Char(' ' | 'j' | 'k' | 'h' | 'l' | 'e' | 'f' | 'A' | '[' | ']')
        )
    }

    fn read_child_preview(&mut self, target: crate::sidebar::SessionId, title: &str, journal: Option<std::path::PathBuf>) {
        let selector = target.selector();
        let preview = if let Some(path) = journal.filter(|_| self.bound.is_none()
            && self.client.profile().host.generation == "v0"
            && matches!(self.client.profile().history, ox_protocol::ui::History::JournalFile { .. })
            && target.provider == "ox"
            && matches!(target.flavor.as_str(), "ox-cli" | "ox-child")) {
            child_preview::Preview::journal(title, selector, path)
        } else {
            let reader = self.terminals.activity_chat(&target)
                .or_else(|_| self.terminals.stored_chat(&target));
            child_preview::Preview::chat(title, selector, reader)
        };
        self.ui_extensions.child_preview = Some(preview);
        self.ui_extensions.invalidate_paint();
        self.dirty = true;
    }

    pub(super) fn child_preview_event(&mut self, event: &Event) -> bool {
        let Some(preview) = self.ui_extensions.child_preview.as_mut() else { return false };
        let key = match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => *key,
            Event::Mouse(mouse) => {
                use lib_terminal_io::event::MouseEventKind;
                match mouse.kind {
                    MouseEventKind::ScrollUp => KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
                    MouseEventKind::ScrollDown => KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                    _ => return true,
                }
            }
            Event::Key(_) | Event::Paste(_) => return true,
            _ => return false,
        };
        match preview.overlay.handle(key) {
            OverlayAction::Cancel => {
                if let Some(preview) = self.ui_extensions.child_preview.take() {
                    let position = self.ui_extensions.agent_rows.iter().position(|row| matches!(row,
                        PaintedRow::Child { target: Some(session), .. } | PaintedRow::Family { target: Some(session), .. }
                            if session.selector() == preview.selector));
                    if let Some(position) = position {
                        self.ui_extensions.agent_cursor = position;
                    }
                }
                self.sides.focus(self.ui_extensions.slice);
                self.ui_extensions.invalidate_paint();
            }
            OverlayAction::Copy { text } => {
                let result = crate::commands::write_clipboard(text.as_deref().unwrap_or_default())
                    .and_then(|request| self.device.copy(request));
                preview.overlay.detail_copy_result(result);
            }
            _ => {}
        }
        self.dirty = true;
        true
    }

    pub(super) fn ui_extension_event(&mut self, event: ZoneEvent) -> bool {
        let id = match event { ZoneEvent::Click(hit) | ZoneEvent::Context(hit) | ZoneEvent::Mark { hit, .. } => hit.id, ZoneEvent::Scroll { id, .. } | ZoneEvent::Key { id, .. } => id };
        if self.ui_extensions.slice != Some(id) { return false; }
        if matches!(event, ZoneEvent::Key { key: KeyEvent { code: KeyCode::Esc, .. }, .. }) {
            self.ui_extensions.invalidate_paint();
            self.ui_extensions.focus_requested = false;
            self.sides.focus(None);
            self.dirty = true;
            return true;
        }

        if let ZoneEvent::Click(hit) = event {
            if hit.row == 0 {
                if let Some((target, _, _)) = self.ui_extensions.header_hits.iter().find(|(_, start, end)| hit.col >= *start && hit.col < *end).cloned() {
                    if !matches!(&target, HeaderTarget::AllTasks) {
                        self.sides.focus(Some(id));
                    }
                    match target {
                        HeaderTarget::Slot(key) => { self.ui_extensions.view = ActiveView::Slot(key); }
                        HeaderTarget::Agents => { self.ui_extensions.view = ActiveView::Agents; }
                        HeaderTarget::AllTasks => {
                            self.ui_extensions.focus_requested = false;
                            self.sides.focus(None);
                            self.open_management();
                        }
                    }
                    self.ui_extensions.invalidate_paint();
                    self.dirty = true;
                    return true;
                }
            }
        }

        if let ZoneEvent::Key { key: pressed, .. } = event {
            match pressed.code {
                KeyCode::Char('A') => {
                    self.ui_extensions.invalidate_paint();
                    self.ui_extensions.focus_requested = false;
                    self.sides.focus(None);
                    self.open_management();
                    return true;
                }
                KeyCode::Char(']') | KeyCode::Tab => {
                    self.cycle_views(true);
                    return true;
                }
                KeyCode::Char('[') | KeyCode::BackTab => {
                    self.cycle_views(false);
                    return true;
                }
                _ => {}
            }
        }

        if self.ui_extensions.view == ActiveView::Agents {
            let mut chosen = None;
            let mut scan_family = false;
            let at_cursor = self.ui_extensions.agent_rows.get(self.ui_extensions.agent_cursor).cloned();
            match event {
                ZoneEvent::Click(hit) => { chosen = self.ui_extensions.row_map.get(hit.row).cloned(); }
                ZoneEvent::Scroll { delta, .. } => {
                    self.ui_extensions.agent_scroll = self.ui_extensions.agent_scroll.saturating_add_signed((delta * 3) as isize);
                }
                ZoneEvent::Key { key: pressed, .. } => match pressed.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.ui_extensions.agent_cursor = self.ui_extensions.agent_cursor.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        let last = self.ui_extensions.agent_rows.len().saturating_sub(1);
                        self.ui_extensions.agent_cursor = (self.ui_extensions.agent_cursor + 1).min(last);
                    }
                    KeyCode::Char('f') => { scan_family = true; }
                    KeyCode::Char('p') => {
                        match at_cursor {
                            Some(PaintedRow::Child { target: Some(target), label, journal, .. }) => self.read_child_preview(target, &label, journal),
                            Some(PaintedRow::Child { .. }) => self.transcript.show_status("No recorded child session target"),
                            Some(PaintedRow::Family { target: Some(target), native_id, .. }) => {
                                let label = self.active_family_rows().into_iter().find(|row| row.native_id == native_id).and_then(|row| row.label);
                                self.read_child_preview(target, label.as_deref().unwrap_or(&native_id), None);
                            }
                            Some(PaintedRow::Family { unavailable, .. }) => {
                                self.transcript.show_status(unavailable.as_deref().unwrap_or("Native session source unavailable"));
                            }
                            _ => {}
                        }
                        self.dirty = true;
                        return true;
                    }
                    KeyCode::Enter => { chosen = at_cursor; }
                    _ => {}
                },
                _ => {}
            }
            self.ui_extensions.invalidate_paint();
            match chosen {
                Some(PaintedRow::Child { target: Some(session), .. } | PaintedRow::Family { target: Some(session), .. }) => self.open_agent(&session),
                Some(PaintedRow::Earlier(conversation)) => if let Some(panel) = self.sidebar.as_mut() {
                    self.sides.focus(Some(id));
                    panel.fold_earlier(&conversation, &mut self.sides);
                },
                Some(PaintedRow::Family { unavailable, .. }) => {
                    self.sides.focus(Some(id));
                    self.transcript.show_status(unavailable.as_deref().unwrap_or("Native session source unavailable"));
                }
                Some(PaintedRow::Child { .. }) => {
                    self.sides.focus(Some(id));
                    self.transcript.show_status("No recorded child session target");
                }
                _ => if scan_family { self.ask_family(""); },
            }
            self.dirty = true;
            return true;
        }

        if !self.ui_hits_current() { return true; }
        let body_height = self.ui_extensions.height.saturating_sub(2).max(1);
        let Some(active_idx) = self.ui_extensions.active_slot_index() else { return true; };
        let key = self.ui_extensions.slots[active_idx].key.clone();
        let mut activate: Option<(ContributionKey, String)> = None;
        let mut open_child: Option<crate::sidebar::SessionId> = None;
        let mut switch_agents = false;
        let mut status_msg: Option<String> = None;

        match event {
            ZoneEvent::Click(hit) => {
                if let Some(mapped) = self.ui_extensions.row_map.get(hit.row).cloned() {
                    match mapped {
                        PaintedRow::Node { key: node_key, id: node_id } => {
                            if let Some(surface) = self.ui_extensions.surfaces.surface_mut(&node_key) {
                                self.sides.focus(Some(id));
                                surface.select(&node_id);
                                if hit.col <= 2 && surface.has_children(&node_id) {
                                    surface.toggle_fold(&node_id);
                                } else if let Some(origin) = surface.selected().and_then(|n| n.source_origin.clone()) {
                                    activate = Some((node_key, origin));
                                } else if surface.has_children(&node_id) {
                                    surface.toggle_fold(&node_id);
                                } else {
                                    status_msg = Some(surface.selected().and_then(|n| n.detail.clone()).unwrap_or_else(|| "Earlier canonical history".into()));
                                }
                            }
                        }
                        PaintedRow::Child { target: Some(session), .. } => { open_child = Some(session); }
                        PaintedRow::Child { target: None, .. } => {
                            self.sides.focus(Some(id));
                            switch_agents = true;
                        }
                        _ => {}
                    }
                }
            }
            ZoneEvent::Scroll { delta, .. } => {
                if let Some(surface) = self.ui_extensions.surfaces.surface_mut(&key) {
                    surface.scroll(i32::from(delta) * 3, body_height);
                }
            }
            ZoneEvent::Key { key: pressed, .. } => {
                if let Some(surface) = self.ui_extensions.surfaces.surface_mut(&key) {
                    match pressed.code {
                        KeyCode::Up | KeyCode::Char('k') => surface.step(-1, body_height),
                        KeyCode::Down | KeyCode::Char('j') => surface.step(1, body_height),
                        KeyCode::Enter => {
                            if let Some(origin) = surface.selected().and_then(|n| n.source_origin.clone()) {
                                activate = Some((key.clone(), origin));
                            } else if let Some(sel_id) = surface.selected().map(|n| n.id.clone()) {
                                if surface.has_children(&sel_id) { surface.toggle_fold(&sel_id); }
                                else {
                                    status_msg = Some(surface.selected().and_then(|n| n.detail.clone()).unwrap_or_else(|| "Earlier canonical history".into()));
                                }
                            }
                        }
                        KeyCode::Char(' ') => {
                            if let Some(sel_id) = surface.selected().map(|n| n.id.clone()) {
                                if surface.has_children(&sel_id) { surface.toggle_fold(&sel_id); }
                            }
                        }
                        KeyCode::Left | KeyCode::Char('h') => {
                            if let Some(sel_id) = surface.selected().map(|n| n.id.clone()) {
                                if surface.has_children(&sel_id) && !surface.is_folded(&sel_id) {
                                    surface.fold_node(&sel_id, true);
                                } else {
                                    let parent = surface.top_ancestor(&sel_id);
                                    if parent != sel_id {
                                        surface.select(&parent);
                                        surface.fold_node(&parent, true);
                                    }
                                }
                            }
                        }
                        KeyCode::Right | KeyCode::Char('l') => {
                            if let Some(sel_id) = surface.selected().map(|n| n.id.clone()) {
                                if surface.has_children(&sel_id) && surface.is_folded(&sel_id) {
                                    surface.fold_node(&sel_id, false);
                                }
                            }
                        }
                        KeyCode::Char('e') => {
                            let next = surface.fold_mode.cycle();
                            surface.set_fold_mode(next);
                            status_msg = Some(format!("Panel view: {}", next.label()));
                        }
                        KeyCode::End => surface.follow_tail(true),
                        KeyCode::Home => surface.scroll(i32::MIN, body_height),
                        _ => {}
                    }
                }
            }
            _ => {}
        }

        if switch_agents { self.ui_extensions.view = ActiveView::Agents; }
        self.ui_extensions.painted = None;
        self.ui_extensions.hover = None;
        self.ui_extensions.overlays.close(&key);
        if let Some((slot_key, origin)) = activate {
            self.activate_slot_origin(&slot_key, &origin);
            if self.covers(Menu::Panel) { self.close_cover(); }
        }
        if let Some(session) = open_child {
            self.open_agent(&session);
        }
        if let Some(msg) = status_msg { self.transcript.show_status(&msg); }
        self.dirty = true;
        true
    }

    pub(super) fn ui_extension_hover(&mut self, mouse: &lib_terminal_io::event::MouseEvent) {
        if !matches!(mouse.kind, MouseEventKind::Moved) { return; }
        let rail_ready = self.ui_hits_current() && self.ui_extensions.rail_scroll == self.scroll;
        let hit = self.view.hit(mouse.column, mouse.row);
        let s = &mut self.ui_extensions;
        let (overlay_key, hover_id, body): (Option<ContributionKey>, Option<String>, Option<String>) = match hit {
            Hit::RightZone { row, col } => {
                let mapped = self.sides.hit_at(Side::Right, usize::from(row), usize::from(col), usize::from(self.view.rows))
                    .filter(|hit| Some(hit.id) == s.slice)
                    .and_then(|hit| s.row_map.get(hit.row).cloned());
                match mapped {
                    Some(PaintedRow::Node { key, id }) => {
                        let can_preview = s.slot_index(&key)
                            .is_some_and(|i| s.slots[i].capabilities.contains(&Capability::PassivePreview));
                        let is_nav = s.slot_index(&key)
                            .is_some_and(|i| s.slots[i].is_canonical_navigation());
                        if can_preview {
                            if let Some(surface) = s.surfaces.surface(&key) {
                                if let Some(node) = surface.model().and_then(|m| m.nodes.iter().find(|n| n.id == id)) {
                                    let st = status_word(node.status);
                                    let icon = if !is_nav {
                                        surface_status_dot(node.status).0
                                    } else if node.parent_id.is_some() {
                                        tool_icon(&node.label)
                                    } else {
                                        crate::glyphs::pick("▸", "▸", ">")
                                    };
                                    let lines = if is_nav && node.parent_id.is_none() && !is_boundary_node(node) {
                                        let heading = match surface.turn_number(&node.id) {
                                            Some(n) => format!("{icon} Turn {n}"),
                                            None => format!("{icon} Prompt"),
                                        };
                                        let title = if st.is_empty() { heading } else { format!("{heading} · {st}") };
                                        let mut lines = vec![title];
                                        let body = node.preview.as_deref()
                                            .filter(|p| !p.trim().is_empty())
                                            .unwrap_or(&node.label);
                                        if !body.trim().is_empty() {
                                            lines.push(body.to_owned());
                                        }
                                        lines
                                    } else {
                                        let title = if st.is_empty() { format!("{icon} {}", node.label) } else { format!("{icon} {} · {st}", node.label) };
                                        let mut lines = vec![title];
                                        let label_trimmed = node.label.trim();
                                        if let Some(detail) = node.detail.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                                            let redundant = detail.eq_ignore_ascii_case(st)
                                                || detail == label_trimmed
                                                || (detail.eq_ignore_ascii_case("unknown") && st == "unavailable");
                                            if !redundant {
                                                let prefix = if matches!(node.status, Some(NodeStatus::Failed | NodeStatus::Cancelled)) { "err " } else { "" };
                                                lines.push(format!("{prefix}{detail}"));
                                            }
                                        }
                                        if let Some(preview) = node.preview.as_deref() {
                                            let mut first_body = true;
                                            for raw in preview.lines() {
                                                let trimmed = raw.trim();
                                                if trimmed.is_empty() { continue; }
                                                if first_body && (trimmed == label_trimmed || trimmed.strip_prefix(label_trimmed).is_some_and(|rest| rest.starts_with(" · "))) {
                                                    first_body = false;
                                                    continue;
                                                }
                                                first_body = false;
                                                lines.push(trimmed.to_owned());
                                            }
                                        }
                                        lines
                                    };
                                    (Some(key), Some(format!("node:{id}")), Some(lines.join("\n")))
                                } else { (None, None, None) }
                            } else { (None, None, None) }
                        } else { (None, None, None) }
                    }
                    Some(PaintedRow::Child { task_id, preview, .. }) => {
                        let key = s.slots.first().map(|slot| slot.key.clone()).unwrap_or_else(|| ContributionKey {
                            package: "agents".into(), instance_epoch: "builtin".into(), local_id: "agents".into(),
                        });
                        (Some(key), Some(format!("child:{task_id}")), Some(preview))
                    }
                    Some(PaintedRow::Family { native_id, preview, .. }) => {
                        let key = s.slots.first().map(|slot| slot.key.clone()).unwrap_or_else(|| ContributionKey {
                            package: "agents".into(), instance_epoch: "builtin".into(), local_id: "agents".into(),
                        });
                        (Some(key), Some(format!("family:{native_id}")), Some(preview))
                    }
                    _ => (None, None, None),
                }
            }
            Hit::Rail { .. } if rail_ready => {
                if let Some(rail) = s.rail.as_ref().filter(|r| !r.expanded) {
                    let target = rail.target(usize::from(mouse.row));
                    let nav_idx = s.nav_slot_index();
                    let can_preview = nav_idx.is_some_and(|i| s.slots[i].capabilities.contains(&Capability::PassivePreview));
                    if let (true, Some(target), Some(idx)) = (can_preview, target, nav_idx) {
                        if let Some(dest) = rail.destination(target) {
                            if let Some(prompt) = rail.prompts.get(dest) {
                                let header = match target {
                                    super::super::navigation_rail::Target::Previous => format!("{} Previous", crate::glyphs::pick("▴", "▴", "^")),
                                    super::super::navigation_rail::Target::Next => format!("{} Next", crate::glyphs::pick("▾", "▾", "v")),
                                    super::super::navigation_rail::Target::Prompt(i) => format!("{} Turn {}/{}", crate::glyphs::pick("▸", "▸", ">"), i + 1, rail.prompts.len()),
                                };
                                let mut lines = vec![header];
                                let body_text = prompt.preview.as_deref()
                                    .filter(|p| !p.trim().is_empty())
                                    .unwrap_or(&prompt.label);
                                if !body_text.trim().is_empty() {
                                    lines.push(body_text.to_owned());
                                }
                                (Some(s.slots[idx].key.clone()), Some(format!("rail:{dest}:{}", mouse.row)), Some(lines.join("\n")))
                            } else { (None, None, None) }
                        } else { (None, None, None) }
                    } else { (None, None, None) }
                } else { (None, None, None) }
            }
            _ => (None, None, None),
        };
        if hover_id == s.hover { return; }
        s.hover = hover_id;
        for slot in &s.slots {
            s.overlays.close(&slot.key);
        }
        s.overlays.dispose_instance("agents", "builtin");
        if let (Some(key), Some(body)) = (overlay_key, body) {
            let end = body.char_indices().map(|(i, _)| i).chain(std::iter::once(body.len())).take_while(|i| *i <= 4096).last().unwrap_or(0);
            let body = body[..end].to_owned();
            let _ = s.overlays.open(key, body, api::OverlayPlacement::Anchor(api::Rect { x: self.view.main_width(), y: usize::from(mouse.row), width: 1, height: 1 }));
        }
        self.dirty = true;
    }

    pub(super) fn ui_extension_preview(&self) -> Option<&api::PassiveOverlay> {
        self.ui_extensions.overlays.top()
    }

    pub(super) fn put_right_panel_away(&mut self) {
        self.ui_extensions.focus_requested = false;
        self.ui_extensions.invalidate_paint();
        if let Some(id) = self.ui_extensions.slice.take() { self.sides.close_slice(id); }
    }

    pub(super) fn set_right_panel_open(&mut self, open: bool) {
        if !open && self.covers(Menu::Panel) {
            self.close_cover();
            return;
        }
        let s = &mut self.ui_extensions;
        if open && !s.enabled {
            if let Some(host) = s.host.as_mut() {
                match host.set_enabled(true) {
                    Ok(()) => s.enabled = true,
                    Err(reason) => self.transcript.show_warning(&format!("UI panels: {}", text(&reason, 512))),
                }
            }
        }
        let opened = open && !s.open;
        if opened {
            s.expand_requested = true;
            s.focus_requested = true;
        }
        s.open = open;
        s.invalidate_paint();
        if !open {
            s.child_preview = None;
            if let Some(id) = s.slice.take() { self.sides.close_slice(id); }
            if s.chrome_owned { self.sides.set_chrome(Side::Right, None); s.chrome_owned = false; }
            s.focus_requested = false;
            self.sync_workzone_compaction(false);
        }
        if open && self.right_panel_room() == 0 {
            self.close_cover();
            self.cover = Some(Cover { menu: Menu::Panel, opened });
            self.ui_extensions.focus_requested = true;
        }
        self.dirty = true;
    }

    pub(super) fn ui_extension_toggle(&mut self, key: KeyEvent) -> bool {
        if key.code != KeyCode::Char('n') || key.modifiers != (lib_terminal_io::event::KeyModifiers::CONTROL | lib_terminal_io::event::KeyModifiers::ALT) {
            return false;
        }
        let shown = self.ui_extensions.open && self.view.right_zone().width > 0;
        self.set_right_panel_open(!shown);
        true
    }
}
