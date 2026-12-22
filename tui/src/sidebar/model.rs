use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const ARCHIVED: &str = "archived";

pub const UNGROUPED_ID: &str = "";
pub const UNGROUPED_LABEL: &str = "Live";
pub(crate) const NATIVE_UNGROUPED_LABEL: &str = "Ungrouped";

pub const TERMINALS_ID: &str = "\u{1}terminals";
pub const TERMINALS_LABEL: &str = "Terminals";

pub const TERMINAL_PROVIDER: &str = "terminal";

pub const HEADLESS_PROVIDER: &str = "headless";

pub const TERMINAL_MARK: &str = "›_";

#[must_use]
pub fn is_terminal(provider: &str) -> bool {
    matches!(provider, TERMINAL_PROVIDER | HEADLESS_PROVIDER)
}

pub const OPENING: &str = "opening";

#[must_use]
pub fn is_opening(session: &Session) -> bool {
    session.status == OPENING
}

pub const CLOSING: &str = "closing";

#[must_use]
pub fn is_closing(session: &Session) -> bool {
    session.status == CLOSING
        || session
            .status
            .strip_prefix(CLOSING)
            .is_some_and(|reason| reason.starts_with(" · "))
}

pub const EXITED: &str = "exited";

#[must_use]
pub fn is_exited(session: &Session) -> bool {
    session.status == EXITED
}

pub const RESUMING: &str = "resuming";

#[must_use]
pub fn resuming_phase(session: &Session) -> Option<&str> {
    session
        .status
        .strip_prefix(RESUMING)?
        .strip_prefix(" · ")
        .map(str::trim)
        .filter(|phase| !phase.is_empty())
}

pub const NEW_ID: &str = "\u{1}new";
pub const NEW_LABEL: &str = "New +";

pub const REFERENCES_ID: &str = "\u{1}references";
pub const STRUCTURE_ID: &str = "\u{1}structure";
pub const REFERENCES_LABEL: &str = "References";
pub const REFERENCE_CAPTION: &str = "Reference · Read only";

#[must_use]
pub fn is_topic_id(text: &str) -> bool {
    text.strip_prefix("top_")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
}

pub(crate) const DEPTH_MAX: usize = 32;

pub const MARK_CELLS: usize = 2;
pub const BADGE_CELLS: usize = MARK_CELLS + 2;
pub use super::live::{LiveEdit, LiveView, RuntimeKey};

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SessionId {
    pub provider: String,
    pub flavor: String,
    pub native_id: String,
}

impl SessionId {
    #[must_use]
    pub fn new(provider: &str, flavor: &str, native_id: &str) -> Self {
        Self {
            provider: provider.to_owned(),
            flavor: flavor.to_owned(),
            native_id: native_id.to_owned(),
        }
    }

    #[must_use]
    pub fn selector(&self) -> String {
        format!("{}{SELECTOR_PATH}{}{SELECTOR_ID}{}", self.provider, self.flavor, self.native_id)
    }

    #[must_use]
    pub fn from_selector(selector: &str) -> Option<Self> {
        let (provider, rest) = selector.split_once(SELECTOR_PATH)?;
        let (flavor, native_id) = rest.split_once(SELECTOR_ID)?;
        Some(Self::new(provider, flavor, native_id))
    }
}

const SELECTOR_PATH: char = '/';
const SELECTOR_ID: char = ':';

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Working,
    Idle,
    This,
    #[default]
    Unknown,
    Gone,
    Ended,
    Interrupted,
    Blocked,
}

impl Mark {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::This => "this",
            Self::Unknown => "unknown",
            Self::Gone => "gone",
            Self::Ended => "ended",
            Self::Interrupted => "interrupted",
            Self::Blocked => "blocked",
        }
    }

    #[must_use]
    pub fn glyph(self) -> &'static str {
        if crate::glyphs::ascii(){return match self {Self::Working=>"*",Self::Blocked=>"!",Self::Idle=>"-",Self::This=>">",Self::Unknown=>"?",Self::Gone=>"x",Self::Ended=>"+",Self::Interrupted=>"!"};}
        if crate::glyphs::mode()==crate::glyphs::Mode::Nerd{return crate::activity::native_icon(self,true);}
        match self {
            Self::Working => "✶",
            Self::Blocked => "!",
            Self::Idle => "−",
            Self::This => "→",
            Self::Unknown => "?",
            Self::Gone => "×",
            Self::Ended => "✓",
            Self::Interrupted => "■",
        }
    }
}

pub use lib_presentation::navigation::BLOCKED_WORDS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    Tty,
    Chat,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowView {
    #[serde(with = "selector_text")]
    pub bound: SessionId,
    pub mode: ViewMode,
}

mod selector_text {
    use super::SessionId;
    use serde::{de::Error as _, Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(id: &SessionId, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&id.selector())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SessionId, D::Error> {
        let text = String::deserialize(deserializer)?;
        SessionId::from_selector(&text).ok_or_else(|| D::Error::custom(format!("not a session selector: {text:?}")))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub mark: Mark,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub stored: bool,
    #[serde(default)]
    pub named: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_clicks: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<SessionId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub session: SessionId,
    #[serde(default)]
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionMemo {
    pub scope: String,
    pub revision: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub revalidating: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stable_rows: Vec<(SessionId, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_view: Option<LiveView>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace_sections: bool,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_sections: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_memos: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ungrouped_memo: Option<SectionMemo>,
    #[serde(default)]
    pub ungrouped: Vec<SessionId>,
    #[serde(default, with = "sessions_as_list")]
    pub sessions: BTreeMap<SessionId, Session>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub folds: Folds,
    #[serde(default)]
    pub hidden: Vec<Group>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub record_elsewhere: Option<String>,
    #[serde(default)]
    pub kept: Vec<SessionId>,
    #[serde(default)]
    pub hidden_terminals: Vec<SessionId>,
    #[serde(default)]
    pub references: Vec<Reference>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    pub id: String,
    #[serde(default)]
    pub db: Option<String>,
    pub topic: String,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub roster: Option<Roster>,
}

impl Reference {
    #[must_use]
    pub fn label(&self) -> &str {
        match &self.roster {
            Some(Roster::Available { label, .. }) if !label.trim().is_empty() => label,
            _ => &self.topic,
        }
    }

    #[must_use]
    pub fn participants(&self) -> &[Participant] {
        match &self.roster {
            Some(Roster::Available { participants, .. }) => participants,
            _ => &[],
        }
    }

    #[must_use]
    pub fn readable(&self) -> bool {
        matches!(self.roster, Some(Roster::Available { .. }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Roster {
    Available {
        label: String,
        #[serde(default)]
        main_epoch: u64,
        #[serde(default)]
        truncated: bool,
        #[serde(default)]
        participants: Vec<Participant>,
    },
    Unavailable { reason: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    pub session: SessionId,
    #[serde(default)]
    pub locus: String,
    #[serde(default)]
    pub main: bool,
    #[serde(default)]
    pub roles: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folds {
    pub groups: Vec<String>,
    pub nodes: Vec<(String, String)>,
}

mod sessions_as_list {
    use super::{Session, SessionId};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub(super) fn serialize<S: Serializer>(
        map: &BTreeMap<SessionId, Session>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        map.values().collect::<Vec<_>>().serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<SessionId, Session>, D::Error> {
        Ok(Vec::<Session>::deserialize(deserializer)?
            .into_iter()
            .map(|session| (session.id.clone(), session))
            .collect())
    }
}

impl Tree {
    #[must_use]
    pub fn session(&self, id: &SessionId) -> Option<&Session> {
        self.sessions.get(id)
    }

    pub fn put(&mut self, session: Session) {
        self.sessions.insert(session.id.clone(), session);
    }

    #[must_use]
    pub fn is_grouped(&self, id: &SessionId) -> bool {
        self.groups
            .iter()
            .filter(|group| !group.archived)
            .any(|group| group.nodes.iter().any(|node| &node.session == id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edit {
    CreateGroup {
        id: String,
        label: String,
        first: Option<SessionId>,
    },
    RenameGroup {
        id: String,
        label: String,
        purpose: String,
    },
    SetNodeMemo { group: String, node: String, text: String },
    SetSectionMemo { scope: String, expected_revision: u64, text: String },
    Ungroup { id: String },
    Add {
        group: String,
        session: SessionId,
        parent: Option<String>,
    },
    AlsoAdd { group: String, session: SessionId },
    Remove { group: String, node: String },
    Node {
        group: String,
        node: String,
        action: NodeAction,
    },
    GroupSessions {
        id: String,
        label: String,
        sessions: Vec<SessionId>,
    },
    Restore { id: String },
    Archive { id: String },
    Place {
        group: String,
        sessions: Vec<SessionId>,
        parent: Option<String>,
        before: Option<String>,
    },
    RenameSession { session: SessionId, title: String },
    ClearSessionName { session: SessionId },
    SetRightClicks { session: SessionId, value: bool },
    Window(WindowEdit),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowEdit {
    Live(LiveEdit),
    Move { group: String, up: bool },
    Hide { group: String },
    Mount { group: String },
    Fold { group: String, node: Option<String>, folded: bool },
    ShiftLoose { session: SessionId, up: bool },
    Forget { session: SessionId },
    Keep { session: SessionId },
    MoveTerminal { session: SessionId, before: Option<SessionId> },
    HideTerminal { session: SessionId },
    ShowTerminal { session: SessionId },
    MountReference { id: String, db: String, topic: String },
    MoveReference { id: String, before: Option<String> },
    DetachReference { id: String },
    FoldReference { id: String, folded: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeAction {
    Indent,
    Outdent,
    Up,
    Down,
    Flatten,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collapsed {
    pub runtimes: BTreeSet<RuntimeKey>,
    pub groups: BTreeSet<String>,
    pub nodes: BTreeSet<(String, String)>,
    pub references: BTreeSet<String>,
}

impl Collapsed {
    fn group(&self, id: &str) -> bool {
        self.groups.contains(id)
    }

    fn node(&self, group: &str, node: &str) -> bool {
        self.nodes.contains(&(group.to_owned(), node.to_owned()))
    }

    pub fn toggle_group(&mut self, id: &str) -> bool {
        if self.groups.remove(id) {
            return false;
        }
        self.groups.insert(id.to_owned());
        true
    }

    pub fn toggle_node(&mut self, group: &str, node: &str) -> bool {
        let key = (group.to_owned(), node.to_owned());
        if self.nodes.remove(&key) {
            return false;
        }
        self.nodes.insert(key);
        true
    }

    pub fn set_group(&mut self, id: &str, folded: bool) {
        if folded {
            self.groups.insert(id.to_owned());
        } else {
            self.groups.remove(id);
        }
    }

    pub fn set_node(&mut self, group: &str, node: &str, folded: bool) {
        let key = (group.to_owned(), node.to_owned());
        if folded {
            self.nodes.insert(key);
        } else {
            self.nodes.remove(&key);
        }
    }

    fn reference(&self, id: &str) -> bool {
        self.references.contains(id)
    }

    pub fn toggle_reference(&mut self, id: &str) -> bool {
        if self.references.remove(id) {
            return false;
        }
        self.references.insert(id.to_owned());
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guide {
    Blank,
    Quiet,
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    Loose,
    Inside,
    Last,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Offered {
    pub(crate) name: String,
    pub(crate) label: String,
    pub(crate) bracket: Option<String>,
}

impl Offered {
    pub(crate) fn loose(name: &str, label: &str) -> Self {
        Self { name: name.to_owned(), label: label.to_owned(), bracket: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    App(crate::terminal_source::TerminalApp),
    LiveSection { count: usize },
    LiveRuntime { key: RuntimeKey, count: usize, collapsed: bool, mark: Mark },
    Heading {
        group: Option<String>,
        label: String,
        count: usize,
        collapsed: bool,
        mark: Mark,
    },
    Memo { group: String, text: String },
    NodeMemo { group: String, node: String, text: String, guides: Vec<Guide> },
    NodeGap { group: String, guides: Vec<Guide> },
    Session {
        group: Option<String>,
        node: Option<String>,
        session: SessionId,
        mark: Mark,
        depth: usize,
        has_children: bool,
        collapsed: bool,
        guides: Vec<Guide>,
    },
    Terminals { count: usize, collapsed: bool, mark: Mark },
    Hosts { count: usize, collapsed: bool },
    Host { name: String, rail: Rail },
    Bracket { label: String, count: Option<usize> },
    References { count: usize, collapsed: bool },
    Reference { id: String, label: String, count: usize, collapsed: bool, readable: bool },
    Participant { reference: String, session: SessionId },
    Structure { anchor: String, title: String, depth: usize, leaf: bool, collapsed: bool, count: usize },
    Gap,
}

impl Row {
    #[must_use]
    pub fn group_id(&self) -> &str {
        match self {
            Self::App(_) => "\u{1}terminal-apps",
            Self::LiveSection { .. } | Self::LiveRuntime { .. } => UNGROUPED_ID,
            Self::Heading { group, .. } | Self::Session { group, .. } => {
                group.as_deref().unwrap_or(UNGROUPED_ID)
            }
            Self::Memo { group, .. } | Self::NodeMemo { group, .. } | Self::NodeGap { group, .. } => group,
            Self::Terminals { .. } => TERMINALS_ID,
            Self::Hosts { .. } | Self::Host { .. } | Self::Bracket { .. } => NEW_ID,
            Self::References { .. } | Self::Reference { .. } | Self::Participant { .. } => REFERENCES_ID,
            Self::Structure { .. } => STRUCTURE_ID,
            Self::Gap => "",
        }
    }

    #[must_use]
    pub fn session(&self) -> Option<&SessionId> {
        match self {
            Self::App(_) => None,
            Self::Heading { .. }
            | Self::LiveSection { .. }
            | Self::LiveRuntime { .. }
            | Self::Memo { .. }
            | Self::NodeMemo { .. }
            | Self::NodeGap { .. }
            | Self::Terminals { .. }
            | Self::Hosts { .. }
            | Self::Host { .. }
            | Self::Bracket { .. }
            | Self::References { .. }
            | Self::Reference { .. }
            | Self::Participant { .. }
            | Self::Structure { .. }
            | Self::Gap => None,
            Self::Session { session, .. } => Some(session),
        }
    }

    #[must_use]
    pub fn is_gap(&self) -> bool {
        matches!(self, Self::Gap | Self::NodeGap { .. })
    }

    #[must_use]
    pub fn is_inert(&self) -> bool {
        matches!(self, Self::Gap | Self::NodeGap { .. } | Self::LiveSection { .. } | Self::Bracket { .. })
    }

    pub(crate) fn is_runtime_child(&self) -> bool {
        matches!(self, Self::Session { group: None, node: None, depth: 0, guides, .. }
            if matches!(guides.as_slice(),
                [Guide::Quiet] | [Guide::Quiet, Guide::Quiet] | [Guide::Quiet, Guide::Live]))
    }

    #[must_use]
    pub fn is_memo(&self) -> bool {
        matches!(self, Self::Memo { .. } | Self::NodeMemo { .. })
    }

    #[must_use]
    pub fn participant(&self) -> Option<&SessionId> {
        match self {
            Self::Participant { session, .. } => Some(session),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_heading(&self) -> bool {
        matches!(
            self,
            Self::Heading { .. } | Self::LiveRuntime { .. } | Self::Terminals { .. } | Self::Hosts { .. } | Self::References { .. } | Self::Reference { .. }
        )
    }
}

#[must_use]
pub fn header(tree: &Tree) -> String {
    let reached = reachable(tree);
    let shells = reachable_terminals(tree);
    let count = |mark: Mark| reached.iter().filter(|session| session.mark == mark).count();
    let mut parts = vec![format!("{} {}", reached.len(), if reached.len()==1 {"session"} else {"sessions"})];
    if shells > 0 {
        parts.push(format!("{shells} {}", if shells == 1 { "shell" } else { "shells" }));
    }
    let working = count(Mark::Working);
    if working > 0 {
        parts.push(format!("{working} working"));
    }
    let blocked = count(Mark::Blocked);
    if blocked > 0 {
        parts.push(format!("{blocked} {BLOCKED_WORDS}"));
    }
    parts.join(" · ")
}

#[must_use]
pub fn compact_header(tree: &Tree) -> String {
    let reached = reachable(tree);
    let shells = reachable_terminals(tree);
    let count = |mark: Mark| reached.iter().filter(|session| session.mark == mark).count();
    let mut parts = vec![format!("{} AI", reached.len())];
    if shells > 0 {
        parts.push(format!("{shells} sh"));
    }
    let working = count(Mark::Working);
    if working > 0 {
        parts.push(format!("{working} working"));
    }
    let blocked = count(Mark::Blocked);
    if blocked > 0 {
        parts.push(format!("{blocked} {BLOCKED_WORDS}"));
    }
    parts.join(" · ")
}

fn distinct_sessions(tree: &Tree) -> impl Iterator<Item=&Session> {
    let mut seen = BTreeSet::new();
    tree.groups
        .iter()
        .filter(|group| !group.archived)
        .flat_map(|group| group.nodes.iter().map(|node| &node.session))
        .chain(tree.ungrouped.iter().filter(|id| !tree.hidden_terminals.contains(id)))
        .filter(move |id| seen.insert(*id))
        .filter_map(|id| tree.session(id))
}

fn reachable_terminals(tree: &Tree) -> usize {
    distinct_sessions(tree).filter(|session|is_terminal(&session.id.provider)).count()
}

#[must_use]
pub fn reachable(tree: &Tree) -> Vec<&Session> {
    distinct_sessions(tree).filter(|session|!is_terminal(&session.id.provider)).collect()
}

#[must_use]
pub fn runtime_key(tree: &Tree, id: &SessionId) -> Option<RuntimeKey> {
    if !is_terminal(&id.provider) {
        return Some(RuntimeKey::of(id));
    }
    tree.session(id).and_then(|session| session.runtime.clone())
}

#[must_use]
pub fn is_terminal_row(tree: &Tree, id: &SessionId) -> bool {
    lib_presentation::navigation::loose_section(runtime_key(tree, id).is_some(), false) == "terminals"
}

#[must_use]
pub fn row_provider(tree: &Tree, id: &SessionId) -> String {
    runtime_key(tree, id).map_or_else(|| id.provider.clone(), |key| key.provider)
}

#[must_use]
pub fn provider_mark(provider: &str) -> String {
    if is_terminal(provider) {
        return if crate::glyphs::ascii(){">_".into()}else{TERMINAL_MARK.to_owned()};
    }
    let text = crate::paint::truncate_cells(&provider.to_uppercase(), MARK_CELLS);
    let pad = MARK_CELLS.saturating_sub(crate::paint::cells(&text));
    format!("{text}{}", " ".repeat(pad))
}

#[must_use]
pub fn provider_colors(provider: &str) -> Option<([u8; 3], [u8; 3])> {
    provider_ansi_colors(provider).map(|(brand, ink)| (extended_rgb(brand), extended_rgb(ink)))
}

pub(crate) fn provider_ansi_colors(provider: &str) -> Option<(u8, u8)> {
    super::runtimes::Runtimes::default().chip(provider).map(|brand| (brand, CHIP_INK))
}

pub(crate) const CHIP_INK: u8 = 231;

pub(crate) const TERMINAL_MARK_COLORS: (u8, u8) = (237, 248);

fn extended_rgb(index: u8) -> [u8; 3] {
    debug_assert!(index >= 16);
    if index >= 232 {
        return [8 + 10 * (index - 232); 3];
    }
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let cube = usize::from(index - 16);
    [LEVELS[cube / 36], LEVELS[cube / 6 % 6], LEVELS[cube % 6]]
}

#[must_use]
pub fn title_of(session: &Session) -> String {
    lib_presentation::navigation::session_title(&session.title, &session.id.flavor, &session.id.native_id)
}

#[must_use]
pub fn path_of(session: &Session) -> String {
    if session.path.is_empty() {
        return session.id.flavor.clone();
    }
    tilde(&session.path)
}

pub(crate) fn tilde(path: &str) -> String {
    for root in ["/Users/", "/home/"] {
        let Some(rest) = path.strip_prefix(root) else {
            continue;
        };
        let name_len = rest.find('/').unwrap_or(rest.len());
        if name_len == 0 {
            continue;
        }
        return format!("~{}", &rest[name_len..]);
    }
    path.to_owned()
}

#[must_use]
pub fn project(
    tree: &Tree,
    collapsed: &Collapsed,
    query: &str,
    this: Option<&SessionId>,
) -> Vec<Row> {
    project_with_hosts(tree, collapsed, query, this, &[])
}

#[must_use]
pub fn project_with_hosts(
    tree: &Tree,
    collapsed: &Collapsed,
    query: &str,
    this: Option<&SessionId>,
    hosts: &[String],
) -> Vec<Row> {
    let named: Vec<Offered> = hosts.iter().map(|name| Offered::loose(name, name)).collect();
    project_with_new(tree, collapsed, query, this, &named, &[])
}

#[must_use]
pub(crate) fn project_with_new(
    tree: &Tree,
    collapsed: &Collapsed,
    query: &str,
    this: Option<&SessionId>,
    hosts: &[Offered],
    short: &[String],
) -> Vec<Row> {
    project_with_new_ordered(tree,collapsed,query,this,hosts,short,false)
}

pub(crate) fn project_with_new_ordered(
    tree:&Tree,collapsed:&Collapsed,query:&str,this:Option<&SessionId>,
    hosts:&[Offered],short:&[String],ordered:bool,
) -> Vec<Row> {
    project_without_app_terminals(tree, collapsed, query, this, hosts, short, ordered, &BTreeSet::new())
}

pub(crate) fn project_without_app_terminals(
    tree:&Tree,collapsed:&Collapsed,query:&str,this:Option<&SessionId>,
    hosts:&[Offered],short:&[String],ordered:bool,apps:&BTreeSet<SessionId>,
) -> Vec<Row> {
    project_for_panel(tree, collapsed, query, this, hosts, short, ordered, apps, false)
}

pub(crate) fn project_for_panel(
    tree:&Tree,collapsed:&Collapsed,query:&str,this:Option<&SessionId>,
    hosts:&[Offered],short:&[String],ordered:bool,apps:&BTreeSet<SessionId>,read_only:bool,
) -> Vec<Row> {
    let needle = query.trim().to_lowercase();
    let searching = !needle.is_empty();
    let hide_empty_memo = crate::settings::sidebar_hide_empty_memo() || read_only;
    let inline_single = crate::settings::sidebar_inline_single_runtime();
    let children = runtime_children(tree);
    let mut rows = Vec::new();
    let mut later = Vec::new();
    let mut section = None;
    let mut sections = 0;
    for group in &tree.groups {
        sections += 1;
        let label = tree.group_sections.get(&group.id);
        let rows = if label.is_some() { &mut later } else { &mut rows };
        set_apart(rows);
        if let Some(label) = label.filter(|label| section != Some(*label)) {
            let count = tree.groups.iter()
                .filter(|other| tree.group_sections.get(&other.id) == Some(label))
                .map(|other| other.nodes.len())
                .sum();
            rows.push(Row::Bracket { label: label.clone(), count: Some(count) });
            section = Some(label);
        }
        if group.archived {
            rows.push(Row::Heading {
                group: Some(group.id.clone()),
                label: format!("{} · {ARCHIVED}", group.label),
                count: group.nodes.len(),
                collapsed: true,
                mark: Mark::Unknown,
            });
            if !group.purpose.trim().is_empty() {
                rows.push(Row::Memo { group: group.id.clone(), text: group.purpose.clone() });
            }
            continue;
        }
        let folded = lib_presentation::navigation::folded_now(collapsed.group(&group.id), searching);
        rows.push(Row::Heading {
            group: Some(group.id.clone()),
            label: group.label.clone(),
            count: group.nodes.len(),
            collapsed: folded,
            mark: held(tree, group.nodes.iter().map(|node| &node.session), this),
        });
        if !folded {
            rows.extend(group_rows(tree, group, collapsed, &children, &needle, searching, this, hide_empty_memo));
            if !hide_empty_memo || !group.purpose.trim().is_empty() {
                rows.push(Row::Memo { group: group.id.clone(), text: group.purpose.clone() });
            }
        }
    }
    let hidden: BTreeSet<&SessionId> = tree.hidden_terminals.iter().chain(apps.iter()).collect();
    let (terminals, live): (Vec<&SessionId>, Vec<&SessionId>) = tree
        .ungrouped
        .iter()
        .filter(|id| !hidden.contains(id))
        .filter(|id| tree.session(id).is_none_or(|session| session.parent.is_none()))
        .partition(|id| is_terminal_row(tree, id));
    let keyed: Vec<(&SessionId, RuntimeKey)> = live.iter().filter_map(|id| runtime_key(tree, id).map(|key| (*id, key))).collect();
    let native = tree.live_view.is_some();
    let grouped = native && tree.workspace_sections;
    let loose = |rows: &mut Vec<Row>, ids: &[&SessionId], guide| {
        for id in ids {
            if searching && !matches(tree, id, &needle) {
                continue;
            }
            let has = children.contains_key(id);
            rows.push(Row::Session {
                group: None,
                node: None,
                session: (*id).clone(),
                mark: mark_of(tree, id, this),
                depth: 0,
                has_children: has,
                collapsed: has && !children_open(collapsed, id),
                guides: if grouped && guide != Guide::Blank { vec![Guide::Quiet, guide] } else { vec![guide] },
            });
            push_runtime_children(rows, tree, &children, collapsed, id, 0, this);
        }
    };
    let mut references = reference_rows(tree, collapsed);
    let (states, text) = presence_query(&needle);
    let shown: Vec<&Offered> = hosts
        .iter()
        .filter(|row| {
            !searching
                || (states.is_empty() && holds_query([row.name.as_str(), row.label.as_str()], &text))
        })
        .collect();
    for section in lib_presentation::navigation::sidebar_sections(
        terminals.len(), references.len(), hosts.len(), shown.len(), grouped, searching) {
        match section {
            "live" => {
                let folded = !native && lib_presentation::navigation::folded_now(collapsed.group(UNGROUPED_ID), searching);
                if native || (!live.is_empty() && (sections > 0 || !hosts.is_empty() || !terminals.is_empty() || !tree.references.is_empty())) {
                    set_apart(&mut rows);
                    if native {
                        rows.push(Row::LiveSection { count: live.len() + terminals.len() });
                    } else {
                        rows.push(Row::Heading {
                            group: None,
                            label: UNGROUPED_LABEL.to_owned(),
                            count: live.len(),
                            collapsed: folded,
                            mark: held(tree, live.iter().copied(), this),
                        });
                    }
                }
                if !folded {
                    if let Some(view) = &tree.live_view {
                        for key in view.runtimes(&keyed) {
                            let ids = view.sessions(&keyed, &key);
                            let visible: Vec<_> = ids.iter().copied().filter(|id| !searching || matches(tree, id, &needle)).collect();
                            if searching && visible.is_empty() { continue; }
                            if inline_single && ids.len() == 1 && !collapsed.runtimes.contains(&key) {
                                if let Some(id) = visible.first() {
                                    let has = children.contains_key(id);
                                    rows.push(Row::Session { group: None, node: None, session: (*id).clone(),
                                        mark: mark_of(tree, id, this), depth: 0, has_children: has,
                                        collapsed: has && !children_open(collapsed, id),
                                        guides: vec![if has { Guide::Live } else { Guide::Blank }] });
                                    push_runtime_children(&mut rows, tree, &children, collapsed, id, 0, this);
                                }
                                continue;
                            }
                            let folded = lib_presentation::navigation::folded_now(collapsed.runtimes.contains(&key), searching);
                            let closed_above = rows.last().is_some_and(Row::is_runtime_child);
                            let folded_above = !folded && matches!(rows.last(), Some(Row::LiveRuntime { .. }));
                            if !grouped && (closed_above || folded_above) {
                                rows.push(Row::Gap);
                            }
                            rows.push(Row::LiveRuntime { key: key.clone(), count: ids.len(), collapsed: folded,
                                mark: held(tree, ids.iter().copied(), this) });
                            if !folded {
                                for id in visible {
                                    let has = children.contains_key(id);
                                    rows.push(Row::Session { group: None, node: None, session: id.clone(),
                                        mark: mark_of(tree, id, this), depth: 0, has_children: has,
                                        collapsed: has && !children_open(collapsed, id),
                                        guides: if has { vec![Guide::Quiet, Guide::Live] } else if grouped { vec![Guide::Quiet, Guide::Quiet] } else { vec![Guide::Quiet] } });
                                    push_runtime_children(&mut rows, tree, &children, collapsed, id, 0, this);
                                }
                            }
                        }
                    } else {
                        loose(&mut rows, &live, Guide::Blank);
                    }
                }
                if !later.is_empty() {
                    set_apart(&mut rows);
                    rows.append(&mut later);
                }
            }
            "terminals" => {
                let folded = lib_presentation::navigation::folded_now(collapsed.group(TERMINALS_ID), searching);
                if !native || (!grouped && (rows.last().is_some_and(Row::is_runtime_child)
                    || (!folded && matches!(rows.last(), Some(Row::LiveRuntime { .. }))))) {
                    set_apart(&mut rows);
                }
                rows.push(Row::Terminals {
                    count: terminals.len(),
                    collapsed: folded,
                    mark: held(tree, terminals.iter().copied(), this),
                });
                if !folded {
                    loose(&mut rows, &terminals, if native { Guide::Quiet } else { Guide::Blank });
                }
            }
            "memo" => {
                let text = tree.ungrouped_memo.as_ref().map_or_else(String::new, |memo| memo.text.clone());
                if !hide_empty_memo || !text.trim().is_empty() {
                    rows.push(Row::Memo { group: UNGROUPED_ID.into(), text });
                }
            }
            "references" => {
                set_apart(&mut rows);
                rows.append(&mut references);
            }
            _ => {
                let folded = lib_presentation::navigation::folded_now(collapsed.group(NEW_ID), searching);
                set_apart(&mut rows);
                rows.push(Row::Hosts {
                    count: hosts.len(),
                    collapsed: folded,
                });
                if grouped {
                } else if folded {
                    let mut kept: Vec<&String> = Vec::new();
                    for name in short {
                        if hosts.iter().any(|host| &host.name == name) && !kept.contains(&name) {
                            kept.push(name);
                        }
                    }
                    if kept.len() < shown.len() {
                        let count = kept.len();
                        rows.extend(kept.into_iter().enumerate().map(|(at, name)| Row::Host {
                            name: name.clone(),
                            rail: if !native { Rail::Loose } else if at + 1 == count { Rail::Last } else { Rail::Inside },
                        }));
                    }
                } else {
                    if ordered {bracketed_in_order(&mut rows,&shown);} else {bracketed(&mut rows,&shown);}
                }
            }
        }
    }
    rows
}

fn bracketed(rows: &mut Vec<Row>, shown: &[&Offered]) {
    let owned:Vec<_>=shown.iter().map(|row|(*row).clone()).collect();
    let ordered=legacy_new_order(&owned).into_iter().map(|index|shown[index]).collect::<Vec<_>>();
    bracketed_in_order(rows,&ordered);
}

pub(crate) fn legacy_new_order(shown:&[Offered]) -> Vec<usize> {
    let groups: Vec<_> = shown.iter().map(|row| row.bracket.as_deref()).collect();
    lib_presentation::navigation::bracket_order(&groups)
}

fn bracketed_in_order(rows:&mut Vec<Row>,shown:&[&Offered]) {
    let mut at=0;
    while at<shown.len() {
        let label=shown[at].bracket.as_deref();
        let end=(at+1..shown.len()).find(|&next|shown[next].bracket.as_deref()!=label).unwrap_or(shown.len());
        if at>0 {set_apart(rows);}
        rows.extend(shown[at..end].iter().map(|row|Row::Host {name:row.name.clone(),rail:Rail::Loose}));
        at=end;
    }
}

fn set_apart(rows: &mut Vec<Row>) {
    if rows.last().is_some_and(|row| !row.is_gap()) {
        rows.push(Row::Gap);
    }
}

fn reference_rows(tree: &Tree, collapsed: &Collapsed) -> Vec<Row> {
    let mut rows = Vec::new();
    if tree.references.is_empty() {
        return rows;
    }
    let folded = collapsed.group(REFERENCES_ID);
    rows.push(Row::References { count: tree.references.len(), collapsed: folded });
    if folded {
        return rows;
    }
    for reference in &tree.references {
        let shut = collapsed.reference(&reference.id);
        rows.push(Row::Reference {
            id: reference.id.clone(),
            label: reference.label().to_owned(),
            count: reference.participants().len(),
            collapsed: shut,
            readable: reference.readable(),
        });
        if !shut {
            rows.extend(reference.participants().iter().map(|participant| Row::Participant {
                reference: reference.id.clone(),
                session: participant.session.clone(),
            }));
        }
    }
    rows
}

#[must_use]
pub(crate) fn project_group(tree: &Tree, group: &Group) -> Vec<Row> {
    group_rows(tree, group, &Collapsed::default(), &runtime_children(tree), "", false, None, true)
        .into_iter().filter(|row| !matches!(row, Row::NodeMemo { .. } | Row::NodeGap { .. })).collect()
}

fn group_rows(
    tree: &Tree,
    group: &Group,
    collapsed: &Collapsed,
    children: &Children<'_>,
    needle: &str,
    searching: bool,
    this: Option<&SessionId>,
    hide_empty_memo: bool,
) -> Vec<Row> {
    let by_id: BTreeMap<&str, &Node> = group
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let parents: BTreeSet<&str> = group
        .nodes
        .iter()
        .filter_map(|node| node.parent.as_deref())
        .collect();
    let mut shown: BTreeSet<&str> = BTreeSet::new();
    if searching {
        for node in &group.nodes {
            if !matches(tree, &node.session, needle) {
                continue;
            }
            shown.insert(node.id.as_str());
            let mut parent = node.parent.as_deref();
            let mut steps = 0;
            while let Some(id) = parent {
                if steps >= DEPTH_MAX || !shown.insert(id) {
                    break;
                }
                steps += 1;
                parent = by_id.get(id).and_then(|node| node.parent.as_deref());
            }
        }
    }
    let mut rows = Vec::new();
    let mut closing: Vec<(&Node, usize)> = Vec::new();
    let memo = |node: &Node, depth: usize| -> Option<Row> {
        let text = tree.node_memos.get(&group.id).and_then(|notes| notes.get(&node.id)).cloned().unwrap_or_default();
        if hide_empty_memo && text.trim().is_empty() {
            return None;
        }
        Some(Row::NodeMemo {
            group: group.id.clone(),
            node: node.id.clone(),
            text,
            guides: vec![Guide::Quiet; depth.saturating_add(1)],
        })
    };
    for node in &group.nodes {
        if searching && !shown.contains(node.id.as_str()) {
            continue;
        }
        let (depth, hidden) = place(&by_id, node, group, collapsed, searching);
        if hidden {
            continue;
        }
        let closed = rows.len();
        while closing.last().is_some_and(|(_, parent_depth)| *parent_depth >= depth) {
            let (parent, parent_depth) = closing.pop().expect("a pending subtree");
            if let Some(row) = memo(parent, parent_depth) {
                rows.push(row);
            }
        }
        if rows.len() > closed {
            rows.push(Row::NodeGap { group: group.id.clone(), guides: vec![Guide::Quiet; depth.saturating_add(1)] });
        }
        let has_children = parents.contains(node.id.as_str());
        let runtime = !has_children && children.contains_key(&node.session);
        let folded = if runtime { !children_open(collapsed, &node.session) } else { collapsed.node(&group.id, &node.id) };
        rows.push(Row::Session {
            group: Some(group.id.clone()),
            node: Some(node.id.clone()),
            session: node.session.clone(),
            mark: mark_of(tree, &node.session, this),
            depth,
            has_children: has_children || runtime,
            collapsed: folded,
            guides: guides(depth, has_children || runtime),
        });
        if runtime {
            push_runtime_children(&mut rows, tree, children, collapsed, &node.session, depth, this);
        }
        if has_children || tree.node_memos.get(&group.id).and_then(|notes| notes.get(&node.id)).is_some_and(|text| !text.is_empty()) {
            closing.push((node, depth));
        }
    }
    while let Some((node, depth)) = closing.pop() {
        if let Some(row) = memo(node, depth) {
            rows.push(row);
        }
    }
    rows
}

fn place(
    by_id: &BTreeMap<&str, &Node>,
    node: &Node,
    group: &Group,
    collapsed: &Collapsed,
    searching: bool,
) -> (usize, bool) {
    let mut depth = 0;
    let mut hidden = false;
    let mut parent = node.parent.as_deref();
    while let Some(id) = parent {
        if depth >= DEPTH_MAX {
            break;
        }
        depth += 1;
        if !searching && collapsed.node(&group.id, id) {
            hidden = true;
        }
        parent = by_id.get(id).and_then(|node| node.parent.as_deref());
    }
    (depth, hidden)
}

fn guides(depth: usize, has_children: bool) -> Vec<Guide> {
    let mut guides = vec![Guide::Quiet; depth];
    guides.push(if has_children { Guide::Live } else { Guide::Quiet });
    guides
}

pub(crate) const CHILDREN_ID: &str = "\u{1}children";

type Children<'a> = BTreeMap<&'a SessionId, Vec<&'a SessionId>>;

fn runtime_children(tree: &Tree) -> Children<'_> {
    let mut children: Children<'_> = BTreeMap::new();
    for session in tree.sessions.values() {
        if let Some(parent) = &session.parent {
            children.entry(parent).or_default().push(&session.id);
        }
    }
    children
}

pub(crate) fn children_open(collapsed: &Collapsed, parent: &SessionId) -> bool {
    collapsed.nodes.contains(&(CHILDREN_ID.to_owned(), parent.selector()))
}

fn push_runtime_children(rows: &mut Vec<Row>, tree: &Tree, children: &Children<'_>, collapsed: &Collapsed,
    parent: &SessionId, depth: usize, this: Option<&SessionId>) {
    if depth >= DEPTH_MAX || !children_open(collapsed, parent) {
        return;
    }
    for child in children.get(&parent).into_iter().flatten() {
        let has = children.contains_key(child);
        rows.push(Row::Session { group: None, node: None, session: (*child).clone(), mark: mark_of(tree, child, this),
            depth: depth + 1, has_children: has, collapsed: has && !children_open(collapsed, child), guides: guides(depth + 1, has) });
        push_runtime_children(rows, tree, children, collapsed, child, depth + 1, this);
    }
}

pub(crate) fn mark_of(tree: &Tree, id: &SessionId, this: Option<&SessionId>) -> Mark {
    if this == Some(id) {
        return Mark::This;
    }
    tree.session(id).map_or(Mark::Unknown, |session| session.mark)
}

fn held<'a>(tree: &Tree, ids: impl IntoIterator<Item = &'a SessionId>, this: Option<&SessionId>) -> Mark {
    let word = ids.into_iter().fold("unknown", |held, id| {
        let observed = tree.session(id).map_or(Mark::Unknown, |session| session.mark);
        lib_presentation::navigation::held_mark(held, mark_of(tree, id, this).word(), observed.word())
    });
    match word {
        "blocked" => Mark::Blocked,
        "interrupted" => Mark::Interrupted,
        "ended" => Mark::Ended,
        "working" => Mark::Working,
        "idle" => Mark::Idle,
        _ => Mark::Unknown,
    }
}

#[must_use]
pub fn attention_rank(mark: Mark) -> Option<u8> {
    lib_presentation::navigation::attention_rank(mark.word())
}

pub(crate) fn matches(tree: &Tree, id: &SessionId, needle: &str) -> bool {
    let (states, text) = presence_query(needle);
    if !states.is_empty() {
        let mark = tree.session(id).map_or(Mark::Unknown, |session| session.mark);
        if !states.iter().any(|state| state.contains(&mark)) {
            return false;
        }
        if text.is_empty() {
            return true;
        }
    }
    let session = tree.session(id);
    let title = session.map(title_of);
    let mut values = vec![id.provider.as_str(), id.flavor.as_str(), id.native_id.as_str()];
    if let (Some(session), Some(title)) = (session, title.as_deref()) {
        values.extend([title, session.path.as_str(), session.title.as_str()]);
    }
    holds_query(values, &text)
}

fn holds_query<'a>(values: impl IntoIterator<Item = &'a str>, text: &str) -> bool {
    let values: Vec<String> = values.into_iter().map(str::to_lowercase).collect();
    text.split_whitespace().all(|word| values.iter().any(|value| value.contains(word)))
}

pub const PRESENCE_WORDS: &[(&str, &[Mark])] = &[
    ("working", &[Mark::Working]),
    ("idle", &[Mark::Idle, Mark::Ended, Mark::Interrupted]),
    ("blocked", &[Mark::Blocked]),
    ("ended", &[Mark::Ended]),
    ("done", &[Mark::Ended]),
    ("interrupted", &[Mark::Interrupted]),
    ("attention", &[Mark::Blocked, Mark::Ended, Mark::Interrupted]),
    ("gone", &[Mark::Gone]),
    ("unknown", &[Mark::Unknown]),
];

fn presence_query(needle: &str) -> (Vec<&'static [Mark]>, String) {
    let mut states = Vec::new();
    let mut text = Vec::new();
    for word in needle.split_whitespace() {
        match word.strip_prefix("is:") {
            Some(state) => states.push(
                PRESENCE_WORDS
                    .iter()
                    .find(|(name, _)| *name == state)
                    .map_or(&[][..], |(_, marks)| *marks),
            ),
            None => text.push(word),
        }
    }
    (states, text.join(" "))
}

