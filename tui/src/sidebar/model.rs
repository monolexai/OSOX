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
            flavor: canonical_core::source::SourceFlavor::parse(flavor).filter(|known| known.as_str() == flavor)
                .map_or_else(|| flavor.to_owned(), |known| known.canonical_id().to_string()),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Alone,
    Agents,
    Machine,
    Machines,
}

impl Net {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Alone => "",
            Self::Agents => "with agents on this machine",
            Self::Machine => "with one other machine",
            Self::Machines => "with several other machines",
        }
    }
}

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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fork: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<Asked>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

impl Session {
    pub(crate) fn asker(&self) -> Option<&SessionId> {
        self.parent.as_ref().filter(|_| !self.fork)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Asked {
    pub question: u64,
    pub at: u64,
    pub place: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub tabs: usize,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub groups: Vec<Group>,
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
    Agents { conversation: SessionId, earlier: bool, count: usize, collapsed: bool, guides: Vec<Guide> },
    Terminals { count: usize, collapsed: bool, mark: Mark },
    Hosts { count: usize, collapsed: bool },
    Host { name: String, rail: Rail },
    Bracket { label: String },
    References { count: usize, collapsed: bool },
    Reference { id: String, label: String, count: usize, collapsed: bool, readable: bool },
    Participant { reference: String, session: SessionId },
    Structure { anchor: String, title: String, depth: usize, leaf: bool, collapsed: bool, count: usize },
    Workspace { id: String, label: String, tabs: usize, grouped: usize, collapsed: bool, mark: Mark },
    Bundle { id: String, label: String, count: usize, depth: usize, collapsed: bool, mark: Mark },
    Where { bundle: String, label: String },
    Place { bundle: String, depth: usize, place: Place },
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seat {
    pub(crate) group: Option<String>,
    pub(crate) node: Option<String>,
    pub(crate) session: SessionId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub id: String,
    pub label: String,
    pub machine: String,
    pub pending: bool,
    pub offline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) label: Option<String>,
    pub(crate) seats: Vec<Seat>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bundle {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) parts: Vec<Part>,
    pub(crate) places: Vec<Place>,
}

impl Bundle {
    pub(crate) fn rest(label: &str, seats: Vec<Seat>) -> Self {
        Self { id: super::sources::UNTAGGED.to_owned(), label: label.to_owned(), parts: vec![Part { label: None, seats }], places: Vec::new() }
    }
    pub(crate) fn seats(&self) -> impl Iterator<Item = &Seat> { self.parts.iter().flat_map(|part| &part.seats) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Arrangement {
    pub(crate) bundles: Vec<Bundle>,
    pub(crate) rest: Bundle,
    pub(crate) idle: bool,
}

impl Arrangement {
    pub(crate) fn holding<'a>(&'a self, session: &'a SessionId) -> impl Iterator<Item = &'a str> {
        self.bundles.iter().chain([&self.rest]).filter(move |bundle| bundle.seats().any(|seat| &seat.session == session))
            .map(|bundle| bundle.id.as_str())
    }
}

pub(crate) fn seats(tree: &Tree, elsewhere: &BTreeSet<SessionId>) -> Vec<Seat> {
    let mut seen = BTreeSet::new();
    let grouped = tree.groups.iter().filter(|group| !group.archived).flat_map(|group| group.nodes.iter()
        .map(|node| Seat { group: Some(group.id.clone()), node: Some(node.id.clone()), session: node.session.clone() }));
    let loose = tree.ungrouped.iter()
        .filter(|id| !tree.hidden_terminals.contains(id))
        .map(|id| Seat { group: None, node: None, session: id.clone() });
    grouped.chain(loose).filter(|seat| !elsewhere.contains(&seat.session) && seen.insert(seat.session.clone())).collect()
}

pub(crate) const WORKSPACE_FOLD: &str = "\u{1}workspace:";

pub(crate) fn workspace_fold(id: &str) -> String { format!("{WORKSPACE_FOLD}{id}") }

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
            Self::Agents { .. } => CHILDREN_ID,
            Self::Terminals { .. } => TERMINALS_ID,
            Self::Hosts { .. } | Self::Host { .. } | Self::Bracket { .. } => NEW_ID,
            Self::References { .. } | Self::Reference { .. } | Self::Participant { .. } => REFERENCES_ID,
            Self::Structure { .. } => STRUCTURE_ID,
            Self::Workspace { id, .. } | Self::Bundle { id, .. } => id,
            Self::Where { bundle, .. } | Self::Place { bundle, .. } => bundle,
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
            | Self::Agents { .. }
            | Self::Terminals { .. }
            | Self::Hosts { .. }
            | Self::Host { .. }
            | Self::Bracket { .. }
            | Self::References { .. }
            | Self::Reference { .. }
            | Self::Participant { .. }
            | Self::Structure { .. }
            | Self::Workspace { .. }
            | Self::Bundle { .. }
            | Self::Where { .. }
            | Self::Place { .. }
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
        matches!(self, Self::Gap | Self::NodeGap { .. } | Self::LiveSection { .. } | Self::Bracket { .. } | Self::Where { .. })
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
                | Self::Workspace { .. } | Self::Bundle { .. }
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
    tree.session(id).and_then(|session| session.runtime.as_ref()).map(|key| RuntimeKey::of(&SessionId::new(&key.provider, &key.flavor, "")))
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
    project_for_panel(tree, &runtime_children(tree), collapsed, query, this, hosts, short, ordered, apps, false, None)
}

fn plain_session(rows: &mut Vec<Row>, tree: &Tree, children: &Children, collapsed: &Collapsed, needle: &str,
    group: Option<&String>, node: Option<&String>, id: &SessionId, this: Option<&SessionId>) {
    push_conversation(rows, tree, children, collapsed, needle, this, group, node, id, 0,
        |has| vec![if has { Guide::Live } else { Guide::Blank }]);
}

fn in_live_order<'a>(tree: &Tree, ids: &[&'a SessionId]) -> Vec<&'a SessionId> {
    let Some(view) = &tree.live_view else { return ids.to_vec() };
    let keyed: Vec<(&SessionId, RuntimeKey)> = ids.iter().filter(|id| !is_terminal_row(tree, id))
        .filter_map(|id| runtime_key(tree, id).map(|key| (*id, key))).collect();
    let mut ordered: Vec<&SessionId> = view.runtimes(&keyed).iter().flat_map(|key| view.sessions(&keyed, key)).collect();
    ordered.extend(ids.iter().copied().filter(|id| is_terminal_row(tree, id)));
    ordered
}

fn workspace_rows(rows: &mut Vec<Row>, tree: &Tree, ids: &[&SessionId], children: &Children, collapsed: &Collapsed,
    needle: &str, this: Option<&SessionId>) {
    let searching = !needle.is_empty();
    let stands_in = |id: &SessionId, workspace: &str| tree.session(id).and_then(|session| session.workspace.as_deref()) == Some(workspace);
    let (used, empty): (Vec<&Workspace>, Vec<&Workspace>) = tree.workspaces.iter().partition(|workspace| workspace.tabs > 0);
    for workspace in used.into_iter().chain(empty) {
        let here: Vec<&SessionId> = ids.iter().copied().filter(|id| stands_in(id, &workspace.id)).collect();
        let named = searching && workspace.title.to_lowercase().contains(needle);
        let visible: Vec<&SessionId> = in_live_order(tree, &here).into_iter()
            .filter(|id| !searching || named || family_matches(tree, children, id, needle)).collect();
        if searching && !named && visible.is_empty() { continue; }
        if workspace.tabs > 0 || !matches!(rows.last(), Some(Row::Workspace { .. })) { set_apart(rows); }
        let folded = lib_presentation::navigation::folded_now(collapsed.group(&workspace_fold(&workspace.id)), searching);
        rows.push(Row::Workspace { id: workspace.id.clone(), label: workspace.title.clone(), tabs: workspace.tabs,
            grouped: tree.groups.iter().filter(|group| !group.archived).flat_map(|group| &group.nodes)
                .filter(|node| stands_in(&node.session, &workspace.id)).count(),
            collapsed: folded, mark: held(tree, here.iter().copied(), this) });
        if folded { continue; }
        for id in visible { plain_session(rows, tree, children, collapsed, needle, None, None, id, this); }
    }
}

fn bundle_rows(rows: &mut Vec<Row>, tree: &Tree, bundle: &Bundle, depth: usize, open: bool, children: &Children,
    collapsed: &Collapsed, needle: &str, this: Option<&SessionId>) {
    let searching = !needle.is_empty();
    let named = searching && bundle.label.to_lowercase().contains(needle);
    let visible = |seat: &Seat| !searching || named || family_matches(tree, children, &seat.session, needle);
    if searching && !named && !bundle.seats().any(visible) { return; }
    if depth == 0 { set_apart(rows); }
    let open = open || searching;
    rows.push(Row::Bundle { id: bundle.id.clone(), label: bundle.label.clone(), count: bundle.seats().count(), depth, collapsed: !open,
        mark: held(tree, bundle.seats().map(|seat| &seat.session), this) });
    if !open { return; }
    for part in &bundle.parts {
        let seats: Vec<&Seat> = part.seats.iter().filter(|seat| visible(seat)).collect();
        if searching && seats.is_empty() { continue; }
        if let Some(label) = part.label.as_ref().filter(|_| depth == 0) {
            rows.push(Row::Where { bundle: bundle.id.clone(), label: label.clone() });
        }
        for seat in seats {
            plain_session(rows, tree, children, collapsed, needle, seat.group.as_ref(), seat.node.as_ref(), &seat.session, this);
        }
    }
    if searching { return; }
    rows.extend(bundle.places.iter().map(|place| Row::Place { bundle: bundle.id.clone(), depth, place: place.clone() }));
}

fn arranged_rows(rows: &mut Vec<Row>, tree: &Tree, arrangement: &Arrangement, folds: &BTreeSet<String>, children: &Children,
    collapsed: &Collapsed, needle: &str, this: Option<&SessionId>) {
    use super::sources::{tag_fold, tag_opened, IDLE};
    let (idle, mut shown): (Vec<&Bundle>, Vec<&Bundle>) = arrangement.bundles.iter()
        .partition(|bundle| arrangement.idle && bundle.seats().next().is_none());
    if arrangement.rest.seats().next().is_some() { shown.push(&arrangement.rest); }
    for bundle in shown {
        bundle_rows(rows, tree, bundle, 0, !folds.contains(&tag_fold(&bundle.id)), children, collapsed, needle, this);
    }
    let idle: Vec<&Bundle> = idle.into_iter().filter(|bundle| needle.is_empty() || bundle.label.to_lowercase().contains(needle)).collect();
    if idle.is_empty() { return; }
    let open = !needle.is_empty() || folds.contains(&tag_opened(IDLE));
    set_apart(rows);
    rows.push(Row::Bundle { id: IDLE.to_owned(), label: "Nothing open".to_owned(), count: idle.len(), depth: 0, collapsed: !open, mark: Mark::Unknown });
    if !open { return; }
    for bundle in idle {
        bundle_rows(rows, tree, bundle, 1, folds.contains(&tag_opened(&bundle.id)), children, collapsed, needle, this);
    }
}

pub(crate) fn project_for_panel(
    tree:&Tree,children:&Children,collapsed:&Collapsed,query:&str,this:Option<&SessionId>,
    hosts:&[Offered],short:&[String],ordered:bool,apps:&BTreeSet<SessionId>,read_only:bool,
    arranged:Option<(&Arrangement,&BTreeSet<String>)>,
) -> Vec<Row> {
    let needle = query.trim().to_lowercase();
    let searching = !needle.is_empty();
    let hide_empty_memo = crate::settings::sidebar_hide_empty_memo() || read_only;
    let inline_single = crate::settings::sidebar_inline_single_runtime();
    let mut rows = Vec::new();
    let mut sections = 0;
    for group in tree.groups.iter().filter(|_| arranged.is_none()) {
        sections += 1;
        set_apart(&mut rows);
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
            rows.extend(group_rows(tree, group, collapsed, children, &needle, searching, this, hide_empty_memo));
            if !hide_empty_memo || !group.purpose.trim().is_empty() {
                rows.push(Row::Memo { group: group.id.clone(), text: group.purpose.clone() });
            }
        }
    }
    let native = tree.live_view.is_some();
    let grouped = native && tree.workspace_sections;
    let sectioned = native && arranged.is_none() && tree.workspaces.len() > 1;
    let hidden: BTreeSet<&SessionId> = tree.hidden_terminals.iter().chain(apps.iter()).collect();
    let (placed, unplaced): (Vec<&SessionId>, Vec<&SessionId>) = tree
        .ungrouped
        .iter()
        .filter(|id| !hidden.contains(id))
        .partition(|id| arranged.is_some() || (sectioned && tree.session(id).and_then(|session| session.workspace.as_ref())
            .is_some_and(|workspace| tree.workspaces.iter().any(|known| &known.id == workspace))));
    let (terminals, live): (Vec<&SessionId>, Vec<&SessionId>) = unplaced.into_iter().partition(|id| is_terminal_row(tree, id));
    let keyed: Vec<(&SessionId, RuntimeKey)> = live.iter().filter_map(|id| runtime_key(tree, id).map(|key| (*id, key))).collect();
    let loose = |rows: &mut Vec<Row>, ids: &[&SessionId], guide| {
        for id in ids {
            if searching && !family_matches(tree, children, id, &needle) {
                continue;
            }
            push_conversation(rows, tree, children, collapsed, &needle, this, None, None, id, 0, |has| {
                let own = if has { Guide::Live } else { guide };
                if grouped && guide != Guide::Blank { vec![Guide::Quiet, own] } else { vec![own] }
            });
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
                if let Some((arrangement, folds)) = arranged {
                    arranged_rows(&mut rows, tree, arrangement, folds, children, collapsed, &needle, this);
                    continue;
                }
                if sectioned { workspace_rows(&mut rows, tree, &placed, children, collapsed, &needle, this); }
                let folded = !native && lib_presentation::navigation::folded_now(collapsed.group(UNGROUPED_ID), searching);
                let labelled = native && !(sectioned && live.is_empty() && terminals.is_empty());
                if labelled || (!live.is_empty() && (sections > 0 || !hosts.is_empty() || !terminals.is_empty() || !tree.references.is_empty())) {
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
                            let visible: Vec<_> = ids.iter().copied().filter(|id| !searching || family_matches(tree, children, id, &needle)).collect();
                            if searching && visible.is_empty() { continue; }
                            if inline_single && ids.len() == 1 && !collapsed.runtimes.contains(&key) {
                                if let Some(id) = visible.first() {
                                    plain_session(&mut rows, tree, children, collapsed, &needle, None, None, id, this);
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
                                    push_conversation(&mut rows, tree, children, collapsed, &needle, this, None, None, id, 0, |has|
                                        if has { vec![Guide::Quiet, Guide::Live] } else if grouped { vec![Guide::Quiet, Guide::Quiet] } else { vec![Guide::Quiet] });
                                }
                            }
                        }
                    } else {
                        loose(&mut rows, &live, Guide::Blank);
                    }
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
            "memo" if arranged.is_some() => {}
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
    children: &Children,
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
            if !family_matches(tree, children, &node.session, needle) {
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
        let nested = parents.contains(node.id.as_str());
        if nested {
            let folded = collapsed.node(&group.id, &node.id);
            rows.push(Row::Session {
                group: Some(group.id.clone()),
                node: Some(node.id.clone()),
                session: node.session.clone(),
                mark: mark_of(tree, &node.session, this),
                depth,
                has_children: true,
                collapsed: folded,
                guides: guides(depth, true),
            });
            if searching || !folded {
                push_agents_apart(&mut rows, tree, children, collapsed, needle, this, &node.session, depth, depth + 1);
            }
        } else {
            push_conversation(&mut rows, tree, children, collapsed, needle, this, Some(&group.id), Some(&node.id), &node.session, depth,
                |has| guides(depth, has));
        }
        if nested || tree.node_memos.get(&group.id).and_then(|notes| notes.get(&node.id)).is_some_and(|text| !text.is_empty()) {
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
pub(crate) const EARLIER_ID: &str = "\u{1}earlier";
const RECENT_AGENTS: usize = 5;

pub(crate) type Children = BTreeMap<SessionId, Vec<SessionId>>;

pub(crate) fn stand_alone(tree: &mut Tree) {
    let own: BTreeSet<SessionId> = tree.groups.iter().filter(|group| !group.archived)
        .flat_map(|group| group.nodes.iter().map(|node| &node.session)).chain(&tree.ungrouped).cloned().collect();
    for session in tree.sessions.values_mut().filter(|session| own.contains(&session.id)) {
        session.parent = None;
    }
}

pub(crate) fn runtime_children(tree: &Tree) -> Children {
    let mut children = Children::new();
    for session in tree.sessions.values() {
        if let Some(parent) = &session.parent {
            children.entry(parent.clone()).or_default().push(session.id.clone());
        }
    }
    for family in children.values_mut() {
        family.sort_by_key(|id| tree.session(id).map(|session| (session.fork, session.asked)));
    }
    children
}

pub(crate) fn agents_and_forks<'a>(tree: &Tree, family: &'a [SessionId]) -> (&'a [SessionId], &'a [SessionId]) {
    family.split_at(family.partition_point(|id| tree.session(id).is_none_or(|session| !session.fork)))
}

pub(crate) fn children_open(collapsed: &Collapsed, parent: &SessionId) -> bool {
    collapsed.nodes.contains(&(CHILDREN_ID.to_owned(), parent.selector()))
}

fn earlier_open(collapsed: &Collapsed, parent: &SessionId) -> bool {
    collapsed.nodes.contains(&(EARLIER_ID.to_owned(), parent.selector()))
}

pub(crate) fn push_conversation(rows: &mut Vec<Row>, tree: &Tree, children: &Children, collapsed: &Collapsed, needle: &str,
    this: Option<&SessionId>, group: Option<&String>, node: Option<&String>, id: &SessionId, depth: usize, guides: impl Fn(bool) -> Vec<Guide>) {
    let has = children.contains_key(id);
    let open = if needle.is_empty() { children_open(collapsed, id) } else { agents_match(tree, children, id, needle) };
    let guides = guides(has);
    let above = guides.len();
    rows.push(Row::Session { group: group.cloned(), node: node.cloned(), session: id.clone(), mark: mark_of(tree, id, this), depth,
        has_children: has, collapsed: has && !open, guides });
    push_agents(rows, tree, children, collapsed, needle, this, id, depth, above);
}

fn push_agents_apart(rows: &mut Vec<Row>, tree: &Tree, children: &Children, collapsed: &Collapsed, needle: &str,
    this: Option<&SessionId>, conversation: &SessionId, depth: usize, above: usize) {
    let Some(family) = children.get(conversation) else { return };
    if !needle.is_empty() {
        push_agents(rows, tree, children, collapsed, needle, this, conversation, depth, above);
        return;
    }
    let (agents, forks) = agents_and_forks(tree, family);
    if !agents.is_empty() {
        rows.push(Row::Agents { conversation: conversation.clone(), earlier: false, count: agents.len(),
            collapsed: !children_open(collapsed, conversation), guides: guides(above, true) });
        push_agents(rows, tree, children, collapsed, needle, this, conversation, depth + 1, above + 1);
    }
    for fork in forks {
        push_conversation(rows, tree, children, collapsed, needle, this, None, None, fork, depth + 1, |has| guides(above, has));
    }
}

fn push_agents(rows: &mut Vec<Row>, tree: &Tree, children: &Children, collapsed: &Collapsed, needle: &str,
    this: Option<&SessionId>, conversation: &SessionId, depth: usize, above: usize) {
    let Some(family) = children.get(conversation).filter(|_| depth < DEPTH_MAX) else { return };
    let push = |rows: &mut Vec<Row>, agent: &SessionId| push_conversation(rows, tree, children, collapsed, needle, this,
        None, None, agent, depth + 1, |has| guides(above, has));
    if !needle.is_empty() {
        for agent in family.iter().filter(|agent| family_matches(tree, children, agent, needle)) {
            push(rows, agent);
        }
        return;
    }
    if !children_open(collapsed, conversation) {
        return;
    }
    let (agents, forks) = agents_and_forks(tree, family);
    let (now, earlier) = now_and_earlier(tree, agents);
    for agent in now {
        push(rows, agent);
    }
    if !earlier.is_empty() {
        let open = earlier_open(collapsed, conversation);
        rows.push(Row::Agents { conversation: conversation.clone(), earlier: true, count: earlier.len(), collapsed: !open, guides: guides(above, true) });
        for agent in earlier.into_iter().filter(|_| open) {
            push(rows, agent);
        }
    }
    for fork in forks {
        push(rows, fork);
    }
}

pub(crate) fn agent_rows(tree: &Tree, children: &Children, collapsed: &Collapsed, conversation: &SessionId) -> Vec<Row> {
    let mut open = Collapsed::default();
    let mut left = vec![conversation];
    while let Some(id) = left.pop() {
        if open.nodes.insert((CHILDREN_ID.to_owned(), id.selector())) {
            left.extend(children.get(id).into_iter().flatten());
        }
        if earlier_open(collapsed, id) {
            open.nodes.insert((EARLIER_ID.to_owned(), id.selector()));
        }
    }
    let mut rows = Vec::new();
    push_agents(&mut rows, tree, children, &open, "", None, conversation, 0, 0);
    rows
}

fn question(tree: &Tree, agent: &SessionId) -> Option<u64> {
    tree.session(agent).and_then(|session| session.asked).map(|asked| asked.question)
}

fn now_and_earlier<'a>(tree: &Tree, agents: &'a [SessionId]) -> (Vec<&'a SessionId>, Vec<&'a SessionId>) {
    let last = agents.last().and_then(|id| question(tree, id));
    let recent = &agents[agents.len().saturating_sub(RECENT_AGENTS)..];
    agents.iter().partition(|id| recent.contains(id) || question(tree, id) == last || tree.session(id).is_some_and(pending))
}

pub(crate) fn waiting(session: &Session) -> bool {
    session.asked.is_some() && session.started.is_none()
}

pub(crate) fn pending(session: &Session) -> bool {
    waiting(session) || matches!(session.mark, Mark::Working | Mark::Blocked)
}

pub(crate) fn asked_for(tree: &Tree, agents: &[SessionId]) -> usize {
    let last = agents.last().and_then(|id| question(tree, id));
    agents.iter().filter(|id| question(tree, id) == last || tree.session(id).is_some_and(pending)).count()
}

pub(crate) fn others_at_work(tree: &Tree, agents: &[SessionId], agent: &SessionId) -> bool {
    let own = question(tree, agent);
    agents.iter().any(|id| question(tree, id) == own && tree.session(id).is_some_and(pending))
}

pub(crate) fn conversation_of(tree: &Tree, agent: &SessionId) -> SessionId {
    let mut at = agent.clone();
    for _ in 0..DEPTH_MAX {
        let Some(asker) = tree.session(&at).and_then(|session| session.asker().cloned()) else { break };
        at = asker;
    }
    at
}

pub(crate) fn settle_agents(tree: &mut Tree, held: impl Fn(&SessionId) -> bool) {
    let left: Vec<SessionId> = tree.sessions.values()
        .filter(|session| session.asker().is_some() && matches!(session.id.provider.as_str(), "ox" | "oxv1") && pending(session))
        .filter(|session| !held(&session.id) && !held(&conversation_of(tree, &session.id)))
        .map(|session| session.id.clone()).collect();
    for id in left {
        if tree.session(&id).is_some_and(waiting) {
            tree.sessions.remove(&id);
        } else if let Some(session) = tree.sessions.get_mut(&id) {
            session.mark = Mark::Unknown;
            session.status.clear();
        }
    }
}

pub(crate) fn lift_marks(tree: &mut Tree) {
    let busy: Vec<(SessionId, Mark)> = tree.sessions.values()
        .filter(|session| matches!(session.mark, Mark::Working | Mark::Blocked))
        .filter_map(|session| session.asker().cloned().map(|asker| (asker, session.mark))).collect();
    for (mut at, mark) in busy {
        for _ in 0..DEPTH_MAX {
            let Some(session) = tree.sessions.get_mut(&at) else { break };
            if mark == Mark::Blocked {
                session.mark = mark;
            } else if matches!(session.mark, Mark::Unknown | Mark::Idle) || (session.mark == Mark::Ended && session.asker().is_some()) {
                session.mark = mark;
                "agents at work".clone_into(&mut session.status);
            }
            let Some(asker) = session.asker().cloned() else { break };
            at = asker;
        }
    }
}

pub(crate) fn cut_apart<'a>(name: &str, mut others: impl Iterator<Item = &'a str>, room: usize) -> String {
    let cut = |text: &str| crate::paint::truncate_cells(text, room);
    if crate::paint::cells(name) <= room || !others.any(|other| other != name && cut(other) == cut(name)) {
        return cut(name);
    }
    let end = name.char_indices().map(|(at, _)| &name[at..]).find(|end| crate::paint::cells(end) < room).unwrap_or_default();
    let words = end.split_once(' ').map_or(end, |(_, words)| if name.ends_with(&format!(" {end}")) { end } else { words });
    format!("{}{words}", crate::glyphs::pick("…", "…", "~"))
}

fn agents_match(tree: &Tree, children: &Children, conversation: &SessionId, needle: &str) -> bool {
    children.get(conversation).into_iter().flatten().any(|agent| family_matches(tree, children, agent, needle))
}

pub(crate) fn family_matches(tree: &Tree, children: &Children, id: &SessionId, needle: &str) -> bool {
    matches(tree, id, needle) || agents_match(tree, children, id, needle)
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

