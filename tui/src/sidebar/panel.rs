use super::model::{self, Collapsed, Edit, Guide, LiveEdit, Mark, NodeAction, Rail, Row, RuntimeKey, Session, SessionId, Tree, WindowEdit};
use super::source::{Presentation, SidebarSource};
use super::sources::ListRow;
use super::tones::{Sections, Tone};
use crate::terminal_source::OfferReadiness;
use crate::entry::{sidebar_key, sidebar_key_in_query, SidebarKey};
use crate::live::{self, LiveRoot, STALE_ROOT};
use crate::paint::{cells, truncate_cells, Transcript};
use super::palette::{self, Style};
use crate::term::controller::ZoneEvent;
use crate::term::leader::SessionStep;
use crate::term::sides::{Side, Sides, SliceId, SLICE_MAX};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RowKey {
    App(String),
    LiveSection,
    LiveRuntime(RuntimeKey),
    Heading(Option<String>),
    Memo(String),
    NodeMemo(String, String),
    Placement(Option<String>, Option<String>, SessionId),
    Agents(SessionId, bool),
    Terminals,
    Hosts,
    Host(String),
    Bracket(String),
    References,
    Reference(String),
    Participant(String, SessionId),
    Structure(String),
    Workspace(String),
    Bundle(String),
    Where(String, String),
    Place(String, String),
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StructureRow {
    pub anchor: String,
    pub title: String,
    pub depth: usize,
    pub leaf: bool,
    pub collapsed: bool,
    pub count: usize,
    pub session: Option<SessionId>,
    pub origin: bool,
    pub listed: bool,
    pub hidden: bool,
    pub marked: bool,
    pub workspace: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StructureAct {
    Open,
    Menu,
    Fold(bool),
    Mark,
}
fn row_key(row: &Row) -> RowKey {
    match row {
        Row::App(app) => RowKey::App(app.id.clone()),
        Row::LiveSection { .. } => RowKey::LiveSection,
        Row::LiveRuntime { key, .. } => RowKey::LiveRuntime(key.clone()),
        Row::Heading { group, .. } => RowKey::Heading(group.clone()),
        Row::Memo { group, .. } => RowKey::Memo(group.clone()),
        Row::NodeMemo { group, node, .. } => RowKey::NodeMemo(group.clone(), node.clone()),
        Row::Session {
            group,
            node,
            session,
            ..
        } => RowKey::Placement(group.clone(), node.clone(), session.clone()),
        Row::Agents { conversation, earlier, .. } => RowKey::Agents(conversation.clone(), *earlier),
        Row::Terminals { .. } => RowKey::Terminals,
        Row::Hosts { .. } => RowKey::Hosts,
        Row::Host { name, .. } => RowKey::Host(name.clone()),
        Row::Bracket { label } => RowKey::Bracket(label.clone()),
        Row::References { .. } => RowKey::References,
        Row::Reference { id, .. } => RowKey::Reference(id.clone()),
        Row::Participant { reference, session } => RowKey::Participant(reference.clone(), session.clone()),
        Row::Structure { anchor, .. } => RowKey::Structure(anchor.clone()),
        Row::Workspace { id, .. } => RowKey::Workspace(id.clone()),
        Row::Bundle { id, .. } => RowKey::Bundle(id.clone()),
        Row::Where { bundle, label } => RowKey::Where(bundle.clone(), label.clone()),
        Row::Place { bundle, place, .. } => RowKey::Place(bundle.clone(), place.id.clone()),
        Row::Gap | Row::NodeGap { .. } => RowKey::Gap,
    }
}
use std::time::{Duration, Instant};

pub(crate) const SIDEBAR_WIDTH: usize = crate::settings::SIDEBAR_WIDTH_DEFAULT;

pub(crate) const SIDEBAR_REFRESH: Duration = Duration::from_secs(2);

pub(crate) const SIDEBAR_POLL: Duration = Duration::from_millis(100);

const SLICE_MIN: usize = 1;

const STATUS_CELLS: usize = 1;
const SHORT_NEW: usize = 4;
const LEFT_GAP: usize = 1;
const GUIDE_CELLS: usize = 2;
const TITLE_MIN: usize = 6;

pub(crate) const CHROME_MENU: &str = "menu";
pub(crate) const CHROME_FOLD: &str = "« ";

pub(crate) const KEYS: &str =
    "⏎ open · ←→ fold · ⇧↑↓ order · ⇧←→ nest · / find · m menu · Esc back";

pub(crate) const READING: &str = "Reading…";
pub(crate) const RETRY: &str = "r retry";
pub(crate) const RECORD_ELSEWHERE: &str = "read-only";

pub(crate) const QUERY_HINT: &str =
    "Type to filter · is:blocked · is:working · is:attention · is:idle · is:gone · Esc clears";

pub(crate) const NO_SESSION_TO_STEP: &str = "No session to go to: no terminal or living root runs a row";

pub(crate) const NO_ATTENTION: &str = "No session needs you: none is blocked, ended or was interrupted";
pub(crate) const ONLY_THIS_NEEDS_YOU: &str = "Only the session on screen needs you";

fn needs_the_reader(mark: Mark) -> Option<u8> {
    match mark {
        Mark::Blocked => Some(2),
        Mark::Ended | Mark::Interrupted => Some(1),
        Mark::Working | Mark::Idle | Mark::This | Mark::Unknown | Mark::Gone => None,
    }
}

pub(crate) const GROUP_KEY: &str = "^G group";

const NO_ROW: &str = "no session under the cursor";
const NO_NODE: &str = "this chat is in no group";
pub(crate) const FIRST_TERMINAL: &str = "the first terminal moves only down";
pub(crate) const LAST_TERMINAL: &str = "the last terminal moves only up";
pub(crate) const NOT_A_TERMINAL_ROW: &str = "not a loose row of this window: a terminal's loose row moves in its order";
pub(crate) const FIRST_REFERENCE: &str = "the first reference moves only down";
pub(crate) const LAST_REFERENCE: &str = "the last reference moves only up";
pub(crate) const NOT_MOUNTED: &str = "reference_not_mounted";
pub(crate) const FILTERED: &str =
    "Clear search to organize the complete group, including hidden siblings.";
const NO_ATTACHMENT: &str = "No live runtime attachment for this session; open it through its workspace adapter";
const STILL_OPENING: &str = "still opening · it opens once its terminal is ready";
const STILL_CLOSING: &str = "closing · its terminal is on its way out";
const PROGRAM_ENDED: &str = "exited · its program ended, and nothing runs in it";
const STORED: &str = "stored";
const STORED_KEYS: &str = "⏎ Chat · m → Resume";
const UNKNOWN: &str = "unknown";

const HEADING_FOLDED: &str = "▸";
const HEADING_OPEN: &str = "▾";
const OPENING_GLYPH: &str = "…";
const CLOSING_GLYPH: &str = "−";
const EXITED_GLYPH: &str = "■";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    AppOpen(String),
    AppClose(String),
    Attach(PathBuf),
    Continue(SessionId),
    Tasks(Box<Request>),
    Watch(PathBuf),
    Stop,
    New,
    Menu,
    Fold,
    Edit(Edit),
    RowMenu,
    Start(String),
    Stored(SessionId),
    Here,
    Bind(SessionId),
    Create(String),
    OpenNew,
    CreateHere(SessionId),
    Retry,
    GroupSelection,
    Memo,
    Structure { anchor: String, act: StructureAct },
    Source { revision: u64, choice: String },
    OpenLastKnown { choice: String, label: String, machine: String, whole_machine: bool },
    Machines,
    CancelSource,
    SourcesView,
    Arrange,
    WorkspaceMenu { choice: String },
    TagMenu { tag: String },
    MachineMenu { choice: String },
    MoveMachine { choice: String, up: bool },
}

pub(crate) fn width_of(sides: &Sides, side: Side) -> usize {
    match side {
        Side::Left => sides.widths().left,
        Side::Right => sides.widths().right,
    }
}

fn side_setting() -> Side {
    if crate::settings::roots_side() == crate::settings::ROOTS_SIDE_RIGHT {
        Side::Right
    } else {
        Side::Left
    }
}

pub(crate) fn slice_height(rows: usize, watch: bool) -> usize {
    let taken = 1 + if watch {
        crate::watch_panel::WATCH_ROWS
    } else {
        0
    };
    rows.saturating_sub(taken).clamp(SLICE_MIN, SLICE_MAX)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chrome {
    row: String,
    menu: std::ops::Range<usize>,
    fold: std::ops::Range<usize>,
}

impl Chrome {
    pub(crate) fn new(_leader: &str, width: usize) -> Self {
        let menu = format!(" {CHROME_MENU}");
        let menu_at = 0..cells(&menu);
        let row = format!("{menu}{}{CHROME_FOLD}", " ".repeat(width.saturating_sub(menu_at.end + cells(CHROME_FOLD))));
        let fold_at = width.saturating_sub(cells(CHROME_FOLD) + 2).max(menu_at.end)..width;
        Self {
            row,
            menu: menu_at,
            fold: fold_at,
        }
    }

    fn styled_row(&self) -> String {
        if palette::colour_allowed() {
            palette::styled(&self.row, Style::Dim)
        } else {
            self.row.clone()
        }
    }

    pub(crate) fn request(&self, col: usize) -> Option<Request> {
        if self.menu.contains(&col) {
            Some(Request::Menu)
        } else if self.fold.contains(&col) {
            Some(Request::Fold)
        } else {
            None
        }
    }
}

fn semantic_header_text(text: &str, colour: bool) -> String {
    if !colour || !palette::colour_allowed() { return text.to_owned(); }
    text.split(" · ").map(|part| {
        let style = if part.ends_with(" working") { mark_style(Mark::Working) }
            else if part.ends_with(model::BLOCKED_WORDS) { mark_style(Mark::Blocked) } else { Style::Dim };
        palette::styled(part, style)
    }).collect::<Vec<_>>().join(&palette::styled(" · ", Style::Dim))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Drag {
    from: usize,
    over: Option<usize>,
    drop: Landing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Landing {
    Siblings(i64),
    Into { group: String, label: String },
    Before { group: String, parent: Option<String>, node: String, title: String },
    Nowhere,
    #[cfg_attr(not(feature = "work-model"), allow(dead_code))]
    Said(String),
}

pub(crate) struct SidebarPanel {
    nerd_icons: bool,
    status_animation: bool,
    status_clock: Instant,
    status_step: u8,
    status_cadence: Option<Duration>,
    breath_resting: bool,
    written_style: Option<StyleMark>,
    slice: SliceId,
    side: Side,
    height: usize,
    cursor: usize,
    scroll: usize,
    source_tree: Tree,
    source_loaded: bool,
    source_read_only: bool,
    presentation: Presentation,
    initial_selection_chosen: bool,
    tree: Tree,
    children: model::Children,
    projected: Vec<Row>,
    drag: Option<Drag>,
    collapsed: Collapsed,
    query: Option<String>,
    selected: BTreeSet<RowKey>,
    mark_anchor: Option<RowKey>,
    roots: Vec<LiveRoot>,
    live: BTreeMap<SessionId, PathBuf>,
    journals: crate::sessions::JournalTails,
    own: Option<PathBuf>,
    own_session: Option<SessionId>,
    parked_roots: Vec<PathBuf>,
    merge_due: bool,
    folded: bool,
    chrome: Chrome,
    leader: String,
    hosts: Vec<(String, String)>,
    hosts_live: bool,
    local_roots: bool,
    every_root: bool,
    hosts_read: Instant,
    offers: Vec<crate::terminal_source::Offer>,
    offer_providers: BTreeMap<String, String>,
    offer_brackets: BTreeMap<String, String>,
    offer_presentations:BTreeMap<String,crate::terminal_source::OfferPresentation>,
    offer_short: Vec<String>,
    structure: Option<Vec<StructureRow>>,
    structure_focus: Option<String>,
    structure_sessions: BTreeMap<SessionId, String>,
    structure_drawn: BTreeSet<SessionId>,
    apps: Vec<crate::terminal_source::TerminalApp>,
    apps_error: Option<String>,
    runtimes: super::runtimes::Runtimes,
    offer_unavailable: BTreeMap<String, String>,
    offer_steps: BTreeMap<String, String>,
    offers_read: Option<Instant>,
    offers_readiness: OfferReadiness,
    bound: Option<SessionId>,
    previous: Option<SessionId>,
    follow: Option<SessionId>,
    projection: u64,
    follow_missed: Option<(SessionId, u64)>,
    sections: Sections,
    colour: bool,
    read: ReadState,
    window_folds: model::Folds,
    runtime_folds: Vec<RuntimeKey>,
    reference_folds: Vec<(String, bool)>,
    window_edits: Vec<WindowEdit>,
    read_notice: Option<String>,
    previous_announcement: RefCell<Option<String>>,
    focused: bool,
    arrows: bool,
    looked_away: bool,
    written: Vec<String>,
    reads: u64,
    notified: Option<SessionId>,
    width: usize,
    cover: Option<usize>,
    left_gap: bool,
    list: super::sources::List,
    arranged: Option<model::Arrangement>,
    heading: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ReadState {
    Reading,
    Read,
    Failed(String),
}

impl SidebarPanel {
    pub(crate) fn open(
        sides: &mut Sides,
        rows: usize,
        watch: bool,
        own: Option<&Path>,
        leader: &str,
    ) -> Self {
        Self::open_scoped(sides, rows, watch, own, leader, true)
    }

    pub(crate) fn open_scoped(
        sides: &mut Sides, rows: usize, watch: bool, own: Option<&Path>, leader: &str, local_roots: bool,
    ) -> Self {
        let mut panel = Self::open_with(
            sides,
            side_setting(),
            rows,
            watch,
            if local_roots { live::list_living().unwrap_or_default() } else { Vec::new() },
            own,
            leader,
        );
        panel.nerd_icons = crate::settings::nerd_status_icons();
        panel.status_animation = crate::settings::status_animation();
        panel.hosts_live = local_roots;
        panel.local_roots = local_roots;
        if local_roots { panel.set_hosts(sides, live::offered_hosts()); }
        panel.set_width(sides, crate::settings::sidebar_width());
        panel.set_left_gap(sides, crate::settings::sidebar_left_gap());
        panel.sync_status_cadence(sides);
        panel
    }

    pub(crate) fn width(&self) -> usize {
        self.width
    }

    fn drawn_width(&self) -> usize {
        self.cover.unwrap_or(self.width)
    }

    pub(crate) fn set_cover(&mut self, sides: &mut Sides, cover: Option<usize>) {
        if cover == self.cover {
            return;
        }
        self.cover = cover;
        self.chrome = Chrome::new(&self.leader, self.drawn_width());
        if self.folded {
            return;
        }
        sides.set_chrome(self.side, Some(&self.chrome.styled_row()));
        self.show_cursor();
        self.write(sides);
    }

    pub(crate) fn restyle(&mut self, sides: &mut Sides) {
        self.reproject();
        if !self.folded {
            sides.set_chrome(self.side, Some(&self.chrome.styled_row()));
        }
        self.write(sides);
    }

    pub(crate) fn set_status_icons(&mut self, sides: &mut Sides, nerd: bool) {
        if self.nerd_icons == nerd { return; }
        self.nerd_icons = nerd;
        self.write(sides);
    }

    pub(crate) fn set_width(&mut self, sides: &mut Sides, width: usize) {
        let width = width.clamp(crate::settings::SIDEBAR_WIDTH_MIN, crate::settings::SIDEBAR_WIDTH_MAX);
        if width == self.width {
            return;
        }
        self.width = width;
        self.chrome = Chrome::new(&self.leader, self.drawn_width());
        if self.folded {
            return;
        }
        sides.declare(self.side, width);
        sides.set_chrome(self.side, Some(&self.chrome.styled_row()));
        self.show_cursor();
        self.write(sides);
    }

    pub(crate) fn set_left_gap(&mut self, sides: &mut Sides, on: bool) {
        if on == self.left_gap {
            return;
        }
        self.left_gap = on;
        if self.folded {
            return;
        }
        self.write(sides);
    }

    fn left_cells(&self) -> usize {
        if self.left_gap { LEFT_GAP } else { 0 }
    }

    fn has_scrollbar(&self) -> bool {
        let viewport = self.tree_rows();
        crate::settings::sidebar_scrollbar() && viewport > 0 && self.projected.len() > viewport
    }

    fn right_cells(&self) -> usize {
        1
    }

    fn inner(&self) -> usize {
        self.drawn_width().saturating_sub(self.right_cells() + self.left_cells())
    }

    pub(crate) fn set_hosts(&mut self, sides: &mut Sides, hosts: Vec<(String, String)>) {
        self.hosts_read = Instant::now();
        if hosts == self.hosts {
            return;
        }
        let announcement = self.cursor_announcement();
        self.hosts = hosts;
        self.reproject();
        self.remember_announcement(announcement);
        self.write(sides);
    }

    pub(crate) fn set_offers_with(&mut self, sides: &mut Sides,
        offers: Vec<crate::terminal_source::Offer>, providers: BTreeMap<String, String>,
        brackets: BTreeMap<String, String>, short: Vec<String>) {
        self.offers_read = Some(Instant::now());
        if offers == self.offers && providers == self.offer_providers && brackets == self.offer_brackets
            && short == self.offer_short {
            return;
        }
        let announcement = self.cursor_announcement();
        self.offers = offers;
        self.offer_providers = providers;
        self.offer_brackets = brackets;
        self.offer_short = short;
        self.reproject();
        self.remember_announcement(announcement);
        self.write(sides);
    }

    pub(crate) fn set_apps(&mut self, sides: &mut Sides,
        apps: Vec<crate::terminal_source::TerminalApp>) -> Result<(), String> {
        let mut checked = Ok(());
        let apps: Vec<_> = apps.into_iter().filter(|app| app.validate().map_err(|error| checked = Err(error)).is_ok()).collect();
        let said = match &checked {
            Err(error) if self.apps_error.as_ref() == Some(error) => Ok(()),
            _ => checked.clone(),
        };
        self.apps_error = checked.err();
        if apps == self.apps { return said; }
        let announcement = self.cursor_announcement();
        self.apps = apps;
        self.reproject();
        self.remember_announcement(announcement);
        self.write(sides);
        said
    }

    pub(crate) fn set_offer_presentations(&mut self,sides:&mut Sides,descriptors:BTreeMap<String,crate::terminal_source::OfferPresentation>) {
        if self.offer_presentations==descriptors {return;}
        let announcement=self.cursor_announcement();
        self.offer_presentations=descriptors;self.reproject();self.remember_announcement(announcement);self.write(sides);
    }

    pub(crate) fn set_runtimes(&mut self, sides: &mut Sides,
        runtimes: Vec<crate::terminal_source::RuntimeDisplay>, unavailable: BTreeMap<String, String>,
        steps: BTreeMap<String, String>) {
        let runtimes = super::runtimes::Runtimes::new(runtimes);
        if runtimes == self.runtimes && unavailable == self.offer_unavailable && steps == self.offer_steps {
            return;
        }
        let announcement = self.cursor_announcement();
        self.runtimes = runtimes;
        self.offer_unavailable = unavailable;
        self.offer_steps = steps;
        self.reproject();
        self.remember_announcement(announcement);
        self.write(sides);
    }

    pub(crate) fn offers_due(&self) -> bool {
        self.offers_read
            .is_none_or(|read| read.elapsed() >= SIDEBAR_REFRESH)
    }

    pub(crate) fn offers_readiness(&self) -> &OfferReadiness { &self.offers_readiness }

    pub(crate) fn set_offers_readiness(&mut self, sides: &mut Sides, readiness: OfferReadiness) {
        if self.offers_readiness == readiness { return; }
        let announcement = self.cursor_announcement();
        self.offers_readiness = readiness;
        self.remember_announcement(announcement);
        self.write(sides);
    }

    #[cfg_attr(not(feature = "work-model"), allow(dead_code))]
    pub(crate) fn set_structure(&mut self, rows: Option<Vec<StructureRow>>, focus: Option<&str>, sides: &mut Sides) {
        let changed = self.structure != rows;
        if changed {
            self.structure = rows;
            self.reproject();
        }
        let mut moved = false;
        if let Some(anchor) = focus.filter(|anchor| self.structure_focus.as_deref() != Some(*anchor)) {
            let at = self.projected.iter().position(|row| match row {
                Row::Structure { anchor: own, .. } => own == anchor,
                Row::Session { session, .. } => self.structure_sessions.get(session).is_some_and(|own| own == anchor),
                _ => false,
            });
            if let Some(at) = at {
                self.structure_focus = Some(anchor.to_owned());
                if sides.focused() != Some(self.slice) && at != self.cursor {
                    self.cursor = at;
                    self.show_cursor();
                    moved = true;
                }
            }
        } else if focus.is_none() {
            self.structure_focus = None;
        }
        if changed || moved {
            self.write(sides);
        }
    }

    fn structure_marked(&self, anchor: &str) -> bool {
        self.structure.iter().flatten().any(|row| row.marked && row.anchor == anchor)
    }

    fn structure_at(&self, at: usize) -> Option<(String, bool)> {
        match self.projected.get(at)? {
            Row::Structure { anchor, leaf, .. } => Some((anchor.clone(), *leaf)),
            Row::Session { session, .. } => self.structure_sessions.get(session).map(|anchor| (anchor.clone(), true)),
            _ => None,
        }
    }

    #[cfg_attr(not(feature = "work-model"), allow(dead_code))]
    pub(crate) fn structure_at_row(&self, slice_row: usize) -> Option<(usize, &StructureRow)> {
        let index = self.row_at(slice_row)?;
        let (anchor, _) = self.structure_at(index)?;
        self.structure.as_ref()?.iter().find(|row| row.anchor == anchor).map(|row| (index, row))
    }

    #[cfg_attr(not(feature = "work-model"), allow(dead_code))]
    pub(crate) fn structure_drag(&mut self, sides: &mut Sides, from: usize, over: Option<usize>, said: &str) {
        let next = Drag { from, over, drop: Landing::Said(said.to_owned()) };
        if self.drag.as_ref() != Some(&next) {
            self.drag = Some(next);
            self.write(sides);
        }
    }

    fn structure_key(&self, action: &SidebarKey) -> Option<Request> {
        let (anchor, leaf) = self.structure_at(self.cursor)?;
        let act = match action {
            SidebarKey::Open => StructureAct::Open,
            SidebarKey::Menu => StructureAct::Menu,
            SidebarKey::Left if !leaf => StructureAct::Fold(true),
            SidebarKey::Right if !leaf => StructureAct::Fold(false),
            SidebarKey::Select if leaf => StructureAct::Mark,
            _ => return None,
        };
        Some(Request::Structure { anchor, act })
    }

    pub(crate) fn set_bound(&mut self, bound: Option<&SessionId>, sides: &mut Sides) {
        if self.bound.as_ref() == bound {
            if let Some(session) = bound {
                self.reveal_session(session, sides);
            }
            return;
        }
        let before = self.this();
        self.bound = bound.cloned();
        self.follow = bound.cloned();
        self.take(self.roots.clone());
        self.remember(before);
        self.write(sides);
    }

    pub(crate) fn reveal_session(&mut self, session: &SessionId, sides: &mut Sides) {
        if let Some(at) = self.reveal(session) {
            self.follow = None;
            self.list.cursor = None;
            self.cursor = at;
            self.show_cursor();
            self.write(sides);
        }
    }

    pub(crate) fn rename_bound(&mut self, now: &SessionId, sides: &mut Sides) {
        let Some(before) = self.bound.clone() else {
            return;
        };
        if &before == now {
            return;
        }
        let on_it = self.cursor_row().and_then(Row::session) == Some(&before);
        if self.follow.as_ref() == Some(&before) || on_it || self.tree.session(&before).is_none() {
            self.follow = Some(now.clone());
        }
        self.bound = Some(now.clone());
        self.take(self.roots.clone());
        self.write(sides);
    }

    fn follow_bound(&mut self) {
        let Some(session) = self.follow.clone() else {
            return;
        };
        if let Some(at) = self.reveal(&session) {
            self.list.cursor = None;
            self.cursor = at;
            self.show_cursor();
            self.follow = None;
        } else {
            self.follow_missed = Some((session, self.projection));
        }
    }

    fn follow_owed(&self) -> bool {
        self.follow.as_ref().is_some_and(|follow| {
            self.follow_missed.as_ref().is_none_or(|(missed, at)| missed != follow || *at != self.projection)
        })
    }

    fn this(&self) -> Option<SessionId> {
        self.bound.clone().or_else(|| self.own_session.clone())
    }

    fn remember(&mut self, before: Option<SessionId>) {
        if before.is_some() && before != self.this() {
            self.previous = before;
        }
    }

    pub(crate) fn step_session(
        &mut self,
        sides: &mut Sides,
        transcript: &mut Transcript,
        step: SessionStep,
        owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        self.follow = None;
        let listed = self.sessions_in_order();
        let order: Vec<SessionId> = listed
            .iter()
            .filter(|id| owned(id) || self.live.contains_key(*id))
            .cloned()
            .collect();
        let count = order.len();
        if count == 0 {
            transcript.show_status(NO_SESSION_TO_STEP);
            return None;
        }
        let this = self.this();
        let here = this.as_ref().and_then(|this| order.iter().position(|id| id == this));
        let index = match step {
            SessionStep::Previous => here.map_or(count - 1, |at| (at + count - 1) % count),
            SessionStep::Next => here.map_or(0, |at| (at + 1) % count),
            SessionStep::Number(number) => {
                let number = usize::from(number);
                if number == 0 || number > count {
                    transcript.show_status(&format!("No session {number}: {count} to go to"));
                    return None;
                }
                number - 1
            }
            SessionStep::Last => {
                let Some(previous) = self.previous.clone() else {
                    transcript.show_status("No session was on screen before this one");
                    return None;
                };
                let Some(at) = order.iter().position(|id| *id == previous) else {
                    let why = if listed.contains(&previous) {
                        "runs in no terminal now"
                    } else if owned(&previous) || self.live.contains_key(&previous) {
                        "is in no row of this window"
                    } else {
                        "is gone"
                    };
                    transcript.show_status(&format!("The session before this one {why}"));
                    return None;
                };
                at
            }
            SessionStep::Attention => {
                let class = |at: usize| {
                    (Some(at) != here)
                        .then(|| self.tree.session(&order[at]))
                        .flatten()
                        .and_then(|session| needs_the_reader(session.mark))
                };
                let Some(best) = (0..count).filter_map(class).max() else {
                    let only_this = here
                        .and_then(|at| self.tree.session(&order[at]))
                        .is_some_and(|session| needs_the_reader(session.mark).is_some());
                    transcript.show_status(if only_this { ONLY_THIS_NEEDS_YOU } else { NO_ATTENTION });
                    return None;
                };
                let notified = self
                    .notified
                    .as_ref()
                    .and_then(|notified| order.iter().position(|id| id == notified))
                    .filter(|at| class(*at) == Some(best));
                let start = here.map_or(0, |at| at + 1);
                match notified {
                    Some(at) => at,
                    None => (0..count)
                        .map(|offset| (start + offset) % count)
                        .find(|at| class(*at) == Some(best))?,
                }
            }
        };
        let target = order[index].clone();
        if self.notified.as_ref() == Some(&target) {
            self.notified = None;
        }
        if let Some(at) = self.reveal(&target) {
            self.initial_selection_chosen = true;
            self.cursor = at;
            self.show_cursor();
            self.write(sides);
            self.announce(transcript);
        } else {
            self.write(sides);
            let title = self
                .tree
                .session(&target)
                .map_or_else(|| target.native_id.clone(), model::title_of);
            transcript.show_status(&format!("{title} · hidden by the filter"));
        }
        if owned(&target) {
            return Some(Request::Bind(target));
        }
        let socket = self.live.get(&target).cloned()?;
        self.open_root(transcript, &socket)
    }

    fn every_row(&self) -> Vec<Row> {
        let this = self.bound.as_ref().or(self.own_session.as_ref());
        let unfolded = BTreeSet::new();
        model::project_for_panel(&self.tree, &self.children, &Collapsed::default(), "", this, &[], &[], false, &BTreeSet::new(), false,
            self.arranged.as_ref().map(|arranged| (arranged, &unfolded)))
    }

    fn is_agent(&self, id: &SessionId) -> bool {
        self.tree.session(id).is_some_and(|session| session.asker().is_some())
    }

    fn under_another(&self, id: &SessionId) -> bool {
        self.tree.session(id).is_some_and(|session| session.parent.is_some())
    }

    pub(crate) fn agents(&self, conversation: &SessionId) -> &[SessionId] {
        self.children.get(conversation).map(|family| model::agents_and_forks(&self.tree, family).0).unwrap_or_default()
    }

    fn sessions_in_order(&self) -> Vec<SessionId> {
        let mut order: Vec<SessionId> = Vec::new();
        for row in self.every_row() {
            if let Some(id) = row.session() {
                if !order.contains(id) {
                    order.push(id.clone());
                }
            }
        }
        order
    }

    pub(crate) fn group_sessions(&self, id: &str) -> Vec<SessionId> {
        let mut order: Vec<SessionId> = Vec::new();
        for row in self.every_row() {
            if let Row::Session { group: Some(group), session, .. } = row {
                if group == id && !order.contains(&session) {
                    order.push(session);
                }
            }
        }
        order
    }

    pub(crate) fn holds(&self, target: &Target) -> bool {
        match target {
            Target::Heading { group: Some(id), .. } => self.group(id).is_some(),
            Target::Heading { group: None, label } => self.tree.live_view.is_some()
                && label == model::NATIVE_UNGROUPED_LABEL && self.tree.ungrouped_memo.is_some(),
            Target::Session { group: None, node: None, session } if self.under_another(session) => true,
            Target::Session { group, node, session } => {
                let key = RowKey::Placement(group.clone(), node.clone(), session.clone());
                self.every_row().iter().any(|row| row_key(row) == key)
            }
            Target::Reference { id, .. } => self.tree.references.iter().any(|reference| &reference.id == id),
            Target::Participant { reference, session } => {
                let key = RowKey::Participant(reference.clone(), session.clone());
                self.every_row().iter().any(|row| row_key(row) == key)
            }
        }
    }

    pub(crate) fn this_target(&self) -> Option<Target> {
        let this = self.this()?;
        self.every_row().into_iter().find_map(|row| match row {
            Row::Session { group, node, session, .. } if session == this => Some(Target::Session { group, node, session }),
            _ => None,
        })
    }

    pub(crate) fn cursor_to_target(&mut self, target: &Target, sides: &mut Sides) -> bool {
        let key = match target {
            Target::Heading { group: None, .. } if self.tree.live_view.is_some() => RowKey::Memo(String::new()),
            Target::Heading { group, .. } => RowKey::Heading(group.clone()),
            Target::Session { group, node, session } => RowKey::Placement(group.clone(), node.clone(), session.clone()),
            Target::Reference { id, .. } => RowKey::Reference(id.clone()),
            Target::Participant { reference, session } => RowKey::Participant(reference.clone(), session.clone()),
        };
        let find = |rows: &[Row]| rows.iter().position(|row| row_key(row) == key);
        let mut at = find(&self.projected);
        if at.is_none() {
            match target {
                Target::Session { session, .. } => {
                    self.reveal(session);
                    at = find(&self.projected);
                }
                Target::Reference { .. } | Target::Participant { .. } => {
                    self.collapsed.set_group(model::REFERENCES_ID, false);
                    if let Target::Participant { reference, .. } = target {
                        if self.collapsed.references.remove(reference) {
                            self.window_edits.push(WindowEdit::FoldReference { id: reference.clone(), folded: false });
                        }
                    }
                    self.reproject();
                    at = find(&self.projected);
                }
                Target::Heading { .. } => {}
            }
        }
        let Some(at) = at else {
            self.merge_due = true;
            return false;
        };
        self.follow = None;
        self.initial_selection_chosen = true;
        self.cursor = at;
        self.show_cursor();
        self.write(sides);
        true
    }

    pub(crate) fn shown_before(&self, closing: &[SessionId], owned: &dyn Fn(&SessionId) -> bool) -> Option<SessionId> {
        self.previous
            .clone()
            .filter(|id| owned(id) && !closing.contains(id) && self.sessions_in_order().contains(id))
    }

    fn reveal(&mut self, session: &SessionId) -> Option<usize> {
        let shown = |rows: &[Row]| rows.iter().position(|row| row.session() == Some(session));
        if let Some(at) = shown(&self.projected) {
            return Some(at);
        }
        if self.filtering() {
            return None;
        }
        let every = self.every_row();
        let mut root = session.clone();
        let mut parents: Vec<SessionId> = Vec::new();
        if every.iter().all(|row| row.session() != Some(&root)) {
            for _ in 0..model::DEPTH_MAX {
                let Some(parent) = self.tree.session(&root).and_then(|found| found.parent.clone()) else {
                    break;
                };
                if parent == *session || parents.contains(&parent) {
                    break;
                }
                parents.push(parent.clone());
                root = parent;
                if every.iter().any(|row| row.session() == Some(&root)) {
                    break;
                }
            }
        }
        let Some(Row::Session { group, node, .. }) = every.iter().find(|row| row.session() == Some(&root)) else {
            return None;
        };
        if let Some(arranged) = &self.arranged {
            for bundle in arranged.holding(&root) { self.list.folded.remove(&super::sources::tag_fold(bundle)); }
        } else if let Some(group) = group {
            if self.collapsed.groups.remove(group) {
                self.window_edits.push(WindowEdit::Fold { group: group.clone(), node: None, folded: false });
            }
            let nodes = self.tree.groups.iter().find(|found| &found.id == group).map_or(&[][..], |found| &found.nodes[..]);
            let mut parent = if parents.is_empty() {
                node.as_deref()
                    .and_then(|id| nodes.iter().find(|found| found.id == id))
                    .and_then(|found| found.parent.clone())
            } else {
                node.clone()
            };
            for _ in 0..nodes.len() {
                let Some(above) = parent else {
                    break;
                };
                if self.collapsed.nodes.remove(&(group.clone(), above.clone())) {
                    self.window_edits.push(WindowEdit::Fold { group: group.clone(), node: Some(above.clone()), folded: false });
                }
                parent = nodes.iter().find(|found| found.id == above).and_then(|found| found.parent.clone());
            }
        } else {
            let section = if model::is_terminal_row(&self.tree, &root) {
                model::TERMINALS_ID
            } else {
                model::UNGROUPED_ID
            };
            self.collapsed.set_group(section, false);
            if let Some(workspace) = self.tree.session(&root).and_then(|session| session.workspace.as_ref()) {
                self.collapsed.set_group(&model::workspace_fold(workspace), false);
            }
            if let Some(runtime) = model::runtime_key(&self.tree, &root) {
                if self.tree.live_view.is_some() && self.collapsed.runtimes.remove(&runtime) {
                    self.window_edits.push(WindowEdit::Live(LiveEdit::Fold { runtime, folded: false }));
                }
            }
        }
        for fold in [model::CHILDREN_ID, model::EARLIER_ID] {
            self.collapsed.nodes.extend(parents.iter().map(|parent| (fold.to_owned(), parent.selector())));
            self.reproject();
            if parents.is_empty() || shown(&self.projected).is_some() {
                break;
            }
        }
        shown(&self.projected)
    }

    pub(crate) fn press(&mut self, sides: &mut Sides, slice_row: usize) {
        if let Some(at) = self.list_at(slice_row) {
            self.list.cursor = Some(at);
        } else if let Some(at) = self.row_at(slice_row) {
            self.cursor = at;
            self.list.cursor = None;
            self.follow = None;
            self.initial_selection_chosen = true;
        } else {
            return;
        }
        sides.focus(Some(self.slice));
        self.write(sides);
    }

    pub(crate) fn drag_source(&self, slice_row: usize) -> Option<usize> {
        if self.filtering() || self.arranged.is_some() {
            return None;
        }
        let index = self.row_at(slice_row)?;
        if self.structure_at(index).is_some() {
            return None;
        }
        matches!(self.projected.get(index)?, Row::Heading { group: Some(_), .. } | Row::Session { .. }).then_some(index)
    }

    pub(crate) fn drag_over(&mut self, sides: &mut Sides, from: usize, slice_row: Option<usize>) -> Landing {
        let over = slice_row.and_then(|row| self.row_at(row));
        let drop = over.map_or(Landing::Nowhere, |over| self.drop_on(from, over));
        let lit = over.filter(|_| drop != Landing::Nowhere);
        self.drag = Some(Drag { from, over: lit, drop: drop.clone() });
        self.write(sides);
        drop
    }

    fn drop_on(&self, from: usize, over: usize) -> Landing {
        if let (Some(start), Some(end)) = (self.sibling_rank(from, from), self.sibling_rank(from, over)) {
            return Landing::Siblings(i64::try_from(end).unwrap_or(0) - i64::try_from(start).unwrap_or(0));
        }
        if !matches!(self.projected.get(from), Some(Row::Session { .. })) {
            return Landing::Nowhere;
        }
        match self.projected.get(over) {
            Some(Row::Heading { group: Some(group), label, .. })
                if self.tree.groups.iter().any(|kept| &kept.id == group && !kept.archived) =>
            {
                Landing::Into { group: group.clone(), label: label.clone() }
            }
            Some(Row::Session { group: Some(group), node: Some(node), session, .. })
                if !self.carries_to(from, group, node) =>
            {
                let parent = self.tree.groups.iter().find(|kept| &kept.id == group).and_then(|kept| {
                    kept.nodes.iter().find(|found| &found.id == node).and_then(|found| found.parent.clone())
                });
                let title = self.tree.session(session).map_or_else(|| session.native_id.clone(), model::title_of);
                Landing::Before { group: group.clone(), parent, node: node.clone(), title }
            }
            _ => Landing::Nowhere,
        }
    }

    pub(crate) fn marked_at(&self, index: usize) -> bool {
        self.projected.get(index).is_some_and(|row| self.selected.contains(&row_key(row)))
    }

    pub(crate) fn carried(&self, from: usize) -> Vec<SessionId> {
        let Some(row @ Row::Session { session, .. }) = self.projected.get(from) else {
            return Vec::new();
        };
        if self.selected.contains(&row_key(row)) {
            self.marked_sessions()
        } else {
            vec![session.clone()]
        }
    }

    fn carries_to(&self, from: usize, group: &str, node: &str) -> bool {
        let Some(nodes) = self.tree.groups.iter().find(|kept| kept.id == group).map(|kept| &kept.nodes) else {
            return true;
        };
        let carried = self.carried(from);
        let mut at = Some(node.to_owned());
        for _ in 0..=nodes.len() {
            let Some(id) = at else {
                return false;
            };
            let Some(found) = nodes.iter().find(|found| found.id == id) else {
                return false;
            };
            if carried.contains(&found.session) {
                return true;
            }
            at = found.parent.clone();
        }
        true
    }

    pub(crate) fn drag_end(&mut self, sides: &mut Sides) {
        if self.drag.take().is_some() {
            self.write(sides);
        }
    }

    pub(crate) fn cursor_to_index(&mut self, sides: &mut Sides, index: usize) {
        if index < self.projected.len() {
            self.follow = None;
            self.initial_selection_chosen = true;
            self.cursor = self.off_gap(index, true);
            self.show_cursor();
            self.write(sides);
        }
    }

    fn parent_of(&self, index: usize) -> Option<usize> {
        let Row::Session { group, depth, .. } = self.projected.get(index)? else {
            return None;
        };
        let wanted = depth.checked_sub(1)?;
        (0..index).rev().find(|&at| {
            matches!(&self.projected[at], Row::Session { group: other, depth: level, .. } if other == group && *level == wanted)
        })
    }

    fn sibling_rank(&self, from: usize, over: usize) -> Option<usize> {
        match self.projected.get(from)? {
            Row::Heading { group: Some(_), .. } => {
                let group = match self.projected.get(over)? {
                    Row::Heading { group: Some(group), .. } | Row::Session { group: Some(group), .. } => group,
                    _ => return None,
                };
                self.tree.groups.iter().position(|kept| &kept.id == group)
            }
            Row::Session { group: group @ Some(_), node: Some(_), depth, .. } => {
                let mut at = over;
                loop {
                    match self.projected.get(at)? {
                        Row::Session { group: other, depth: level, .. } if other == group => {
                            if level == depth {
                                break;
                            }
                            if level < depth {
                                return None;
                            }
                            at = self.parent_of(at)?;
                        }
                        _ => return None,
                    }
                }
                let parent = self.parent_of(from);
                if self.parent_of(at) != parent {
                    return None;
                }
                Some((0..at).filter(|&index| {
                    matches!(&self.projected[index], Row::Session { group: other, depth: level, .. } if other == group && level == depth)
                        && self.parent_of(index) == parent
                }).count())
            }
            Row::Session { group: None, session, .. } if self.tree.kept.contains(session) => match self.projected.get(over)? {
                Row::Session { group: None, session: target, .. } => self.tree.kept.iter().position(|kept| kept == target),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn cursor_to_new(&mut self, sides: &mut Sides, transcript: &mut Transcript) -> bool {
        if !self.tree.workspace_sections && self.hosts.is_empty() && self.offers.is_empty() {
            return false;
        }
        self.follow = None;
        self.query = None;
        self.collapsed.set_group(model::NEW_ID, false);
        self.reproject();
        let Some(at) = self
            .projected
            .iter()
            .position(|row| if self.tree.workspace_sections { matches!(row, Row::Hosts { .. }) } else { matches!(row, Row::Host { .. }) })
        else {
            self.merge_due = true;
            return false;
        };
        self.cursor = at;
        self.initial_selection_chosen = true;
        self.show_cursor();
        self.write(sides);
        self.announce(transcript);
        true
    }

    pub(crate) fn open_with(
        sides: &mut Sides,
        side: Side,
        rows: usize,
        watch: bool,
        roots: Vec<LiveRoot>,
        own: Option<&Path>,
        leader: &str,
    ) -> Self {
        if width_of(sides, side) < SIDEBAR_WIDTH {
            sides.declare(side, SIDEBAR_WIDTH);
        }
        let height = slice_height(rows, watch);
        let slice = sides.open_slice(side, height);
        let mut panel = Self {
            slice,
            side,
            height,
            cursor: 0,
            scroll: 0,
            source_tree: Tree::default(),
            nerd_icons: false,
            status_animation: true,
            status_clock: Instant::now(),
            status_step: crate::status_style::BREATH_PEAK,
            status_cadence: None,
            breath_resting: false,
            written_style: None,
            source_loaded: false,
            source_read_only: false,
            presentation: Presentation::FromTree,
            initial_selection_chosen: false,
            tree: Tree::default(),
            children: model::Children::new(),
            projected: Vec::new(),
            drag: None,
            collapsed: Collapsed::default(),
            query: None,
            selected: BTreeSet::new(),
            mark_anchor: None,
            roots: Vec::new(),
            live: BTreeMap::new(),
            journals: crate::sessions::JournalTails::default(),
            own: own.map(Path::to_path_buf),
            own_session: None,
            parked_roots: Vec::new(),
            merge_due: false,
            folded: false,
            chrome: Chrome::new(leader, SIDEBAR_WIDTH),
            leader: leader.to_owned(),
            hosts: Vec::new(),
            hosts_live: false,
            local_roots: true,
            every_root: true,
            hosts_read: Instant::now(),
            offers: Vec::new(),
            offer_providers: BTreeMap::new(),
            offer_presentations:BTreeMap::new(),
            offer_brackets: BTreeMap::new(),
            offer_short: Vec::new(),
            structure: None,
            structure_focus: None,
            structure_sessions: BTreeMap::new(),
            structure_drawn: BTreeSet::new(),
            apps: Vec::new(),
            apps_error: None,
            runtimes: super::runtimes::Runtimes::default(),
            offer_unavailable: BTreeMap::new(),
            offer_steps: BTreeMap::new(),
            offers_read: None,
            offers_readiness: OfferReadiness::Ready,
            bound: None,
            previous: None,
            follow: None,
            projection: 0,
            follow_missed: None,
            sections: Sections::default(),
            colour: palette::colour_allowed(),
            read: ReadState::Read,
            read_notice: None,
            previous_announcement: RefCell::new(None),
            window_folds: model::Folds::default(),
            runtime_folds: Vec::new(),
            reference_folds: Vec::new(),
            window_edits: Vec::new(),
            focused: false,
            arrows: false,
            looked_away: false,
            written: Vec::new(),
            reads: 0,
            notified: None,
            width: SIDEBAR_WIDTH,
            cover: None,
            left_gap: false,
            list: super::sources::List::default(),
            arranged: None,
            heading: None,
        };
        sides.set_chrome(side, Some(&panel.chrome.styled_row()));
        panel.take(roots);
        panel.write(sides);
        panel.sync_status_cadence(sides);
        panel
    }

    pub(crate) fn slice(&self) -> SliceId {
        self.slice
    }

    pub(crate) fn allow_local_roots(&mut self, sides: &mut Sides, allowed: bool) {
        self.local_roots = allowed;
        if !allowed {
            self.hosts_live = false;
            self.hosts.clear();
            self.take(Vec::new());
            self.write(sides);
        }
    }

    pub(crate) fn resume_context(&mut self, sides: &mut Sides, rows: usize, watch: bool, visible: bool) {
        self.side = side_setting();
        self.resize(sides, rows, watch);
        self.set_width(sides, crate::settings::sidebar_width());
        self.set_left_gap(sides, crate::settings::sidebar_left_gap());
        self.set_status_icons(sides, crate::settings::nerd_status_icons());
        if visible { self.unfold(sides); }
        self.restyle(sides);
    }

    pub(crate) fn side(&self) -> Side {
        self.side
    }

    pub(crate) fn query_open(&self) -> bool {
        self.query.is_some()
    }

    pub(crate) fn no_session_to_find(&self) -> bool {
        self.query.is_none() && self.tree.sessions.is_empty() && self.apps.is_empty()
    }

    pub(crate) fn filtering(&self) -> bool {
        self.query.as_deref().is_some_and(|query| !query.trim().is_empty())
    }

    pub(crate) fn paste_query(&mut self, text: &str, sides: &mut Sides) {
        if let Some(query) = self.query.as_mut() {
            query.extend(text.chars().filter(|ch| !ch.is_control()));
            self.reproject();
            self.write(sides);
        }
    }

    pub(crate) fn set_current_root(&mut self, own: Option<&Path>, sides: &mut Sides) {
        let before = self.this();
        self.own = own.map(Path::to_path_buf);
        self.take(self.roots.clone());
        self.remember(before);
        self.write(sides);
    }

    pub(crate) fn set_parked_roots(&mut self, parked: Vec<PathBuf>, sides: &mut Sides) {
        if self.parked_roots == parked {
            return;
        }
        self.parked_roots = parked;
        self.take(self.roots.clone());
        self.write(sides);
    }

    pub(crate) fn is_folded(&self) -> bool {
        self.folded
    }

    pub(crate) fn chrome_request(&self, col: usize) -> Option<Request> {
        self.chrome.request(col)
    }

    pub(crate) fn resize(&mut self, sides: &mut Sides, rows: usize, watch: bool) {
        let height = slice_height(rows, watch);
        if height == self.height {
            return;
        }
        self.height = height;
        self.list.relist(height);
        if self.folded {
            return;
        }
        sides.resize_slice(self.slice, height);
        self.keep_in_view();
        self.write(sides);
        self.sync_status_cadence(sides);
    }

    pub(crate) fn fold(&mut self, sides: &mut Sides) {
        if self.folded {
            return;
        }
        sides.set_chrome(self.side, None);
        sides.close_slice(self.slice);
        if sides.slices(self.side) == 0 {
            sides.declare(self.side, 0);
        }
        self.folded = true;
        self.status_cadence = None;
    }

    pub(crate) fn unfold(&mut self, sides: &mut Sides) {
        if !self.folded {
            return;
        }
        if width_of(sides, self.side) < self.width {
            sides.declare(self.side, self.width);
        }
        self.slice = sides.open_slice(self.side, self.height);
        self.status_cadence = None;
        sides.set_chrome(self.side, Some(&self.chrome.styled_row()));
        self.folded = false;
        self.write(sides);
        self.sync_status_cadence(sides);
    }

    pub(crate) fn set_status_animation(&mut self, sides: &mut Sides, enabled: bool) {
        if self.status_animation == enabled { return; }
        self.status_animation = enabled;
        self.status_step = crate::status_style::BREATH_PEAK;
        self.status_clock = Instant::now();
        self.write(sides);
        self.sync_status_cadence(sides);
    }

    fn sync_status_cadence(&mut self, sides: &mut Sides) {
        let cadence = (!self.folded && self.status_animation && palette::colour_allowed() && !self.breath_resting
            && self.projected.iter().skip(self.scroll).take(self.tree_rows()).any(|row| self.breathes(row)))
            .then_some(SIDEBAR_POLL);
        if cadence != self.status_cadence {
            sides.animate(self.slice, cadence);
            self.status_cadence = cadence;
        }
    }

    pub(crate) fn animate_status(&mut self, sides: &mut Sides, away: bool) {
        if away {
            self.breath_resting = true;
        } else if std::mem::take(&mut self.breath_resting) {
            self.status_clock = Instant::now();
        }
        self.sync_status_cadence(sides);
        if self.folded || !self.status_animation || !palette::colour_allowed() { return; }
        let step = if away {
            crate::status_style::BREATH_PEAK
        } else {
            crate::status_style::breath_step(self.status_clock.elapsed())
        };
        if step == self.status_step { return; }
        let working = self.projected.iter().skip(self.scroll).take(self.tree_rows()).any(|row| self.breathes(row));
        if !working { return; }
        self.status_step = step;
        let due = self.merge_due;
        self.write_breath(sides);
        self.merge_due = due;
    }

    fn breathes(&self, row: &Row) -> bool {
        let Row::Session { session, mark, .. } = row else { return false; };
        let text = self.tree.session(session);
        let passing = text.filter(|text| *mark != Mark::This || model::is_exited(text)).and_then(passing_glyph);
        let native = if self.nerd_icons && *mark == Mark::This {
            text.map(|text| text.mark).filter(|mark| !matches!(mark, Mark::Idle | Mark::Unknown | Mark::This)).unwrap_or(*mark)
        } else { *mark };
        passing.is_none() && native == Mark::Working
    }

    fn write_breath(&mut self, sides: &mut Sides) {
        if self.folded || self.written.len() != self.height
            || self.written_style != Some(style_mark()) {
            return self.paint(sides);
        }
        self.merge_due = true;
        let top = self.tree_top();
        let mut rows = std::mem::take(&mut self.written);
        for (offset, row) in self.projected.iter().skip(self.scroll).take(self.tree_rows()).enumerate() {
            if self.breathes(row) {
                if let Some(slot) = rows.get_mut(top + offset) {
                    *slot = self.tree_row(self.scroll + offset, row, self.scrollbar_cell(offset));
                }
            }
        }
        for (slot, row) in sides.slice_slots(self.slice).iter_mut().zip(&rows) {
            slot.set(row);
        }
        self.written = rows;
    }

    pub(crate) fn relist(
        &mut self,
        sides: &mut Sides,
        source: &mut dyn SidebarSource,
        roots: Vec<LiveRoot>,
    ) {
        let presentation = source.presentation();
        let read_only = source.read_only();
        let read = source.changed();
        let hosts = (self.hosts_live && self.hosts_read.elapsed() >= SIDEBAR_REFRESH).then(|| {
            self.hosts_read = Instant::now();
            live::offered_hosts()
        });
        let hosts_moved = hosts.as_ref().is_some_and(|hosts| *hosts != self.hosts);
        let roots = if self.local_roots { roots } else { Vec::new() };
        source.living(&roots.iter().filter(|root| self.shows(root)).cloned().collect::<Vec<_>>());
        let roots_changed = roots != self.roots
            || !roots.iter().all(|root| self.journals.unchanged(&root.session_file));
        if !read && !hosts_moved && presentation == self.presentation && read_only == self.source_read_only
            && !self.follow_owed() && !self.merge_due && !roots_changed
        {
            return;
        }
        self.merge_due = false;
        let announcement = self.cursor_announcement();
        self.presentation = presentation;
        self.source_read_only = read_only;
        if read {
            let result = source.read();
            self.accept_read(result);
        }
        if let Some(hosts) = hosts {
            self.hosts = hosts;
        }
        self.take(roots);
        if !read && self.source_loaded && roots_changed {
            self.reads = self.reads.saturating_add(1);
        }
        self.remember_announcement(announcement);
        if !self.folded && self.rows() != self.written {
            self.write(sides);
        }
    }

    pub(crate) fn reread(
        &mut self,
        sides: &mut Sides,
        source: &mut dyn SidebarSource,
        roots: Vec<LiveRoot>,
    ) {
        let announcement = self.cursor_announcement();
        self.presentation = source.presentation();
        self.source_read_only = source.read_only();
        let result = source.read();
        self.accept_read(result);
        self.take(roots);
        self.remember_announcement(announcement);
        self.write(sides);
    }

    fn accept_read(&mut self, result: Result<Tree, String>) {
        match result {
            Ok(tree) => {
                let aliases: BTreeMap<SessionId, SessionId> = self.source_tree.stable_rows.iter()
                    .filter_map(|(old, key)| tree.stable_rows.iter().find(|(_, next)| next == key)
                        .map(|(next, _)| (old.clone(), next.clone())))
                    .filter(|(old, next)| old != next).collect();
                if !aliases.is_empty() {
                    for row in &mut self.projected {
                        if let Row::Session { session, .. } = row {
                            if let Some(next) = aliases.get(session) { *session = next.clone(); }
                        }
                    }
                    let remap = |key: &RowKey| match key {
                        RowKey::Placement(group, node, id) => RowKey::Placement(group.clone(), node.clone(), aliases.get(id).unwrap_or(id).clone()),
                        _ => key.clone(),
                    };
                    self.selected = self.selected.iter().map(remap).collect();
                    self.mark_anchor = self.mark_anchor.as_ref().map(remap);
                }
                if !self.source_loaded {
                    if !self.initial_selection_chosen {
                        self.projected.clear();
                        self.cursor = 0;
                    }
                    self.source_loaded = true;
                }
                if tree.folds != self.window_folds {
                    self.apply_window_folds(&tree.folds);
                    self.window_folds = tree.folds.clone();
                }
                let runtime_folds = tree.live_view.as_ref().map(|view| view.folded.clone()).unwrap_or_default();
                if runtime_folds != self.runtime_folds {
                    self.collapsed.runtimes = runtime_folds.iter().cloned().collect();
                    self.runtime_folds = runtime_folds;
                }
                let reference_folds: Vec<(String, bool)> =
                    tree.references.iter().map(|reference| (reference.id.clone(), reference.collapsed)).collect();
                if reference_folds != self.reference_folds {
                    self.collapsed.references =
                        reference_folds.iter().filter(|(_, folded)| *folded).map(|(id, _)| id.clone()).collect();
                    self.reference_folds = reference_folds;
                }
                if tree.warning.is_some() && tree.warning != self.source_tree.warning {
                    self.read_notice = tree.warning.as_deref().map(one_line);
                } else if tree.record_elsewhere.is_some() && tree.record_elsewhere != self.source_tree.record_elsewhere {
                    self.read_notice = tree.record_elsewhere.as_deref().map(one_line);
                }
                self.source_tree = tree;
                self.read = ReadState::Read;
                self.reads = self.reads.saturating_add(1);
            }
            Err(error) if error == super::source::LOADING => {
                if !self.source_loaded {
                    self.read = ReadState::Reading;
                }
            }
            Err(error) => {
                if self.read != ReadState::Failed(error.clone()) {
                    self.read_notice = Some(error.clone());
                }
                self.read = ReadState::Failed(error);
            }
        }
    }

    pub(crate) fn take_read_notice(&mut self) -> Option<String> {
        self.read_notice.take()
    }

    pub(crate) fn reads(&self) -> u64 {
        self.reads
    }

    pub(crate) fn tree(&self) -> &Tree {
        &self.tree
    }

    pub(crate) fn provider_mark(&self, provider: &str) -> String {
        self.runtimes.mark(provider)
    }

    pub(crate) fn on_screen(&self) -> Option<SessionId> {
        self.this()
    }

    pub(crate) fn set_notified(&mut self, session: Option<SessionId>) {
        self.notified = session;
    }

    pub(crate) fn take_window_edits(&mut self) -> Vec<WindowEdit> {
        std::mem::take(&mut self.window_edits)
    }

    fn archived(&self, id: &str) -> bool {
        self.tree.groups.iter().any(|group| group.id == id && group.archived)
    }

    fn apply_window_folds(&mut self, folds: &model::Folds) {
        let own = [model::UNGROUPED_ID, model::TERMINALS_ID, model::NEW_ID];
        self.collapsed.groups.retain(|id| own.contains(&id.as_str()) || id.starts_with(model::WORKSPACE_FOLD));
        self.collapsed.groups.extend(folds.groups.iter().cloned());
        let open: Vec<(String, String)> = self.collapsed.nodes.iter()
            .filter(|(kind, _)| kind == model::CHILDREN_ID || kind == model::EARLIER_ID).cloned().collect();
        self.collapsed.nodes = folds.nodes.iter().cloned().chain(open).collect();
    }

    fn toggle_agents(&mut self, session: &SessionId, earlier: bool) {
        let kind = if earlier { model::EARLIER_ID } else { model::CHILDREN_ID };
        let key = (kind.to_owned(), session.selector());
        if !self.collapsed.nodes.remove(&key) {
            self.collapsed.nodes.insert(key);
        }
    }

    fn retryable(&self) -> bool {
        match self.read {
            ReadState::Failed(_) => true,
            ReadState::Read => self.source_tree.warning.is_some(),
            ReadState::Reading => false,
        }
    }

    pub(crate) fn retrying(&mut self, sides: &mut Sides) {
        self.read = ReadState::Reading;
        self.write(sides);
    }

    pub(crate) fn list_every_root(&mut self, sides: &mut Sides, every: bool) {
        if self.every_root == every {
            return;
        }
        self.every_root = every;
        let roots = std::mem::take(&mut self.roots);
        self.take(roots);
        self.write(sides);
    }

    fn shows(&self, root: &LiveRoot) -> bool {
        self.every_root || root.on_screen()
            || self.own.as_deref() == Some(root.socket.as_path())
            || self.parked_roots.iter().any(|path| path == &root.socket)
    }

    fn lists(&self, root: &LiveRoot) -> bool {
        self.shows(root) || self.source_tree.session(&matched_session_of(&self.source_tree, root)).is_some()
    }

    fn take(&mut self, roots: Vec<LiveRoot>) {
        let roots = if self.local_roots { roots } else { Vec::new() };
        let listed: Vec<LiveRoot> = roots.iter().filter(|root| self.lists(root)).cloned().collect();
        self.tree = self.source_tree.clone();
        model::stand_alone(&mut self.tree);
        if self.presentation == Presentation::Runtimes && self.tree.live_view.is_none() {
            self.tree.live_view = Some(super::LiveView::default());
        }
        self.live.clear();
        self.own_session = None;
        let mut named: BTreeMap<String, usize> = BTreeMap::new();
        for root in &listed {
            let id = matched_session_of(&self.source_tree, root);
            let known = self
                .source_tree
                .session(&id)
                .is_some_and(|session| !session.title.is_empty());
            if !known {
                *named.entry(root_name(&root.cwd).to_owned()).or_default() += 1;
            }
        }
        for root in &listed {
            let id = matched_session_of(&self.tree, root);
            let own = self.own.as_deref() == Some(root.socket.as_path());
            let parked = self.parked_roots.iter().any(|path| path == &root.socket);
            if own {
                self.own_session = Some(id.clone());
            }
            self.live.insert(id.clone(), root.socket.clone());
            let tail = self.journals.tail(&root.session_file);
            let known = self.tree.session(&id).cloned();
            if known.as_ref().is_some_and(|session| session.asked.is_some()) {
                continue;
            }
            let session = Session {
                id: id.clone(),
                title: known
                    .as_ref()
                    .map(|session| session.title.clone())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| {
                        let name = root_name(&root.cwd);
                        if named.get(name).copied().unwrap_or(0) > 1 {
                            format!("{name} {}", short_id(&id.native_id))
                        } else {
                            name.to_owned()
                        }
                    }),
                path: known
                    .as_ref()
                    .map(|session| session.path.clone())
                    .filter(|path| !path.is_empty())
                    .unwrap_or_else(|| root.cwd.clone()),
                workspace: known.as_ref().and_then(|session| session.workspace.clone()),
                mark: root_mark(root, own && self.bound.is_none(), &tail.status),
                status: root_status(root, own, parked, &tail.status),
                stored: known.as_ref().is_some_and(|session| session.stored),
                named: known.as_ref().is_some_and(|session| session.named),
                right_clicks: known.as_ref().and_then(|session| session.right_clicks),
                runtime: known.as_ref().and_then(|session| session.runtime.clone()),
                detail: known.as_ref().map(|session| session.detail.clone()).unwrap_or_default(),
                parent: known.as_ref().and_then(|session| session.parent.clone()),
                fork: known.as_ref().is_some_and(|session| session.fork),
                ..Session::default()
            };
            let placed = self.tree.is_grouped(&id) || session.parent.is_some();
            self.tree.put(session);
            if !placed && !self.tree.ungrouped.contains(&id) {
                self.tree.ungrouped.push(id);
            }
        }
        self.journals.keep(roots.iter().map(|root| root.session_file.as_str()));
        self.roots = roots;
        tell_terminals_apart(&mut self.tree);
        model::settle_agents(&mut self.tree, |id| self.live.contains_key(id));
        model::lift_marks(&mut self.tree);
        self.children = model::runtime_children(&self.tree);
        self.reproject();
        self.follow_bound();
    }

    fn reproject(&mut self) {
        let mut cursor_key = self.projected.get(self.cursor)
            .filter(|row| !(self.projected.len() == 1 && matches!(row, Row::Heading { group: None, count: 0, .. })))
            .map(row_key);
        if let Some(RowKey::Placement(None, None, session)) = &cursor_key {
            if let Some(app) = self.apps.iter().find(|app| app.session.as_ref() == Some(session)) {
                cursor_key = Some(RowKey::App(app.id.clone()));
            }
        }
        if let Some(heading) = self.heading.take_if(|heading| self.tree.workspaces.iter().any(|workspace| &workspace.id == heading)) {
            self.collapsed.set_group(&model::workspace_fold(&heading), false);
            if self.tree.workspaces.len() > 1 {
                (self.follow, self.list.cursor) = (None, None);
                cursor_key = Some(RowKey::Workspace(heading));
            }
        }
        let (new,ordered) = self.new_projection();
        let short = self.short_new();
        let mut elsewhere: BTreeSet<SessionId> = self.apps.iter().filter_map(|app| app.session.clone()).collect();
        self.arranged = self.list.arrangement(&self.tree, &elsewhere);
        if self.arranged.is_none() { elsewhere.extend(self.drawn_in_structure()); }
        self.projection = self.projection.wrapping_add(1);
        self.projected = model::project_for_panel(
            &self.tree,
            &self.children,
            &self.collapsed,
            self.query.as_deref().unwrap_or_default(),
            self.bound.as_ref().or(self.own_session.as_ref()),
            &new,
            &short,
            ordered,
            &elsewhere,
            self.source_read_only,
            self.arranged.as_ref().map(|arranged| (arranged, &self.list.folded)),
        );
        let query = self.query.as_deref().unwrap_or_default().trim().to_lowercase();
        let apps = self.apps.iter().filter(|app| query.is_empty()
            || app.label.to_lowercase().contains(&query) || app.id.to_lowercase().contains(&query));
        let mut apps = apps.peekable();
        if apps.peek().is_some() {
            if self.projected.last().is_some_and(|row| !row.is_gap()) { self.projected.push(Row::Gap); }
            self.projected.push(Row::Bracket { label: "Apps".into() });
            self.projected.extend(apps.cloned().map(Row::App));
        }
        self.structure_sessions.clear();
        self.structure_drawn.clear();
        if let Some(structure) = self.structure.clone().filter(|_| self.arranged.is_none()) {
            self.projected = self.with_structure(structure, &query);
        }
        if !self.selected.is_empty() {
            let every: BTreeSet<RowKey> = self.every_row().iter().map(row_key)
                .chain(self.children.values().flatten().map(|agent| RowKey::Placement(None, None, agent.clone()))).collect();
            self.selected.retain(|key| every.contains(key));
            if self.mark_anchor.as_ref().is_some_and(|key| !every.contains(key)) {
                self.mark_anchor = None;
            }
        }
        let cursor_key_is_memo = matches!(&cursor_key, Some(RowKey::Memo(_) | RowKey::NodeMemo(..)));
        let at = cursor_key
            .and_then(|key| self.projected.iter().position(|row| row_key(row) == key))
            .unwrap_or_else(|| self.cursor.min(self.projected.len().saturating_sub(1)));
        self.cursor = if self.projected.get(at).is_some_and(Row::is_memo) && cursor_key_is_memo { at } else { self.off_gap(at, true) };
        let open = self.this().map(|id| model::conversation_of(&self.tree, &id));
        self.sections = Sections::of(&self.projected, |row| open.as_ref().is_some_and(|open| self.stands_for(row, open)));
        self.keep_in_view();
    }

    fn stands_for(&self, row: &Row, open: &SessionId) -> bool {
        match row {
            Row::Session { session, .. } => session == open,
            Row::Heading { group: Some(id), collapsed: true, .. } =>
                self.group(id).is_some_and(|group| group.nodes.iter().any(|node| &node.session == open)),
            Row::Workspace { id, collapsed: true, .. } =>
                self.tree.session(open).is_some_and(|session| session.workspace.as_ref() == Some(id)),
            Row::Bundle { id, collapsed: true, .. } =>
                self.arranged.as_ref().is_some_and(|arranged| arranged.holding(open).any(|held| held == id)),
            Row::LiveRuntime { key, collapsed: true, .. } =>
                !self.tree.is_grouped(open) && model::runtime_key(&self.tree, open).as_ref() == Some(key),
            Row::Terminals { collapsed: true, .. } => !self.tree.is_grouped(open) && model::is_terminal_row(&self.tree, open),
            _ => false,
        }
    }

    fn tone(&self, index: usize) -> Option<Tone> {
        if !self.colour || self.query.is_some() || crate::color256::ansi16() || crate::color256::plain() { return None; }
        self.sections.tone(index, crate::settings::sidebar_folder_colors())
    }

    fn with_structure(&mut self, structure: Vec<StructureRow>, query: &str) -> Vec<Row> {
        let this = self.bound.clone().or_else(|| self.own_session.clone());
        let workspaces: BTreeSet<&str> = structure.iter().filter_map(|row| row.workspace.as_deref()).collect();
        let adds = workspaces.len() > 1
            || structure.iter().any(|row| if row.leaf { !self.stays_in_place(row) } else { row.workspace.is_none() });
        enum Part { Context, InPlace, Moved(SessionId), Named, Folded }
        let mut parts: Vec<Part> = Vec::with_capacity(structure.len());
        for row in &structure {
            let part = match &row.session {
                _ if !row.leaf && row.hidden => Part::Folded,
                _ if !row.leaf => Part::Context,
                _ if self.stays_in_place(row) => Part::InPlace,
                _ if row.hidden => Part::Folded,
                Some(session) if self.tree.session(session).is_some() && !self.structure_sessions.contains_key(session) => {
                    Part::Moved(session.clone())
                }
                _ => Part::Named,
            };
            if let (Some(session), Part::InPlace | Part::Moved(_)) = (&row.session, &part) {
                self.structure_sessions.entry(session.clone()).or_insert_with(|| row.anchor.clone());
            }
            parts.push(part);
        }
        let mut rows = Vec::new();
        if adds {
            let matches = |row: &StructureRow, part: &Part| match part {
                Part::InPlace | Part::Folded => false,
                Part::Moved(session) => query.is_empty() || model::family_matches(&self.tree, &self.children, session, query),
                Part::Context | Part::Named => query.is_empty() || row.title.to_lowercase().contains(query),
            };
            let mut keep = vec![false; structure.len()];
            let mut path: Vec<usize> = Vec::new();
            for (at, (row, part)) in structure.iter().zip(&parts).enumerate() {
                path.truncate(row.depth.min(path.len()));
                if matches(row, part) {
                    keep[at] = true;
                    for ancestor in &path { keep[*ancestor] = true; }
                }
                path.push(at);
            }
            for ((row, part), _) in structure.into_iter().zip(parts).zip(keep).filter(|(_, keep)| *keep) {
                match part {
                    Part::InPlace | Part::Folded => {}
                    Part::Moved(session) => {
                        self.structure_drawn.insert(session.clone());
                        model::push_conversation(&mut rows, &self.tree, &self.children, &self.collapsed, query, this.as_ref(),
                            None, None, &session, row.depth, |has| {
                                let mut guides = vec![Guide::Quiet; row.depth];
                                if has {
                                    guides.pop();
                                    guides.push(Guide::Live);
                                }
                                guides
                            });
                    }
                    Part::Context | Part::Named => rows.push(Row::Structure { anchor: row.anchor, title: row.title,
                        depth: row.depth, leaf: row.leaf, collapsed: row.collapsed, count: row.count }),
                }
            }
        }
        let native = std::mem::take(&mut self.projected);
        if !rows.is_empty() && !native.is_empty() {
            rows.push(Row::Gap);
        }
        rows.extend(native);
        rows
    }

    fn stays_in_place(&self, row: &StructureRow) -> bool {
        let Some(session) = row.session.as_ref().filter(|_| row.leaf) else {
            return false;
        };
        (row.origin && (row.listed || self.tree.session(session).is_some())) || self.tree.is_grouped(session)
    }

    fn drawn_in_structure(&self) -> BTreeSet<SessionId> {
        self.structure.iter().flatten()
            .filter(|row| row.leaf && !self.stays_in_place(row))
            .filter_map(|row| row.session.clone())
            .filter(|session| self.tree.session(session).is_some())
            .collect()
    }

    fn off_gap(&self, at: usize, forward: bool) -> usize {
        let open = |index: &usize| self.projected.get(*index).is_some_and(|row| !row.is_inert() && !row.is_memo());
        if open(&at) {
            return at;
        }
        let ahead = (at + 1..self.projected.len()).find(open);
        let behind = (0..at).rev().find(open);
        if forward { ahead.or(behind) } else { behind.or(ahead) }.unwrap_or(at)
    }

    fn scroll_rows(&mut self, delta: i64) {
        let last = self.projected.len().saturating_sub(self.tree_rows());
        let at = i64::try_from(self.scroll).unwrap_or(0) + delta;
        self.scroll = usize::try_from(at.max(0)).unwrap_or(0).min(last);
        self.looked_away = true;
    }

    fn keep_in_view(&mut self) {
        if self.looked_away { self.scroll_rows(0); } else { self.show_cursor(); }
    }

    fn show_cursor(&mut self) {
        self.looked_away = false;
        let shown = self.tree_rows();
        if shown == 0 {
            self.scroll = 0;
            return;
        }
        let (mut first, mut past) = (self.cursor, self.cursor + 1);
        if self.query.is_none() && matches!(self.projected.get(self.cursor), Some(Row::Host { .. } | Row::Hosts { collapsed: false, .. })) {
            if let Some(start) = self.projected[..=self.cursor].iter().rposition(|row| matches!(row, Row::Hosts { .. })) {
                let end = start + 1 + self.projected[start + 1..].iter()
                    .take_while(|row| row.is_gap() || matches!(row, Row::Host { .. } | Row::Bracket { .. })).count();
                let end = end - self.projected[start + 1..end].iter().rev().take_while(|row| row.is_gap()).count();
                if end - start <= shown {
                    (first, past) = (start, end);
                } else if self.cursor - start < shown {
                    (first, past) = (start, start + shown);
                }
            }
        }
        if first < self.scroll {
            self.scroll = first;
        } else if past > self.scroll + shown {
            self.scroll = past - shown;
        }
        let last = self.projected.len().saturating_sub(shown);
        self.scroll = self.scroll.min(last);
    }

    fn tree_rows(&self) -> usize {
        self.height.saturating_sub(1 + self.list.block())
    }

    fn cursor_row(&self) -> Option<&Row> {
        if self.list.cursor.is_some() { return None; }
        self.projected.get(self.cursor)
    }

    pub(crate) fn cursor_offer(&self) -> Option<&str> {
        match self.cursor_row()? { Row::Host { name, .. } => Some(name), _ => None }
    }

    pub(crate) fn cursor_root(&self) -> Option<&LiveRoot> {
        let id = self.cursor_row()?.session()?;
        let socket = self.live.get(id)?;
        self.roots.iter().find(|root| &root.socket == socket)
    }

    pub(crate) fn live_root(&self, id: &SessionId) -> Option<&LiveRoot> {
        let socket = self.live.get(id)?;
        self.roots.iter().find(|root| &root.socket == socket)
    }

    pub(crate) fn root_at(&self, socket: &Path) -> Option<&LiveRoot> {
        self.roots.iter().find(|root| root.socket == socket)
    }

    pub(crate) fn root_named(&self, name: &str) -> Option<&LiveRoot> {
        self.roots.iter().find(|root| root.session_id == name || root.socket == Path::new(name))
    }

    pub(crate) fn is_own_root(&self, id: &SessionId) -> bool {
        self.own_session.as_ref() == Some(id)
    }

    pub(crate) fn open_search(&mut self, sides: &mut Sides, transcript: &mut Transcript) {
        self.query = Some(String::new());
        self.reproject();
        self.write(sides);
        transcript.show_status(QUERY_HINT);
    }

    pub(crate) fn cursor_target(&self) -> Option<Target> {
        match self.cursor_row()? {
            Row::Heading { group: None, .. }
            | Row::LiveSection { .. }
            | Row::LiveRuntime { .. }
            | Row::Terminals { .. }
            | Row::Hosts { .. }
            | Row::Host { .. }
            | Row::Bracket { .. }
            | Row::App(_)
            | Row::References { .. }
            | Row::Agents { .. }
            | Row::NodeGap { .. }
            | Row::Gap => None,
            Row::Memo { group, .. } if group.is_empty() && self.tree.live_view.is_some() =>
                Some(Target::Heading { group: None, label: model::NATIVE_UNGROUPED_LABEL.into() }),
            Row::Memo { group, .. } => self.group(group).map(|group| Target::Heading {
                group: Some(group.id.clone()), label: group.label.clone(),
            }),
            Row::NodeMemo { group, node, .. } => self.group(group)
                .and_then(|current| current.nodes.iter().find(|item| &item.id == node))
                .map(|item| Target::Session { group: Some(group.clone()), node: Some(node.clone()), session: item.session.clone() }),
            Row::Reference { id, label, .. } => Some(Target::Reference { id: id.clone(), label: label.clone() }),
            Row::Participant { reference, session } => {
                Some(Target::Participant { reference: reference.clone(), session: session.clone() })
            }
            Row::Structure { .. } | Row::Workspace { .. } | Row::Bundle { .. } | Row::Where { .. } | Row::Place { .. } => None,
            Row::Heading { group, label, .. } => Some(Target::Heading {
                group: group.clone(),
                label: label.clone(),
            }),
            Row::Session {
                group,
                node,
                session,
                ..
            } => Some(Target::Session {
                group: group.clone(),
                node: node.clone(),
                session: session.clone(),
            }),
        }
    }

    pub(crate) fn select_cursor(&mut self, sides: &mut Sides, transcript: &mut Transcript) {
        self.mark_cursor(transcript, false);
        self.write(sides);
    }

    pub(crate) fn open_at_cursor(
        &mut self,
        sides: &mut Sides,
        transcript: &mut Transcript,
        owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        let request = self.open_owned(transcript, owned);
        self.write(sides);
        request
    }

    pub(crate) fn group(&self, id: &str) -> Option<&super::model::Group> {
        self.tree.groups.iter().find(|group| group.id == id)
    }

    pub(crate) fn groups(&self) -> &[super::model::Group] {
        &self.tree.groups
    }

    pub(crate) fn hidden_groups(&self) -> &[super::model::Group] {
        &self.tree.hidden
    }

    pub(crate) fn hidden_terminals(&self) -> Vec<SessionId> {
        self.tree
            .ungrouped
            .iter()
            .filter(|loose| self.tree.hidden_terminals.contains(loose))
            .cloned()
            .collect()
    }

    pub(crate) fn loose_rows(&self) -> Vec<SessionId> {
        let listed: BTreeSet<&SessionId> = self.source_tree.ungrouped.iter().collect();
        self.every_row()
            .into_iter()
            .filter_map(|row| match row {
                Row::Session { group: None, session, .. } if listed.contains(&session) => Some(session),
                _ => None,
            })
            .collect()
    }

    fn section_rows(&self, session: &SessionId) -> Vec<SessionId> {
        let terminal = model::is_terminal_row(&self.tree, session);
        self.loose_rows()
            .into_iter()
            .filter(|row| model::is_terminal_row(&self.tree, row) == terminal)
            .collect()
    }

    pub(crate) fn terminal_step(&self, session: &SessionId, up: bool) -> Result<WindowEdit, &'static str> {
        let rows = self.section_rows(session);
        let at = rows.iter().position(|row| row == session).ok_or(NOT_A_TERMINAL_ROW)?;
        let before = if up {
            if at == 0 {
                return Err(FIRST_TERMINAL);
            }
            Some(rows[at - 1].clone())
        } else {
            if at + 1 == rows.len() {
                return Err(LAST_TERMINAL);
            }
            rows.get(at + 2).cloned()
        };
        Ok(WindowEdit::MoveTerminal { session: session.clone(), before })
    }

    pub(crate) fn references(&self) -> &[model::Reference] {
        &self.tree.references
    }

    pub(crate) fn reference_step(&self, id: &str, up: bool) -> Result<WindowEdit, &'static str> {
        let ids: Vec<&str> = self.tree.references.iter().map(|reference| reference.id.as_str()).collect();
        let at = ids.iter().position(|mounted| *mounted == id).ok_or(NOT_MOUNTED)?;
        let before = if up {
            if at == 0 {
                return Err(FIRST_REFERENCE);
            }
            Some(ids[at - 1].to_owned())
        } else {
            if at + 1 == ids.len() {
                return Err(LAST_REFERENCE);
            }
            ids.get(at + 2).map(|id| (*id).to_owned())
        };
        Ok(WindowEdit::MoveReference { id: id.to_owned(), before })
    }

    fn participant(&self, reference: &str, session: &SessionId) -> Option<&model::Participant> {
        self.tree
            .references
            .iter()
            .filter(|mounted| mounted.id == reference)
            .flat_map(|mounted| mounted.participants())
            .find(|participant| &participant.session == session)
    }

    fn reference_notice(&self, id: &str) -> String {
        let Some(reference) = self.tree.references.iter().find(|reference| reference.id == id) else {
            return model::REFERENCE_CAPTION.to_owned();
        };
        let detail = match &reference.roster {
            Some(model::Roster::Available { main_epoch, truncated, participants, .. }) => format!(
                "{} · MAIN epoch {main_epoch}{}",
                participants.len(),
                if *truncated { " · partial" } else { "" }
            ),
            Some(model::Roster::Unavailable { reason }) => format!("unavailable · {}", one_line(reason)),
            None => "reading…".to_owned(),
        };
        format!(
            "{} · {detail} · Database: {} · Topic: {}",
            reference.label(),
            reference.db.as_deref().unwrap_or("unavailable"),
            reference.topic
        )
    }

    pub(crate) fn change_rows(&self, group: &model::Group) -> Vec<String> {
        let label = if group.archived {
            format!("{} · {}", group.label, model::ARCHIVED)
        } else {
            group.label.clone()
        };
        let heading = heading_cells(&label, Style::Key, group.nodes.len(), false, Mark::Unknown, false, false, self.inner());
        let mut rows = vec![crate::paint::ansi_strip(&heading).trim_end().to_owned()];
        for row in model::project_group(&self.tree, group) {
            if let Row::Session { session, guides, .. } = row {
                let title = self.tree.session(&session).map_or_else(
                    || model::title_of(&Session { id: session.clone(), ..Session::default() }),
                    model::title_of,
                );
                let cells = plain_session_cells(&guides, &self.runtimes.mark(&session.provider), &title,
                    sidebar_icon(Mark::Unknown, false), self.inner());
                rows.push(cells);
            }
        }
        rows
    }

    pub(crate) fn offline_session(&self, id: &SessionId) -> Option<&Session> {
        if self.live.contains_key(id) {
            return None;
        }
        self.tree.session(id)
    }

    pub(crate) fn session_title(&self, id: &SessionId) -> Option<String> {
        self.tree.session(id).map(model::title_of)
    }

    pub(crate) fn kept_title(&self, id: &SessionId) -> Option<String> {
        self.source_tree.session(id).map(|session| session.title.clone())
    }

    pub(crate) fn rows(&self) -> Vec<String> {
        let mut rows = Vec::with_capacity(self.height);
        let split = self.list.split();
        let place = |at: usize, row: &ListRow| {
            let lit = self.has_keys() && self.drag.is_none() && self.list.cursor == Some(at);
            self.framed(&self.list_cells(row, lit), lit)
        };
        if self.list.catalog.is_some() {
            rows.push(self.framed(&self.arrange_row(), false));
        }
        rows.extend(self.list.rows.iter().enumerate().take(split).map(|(at, row)| place(at, row)));
        rows.push(self.framed(&self.head_row(), false));
        let viewport = self.tree_rows();
        for (offset, row) in self
            .projected
            .iter()
            .skip(self.scroll)
            .take(viewport)
            .enumerate()
        {
            rows.push(self.tree_row(self.scroll + offset, row, self.scrollbar_cell(offset)));
        }
        rows.extend(self.list.rows.iter().enumerate().skip(split).map(|(at, row)| place(at, row)));
        rows.resize(self.height, String::new());
        for row in &mut rows {
            let pad = self.drawn_width().saturating_sub(cells(row));
            row.push_str(&" ".repeat(pad));
        }
        rows
    }

    fn scrollbar_cell(&self, offset: usize) -> Option<String> {
        if !self.has_scrollbar() {
            return None;
        }
        let viewport = self.tree_rows();
        let total = self.projected.len();
        let thumb = (viewport * viewport / total).clamp(1, viewport);
        let max_scroll = total.saturating_sub(viewport).max(1);
        let max_top = viewport.saturating_sub(thumb);
        let top = (self.scroll.min(max_scroll) * max_top) / max_scroll;
        Some(palette::scrollbar_cell(offset >= top && offset < top + thumb))
    }

    fn list_top(&self) -> usize {
        usize::from(self.list.catalog.is_some())
    }

    fn tree_top(&self) -> usize {
        self.list_top() + self.list.split() + 1
    }

    fn tree_shown(&self) -> usize {
        self.projected.len().saturating_sub(self.scroll).min(self.tree_rows())
    }

    fn tree_row(&self, index: usize, row: &Row, bar: Option<String>) -> String {
        let lit = match &self.drag {
            Some(drag) => drag.over == Some(index),
            None => self.has_keys() && self.list.cursor.is_none() && index == self.cursor,
        };
        let current = !lit && matches!(row, Row::Session { mark: Mark::This, .. });
        let tone = if lit { None } else { self.tone(index) };
        let mut built = self.framed_with_bar(&self.cells_of(row, lit, tone), lit, current, bar);
        let pad = self.drawn_width().saturating_sub(cells(&built));
        built.push_str(&" ".repeat(pad));
        built
    }

    fn runtime_child(&self, row: &Row) -> bool {
        self.tree.live_view.is_some()
            && row.is_runtime_child()
            && !matches!(row, Row::Session { session, .. } if self.structure_drawn.contains(session))
    }

    fn framed(&self, row: &str, lit: bool) -> String {
        self.framed_with_bar(row, lit, false, None)
    }

    fn framed_with_bar(&self, row: &str, lit: bool, current: bool, bar: Option<String>) -> String {
        let left = " ".repeat(self.left_cells());
        let right = self.right_cells();
        let fill_pad = " ".repeat(self.inner().saturating_sub(cells(row)));
        let edge = match bar {
            Some(bar_text) if right > 0 => bar_text,
            _ => " ".repeat(right),
        };
        if lit {
            let blank = |text: &str| if text.is_empty() { String::new() } else { palette::on_selection(text, Style::Dim) };
            return format!("{left}{row}{}{edge}", blank(&fill_pad));
        }
        if current {
            let body = palette::current(&format!("{row}{fill_pad}"));
            return format!("{left}{body}{edge}");
        }
        format!("{left}{row}{fill_pad}{edge}")
    }

    fn head_row(&self) -> String {
        let width = self.inner();
        if let Some(drag) = &self.drag {
            let said = match &drag.drop {
                Landing::Siblings(0) | Landing::Nowhere => "↕ no move here".to_owned(),
                Landing::Siblings(steps) if *steps < 0 => format!("↕ drop: {} up", -steps),
                Landing::Siblings(steps) => format!("↕ drop: {steps} down"),
                Landing::Into { label, .. } => format!("↕ move to {label}"),
                Landing::Before { title, .. } => format!("↕ move before {title}"),
                Landing::Said(said) => said.clone(),
            };
            return palette::styled(&truncate_cells(&said, width), Style::Accent);
        }
        match &self.query {
            Some(query) if !query.trim().is_empty() => {
                let count = format!("{} of {} match", self.matched(), model::reachable(&self.tree).len());
                let room = width.saturating_sub(cells(&count) + 1);
                let asked = truncate_cells(&format!("/ {query}"), room);
                let pad = " ".repeat(width.saturating_sub(cells(&asked) + cells(&count)));
                format!(
                    "{}{pad}{}",
                    palette::styled(&asked, Style::Accent),
                    palette::styled(&count, Style::Dim)
                )
            }
            Some(query) => palette::styled(
                &truncate_cells(&format!("/ {query}"), width),
                Style::Accent,
            ),
            None => match &self.read {
                ReadState::Failed(error) => with_retry(error, width),
                ReadState::Reading => palette::styled(READING, Style::Dim),
                ReadState::Read if !self.selected.is_empty() => {
                    let said = format!("{} selected", self.marked_sessions().len());
                    let pad = " ".repeat(width.saturating_sub(cells(&said) + cells(GROUP_KEY)));
                    format!(
                        "{}{pad}{}",
                        palette::styled(&said, Style::Accent),
                        palette::styled(GROUP_KEY, Style::Dim)
                    )
                }
                ReadState::Read => match &self.source_tree.warning {
                    Some(warning) => with_retry(&one_line(warning), width),
                    None if self.source_tree.revalidating => palette::styled(&truncate_cells("Saved · checking…", width), Style::Dim),
                    None if self.source_tree.record_elsewhere.is_some() => {
                        with_state(&model::header(&self.tree), RECORD_ELSEWHERE, width)
                    }
                    None => self.header_with_position(width),
                },
            },
        }
    }

    fn header_with_position(&self, width: usize) -> String {
        let full = model::header(&self.tree);
        let viewport = self.tree_rows();
        let total = self.projected.len();
        let pos = if !self.has_scrollbar() && total > viewport && viewport > 0 {
            let navigable = self.projected.iter().filter(|row| !row.is_inert()).count();
            if navigable > 0 {
                let anchor = if self.list.cursor.is_none()
                    && self.cursor >= self.scroll
                    && self.cursor < self.scroll + viewport
                {
                    self.cursor
                } else {
                    self.scroll.min(total.saturating_sub(1))
                };
                let at = self.projected.iter().take(anchor + 1).filter(|row| !row.is_inert()).count().max(1);
                Some(format!("{at}/{navigable}"))
            } else {
                None
            }
        } else {
            None
        };
        let Some(pos) = pos.filter(|pos| width > cells(pos) + 4) else {
            let chosen = if cells(&full) <= width { full } else { model::compact_header(&self.tree) };
            return truncate_cells(&semantic_header_text(&chosen, self.colour), width);
        };
        let room = width.saturating_sub(cells(&pos) + 1);
        let chosen = if cells(&full) <= room { full } else { model::compact_header(&self.tree) };
        let left = truncate_cells(&semantic_header_text(&chosen, self.colour), room);
        let pad = " ".repeat(width.saturating_sub(cells(&left) + cells(&pos)));
        format!("{left}{pad}{}", palette::styled(&pos, Style::Dim))
    }

    fn line_cells(&self, lead: &str, label: &str, style: Style, tail: &str, mark: Option<(&str, Style)>, cursor: bool) -> String {
        let width = self.inner();
        let gap = usize::from(!tail.is_empty() && mark.is_some());
        let tail_w = cells(tail) + gap + usize::from(mark.is_some()) * STATUS_CELLS;
        let room = width.saturating_sub(cells(lead) + tail_w + usize::from(tail_w > 0));
        let label = if cells(label) <= room { label.to_owned() } else {
            let end = crate::glyphs::pick("…", "…", "~");
            truncate_cells(&format!("{}{end}", truncate_cells(label, room.saturating_sub(cells(end)))), room)
        };
        let pad = " ".repeat(width.saturating_sub(cells(lead) + cells(&label) + tail_w));
        let paint = |text: &str, style| if text.is_empty() { String::new() }
            else if cursor { palette::on_selection(text, style) } else { palette::styled(text, style) };
        format!("{}{}{}{}{}{}", paint(lead, style.beside()), paint(&label, style), paint(&pad, Style::Normal),
            paint(tail, Style::Metadata), paint(&" ".repeat(gap), Style::Normal),
            mark.map_or_else(String::new, |(glyph, style)| paint(glyph, style)))
    }

    fn heading_mark(&self, mark: Mark) -> Option<(&'static str, Style)> {
        (!lib_presentation::navigation::quiet_mark(mark.word())).then(|| (sidebar_icon(mark, self.nerd_icons), mark_style(mark)))
    }

    fn arrange_row(&self) -> String {
        let key = if self.focused { "v" } else { "" };
        self.line_cells("", &format!("{} {}", self.list.shown().title(), crate::glyphs::pick("▾", "▾", "v")), Style::Normal, key, None, false)
    }

    fn place_mark(&self, pending: bool, current: bool, offline: bool) -> Option<(&'static str, Style)> {
        if pending { Some((OPENING_GLYPH, Style::Dim)) }
        else if current { Some((crate::activity::native_icon(Mark::This, self.nerd_icons), mark_style(Mark::This))) }
        else if offline { Some((crate::activity::native_icon(Mark::Gone, self.nerd_icons), mark_style(Mark::Gone))) }
        else { None }
    }

    fn list_cells(&self, row: &ListRow, lit: bool) -> String {
        match row {
            ListRow::Place { label, depth, open, current, pending, offline, .. } => {
                let lead = format!("{}{}", "  ".repeat(usize::from(*depth)), disclosure(*open));
                let style = if *offline { Style::Dim } else if *open { Style::Key } else { Style::Normal };
                self.line_cells(&lead, label, style, "", self.place_mark(*pending, *current, *offline), lit)
            }
            ListRow::Hosts { count, open } => self.line_cells(&disclosure(*open), "Other hosts", Style::Normal, &count.to_string(), None, lit),
            ListRow::More(hidden) => self.line_cells("  ", &format!("{hidden} more machines…"), Style::Dim, "", None, lit),
        }
    }

    fn matched(&self) -> usize {
        self.projected
            .iter()
            .filter_map(Row::session)
            .filter(|session|!model::is_terminal(&session.provider) && self.tree.session(session).is_some_and(|session| session.parent.is_none()))
            .collect::<BTreeSet<_>>().len()
    }

    fn cells_of(&self, row: &Row, cursor: bool, tone: Option<Tone>) -> String {
        let width = self.inner();
        let name = tone.map_or(Style::Key, Tone::name);
        let faded = tone.filter(|tone| !tone.whole());
        let quiet = faded.map_or(Style::Dim, Tone::title);
        match row {
            Row::LiveSection { .. } => self.line_cells("", model::NATIVE_UNGROUPED_LABEL, name.beside(), "", None, false),
            Row::LiveRuntime { key, count, collapsed, mark } => {
                self.runtime_heading_cells(&key.provider, &key.flavor, &self.runtimes.heading(key, self.live_keys()), *count, *collapsed, *mark, tone, cursor)
            }
            Row::Heading { group: Some(id), label, count, collapsed, .. } if !cursor && self.archived(id) => {
                if self.tree.live_view.is_some() {
                    let line = flat_heading_cells(label, name, visible_count("group", *count), Some(*collapsed), Mark::Unknown, self.nerd_icons, false, width);
                    return palette::styled(&crate::paint::ansi_strip(&line), name.beside());
                }
                quiet_heading(label, name.beside(), *count, *collapsed, self.nerd_icons, width)
            }
            Row::Heading { group: Some(_), label, count, collapsed, mark, .. } => {
                if self.tree.live_view.is_some() {
                    return flat_heading_cells(label, name, visible_count("group", *count), Some(*collapsed), *mark, self.nerd_icons, cursor, width);
                }
                heading_cells(label, name, *count, *collapsed, *mark, self.nerd_icons, cursor, width)
            }
            Row::Heading { group: None, label, mark, .. } if self.tree.live_view.is_some() => {
                section_cells(label, "", Some(*mark), self.nerd_icons, cursor, width)
            }
            Row::Heading { label, count, collapsed, mark, .. } => {
                flat_heading_cells(label, name, self.source_count(*count), Some(*collapsed), *mark, self.nerd_icons, cursor, width)
            }
            Row::Terminals { count, collapsed, mark } => {
                if self.tree.live_view.is_some() {
                    return self.runtime_heading_cells(model::TERMINAL_PROVIDER, "", "Shell", *count, *collapsed, *mark, tone, cursor);
                }
                heading_cells(model::TERMINALS_LABEL, name, *count, *collapsed, *mark, self.nerd_icons, cursor, width)
            }
            Row::Hosts { count, collapsed } => {
                let count = if self.offers_readiness == OfferReadiness::Ready { count.to_string() } else { "—".into() };
                if self.tree.live_view.is_some() {
                    return flat_heading_cells(model::NEW_LABEL, name, "", None, Mark::Unknown, self.nerd_icons, cursor, width);
                }
                flat_heading_cells(model::NEW_LABEL, name, count, Some(*collapsed), Mark::Unknown, self.nerd_icons, cursor, width)
            }
            Row::References { count, collapsed } => {
                heading_cells(model::REFERENCES_LABEL, name, *count, *collapsed, Mark::Unknown, self.nerd_icons, cursor, width)
            }
            Row::Reference { label, count, collapsed, readable: false, .. } if !cursor =>
                quiet_heading(label, quiet, *count, *collapsed, self.nerd_icons, width),
            Row::Reference { label, count, collapsed, .. } => {
                heading_cells(label, name, *count, *collapsed, Mark::Unknown, self.nerd_icons, cursor, width)
            }
            Row::Memo { text, .. } | Row::NodeMemo { text, .. } => {
                let text = one_line(&crate::paint::ansi_strip(text)).replace('\t', " ");
                let text = if text.trim().is_empty() { "memo" } else { text.trim() };
                if matches!(row, Row::Memo { group, .. } if group.is_empty() && self.tree.live_view.is_some()) {
                    let line = truncate_cells(text, width);
                    let line = format!("{line}{}", " ".repeat(width.saturating_sub(cells(&line))));
                    return quiet_rail_cells(&line, 0, quiet, cursor);
                }
                if matches!(row, Row::Memo { .. }) {
                    let line = truncate_cells(&format!("  {text}"), width);
                    let line = format!("{line}{}", " ".repeat(width.saturating_sub(cells(&line))));
                    return quiet_rail_cells(&line, 0, quiet, cursor);
                }
                let guides = match row {
                    Row::NodeMemo { guides, .. } => &guides[..guides.len().min(max_guides(self.guide_width()).saturating_sub(1))],
                    _ => &[],
                };
                let guide = plain_guides(guides, width);
                let line = truncate_cells(&format!("{guide}╰ {text}"), width);
                let line = format!("{line}{}", " ".repeat(width.saturating_sub(cells(&line))));
                quiet_rail_cells(&line, cells(&guide) + 1, quiet, cursor)
            }
            Row::Participant { session, .. } => self.participant_cells(session, cursor),
            Row::Structure { anchor, title, depth, leaf, collapsed, count } => {
                let guides = vec![Guide::Quiet; *depth];
                let rails = if *leaf {
                    format!("{}{} ", self.session_guides(&guides), " ".repeat(cells(&self.plain_badge(model::TERMINAL_PROVIDER))))
                } else {
                    plain_guides(&guides, self.guide_width())
                };
                let room = width.saturating_sub(cells(&rails));
                let lead = if cursor { palette::on_selection(&rails, Style::Border) } else { palette::styled(&rails, Style::Border) };
                let body = if *leaf {
                    let name = truncate_cells(title, room);
                    let line = format!("{name}{}", " ".repeat(room.saturating_sub(cells(&name))));
                    let style = if cursor { Style::Selected } else if self.structure_marked(anchor) { Style::Key } else { tone.map_or(Style::Normal, Tone::title) };
                    palette::styled(&line, style)
                } else if self.tree.live_view.is_some() {
                    flat_heading_cells(title, name, visible_count("folder", *count), Some(*collapsed), Mark::Unknown, self.nerd_icons, cursor, room)
                } else {
                    heading_cells(title, name, visible_count("folder", *count), *collapsed, Mark::Unknown, self.nerd_icons, cursor, room)
                };
                format!("{lead}{body}")
            }
            Row::Workspace { label, tabs, collapsed, mark, .. } => {
                let (lead, style) = if *tabs == 0 { ("  ".to_owned(), name.beside()) } else { (disclosure(!*collapsed), name) };
                self.line_cells(&lead, label, style, &tabs_words(*tabs), self.heading_mark(*mark), cursor)
            }
            Row::Bundle { id, label, count, depth, collapsed, mark } => {
                let plain = *depth > 0 || matches!(id.as_str(), super::sources::UNTAGGED | super::sources::IDLE);
                let style = if plain { tone.map_or(Style::Normal, |tone| tone.name().beside()) } else { name };
                let lead = format!("{}{}", "  ".repeat(*depth), disclosure(!*collapsed));
                self.line_cells(&lead, label, style, &visible_count("tag", *count), self.heading_mark(*mark), cursor)
            }
            Row::Where { label, .. } => self.line_cells("  ", label, quiet, "", None, false),
            Row::Place { depth, place, .. } => {
                let lead = format!("{}{}", "  ".repeat(depth + 1), disclosure(false));
                self.line_cells(&lead, &place.label, quiet, "", self.place_mark(place.pending, false, place.offline), cursor)
            }
            Row::Agents { earlier, count, collapsed, guides, .. } => {
                let lead = self.session_guide_text(guides, true, *collapsed);
                let lead = lead.trim_end();
                let line = truncate_cells(&format!("{lead} {}", agents_words(*earlier, *count)), width);
                let line = format!("{line}{}", " ".repeat(width.saturating_sub(cells(&line))));
                quiet_rail_cells(&line, cells(lead).saturating_sub(1), quiet, cursor)
            }
            Row::Gap => " ".repeat(width),
            Row::NodeGap { guides, .. } => {
                let rails = self.session_guides(guides);
                palette::styled(&format!("{rails}{}", " ".repeat(width.saturating_sub(cells(&rails)))), Style::Border)
            }
            Row::App(app) => self.app_cells(app, cursor),
            Row::Bracket { label } => section_cells(label, "", None, self.nerd_icons, false, width),
            Row::Host { name, rail } => self.new_cells(name, *rail, cursor),
            Row::Session {
                group,
                node,
                session,
                mark,
                has_children,
                collapsed,
                guides,
                ..
            } => {
                let text = self.tree.session(session);
                let asker = text.and_then(model::Session::asker);
                let title = text.map_or_else(|| session.native_id.clone(), model::title_of);
                let guide_width = self.guide_width();
                let runtime_child = self.runtime_child(row);
                let compact_child = runtime_child && crate::settings::sidebar_compact_badge();
                let disclosure = *has_children;
                let guide_text = if compact_child {
                    if disclosure {
                        format!(
                            "  {}",
                            if *collapsed {
                                crate::glyphs::pick("▸ ", "▸ ", "> ")
                            } else {
                                crate::glyphs::pick("▾ ", "▾ ", "v ")
                            }
                        )
                    } else {
                        format!("  {} ", crate::glyphs::pick("│", "│", "|"))
                    }
                } else if runtime_child {
                    " ".to_owned()
                } else {
                    self.session_guide_text(guides, disclosure, *collapsed)
                };
                let badge_provider = model::row_provider(&self.tree, session);
                let badge_flavor = model::runtime_key(&self.tree, session)
                    .map_or_else(|| session.flavor.clone(), |key| key.flavor);
                let terminal = model::is_terminal_row(&self.tree, session);
                let provider = if compact_child || asker.is_some() {
                    String::new()
                } else if runtime_child {
                    " ".repeat(self.badge_cells())
                } else { self.plain_badge(&badge_provider) };
                let separator = if !provider.is_empty() || (asker.is_some() && !guide_text.ends_with(' ')) { " " } else { "" };
                let prefix_w = cells(&guide_text) + cells(&provider) + separator.len();
                let passing = text.filter(|text| *mark != Mark::This || model::is_exited(text)).and_then(passing_glyph);
                let native = if self.nerd_icons && *mark == Mark::This {
                    text.map(|session| session.mark)
                        .filter(|mark| !matches!(mark, Mark::Idle | Mark::Unknown | Mark::This))
                        .unwrap_or(*mark)
                } else { *mark };
                let glyph = passing.map(|glyph| if self.nerd_icons {
                    match glyph { OPENING_GLYPH => "\u{ea7c}", CLOSING_GLYPH => "\u{eacc}", _ => "\u{ead7}" }
                } else { glyph }).unwrap_or_else(|| sidebar_icon(native, self.nerd_icons));
                let siblings = asker.map(|asker| self.agents(asker)).unwrap_or_default();
                let glyph = if native == Mark::Ended && self.settled(session) { " " } else { glyph };
                let blocked = *mark == Mark::Blocked && passing.is_none()
                    && width >= prefix_w + TITLE_MIN + cells(model::BLOCKED_WORDS) + 2 + STATUS_CELLS;
                let number = if glyph != " " || asker.is_some() || !disclosure { 0 }
                    else { self.child_count(group.as_deref(), node.as_deref(), session) };
                let tail = if blocked { format!("{} {glyph}", model::BLOCKED_WORDS) }
                    else if number > 0 { number.to_string() }
                    else { glyph.trim().to_owned() };
                let tail_w = cells(&tail);
                let room = width.saturating_sub(prefix_w + tail_w + usize::from(tail_w > 0));
                let title = if siblings.is_empty() { truncate_cells(&title, room) } else {
                    let names: Vec<String> = siblings.iter().filter_map(|id| self.tree.session(id)).map(model::title_of).collect();
                    model::cut_apart(&title, names.iter().map(String::as_str), room)
                };
                let lead = format!("{guide_text}{provider}{separator}{title}");
                let pad = " ".repeat(width.saturating_sub(cells(&lead) + tail_w));
                let style = if passing.is_some() { mark_style(Mark::Unknown) }
                    else if native == Mark::Working && self.status_animation { Style::WorkingPulse(self.status_step) }
                    else { mark_style(native) };
                let chip = if asker.is_some() { Some(String::new()) }
                else if runtime_child { Some(if cursor { palette::on_selection(&provider, Style::Normal) } else { provider.clone() }) } else {
                    self.chip_colours(&badge_provider).map(|_| self.badge_in(&badge_provider, &badge_flavor, faded, cursor))
                };
                let tail = if tail.is_empty() { tail }
                    else if number > 0 { self.number_text(&tail, &badge_provider, &badge_flavor, faded, cursor) }
                    else if cursor { palette::on_selection(&tail, style) } else { palette::styled(&tail, style) };
                if cursor {
                    return format!("{}{}{}{tail}",
                        palette::on_selection(&guide_text, if disclosure { Style::Dim } else { Style::Border }),
                        chip.unwrap_or_else(|| if terminal {
                            palette::on_selection(&provider, Style::Dim)
                        } else { palette::on_selection(&provider, Style::Metadata) }),
                        palette::styled(&format!("{separator}{title}{pad}"), Style::Selected));
                }
                let marked = self.selected.contains(&row_key(row))
                    || self.structure_sessions.get(session).is_some_and(|anchor| self.structure_marked(anchor));
                if passing.is_some() && !marked {
                    let rails = if compact_child || (!runtime_child && guides.iter().any(|guide| *guide != Guide::Blank)) { cells(&guide_text) } else { 0 };
                    return format!("{}{tail}", quiet_rail_cells(&format!("{lead}{pad}"), rails, quiet, false));
                }
                let live_style = if disclosure { quiet } else { Style::Border };
                let styled_guide = if compact_child {
                    palette::styled(&guide_text, live_style)
                } else if runtime_child {
                    guide_text.clone()
                } else {
                    styled_guides(guides, &guide_text, guide_width, live_style)
                };
                let title_style = if marked {
                    Style::Key
                } else if *mark == Mark::This || (asker.is_some() && native == Mark::Working) {
                    Style::Normal
                } else {
                    tone.map_or(Style::Dim, Tone::title)
                };
                let body = match (chip, marked) {
                    (Some(chip), _) => format!(
                        "{styled_guide}{chip}{}",
                        palette::styled(&format!("{separator}{title}"), title_style)
                    ),
                    (None, _) if terminal => format!("{styled_guide}{}{}",
                        palette::styled(&provider, Style::Dim),
                        palette::styled(&format!("{separator}{title}"), title_style)),
                    (None, _) => format!("{styled_guide}{}{}",
                        palette::styled(&provider, Style::Metadata),
                        palette::styled(&format!("{separator}{title}"), title_style)),
                };
                format!("{body}{pad}{tail}")
            }
        }
    }

    fn runtime_heading_cells(&self, provider: &str, flavor: &str, title: &str, count: usize, collapsed: bool, mark: Mark, tone: Option<Tone>, cursor: bool) -> String {
        let width = self.inner();
        let name = tone.map_or(Style::Key, Tone::name);
        let faded = tone.filter(|tone| !tone.whole());
        let badge = self.badge_in(provider, flavor, faded, cursor);
        let compact = crate::settings::sidebar_compact_badge();
        let lead = if collapsed {
            if compact { crate::glyphs::pick("▸ ", "▸ ", "> ") } else { crate::glyphs::pick("▸", "▸", ">") }
        } else if compact {
            crate::glyphs::pick("▾ ", "▾ ", "v ")
        } else {
            crate::glyphs::pick("▾", "▾", "v")
        };
        let glyph = sidebar_icon(mark, self.nerd_icons);
        let has_glyph = glyph != " ";
        let count_str = (!has_glyph && (count > 1 || collapsed)).then(|| count.to_string()).unwrap_or_default();
        let tail_w = if has_glyph { STATUS_CELLS } else { cells(&count_str) };
        let prefix_w = cells(lead) + self.badge_cells() + 1;
        let room = width.saturating_sub(prefix_w + tail_w + usize::from(tail_w > 0));
        let title = truncate_cells(title, room);
        let pad = " ".repeat(width.saturating_sub(prefix_w + cells(&title) + tail_w));
        let styled = |text: &str, style| if cursor { palette::on_selection(text, style) } else { palette::styled(text, style) };
        let tail = if has_glyph {
            styled(glyph, mark_style(mark))
        } else if !count_str.is_empty() {
            let brand = self.chip_colours(provider).map_or(crate::theme::Colour::Default, |(brand, _)| brand);
            badge_text(provider, flavor, &count_str, brand, faded, cursor)
        } else {
            String::new()
        };
        format!("{}{}{}{}", styled(lead, name.beside()), badge, styled(&format!(" {title}{pad}"), name), tail)
    }

    fn marks(&self) -> bool {
        self.tree.live_view.is_some()
            || !self.tree.references.is_empty()
            || self.tree.sessions.keys()
                .chain(self.tree.ungrouped.iter())
                .chain(self.tree.groups.iter().flat_map(|group| group.nodes.iter().map(|node| &node.session)))
                .any(|id| !is_direct_ox(id))
            || self.offers.iter().any(|offer| !matches!(self.offer_provider(&offer.name), "ox" | "oxv1"))
    }

    fn badge_cells(&self) -> usize {
        if self.tree.live_view.is_some() && !crate::settings::sidebar_compact_badge() {
            model::BADGE_CELLS
        } else if self.marks() {
            model::MARK_CELLS
        } else {
            0
        }
    }

    fn source_count(&self, count: usize) -> String {
        if self.source_loaded { count.to_string() } else { "—".into() }
    }

    fn guide_width(&self) -> usize {
        self.inner().saturating_sub(if self.tree.live_view.is_some() { 1 } else { 0 })
    }

    fn live_keys(&self) -> impl Iterator<Item = &RuntimeKey> {
        self.projected.iter().filter_map(|row| match row {
            Row::LiveRuntime { key, .. } => Some(key),
            _ => None,
        })
    }

    fn session_guides(&self, guides: &[Guide]) -> String {
        let mut text = plain_guides(guides, self.guide_width());
        if self.tree.live_view.is_some() && !crate::settings::sidebar_compact_badge() && text.ends_with(' ') { text.pop(); }
        text
    }

    fn session_guide_text(&self, guides: &[Guide], disclosure: bool, collapsed: bool) -> String {
        if !disclosure {
            return self.session_guides(guides);
        }
        let shown = guides.len().min(max_guides(self.guide_width()));
        let mut text = String::with_capacity(shown * GUIDE_CELLS);
        for (at, guide) in guides.iter().take(shown).enumerate() {
            let token = if at + 1 == shown && *guide == Guide::Live {
                if collapsed { crate::glyphs::pick("▸ ", "▸ ", "> ") } else { crate::glyphs::pick("▾ ", "▾ ", "v ") }
            } else {
                match guide {
                    Guide::Blank => "  ",
                    Guide::Quiet if at == 0 => "  ",
                    Guide::Quiet | Guide::Live => "│ ",
                }
            };
            text.push_str(token);
        }
        if self.tree.live_view.is_some() && !crate::settings::sidebar_compact_badge() && text.ends_with(' ') {
            text.pop();
        }
        text
    }

    fn child_count(&self, group: Option<&str>, node: Option<&str>, session: &SessionId) -> usize {
        let agents = self.agents(session).len();
        if agents > 0 {
            return agents;
        }
        self.tree.groups.iter().filter(|entry| Some(entry.id.as_str()) == group).flat_map(|entry| &entry.nodes)
            .filter(|entry| node.is_some() && entry.parent.as_deref() == node).count()
    }

    fn plain_badge(&self, provider: &str) -> String {
        if !self.marks() {
            return String::new();
        }
        let mark = self.runtimes.mark(provider);
        if self.tree.live_view.is_some() && !crate::settings::sidebar_compact_badge() {
            format!(" {mark} ")
        } else {
            mark
        }
    }

    fn chip_colours(&self, provider: &str) -> Option<(crate::theme::Colour, crate::theme::Colour)> {
        if !self.colour {
            return None;
        }
        self.runtimes.chip(provider).map(|brand| crate::theme::runtime_pair(provider,brand))
            .or_else(|| model::is_terminal(provider).then(|| {let (brand,ink)=model::TERMINAL_MARK_COLORS;
                (crate::theme::Colour::Index(brand),crate::theme::Colour::Index(ink))}))
    }

    fn number_text(&self, number: &str, provider: &str, flavor: &str, faded: Option<Tone>, cursor: bool) -> String {
        if cursor { return palette::styled(number, Style::Selected); }
        if self.tree.live_view.is_none() && matches!(provider, "ox" | "oxv1") {
            return badge_text("oxv1", "oxv1-cli", number, crate::theme::Colour::Default, faded, false);
        }
        self.chip_colours(provider).map_or_else(|| palette::styled(number, Style::Metadata),
            |(brand, _)| badge_text(provider, flavor, number, brand, faded, false))
    }

    fn badge_in(&self, provider: &str, flavor: &str, faded: Option<Tone>, cursor: bool) -> String {
        match (faded, self.chip_colours(provider)) {
            (Some(_), Some((brand, _))) => badge_text(provider, flavor, &self.plain_badge(provider), brand, faded, cursor),
            _ => self.badge(provider, flavor, cursor),
        }
    }

    fn badge(&self, provider: &str, flavor: &str, cursor: bool) -> String {
        if !self.marks() {
            return String::new();
        }
        let mark = self.runtimes.mark(provider);
        if let Some((brand, ink)) = self.chip_colours(provider) {
            return if self.tree.live_view.is_some() && !crate::settings::sidebar_compact_badge() {
                palette::padded_chip_pair(&mark, brand, ink, cursor)
            } else {
                palette::provider_badge_text(provider, flavor, &mark, brand, cursor)
            };
        }
        let text = self.plain_badge(provider);
        let style = if model::is_terminal(provider) { Style::Dim } else { Style::Metadata };
        if cursor { palette::on_selection(&text, style) } else { palette::styled(&text, style) }
    }

    pub(crate) fn session_label(&self, session: &SessionId) -> String {
        let provider = model::row_provider(&self.tree, session);
        let flavor = model::runtime_key(&self.tree, session).map_or_else(|| session.flavor.clone(), |key| key.flavor);
        let title = self.tree.session(session).map_or_else(|| session.native_id.clone(), model::title_of);
        let badge = self.badge(&provider, &flavor, false);
        if badge.is_empty() { title } else { format!("{badge} {title}") }
    }

    fn participant_cells(&self, session: &SessionId, cursor: bool) -> String {
        let width = self.inner();
        let body_width = width - STATUS_CELLS - 1;
        let guide_text = self.session_guides(&[Guide::Blank]);
        let provider = self.plain_badge(&session.provider);
        let room = body_width.saturating_sub(cells(&guide_text) + self.badge_cells() + 1);
        let name = truncate_cells(&session.native_id, room);
        let lead = format!("{guide_text}{provider} {name}");
        let pad = " ".repeat(width.saturating_sub(cells(&lead)));
        let chip = self.chip_colours(&session.provider)
            .map(|_| self.badge(&session.provider, &session.flavor, cursor));
        if cursor {
            return format!("{}{}{}", palette::styled(&guide_text, Style::Selected),
                chip.unwrap_or_else(|| if model::is_terminal(&session.provider) {
                            palette::on_selection(&provider, Style::Dim)
                        } else { palette::styled(&provider, Style::Selected) }),
                palette::styled(&format!(" {name}{pad}"), Style::Selected));
        }
        match chip {
            Some(chip) => format!("{guide_text}{chip} {name}{pad}"),
            None if model::is_terminal(&session.provider) => format!("{guide_text}{} {name}{pad}", palette::styled(&provider, Style::Dim)),
            None => format!("{lead}{pad}"),
        }
    }

    fn offer_provider<'a>(&'a self, key: &'a str) -> &'a str {
        if row_host(key).is_some() {
            "ox"
        } else if let Some(provider) = self.offer_providers.get(key) {
            provider
        } else if self.runtimes.knows(key) {
            key
        } else {
            model::TERMINAL_PROVIDER
        }
    }

    fn source_new_rows(&self) -> Vec<model::Offered> {
        let mut rows: Vec<model::Offered> = self.offers.iter().map(|offer| model::Offered {
            name: offer.name.clone(),
            label: offer.label.clone(),
            bracket: self.offer_brackets.get(&offer.name).cloned(),
        }).collect();
        let offers_ox = |row: &model::Offered| matches!(self.offer_provider(&row.name), "ox" | "oxv1");
        let ox = rows.iter().position(|row| row.bracket.is_some() && offers_ox(row));
        let bracket = match ox {
            Some(at) => rows[at].bracket.clone(),
            None => rows.iter().any(|row| row.bracket.is_some()).then(|| "ai".to_owned()),
        };
        let at = ox.unwrap_or(rows.len());
        let offered = self.tree.workspace_sections && rows.iter().any(offers_ox);
        rows.splice(at..at, self.hosts.iter()
            .filter(|_| !offered)
            .map(|(name, _)| model::Offered {
            name: host_row(name),
            label: name.clone(),
            bracket: bracket.clone(),
        }));
        rows
    }

    fn new_descriptors(&self,rows:&[model::Offered]) -> Vec<Option<crate::terminal_source::OfferPresentation>> {
        rows.iter().map(|row| {
            if let Some(host)=row_host(&row.name) {
                let index=self.hosts.iter().position(|(name,_)|name==host).unwrap_or(0);
                Some(crate::terminal_source::OfferPresentation {key:crate::new_presentation::host_key(host),group:Some("hosts".into()),rank:u16::try_from(index).unwrap_or(u16::MAX)})
            } else {self.offer_presentations.get(&row.name).cloned()}
        }).collect()
    }

    fn new_projection(&self) -> (Vec<model::Offered>,bool) {
        let source=self.source_new_rows();
        let legacy=model::legacy_new_order(&source);
        let source=legacy.iter().map(|&index|source[index].clone()).collect::<Vec<_>>();
        let projection=crate::new_presentation::placements_in_source_order(&self.new_descriptors(&source),&legacy);
        (projection.order.into_iter().map(|index|source[index].clone()).collect(),projection.configured)
    }

    fn new_rows(&self) -> Vec<model::Offered> {self.new_projection().0}

    pub(crate) fn launcher_choices(&self) -> Vec<model::Offered> { self.new_rows() }

    pub(crate) fn launcher_badge(&self, key: &str) -> Option<crate::selector::browser::BrowserBadge> {
        self.marks().then(|| crate::selector::browser::BrowserBadge {
            normal: self.new_badge(key, false),
            selected: self.new_badge(key, true),
        })
    }

    fn new_badge(&self, key: &str, selected: bool) -> String {
        self.badge(self.offer_provider(key), "", selected)
    }

    pub(crate) fn declared_new_host<'a>(&self, key: &'a str) -> Option<&'a str> {
        let name = row_host(key)?;
        self.hosts.iter().any(|(host, _)| host == name).then_some(name)
    }

    pub(crate) fn new_configuration(&self)->(Vec<crate::selector::Item>,String) {
        let source=self.source_new_rows();
        let legacy=model::legacy_new_order(&source);
        let rows=legacy.iter().map(|&index|source[index].clone()).collect::<Vec<_>>();
        let descriptors=self.new_descriptors(&rows);
        crate::new_presentation::configuration_in_source_order(&rows.into_iter().zip(descriptors).map(|(row,descriptor)|(row.label,descriptor)).collect::<Vec<_>>(),&legacy)
    }

    fn short_new(&self) -> Vec<String> {
        let names: Vec<String> = self.new_rows().into_iter().map(|row| row.name).collect();
        let row_of = |provider: &str| -> Option<&String> {
            let ox = |provider: &str| matches!(provider, "ox" | "oxv1");
            names.iter().find(|name| {
                let offered = self.offer_provider(name);
                offered == provider || (ox(offered) && ox(provider))
            })
        };
        let mut priorities=Vec::new();
        let mut keep=|name:&String| {if let Some(index)=names.iter().position(|candidate|candidate==name) {priorities.push(index);}};
        if let Some(first)=self.offers.first().map(|offer|&offer.name).or_else(||names.first()) {keep(first);}
        let hidden: BTreeSet<&SessionId> = self.tree.hidden_terminals.iter().collect();
        for id in self.tree.ungrouped.iter().filter(|id| !hidden.contains(id)) {
            if let Some(name) = model::runtime_key(&self.tree, id).and_then(|key| row_of(&key.provider)) {
                keep(name);
            }
        }
        for name in &self.offer_short {
            keep(name);
        }
        let kept = lib_presentation::navigation::compact_in_list_order(&(0..names.len()).collect::<Vec<_>>(),&priorities,SHORT_NEW,crate::theme::compact_policy());
        kept.into_iter().map(|index|names[index].clone()).collect()
    }

    fn app_cells(&self, app: &crate::terminal_source::TerminalApp, cursor: bool) -> String {
        let width = self.inner();
        let active = app.session.as_ref().is_some_and(|session| self.bound.as_ref() == Some(session));
        let lead = if active { "> " } else { "  " };
        let status = format!(" · {}", app.state.word());
        let label = truncate_cells(&app.label, width.saturating_sub(cells(lead) + cells(&status)));
        let text = truncate_cells(&format!("{lead}{label}{status}"), width);
        let line = format!("{text}{}", " ".repeat(width.saturating_sub(cells(&text))));
        palette::styled(&line, if cursor { Style::Selected } else { Style::Normal })
    }

    fn new_cells(&self, key: &str, rail: Rail, cursor: bool) -> String {
        let mut lead = self.session_guides(&[Guide::Blank]);
        let glyph = match rail {
            Rail::Loose => None,
            Rail::Inside => Some("│"),
            Rail::Last => Some("╰"),
        };
        if let Some(glyph) = glyph.filter(|_| !lead.is_empty()) {
            lead.replace_range(..1, glyph);
        }
        let gap = if self.marks() { " " } else { "" };
        let label = truncate_cells(self.new_label(key), self.inner().saturating_sub(STATUS_CELLS + 1 + cells(&lead) + self.badge_cells() + gap.len()));
        let tail = format!("{gap}{label}");
        let unavailable = self.offer_unavailable.contains_key(key);
        let status = if unavailable { STATUS_CELLS } else { 0 };
        let pad = " ".repeat(self.inner().saturating_sub(cells(&lead) + self.badge_cells() + cells(&tail) + status));
        let mark = self.new_badge(key, cursor);
        let offline = if unavailable {
            let glyph = crate::activity::native_icon(Mark::Gone, self.nerd_icons);
            if cursor { palette::on_selection(glyph, mark_style(Mark::Gone)) } else { palette::styled(glyph, mark_style(Mark::Gone)) }
        } else {
            String::new()
        };
        if cursor {
            let lead = if glyph.is_some() { palette::on_selection(&lead, Style::Border) } else { palette::styled(&lead, Style::Selected) };
            return format!("{lead}{mark}{}{offline}", palette::styled(&format!("{tail}{pad}"), Style::Selected));
        }
        let lead = if glyph.is_some() { palette::styled(&lead, Style::Border) } else { lead };
        format!("{lead}{mark}{tail}{pad}{offline}")
    }

    fn write(&mut self, sides: &mut Sides) {
        self.merge_due = true;
        self.paint(sides);
    }

    fn has_keys(&self) -> bool {
        self.focused || self.arrows
    }

    pub(crate) fn set_arrows(&mut self, sides: &mut Sides, arrows: bool) {
        if self.arrows != arrows {
            self.arrows = arrows;
            self.paint(sides);
        }
    }

    pub(crate) fn keeps_keyboard(&self) -> bool {
        self.query.is_some() || !self.selected.is_empty() || self.list.cursor.is_some()
    }

    pub(crate) fn cursor_on_screen(&self) -> bool {
        self.cursor_row().and_then(Row::session).is_some_and(|session| self.this().as_ref() == Some(session))
    }

    pub(crate) fn cursor_starts(&self) -> bool {
        matches!(self.cursor_row(), Some(Row::Host { .. } | Row::App(_)))
    }

    pub(crate) fn rest_request(&mut self, transcript: &mut Transcript, owned: &dyn Fn(&SessionId) -> bool) -> Option<Request> {
        let session = self.cursor_row().and_then(Row::session)?;
        if self.cursor_on_screen() || self.tree.session(session).is_some_and(|session| session.asker().is_some()) { return None; }
        self.open_owned(transcript, owned).filter(|request| matches!(request, Request::Attach(_) | Request::Continue(_)))
    }

    pub(crate) fn paint_focus(&mut self, sides: &mut Sides) {
        if self.focused != (sides.focused() == Some(self.slice)) {
            self.paint(sides);
        }
    }

    fn paint(&mut self, sides: &mut Sides) {
        if self.folded {
            return;
        }
        self.focused = sides.focused() == Some(self.slice);
        let style = style_mark();
        let rows = self.rows();
        for (slot, row) in sides.slice_slots(self.slice).iter_mut().zip(&rows) {
            slot.set(row);
        }
        self.written = rows;
        self.written_style = Some(style);
    }

    pub(crate) fn event_with(
        &mut self,
        sides: &mut Sides,
        transcript: &mut Transcript,
        event: ZoneEvent,
        owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        let before = self.cursor_row().map(row_key);
        let selects_row = matches!(&event, ZoneEvent::Click(_) | ZoneEvent::Mark { .. } | ZoneEvent::Context(_));
        let request = match event {
            ZoneEvent::Click(hit) | ZoneEvent::Context(hit) if hit.row < self.list_top() => Some(Request::Arrange),
            ZoneEvent::Click(hit) if self.list_at(hit.row).is_some() => {
                self.list.cursor = self.list_at(hit.row);
                self.list_open(transcript)
            }
            ZoneEvent::Context(hit) if self.list_at(hit.row).is_some() => {
                self.list.cursor = self.list_at(hit.row);
                self.announce(transcript);
                self.list.cursor.map(|at| self.list_menu(at))
            }
            ZoneEvent::Click(hit) => {
                self.cursor = self.row_at(hit.row)?;
                self.list.cursor = None;
                self.click(transcript, hit.col, owned)
            }
            ZoneEvent::Mark { hit, range } => {
                self.cursor = self.row_at(hit.row)?;
                self.list.cursor = None;
                self.show_cursor();
                self.mark_cursor(transcript, range);
                None
            }
            ZoneEvent::Context(hit) => {
                self.cursor = self.row_at(hit.row)?;
                self.list.cursor = None;
                self.show_cursor();
                self.announce(transcript);
                if let Some((anchor, _)) = self.structure_at(self.cursor) {
                    return Some(Request::Structure { anchor, act: StructureAct::Menu });
                }
                Some(self.cursor_menu())
            }
            ZoneEvent::Scroll { delta, .. } => {
                self.scroll_rows(i64::from(delta));
                None
            }
            ZoneEvent::Key { key, .. } => {
                let map = if self.query.is_some() {
                    sidebar_key_in_query(key)
                } else {
                    sidebar_key(key)
                };
                match map {
                    Some(action) => self.key(transcript, action, owned),
                    None => return None,
                }
            }
        };
        if self.cursor_row().map(row_key) != before {
            self.follow = None;
            self.initial_selection_chosen = true;
        } else if selects_row {
            self.initial_selection_chosen = true;
        }
        self.write(sides);
        request
    }

    fn row_at(&self, slice_row: usize) -> Option<usize> {
        slice_row
            .checked_sub(self.tree_top())
            .filter(|offset| *offset < self.tree_shown())
            .map(|index| index + self.scroll)
            .filter(|index| self.projected.get(*index).is_some_and(|row| !row.is_inert()))
    }

    fn list_at(&self, slice_row: usize) -> Option<usize> {
        let split = self.list.split();
        let foot = self.tree_top() + self.tree_shown();
        let at = if slice_row >= foot { slice_row - foot + split } else { slice_row.checked_sub(self.list_top()).filter(|at| *at < split)? };
        (at < self.list.rows.len()).then_some(at)
    }

    fn cursor_menu(&self) -> Request {
        match self.cursor_row() {
            Some(Row::Workspace { id, .. }) => self.list.workspace_choice(id)
                .map_or(Request::Menu, |choice| Request::WorkspaceMenu { choice: choice.id.clone() }),
            Some(Row::Bundle { id, .. }) => Request::TagMenu { tag: id.clone() },
            Some(Row::Place { place, .. }) => self.place_menu(&place.id),
            _ if self.cursor_target().is_some() => Request::RowMenu,
            _ => Request::Menu,
        }
    }

    fn place_menu(&self, id: &str) -> Request {
        if self.list.choice(id).is_some_and(|choice| choice.kind == crate::workspace_source::ChoiceKind::Expand) {
            return Request::MachineMenu { choice: id.to_owned() };
        }
        Request::WorkspaceMenu { choice: id.to_owned() }
    }

    pub(crate) fn cursor_workspace(&self) -> Option<String> {
        let session = match self.cursor_row() {
            Some(Row::Workspace { id, .. }) => return Some(id.clone()),
            Some(row) => row.session().cloned(),
            None => None,
        };
        session.or_else(|| self.this()).and_then(|id| self.tree.session(&id)?.workspace.clone())
    }

    fn click(
        &mut self,
        transcript: &mut Transcript,
        col: usize,
        owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        if !self.selected.is_empty() && self.cursor_row().and_then(Row::session).is_some() {
            self.mark_cursor(transcript, false);
            return None;
        }
        if self.tree.workspace_sections && matches!(self.cursor_row(), Some(Row::Hosts { .. })) {
            return Some(Request::OpenNew);
        }
        let col = col.checked_sub(self.left_cells());
        let fold = match self.cursor_row() {
            Some(Row::Workspace { tabs: 0, .. }) => false,
            Some(Row::Agents { .. }) => true,
            Some(row) if row.is_heading() => true,
            Some(Row::Session { has_children: true, guides, .. }) => col.is_some_and(|col| {
                disclosure_hit(guides, col, self.guide_width())
            }),
            _ => false,
        };
        if fold {
            self.toggle_fold_at_cursor();
            self.announce(transcript);
            return None;
        }
        if let Some((anchor, _)) = self.structure_at(self.cursor) {
            let act = match self.cursor_row() {
                Some(Row::Structure { depth, leaf: false, collapsed, .. })
                    if col.is_some_and(|col| disclosure_hit(&vec![Guide::Live; depth + 1], col, self.guide_width())) =>
                    StructureAct::Fold(!collapsed),
                _ => StructureAct::Open,
            };
            return Some(Request::Structure { anchor, act });
        }
        self.announce(transcript);
        self.open_owned(transcript, owned)
    }

    fn open_owned(
        &mut self,
        transcript: &mut Transcript,
        owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        if let Some(session) = self.cursor_row().and_then(Row::participant) {
            return Some(Request::Stored(session.clone()));
        }
        let session = self.cursor_row().and_then(Row::session)
            .map(|id| if owned(id) { id.clone() } else { self.conversation_for(id) });
        if self.local_roots && session.as_ref().is_some_and(|id| is_direct_ox(id) && !owned(id)) {
            return self.open_cursor(transcript);
        }
        if let Some(session) = session.as_ref().filter(|id| owned(id)) {
            return Some(Request::Bind(session.clone()));
        }
        if self.tree.revalidating {
            if let Some(session) = session
                .filter(|id| self.tree.stable_rows.iter().any(|(row, _)| row == id)) {
                return Some(Request::Bind(session));
            }
        }
        self.open_cursor(transcript)
    }

    fn conversation_for(&self, id: &SessionId) -> SessionId {
        if id.provider == "ox" && self.is_agent(id) {
            return model::conversation_of(&self.tree, id);
        }
        self.tree.session(id).filter(|_| id.flavor == "oxv1-task").and_then(|task| task.parent.clone()).unwrap_or_else(|| id.clone())
    }

    pub(crate) fn request_open(
        &mut self, session: &SessionId, sides: &mut Sides,
        transcript: &mut Transcript, owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        let rows = self.every_row();
        let target = rows.iter().find_map(|row| match row {
            Row::Session { group, node, session: id, .. } if id == session =>
                Some(Target::Session { group: group.clone(), node: node.clone(), session: id.clone() }),
            _ => None,
        }).or_else(|| self.under_another(session).then(|| Target::Session { group: None, node: None, session: session.clone() }))
        .or_else(|| rows.iter().find_map(|row| match row {
            Row::Participant { reference, session: id, .. } if id == session =>
                Some(Target::Participant { reference: reference.clone(), session: id.clone() }),
            _ => None,
        }));
        let Some(target) = target else { transcript.show_warning(NO_ATTACHMENT); return None; };
        if self.filtering() {
            self.query = None;
            self.reproject();
        }
        if !self.cursor_to_target(&target, sides) {
            transcript.show_warning(NO_ATTACHMENT); return None;
        }
        if self.cursor_row().and_then(Row::participant).is_none()
            && !(self.local_roots && is_direct_ox(session) && !owned(session))
        {
            if let Some(row) = self.tree.session(session) {
                if row.stored { return Some(Request::Stored(session.clone())); }
                let said = if model::is_opening(row) { Some(STILL_OPENING) }
                    else if model::is_closing(row) { Some(STILL_CLOSING) }
                    else if model::is_exited(row) { Some(PROGRAM_ENDED) }
                    else { None };
                if let Some(said) = said {
                    transcript.show_status(&format!("{} · {said}", model::title_of(row)));
                    return None;
                }
            }
        }
        self.open_owned(transcript, owned)
    }

    fn new_label<'a>(&'a self, name: &'a str) -> &'a str {
        if let Some(host) = row_host(name) {
            return host;
        }
        self.offers
            .iter()
            .find(|offer| offer.name == name)
            .map_or(name, |offer| offer.label.as_str())
    }

    #[allow(clippy::too_many_lines)]
    fn key(
        &mut self,
        transcript: &mut Transcript,
        action: SidebarKey,
        owned: &dyn Fn(&SessionId) -> bool,
    ) -> Option<Request> {
        if matches!(action, SidebarKey::Up | SidebarKey::Down | SidebarKey::Home | SidebarKey::End
            | SidebarKey::Left | SidebarKey::Right | SidebarKey::Open | SidebarKey::Select | SidebarKey::Menu) {
            self.initial_selection_chosen = true;
        }
        if self.list.cursor.is_some() {
            if let Some(answer) = self.list_key(transcript, &action) {
                return answer;
            }
        }
        if let Some(request) = self.structure_key(&action) {
            return Some(request);
        }
        match action {
            SidebarKey::Up => {
                let at = self.cursor;
                self.step_row(-1);
                if self.cursor == at && self.query.is_none() { self.list.cursor = self.list.split().checked_sub(1); }
                self.announce(transcript);
            }
            SidebarKey::Down => {
                let at = self.cursor;
                self.step_row(1);
                let below = self.list.split();
                if self.cursor == at && self.query.is_none() { self.list.cursor = (below < self.list.rows.len()).then_some(below); }
                self.announce(transcript);
            }
            SidebarKey::Home => {
                self.cursor = self.off_gap(0, true);
                self.show_cursor();
                self.announce(transcript);
            }
            SidebarKey::End => {
                self.cursor = self.off_gap(self.projected.len().saturating_sub(1), false);
                self.show_cursor();
                self.announce(transcript);
            }
            SidebarKey::PageUp | SidebarKey::PageDown => {
                let page = i64::try_from(self.tree_rows().saturating_sub(1)).unwrap_or(1).max(1);
                self.move_cursor(if action == SidebarKey::PageUp { -page } else { page });
                self.announce(transcript);
            }
            SidebarKey::Left => self.close_or_parent(transcript),
            SidebarKey::Right => self.open_or_child(transcript),
            SidebarKey::Outdent | SidebarKey::Indent | SidebarKey::MoveUp | SidebarKey::MoveDown if self.arranged.is_some() => {}
            SidebarKey::Outdent => return self.node_edit(transcript, NodeAction::Outdent),
            SidebarKey::Indent => return self.node_edit(transcript, NodeAction::Indent),
            SidebarKey::MoveUp => return self.move_edit(transcript, true, owned),
            SidebarKey::MoveDown => return self.move_edit(transcript, false, owned),
            SidebarKey::Open => return self.open_owned(transcript, owned),
            SidebarKey::Select => self.mark_cursor(transcript, false),
            SidebarKey::Search => {
                self.query = Some(String::new());
                self.reproject();
                transcript.show_status(QUERY_HINT);
            }
            SidebarKey::Type(ch) => {
                if let Some(query) = self.query.as_mut() {
                    query.push(ch);
                }
                self.reproject();
                self.announce(transcript);
            }
            SidebarKey::Erase => {
                if let Some(query) = self.query.as_mut() {
                    query.pop();
                }
                self.reproject();
            }
            SidebarKey::Cancel => {
                self.query = None;
                self.reproject();
                self.announce(transcript);
            }
            SidebarKey::Watch => return self.cursor_root().map(|root| Request::Watch(root.socket.clone())),
            SidebarKey::Stop => return match self.cursor_row() {
                Some(Row::App(app)) => Some(Request::AppClose(app.id.clone())),
                _ => self.cursor_root().map(|_| Request::Stop),
            },
            SidebarKey::New => return Some(Request::New),
            SidebarKey::NewHere => {
                return match self.cursor_target() {
                    Some(Target::Session { session, .. }) if owned(&session) => Some(Request::CreateHere(session)),
                    _ => { transcript.show_status("New terminal here needs an owned session row"); None }
                };
            }
            SidebarKey::Menu => return Some(self.cursor_menu()),
            SidebarKey::Fold => return Some(Request::Fold),
            SidebarKey::Retry => return self.retryable().then_some(Request::Retry),
            SidebarKey::Group => return (!self.selected.is_empty()).then_some(Request::GroupSelection),
            SidebarKey::View => return self.list.catalog.is_some().then_some(Request::SourcesView),
        }
        None
    }

    fn list_key(&mut self, transcript: &mut Transcript, action: &SidebarKey) -> Option<Option<Request>> {
        let at = self.list.cursor?;
        let split = self.list.split();
        let request = match action {
            SidebarKey::Up if at == split && !self.projected.is_empty() => { self.into_tree(false); None }
            SidebarKey::Up => { self.list.cursor = Some(at.saturating_sub(1)); None }
            SidebarKey::Down => { self.list_down(at); None }
            SidebarKey::Home => { self.list.cursor = Some(0); None }
            SidebarKey::End | SidebarKey::Search => { self.list.cursor = None; return None; }
            SidebarKey::New | SidebarKey::Fold | SidebarKey::Retry => return None,
            SidebarKey::Left => {
                match self.list.rows.get(at) {
                    Some(ListRow::Hosts { open: true, .. }) => self.fold_hosts(false),
                    Some(ListRow::Place { depth: 1.., .. }) => self.list.cursor = self.list.rows[..at].iter()
                        .rposition(|row| matches!(row, ListRow::Hosts { .. } | ListRow::Place { depth: 0, .. })),
                    _ => {}
                }
                None
            }
            SidebarKey::Right => match self.list.rows.get(at) {
                Some(ListRow::Place { open: true, .. } | ListRow::Place { current: true, .. } | ListRow::Hosts { open: true, .. }) => { self.list_down(at); None }
                Some(ListRow::Place { depth: 0, .. } | ListRow::Hosts { .. }) => return Some(self.list_open(transcript)),
                _ => None,
            },
            SidebarKey::Open => return Some(self.list_open(transcript)),
            SidebarKey::Menu => Some(self.list_menu(at)),
            SidebarKey::View => Some(Request::SourcesView),
            SidebarKey::MoveUp | SidebarKey::MoveDown => match self.list.rows.get(at) {
                Some(ListRow::Place { id, machine: true, .. }) => Some(Request::MoveMachine { choice: id.clone(), up: *action == SidebarKey::MoveUp }),
                _ => None,
            },
            _ => return Some(None),
        };
        self.announce(transcript);
        Some(request)
    }

    fn into_tree(&mut self, first: bool) {
        self.list.cursor = None;
        self.cursor = if first { self.off_gap(0, true) } else { self.off_gap(self.projected.len() - 1, false) };
        self.show_cursor();
    }

    fn list_down(&mut self, at: usize) {
        if at + 1 == self.list.split() && !self.projected.is_empty() { self.into_tree(true); }
        else { self.list.cursor = Some((at + 1).min(self.list.rows.len() - 1)); }
    }

    fn list_open(&mut self, transcript: &mut Transcript) -> Option<Request> {
        let row = self.list.rows.get(self.list.cursor?)?.clone();
        let switching = self.list.pending.is_some();
        let request = match row {
            ListRow::Hosts { open, .. } => { self.fold_hosts(!open); None }
            ListRow::More(_) => Some(Request::Machines),
            ListRow::Place { pending: true, .. } => None,
            ListRow::Place { open, current, .. } if switching && (open || current) => Some(Request::CancelSource),
            ListRow::Place { current: true, .. } => None,
            ListRow::Place { id, label, .. } => self.open_place(&id, &label, self.list.machine_id(&id).unwrap_or(&id)),
        };
        self.announce(transcript);
        request
    }

    fn open_place(&self, id: &str, label: &str, machine: &str) -> Option<Request> {
        let catalog = self.list.catalog.as_ref()?;
        let listed = self.list.choice(id);
        let whole_machine = listed.is_some_and(|choice| choice.kind == crate::workspace_source::ChoiceKind::Expand);
        Some(match if whole_machine { super::sources::main_host(catalog, id) } else { listed } {
            Some(choice) if !choice.cached => Request::Source { revision: catalog.revision, choice: choice.id.clone() },
            Some(choice) => Request::OpenLastKnown { choice: choice.id.clone(), label: choice.label.clone(), machine: machine.to_owned(), whole_machine },
            None => Request::OpenLastKnown { choice: id.to_owned(), label: label.to_owned(), machine: machine.to_owned(), whole_machine },
        })
    }

    fn fold_hosts(&mut self, open: bool) {
        self.list.fold_hosts(open);
        self.list.relist(self.height);
        self.show_cursor();
    }

    fn fold_bundle(&mut self, id: &str, fold: bool) {
        use super::sources::{tag_fold, tag_opened};
        let (closed, opened) = (tag_fold(id), tag_opened(id));
        if fold {
            self.list.folded.remove(&opened);
            self.list.folded.insert(closed);
        } else {
            self.list.folded.remove(&closed);
            self.list.folded.insert(opened);
        }
    }

    pub(crate) fn fold_other_tags(&mut self, sides: &mut Sides, id: &str) {
        let others: Vec<String> = self.arranged.iter().flat_map(|arranged| arranged.bundles.iter().chain([&arranged.rest]))
            .map(|bundle| bundle.id.clone()).filter(|other| other != id).collect();
        for other in &others { self.fold_bundle(other, true); }
        self.fold_bundle(id, false);
        self.reproject();
        self.write(sides);
    }

    pub(crate) fn is_arranged(&self) -> bool { self.arranged.is_some() }

    pub(crate) fn cursor_to_workspace(&mut self, sides: &mut Sides, workspace: &str) {
        self.heading = Some(workspace.to_owned());
        self.reproject();
        self.write(sides);
    }

    fn list_menu(&self, at: usize) -> Request {
        match self.list.rows.get(at) {
            Some(ListRow::Place { id, .. }) => self.place_menu(id),
            _ => Request::Machines,
        }
    }

    fn list_announcement(&self, row: &ListRow) -> String {
        let sep = crate::glyphs::separator();
        match row {
            ListRow::Hosts { count, open } => format!("Other hosts{sep}{count}{sep}{}", if *open { "← folds" } else { "→ unfolds" }),
            ListRow::More(hidden) => format!("{hidden} more machines{sep}⏎ lists them"),
            ListRow::Place { label, pending: true, .. } => format!("{label}{sep}Connecting…{sep}Esc cancels"),
            ListRow::Place { id, label, current, offline, .. } => {
                let tags = self.list.tags_of(id);
                format!("{label}{sep}{}{}", if *current { format!("On screen{sep}m menu") } else if *offline { "Offline".to_owned() } else { "⏎ opens it".to_owned() },
                    if tags.is_empty() { String::new() } else { format!("{sep}in {}", tags.join(", ")) })
            }
        }
    }

    fn rearrange(&mut self, sides: &mut Sides) {
        self.list.relist(self.height);
        if self.arranged.is_some() || self.list.headings().is_some() { self.reproject(); } else { self.show_cursor(); }
        self.write(sides);
    }

    pub(crate) fn set_machines_view(&mut self, sides: &mut Sides, view: super::sources::View) {
        if self.list.view == view {
            return;
        }
        self.list.view = view;
        self.rearrange(sides);
    }

    pub(crate) fn set_sources(&mut self, sides: &mut Sides, catalog: Option<crate::workspace_source::Catalog>, pending: Option<String>) {
        if self.list.catalog == catalog && self.list.pending == pending {
            return;
        }
        let before = self.cursor_announcement();
        (self.list.catalog, self.list.pending) = (catalog, pending);
        self.rearrange(sides);
        self.remember_announcement(before);
    }

    pub(crate) fn set_tags(&mut self, sides: &mut Sides, tags: Option<crate::workspace_source::TagCatalog>) {
        if self.list.tags == tags {
            return;
        }
        let before = self.cursor_announcement();
        self.list.tags = tags;
        self.rearrange(sides);
        self.remember_announcement(before);
    }

    pub(crate) fn set_projects(&mut self, sides: &mut Sides, projects: Option<crate::workspace_source::TagCatalog>) {
        if self.list.projects == projects {
            return;
        }
        let before = self.cursor_announcement();
        self.list.projects = projects;
        self.rearrange(sides);
        self.remember_announcement(before);
    }

    pub(crate) fn machine_folds(&self) -> BTreeSet<String> {
        self.list.folded.clone()
    }

    pub(crate) fn set_machine_folds(&mut self, folded: BTreeSet<String>) {
        self.list.folded = folded;
        self.list.relist(self.height);
        self.reproject();
    }

    pub(crate) fn cursor_to_source(&mut self, sides: &mut Sides, transcript: &mut Transcript) -> bool {
        let Some(at) = self.list.current() else { return false; };
        self.list.cursor = Some(at);
        self.initial_selection_chosen = true;
        self.announce(transcript);
        self.write(sides);
        true
    }

    fn close_or_parent(&mut self, transcript: &mut Transcript) {
        let asker = match self.cursor_row() {
            Some(Row::Agents { conversation, .. }) => Some(conversation.clone()),
            Some(Row::Session { session, .. }) => self.tree.session(session).and_then(|session| session.parent.clone()),
            _ => None,
        };
        match self.cursor_row() {
            Some(
                Row::Heading {
                    collapsed: false, ..
                }
                | Row::Terminals {
                    collapsed: false, ..
                }
                | Row::Hosts {
                    collapsed: false, ..
                }
                | Row::References { collapsed: false, .. }
                | Row::LiveRuntime { collapsed: false, .. }
                | Row::Reference { collapsed: false, .. }
                | Row::Workspace { collapsed: false, tabs: 1.., .. }
                | Row::Bundle { collapsed: false, .. }
                | Row::Agents { collapsed: false, .. }
                | Row::Session {
                    collapsed: false,
                    has_children: true,
                    ..
                },
            ) => {
                self.toggle_fold_at_cursor();
            }
            Some(_) if asker.is_some() => {
                self.cursor = self.projected[..self.cursor].iter()
                    .rposition(|row| match row {
                        Row::Session { session, .. } => Some(session) == asker.as_ref(),
                        Row::Agents { conversation, earlier: false, .. } => Some(conversation) == asker.as_ref(),
                        _ => false,
                    })
                    .unwrap_or(self.cursor);
                self.show_cursor();
            }
            Some(Row::Bundle { depth: 1.., .. }) => {
                self.cursor = self.projected[..self.cursor].iter()
                    .rposition(|row| matches!(row, Row::Bundle { depth: 0, .. }))
                    .unwrap_or(self.cursor);
                self.show_cursor();
            }
            Some(Row::LiveRuntime { .. }) => {
                self.cursor = self.projected[..self.cursor].iter()
                    .rposition(|row| matches!(row, Row::Heading { group: None, .. }))
                    .unwrap_or(self.cursor);
                self.show_cursor();
            }
            Some(Row::Session { depth, .. }) if *depth > 0 => {
                let depth = *depth;
                let group = self.cursor_row().map(|row| row.group_id().to_owned());
                self.cursor = self.projected[..self.cursor]
                    .iter()
                    .rposition(|row| match row {
                        Row::Session {
                            depth: other,
                            group: at,
                            ..
                        } => {
                            *other < depth && Some(at.as_deref().unwrap_or("")) == group.as_deref()
                        }
                        Row::Heading { .. }
                        | Row::LiveSection { .. }
                        | Row::LiveRuntime { .. }
                        | Row::Memo { .. }
                        | Row::NodeMemo { .. }
                        | Row::NodeGap { .. }
                        | Row::Agents { .. }
                        | Row::Terminals { .. }
                        | Row::Hosts { .. }
                        | Row::Host { .. }
                        | Row::Bracket { .. }
                        | Row::App(_)
                        | Row::References { .. }
                        | Row::Reference { .. }
                        | Row::Structure { .. }
                        | Row::Participant { .. }
                        | Row::Workspace { .. }
                        | Row::Bundle { .. }
                        | Row::Where { .. }
                        | Row::Place { .. }
                        | Row::Gap => false,
                    })
                    .unwrap_or(self.cursor);
                self.show_cursor();
            }
            Some(Row::Session { .. } | Row::Host { .. } | Row::Participant { .. } | Row::Memo { .. } | Row::NodeMemo { .. } | Row::Place { .. }) => {
                self.cursor = self.projected[..self.cursor]
                    .iter()
                    .rposition(Row::is_heading)
                    .unwrap_or(self.cursor);
                self.show_cursor();
            }
            _ => {}
        }
        self.announce(transcript);
    }

    fn open_or_child(&mut self, transcript: &mut Transcript) {
        match self.cursor_row() {
            Some(
                Row::Heading {
                    collapsed: true, ..
                }
                | Row::Terminals {
                    collapsed: true, ..
                }
                | Row::Hosts {
                    collapsed: true, ..
                }
                | Row::References { collapsed: true, .. }
                | Row::LiveRuntime { collapsed: true, .. }
                | Row::Reference { collapsed: true, .. }
                | Row::Workspace { collapsed: true, tabs: 1.., .. }
                | Row::Bundle { collapsed: true, .. }
                | Row::Agents { collapsed: true, .. }
                | Row::Session {
                    collapsed: true,
                    has_children: true,
                    ..
                },
            ) => {
                self.toggle_fold_at_cursor();
            }
            Some(_) => {
                if let Some(next) = (self.cursor + 1..self.projected.len()).find(|at| !self.projected[*at].is_inert() && !self.projected[*at].is_memo()) {
                    self.cursor = next;
                    self.show_cursor();
                }
            }
            None => {}
        }
        self.announce(transcript);
    }

    fn toggle_fold_at_cursor(&mut self) {
        self.follow = None;
        match self.cursor_row() {
            Some(Row::LiveRuntime { key, .. }) => {
                let runtime = key.clone();
                let folded = !self.collapsed.runtimes.remove(&runtime);
                if folded { self.collapsed.runtimes.insert(runtime.clone()); }
                self.window_edits.push(WindowEdit::Live(LiveEdit::Fold { runtime, folded }));
            }
            Some(Row::Heading { group, .. }) => {
                let group = group.clone();
                let id = group
                    .clone()
                    .unwrap_or_else(|| model::UNGROUPED_ID.to_owned());
                let folded = self.collapsed.toggle_group(&id);
                if group.is_some() {
                    self.window_edits.push(WindowEdit::Fold { group: id, node: None, folded });
                }
            }
            Some(Row::Session {
                group: Some(group),
                node: Some(node),
                session,
                ..
            }) => {
                let (group, node, session) = (group.clone(), node.clone(), session.clone());
                let branches = self.arranged.is_none() && self.tree.groups.iter().any(|found| found.id == group
                    && found.nodes.iter().any(|child| child.parent.as_deref() == Some(node.as_str())));
                if !branches && self.children.contains_key(&session) {
                    self.toggle_agents(&session, false);
                } else {
                    let folded = self.collapsed.toggle_node(&group, &node);
                    self.window_edits.push(WindowEdit::Fold { group, node: Some(node), folded });
                }
            }
            Some(Row::Session { group: None, node: None, session, has_children: true, .. }) => {
                let session = session.clone();
                self.toggle_agents(&session, false);
            }
            Some(Row::Agents { conversation, earlier, .. }) => {
                let (conversation, earlier) = (conversation.clone(), *earlier);
                self.toggle_agents(&conversation, earlier);
            }
            Some(Row::Terminals { .. }) => {
                self.collapsed.toggle_group(model::TERMINALS_ID);
            }
            Some(Row::Hosts { .. }) => {
                self.collapsed.toggle_group(model::NEW_ID);
            }
            Some(Row::References { .. }) => {
                self.collapsed.toggle_group(model::REFERENCES_ID);
            }
            Some(Row::Reference { id, .. }) => {
                let id = id.clone();
                let folded = self.collapsed.toggle_reference(&id);
                self.window_edits.push(WindowEdit::FoldReference { id, folded });
            }
            Some(Row::Workspace { id, tabs: 1.., .. }) => {
                let fold = model::workspace_fold(id);
                self.collapsed.toggle_group(&fold);
            }
            Some(Row::Bundle { id, collapsed, .. }) => {
                let (id, fold) = (id.clone(), !*collapsed);
                self.fold_bundle(&id, fold);
            }
            _ => return,
        }
        self.reproject();
    }

    fn mark_cursor(&mut self, transcript: &mut Transcript, range: bool) {
        let Some(key) = self
            .cursor_row()
            .filter(|row| row.session().is_some())
            .map(row_key)
        else {
            return;
        };
        let anchor = self
            .mark_anchor
            .as_ref()
            .and_then(|anchor| self.projected.iter().position(|row| &row_key(row) == anchor));
        if let Some(from) = anchor.filter(|_| range) {
            let (low, high) = (from.min(self.cursor), from.max(self.cursor));
            for row in &self.projected[low..=high] {
                if row.session().is_some_and(|session| !self.is_agent(session)) {
                    self.selected.insert(row_key(row));
                }
            }
        } else {
            if !self.selected.remove(&key) {
                self.selected.insert(key.clone());
            }
            self.mark_anchor = Some(key);
        }
        self.announce(transcript);
    }

    pub(crate) fn marked_sessions(&self) -> Vec<SessionId> {
        let mut sessions: Vec<SessionId> = Vec::new();
        let shown = self
            .projected
            .iter()
            .map(row_key)
            .filter(|key| self.selected.contains(key));
        let hidden = self.selected.iter().filter(|key| !self.projected.iter().any(|row| &row_key(row) == *key)).cloned();
        for key in shown.chain(hidden) {
            if let RowKey::Placement(_, _, session) = key {
                if !sessions.contains(&session) {
                    sessions.push(session);
                }
            }
        }
        sessions
    }

    pub(crate) fn has_marks(&self) -> bool {
        !self.selected.is_empty()
    }

    pub(crate) fn clear_marks(&mut self, sides: &mut Sides) {
        self.selected.clear();
        self.mark_anchor = None;
        self.write(sides);
    }

    fn move_edit(&mut self, transcript: &mut Transcript, up: bool, owned: &dyn Fn(&SessionId) -> bool) -> Option<Request> {
        if let Some(view) = &self.tree.live_view {
            let ids: Vec<(&SessionId, RuntimeKey)> = self.tree.ungrouped.iter()
                .filter(|id| !self.tree.hidden_terminals.contains(id))
                .filter_map(|id| model::runtime_key(&self.tree, id).map(|key| (id, key))).collect();
            let edit = match self.cursor_row() {
                Some(Row::LiveRuntime { key, .. }) => {
                    let mut order = view.runtimes(&ids);
                    let at = order.iter().position(|found| found == key)?;
                    let other = if up { at.checked_sub(1) } else { (at + 1 < order.len()).then_some(at + 1) };
                    if let Some(other) = other { order.swap(at, other); }
                    Some(LiveEdit::OrderRuntimes(order))
                }
                Some(Row::Session { group: None, session, .. }) if !model::is_terminal_row(&self.tree, session) => {
                    let runtime = model::runtime_key(&self.tree, session)?;
                    let mut order: Vec<_> = view.sessions(&ids, &runtime).into_iter().cloned().collect();
                    let at = order.iter().position(|found| found == session)?;
                    let other = if up { at.checked_sub(1) } else { (at + 1 < order.len()).then_some(at + 1) };
                    if let Some(other) = other { order.swap(at, other); }
                    Some(LiveEdit::OrderSessions { runtime, order })
                }
                _ => None,
            };
            if let Some(edit) = edit {
                return Some(Request::Edit(Edit::Window(WindowEdit::Live(edit))));
            }
        }
        if let Some(Target::Session { group: None, session, .. }) = self.cursor_target() {
            if let Some(at) = self.tree.kept.iter().position(|kept| *kept == session) {
                if up && at == 0 {
                    transcript.show_warning("the first saved entry moves only down");
                    return None;
                }
                if !up && at + 1 == self.tree.kept.len() {
                    transcript.show_warning("the last saved entry moves only up");
                    return None;
                }
                return Some(Request::Edit(Edit::Window(WindowEdit::ShiftLoose { session, up })));
            }
            if model::is_terminal(&session.provider) || owned(&session) {
                return match self.terminal_step(&session, up) {
                    Ok(edit) => Some(Request::Edit(Edit::Window(edit))),
                    Err(said) => {
                        transcript.show_warning(said);
                        None
                    }
                };
            }
        }
        if let Some(Target::Reference { id, .. }) = self.cursor_target() {
            return match self.reference_step(&id, up) {
                Ok(edit) => Some(Request::Edit(Edit::Window(edit))),
                Err(said) => {
                    transcript.show_warning(said);
                    None
                }
            };
        }
        let Some(Target::Heading { group: Some(group), .. }) = self.cursor_target() else {
            return self.node_edit(transcript, if up { NodeAction::Up } else { NodeAction::Down });
        };
        let at = self.tree.groups.iter().position(|found| found.id == group)?;
        if up && at == 0 {
            transcript.show_warning("the first group moves only down");
            return None;
        }
        if !up && at + 1 == self.tree.groups.len() {
            transcript.show_warning("the last group moves only up");
            return None;
        }
        Some(Request::Edit(Edit::Window(WindowEdit::Move { group, up })))
    }

    fn node_edit(&mut self, transcript: &mut Transcript, action: NodeAction) -> Option<Request> {
        match self.cursor_target() {
            Some(Target::Session {
                group: Some(group),
                node: Some(node),
                ..
            }) => Some(Request::Edit(Edit::Node {
                group,
                node,
                action,
            })),
            Some(Target::Session { .. }) => {
                transcript.show_warning(NO_NODE);
                None
            }
            _ => {
                transcript.show_warning(NO_ROW);
                None
            }
        }
    }

    fn open_cursor(&mut self, transcript: &mut Transcript) -> Option<Request> {
        if let Some(Row::App(app)) = self.cursor_row() {
            return Some(Request::AppOpen(app.id.clone()));
        }
        if self.tree.workspace_sections && matches!(self.cursor_row(), Some(Row::Hosts { .. })) {
            return Some(Request::OpenNew);
        }
        if let Some(Row::Workspace { tabs: 0, .. }) = self.cursor_row() {
            return Some(Request::OpenNew);
        }
        if let Some(Row::Place { place, .. }) = self.cursor_row() {
            return self.open_place(&place.id, &place.label, &place.machine);
        }
        if self.cursor_row().is_some_and(Row::is_memo) {
            return Some(Request::Memo);
        }
        if let Some(session) = self.cursor_row().and_then(Row::participant) {
            return Some(Request::Stored(session.clone()));
        }
        if let Some(Row::Host { name, .. }) = self.cursor_row() {
            return Some(match row_host(name) {
                Some(host) => Request::Start(host.to_owned()),
                None => Request::Create(name.clone()),
            });
        }
        let named = self.cursor_row()?.session().cloned();
        let Some(id) = named else {
            self.toggle_fold_at_cursor();
            return None;
        };
        let conversation = self.conversation_for(&id);
        if id.provider == "ox" && conversation != id {
            let open = match self.live.get(&conversation).cloned() {
                Some(socket) => self.open_root(transcript, &socket)?,
                None => Request::Continue(conversation),
            };
            return Some(Request::Tasks(Box::new(open)));
        }
        let id = conversation;
        if let Some(socket) = self.live.get(&id).cloned() {
            return self.open_root(transcript, &socket);
        }
        if matches!((id.provider.as_str(), id.flavor.as_str()), ("ox", "ox-cli") | ("oxv1", "oxv1-cli" | "oxv1-child")) {
            return Some(Request::Continue(id));
        }
        if self.tree.session(&id).is_some_and(|session| session.stored) {
            return Some(Request::Stored(id));
        }
        if let Some(session) = self.tree.session(&id) {
            let said = if model::is_opening(session) {
                Some(STILL_OPENING)
            } else if model::is_closing(session) {
                Some(STILL_CLOSING)
            } else if model::is_exited(session) {
                Some(PROGRAM_ENDED)
            } else {
                None
            };
            if let Some(said) = said {
                transcript.show_status(&format!("{} · {said}", model::title_of(session)));
                return None;
            }
        }
        transcript.show_warning(NO_ATTACHMENT);
        None
    }

    pub(crate) fn conversation_on_screen(&self) -> Option<SessionId> {
        self.this().map(|id| model::conversation_of(&self.tree, &id))
            .filter(|id| self.agents(id).iter().any(|agent| self.tree.session(agent).is_some_and(|agent| agent.asked.is_some())))
    }

    pub(crate) fn agent_rows(&self, conversation: &SessionId) -> Vec<Row> {
        model::agent_rows(&self.tree, &self.children, &self.collapsed, conversation)
    }

    pub(crate) fn agent_mark(&self, agent: &SessionId) -> Mark {
        match model::mark_of(&self.tree, agent, self.this().as_ref()) {
            Mark::Ended if self.settled(agent) => Mark::Unknown,
            mark => mark,
        }
    }

    fn settled(&self, agent: &SessionId) -> bool {
        self.tree.session(agent).and_then(model::Session::asker)
            .is_some_and(|asker| !model::others_at_work(&self.tree, self.agents(asker), agent))
    }

    pub(crate) fn agents_at_work(&self) -> Option<crate::work::zone::AgentCount> {
        let agents = self.agents(&self.conversation_on_screen()?);
        let count = |mark: Mark| agents.iter().filter(|id| self.tree.session(id).is_some_and(|agent| agent.mark == mark)).count();
        Some(crate::work::zone::AgentCount {
            running: count(Mark::Working),
            attention: count(Mark::Blocked),
            total: model::asked_for(&self.tree, agents),
        })
    }

    pub(crate) fn fold_earlier(&mut self, conversation: &SessionId, sides: &mut Sides) {
        self.toggle_agents(conversation, true);
        self.reproject();
        self.write(sides);
    }

    fn open_root(&self, transcript: &mut Transcript, socket: &Path) -> Option<Request> {
        let root = self.roots.iter().find(|root| root.socket == socket)?;
        if self.own.as_deref() == Some(socket) {
            return Some(Request::Here);
        }
        if self.parked_roots.iter().any(|path| path == socket) {
            return Some(Request::Attach(socket.to_path_buf()));
        }
        if root.attached {
            return Some(Request::Watch(socket.to_path_buf()));
        }
        if root.legacy {
            transcript.show_warning(STALE_ROOT);
            return None;
        }
        Some(Request::Attach(socket.to_path_buf()))
    }

    fn step_row(&mut self, delta: i64) {
        let stands = |row: &Row| !row.is_inert() && !row.is_memo();
        let next = if delta < 0 {
            self.projected[..self.cursor].iter().rposition(stands)
        } else {
            self.projected
                .iter()
                .skip(self.cursor + 1)
                .position(stands)
                .map(|at| at + self.cursor + 1)
        };
        if let Some(at) = next {
            self.cursor = at;
        }
        self.show_cursor();
    }

    fn move_cursor(&mut self, delta: i64) {
        let last = self.projected.len().saturating_sub(1);
        let next = i64::try_from(self.cursor).unwrap_or(0) + delta;
        let at = usize::try_from(next.max(0)).unwrap_or(0).min(last);
        self.cursor = self.off_gap(at, delta >= 0);
        self.show_cursor();
    }

    pub(crate) fn announce(&self, transcript: &mut Transcript) {
        self.previous_announcement.borrow_mut().take();
        transcript.show_status_forms(&self.cursor_announcement(), self.shorter_announcements());
    }

    fn shorter_announcements(&self) -> Vec<String> {
        if self.list.cursor.is_some() { return Vec::new(); }
        let Some(Row::Host { name, .. }) = self.cursor_row() else { return Vec::new(); };
        if row_host(name).is_some() || !self.offer_unavailable.contains_key(name) { return Vec::new(); }
        self.offer_steps.get(name).map(|word| vec![
            format!("{}: {word} · ⏎ sets it up", self.new_label(name)),
            format!("{word} · ⏎"),
        ]).unwrap_or_default()
    }

    fn remember_announcement(&mut self, before: String) {
        if self.previous_announcement.get_mut().is_none() && before != self.cursor_announcement() {
            *self.previous_announcement.get_mut() = Some(before);
        }
    }

    pub(crate) fn refresh_announcement(&mut self, sides: &Sides, transcript: &mut Transcript) -> bool {
        let Some(before) = self.previous_announcement.get_mut().take() else {
            return false;
        };
        if self.folded || sides.focused() != Some(self.slice) || self.query.is_some() || transcript.work_notice() != Some(before.as_str()) {
            return false;
        }
        let after = self.cursor_announcement();
        if before == after {
            return false;
        }
        transcript.show_status_forms(&after, self.shorter_announcements());
        true
    }

    fn cursor_announcement(&self) -> String {
        if let Some(row) = self.list.cursor.and_then(|at| self.list.rows.get(at)) {
            return self.list_announcement(row);
        }
        match self.cursor_row() {
            Some(Row::Heading { group: Some(id), label, .. }) if self.archived(id) => {
                format!("{label} · read-only · m → Restore")
            }
            Some(Row::Heading {
                group,
                label,
                count,
                ..
            }) => {
                let purpose = group
                    .as_ref()
                    .and_then(|id| self.tree.groups.iter().find(|group| &group.id == id))
                    .map(|group| group.purpose.clone())
                    .filter(|purpose| !purpose.is_empty())
                    .unwrap_or_else(|| {
                        if group.is_none() && !self.source_loaded {
                            match self.read {
                                ReadState::Failed(_) => "sessions unavailable".to_owned(),
                                _ => "reading sessions…".to_owned(),
                            }
                        } else { format!("{count} sessions") }
                    });
                format!("{label} · {purpose}")
            }
            Some(Row::Memo { group, text } | Row::NodeMemo { group, text, .. }) => {
                if self.archived(group) { "Memo · read-only".to_owned() }
                else { format!("Memo · {} · Enter edits · Esc back", one_line(text)) }
            }
            Some(Row::Session { session, mark, .. }) => {
                let known = self.tree.session(session);
                let title = known.map_or_else(|| session.native_id.clone(), model::title_of);
                let said = known
                    .map(|session| session.status.clone())
                    .filter(|status| !status.is_empty())
                    .unwrap_or_else(|| UNKNOWN.to_owned());
                let said = match said.as_str() {
                    _ if *mark != Mark::Blocked || said.starts_with(model::BLOCKED_WORDS) => said,
                    UNKNOWN => model::BLOCKED_WORDS.to_owned(),
                    _ => format!("{} · {said}", model::BLOCKED_WORDS),
                };
                let status = if known.is_some_and(|known| known.stored) && !self.live.contains_key(session) {
                    if said == UNKNOWN {
                        format!("{STORED} · {STORED_KEYS}")
                    } else {
                        format!("{STORED} · {said} · {STORED_KEYS}")
                    }
                } else {
                    said
                };
                let path = known.map_or_else(String::new, model::path_of);
                let mark = if self
                    .cursor_row()
                    .is_some_and(|row| self.selected.contains(&row_key(row)))
                {
                    " · selected"
                } else {
                    ""
                };
                let detail = known
                    .map(|session| one_line(&session.detail))
                    .filter(|detail| !detail.is_empty())
                    .map_or_else(String::new, |detail| format!(" · {detail}"));
                format!("{title} · {status} · {path}{mark}{detail}")
            }
            Some(Row::Terminals { count, .. }) => format!(
                "{} · {count} with nothing linked · type a runtime into one and it links",
                model::TERMINALS_LABEL
            ),
            Some(Row::Hosts { .. }) if self.offers_readiness != OfferReadiness::Ready => {
                match &self.offers_readiness {
                    OfferReadiness::Loading => format!("{} · reading available runtimes…", model::NEW_LABEL),
                    OfferReadiness::Failed(reason) => format!("{} · {}", model::NEW_LABEL, one_line(reason)),
                    OfferReadiness::Ready => unreachable!(),
                }
            }
            Some(Row::Hosts { count, .. }) if self.hosts.is_empty() => {
                format!("{} · {count} to start · ⏎ on one opens it in a new terminal", model::NEW_LABEL)
            }
            Some(Row::Hosts { count, .. }) if self.offers.is_empty() => {
                format!("{} · {count} hosts · ⏎ on one starts a new session", model::NEW_LABEL)
            }
            Some(Row::Hosts { count, .. }) => format!(
                "{} · {count} to start · ⏎ on a terminal opens it · ⏎ on a host starts a session there",
                model::NEW_LABEL
            ),
            Some(Row::References { count, .. }) => format!(
                "{} · {} · {count} in this window · ⏎ folds one · m on one moves or removes it",
                model::REFERENCES_LABEL,
                model::REFERENCE_CAPTION
            ),
            Some(Row::Reference { id, .. }) => self.reference_notice(id),
            Some(Row::Participant { reference, session }) => participant_notice(self.participant(reference, session)),
            Some(Row::App(app)) => format!("{} · {} · Enter opens or focuses · x closes{}",
                app.label, app.state.word(), if app.detail.is_empty() { String::new() } else { format!(" · {}", app.detail) }),
            Some(Row::Host { name, .. }) => match row_host(name) {
                Some(host) => {
                    let bin = self
                        .hosts
                        .iter()
                        .find(|(declared, _)| declared == host)
                        .map_or("", |(_, bin)| bin.as_str());
                    format!("{host} · ⏎ starts a new {host} session · {bin}")
                }
                None => match self.offer_unavailable.get(name) {
                    Some(why) if self.offer_steps.contains_key(name) =>
                        format!("{} · {} · ⏎ sets it up", self.new_label(name), one_line(why)),
                    Some(why) => format!("{} · unavailable · {}", self.new_label(name), one_line(why)),
                    None => format!("{} · ⏎ opens it in a new terminal", self.new_label(name)),
                },
            },
            Some(Row::LiveRuntime { key, count, .. }) => format!("{} · {count} sessions · ←→ fold · ⇧↑↓ move runtime",
                self.runtimes.heading(key, self.live_keys())),
            Some(Row::Structure { title, leaf: true, .. }) => format!("{title} · ⏎ shows it · space marks · m menu"),
            Some(Row::Structure { title, .. }) => format!("{title} · ←→ fold · ⏎ m menu"),
            Some(Row::Workspace { label, tabs: 0, .. }) => format!("{label} · {} · ⏎ starts one here · m menu", tabs_words(0)),
            Some(Row::Workspace { label, tabs, grouped, .. }) => format!("{label} · {}{} · ←→ fold · n new here · m menu", tabs_words(*tabs),
                if *grouped == 0 { String::new() } else { format!(" · {grouped} in groups") }),
            Some(Row::Bundle { id, label, count, .. }) => format!("{label} · {count} {} · ←→ fold · m menu",
                if id == super::sources::IDLE { "with no work open" } else { "open" }),
            Some(Row::Place { place, .. }) => format!("{} · {}", place.label,
                if place.pending { "Connecting… · Esc cancels" } else if place.offline { "Offline" }
                else if self.list.starts(&place.id) { "⏎ starts one here" }
                else { "⏎ opens it" }),
            Some(Row::Agents { earlier, count, .. }) => format!("{}{} · ←→ fold", agents_words(false, *count),
                if *earlier { " of earlier questions" } else { "" }),
            Some(Row::Gap | Row::NodeGap { .. } | Row::LiveSection { .. } | Row::Bracket { .. } | Row::Where { .. }) | None => KEYS.to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Heading {
        group: Option<String>,
        label: String,
    },
    Session {
        group: Option<String>,
        node: Option<String>,
        session: SessionId,
    },
    Reference { id: String, label: String },
    Participant { reference: String, session: SessionId },
}

fn sidebar_icon(mark: Mark, nerd: bool) -> &'static str {
    if lib_presentation::navigation::quiet_mark(mark.word()) { " " } else { crate::activity::native_icon(mark, nerd) }
}

fn disclosure(open: bool) -> String {
    format!("{} ", if open { crate::glyphs::pick(HEADING_OPEN, HEADING_OPEN, "v") } else { crate::glyphs::pick(HEADING_FOLDED, HEADING_FOLDED, ">") })
}

fn tabs_words(tabs: usize) -> String { format!("{tabs} {}", if tabs == 1 { "tab" } else { "tabs" }) }

fn agents_words(earlier: bool, count: usize) -> String {
    format!("{count} {}", if earlier { "earlier" } else if count == 1 { "agent" } else { "agents" })
}

fn section_cells(label: &str, count: impl std::fmt::Display, mark: Option<Mark>, nerd: bool, cursor: bool, width: usize) -> String {
    let glyph = mark.map_or(" ", |mark| sidebar_icon(mark, nerd));
    let has_glyph = glyph != " ";
    let count = if has_glyph { String::new() } else { count.to_string() };
    let tail_w = if has_glyph { STATUS_CELLS } else { cells(&count) };
    let room = width.saturating_sub(tail_w + usize::from(tail_w > 0));
    let label = truncate_cells(label, room);
    let pad = " ".repeat(width.saturating_sub(cells(&label) + tail_w));
    let body = format!("{label}{pad}");
    let styled = |text: &str, style| if cursor { palette::on_selection(text, style) } else { palette::styled(text, style) };
    let tail = if has_glyph {
        styled(glyph, mark.map_or(Style::Dim, mark_style))
    } else if !count.is_empty() {
        styled(&count, Style::Dim)
    } else {
        String::new()
    };
    format!("{}{tail}", styled(&body, Style::Dim))
}

fn visible_count(kind: &str, count: usize) -> String {
    lib_presentation::navigation::sidebar_count(kind, count).map(|count| count.to_string()).unwrap_or_default()
}

fn badge_text(provider: &str, flavor: &str, text: &str, brand: crate::theme::Colour, faded: Option<Tone>, cursor: bool) -> String {
    match faded {
        Some(tone) => palette::styled(text, tone.mark(crate::color256::badge_rgb(provider, flavor, brand))),
        None => palette::provider_badge_text(provider, flavor, text, brand, cursor),
    }
}

fn flat_heading_cells(label: &str, name: Style, count: impl std::fmt::Display, folded: Option<bool>, mark: Mark, nerd: bool, cursor: bool, width: usize) -> String {
    let lead = match folded {
        Some(true) => format!("{} ", crate::glyphs::pick("▸", "▸", ">")),
        Some(false) => format!("{} ", crate::glyphs::pick("▾", "▾", "v")),
        None => String::new(),
    };
    let glyph = sidebar_icon(mark, nerd);
    let has_glyph = glyph != " ";
    let count = if has_glyph { String::new() } else { count.to_string() };
    let tail_w = if has_glyph { STATUS_CELLS } else { cells(&count) };
    let room = width.saturating_sub(cells(&lead) + tail_w + usize::from(tail_w > 0));
    let label = truncate_cells(label, room);
    let pad = " ".repeat(width.saturating_sub(cells(&lead) + cells(&label) + tail_w));
    let styled = |text: &str, style| if cursor { palette::on_selection(text, style) } else { palette::styled(text, style) };
    let tail = if has_glyph {
        styled(glyph, mark_style(mark))
    } else if !count.is_empty() {
        styled(&count, Style::Metadata)
    } else {
        String::new()
    };
    format!("{}{}{}{tail}",
        if lead.is_empty() { String::new() } else { styled(&lead, name.beside()) },
        styled(&label, name),
        styled(&pad, Style::Normal))
}

fn heading_cells(label: &str, name: Style, count: impl std::fmt::Display, folded: bool, mark: Mark, nerd: bool, cursor: bool, width: usize) -> String {
    let fold = if folded {
        crate::glyphs::pick(HEADING_FOLDED, HEADING_FOLDED, ">")
    } else {
        crate::glyphs::pick(HEADING_OPEN, HEADING_OPEN, "v")
    };
    let fold_style = name.beside();
    let glyph = sidebar_icon(mark, nerd);
    let has_glyph = glyph != " ";
    let count = if has_glyph { String::new() } else { count.to_string() };
    let tail_w = if has_glyph { STATUS_CELLS } else { cells(&count) };
    let prefix_w = cells(fold) + 1;
    let room = width.saturating_sub(prefix_w + tail_w + usize::from(tail_w > 0));
    let label = truncate_cells(label, room);
    let pad = " ".repeat(width.saturating_sub(prefix_w + cells(&label) + tail_w));
    if cursor {
        let tail = if has_glyph {
            palette::on_selection(glyph, mark_style(mark))
        } else if !count.is_empty() {
            palette::styled(&count, Style::Selected)
        } else {
            String::new()
        };
        return format!("{}{}{tail}", palette::on_selection(fold, fold_style),
            palette::styled(&format!(" {label}{pad}"), Style::Selected));
    }
    let tail = if has_glyph {
        palette::styled(glyph, mark_style(mark))
    } else if !count.is_empty() {
        palette::styled(&count, Style::Metadata)
    } else {
        String::new()
    };
    format!("{} {}{pad}{tail}", palette::styled(fold, fold_style), palette::styled(&label, name))
}

fn with_retry(said: &str, width: usize) -> String {
    let room = width.saturating_sub(cells(RETRY) + 1);
    let said = truncate_cells(said, room);
    let pad = " ".repeat(width.saturating_sub(cells(&said) + cells(RETRY)));
    format!(
        "{}{pad}{}",
        palette::styled(&said, Style::Stopped),
        palette::styled(RETRY, Style::Key)
    )
}

fn with_state(said: &str, word: &str, width: usize) -> String {
    let room = width.saturating_sub(cells(word) + 1);
    let said = truncate_cells(said, room);
    let pad = " ".repeat(width.saturating_sub(cells(&said) + cells(word)));
    palette::styled(&format!("{said}{pad}{word}"), Style::Dim)
}

fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn participant_notice(participant: Option<&model::Participant>) -> String {
    let Some(participant) = participant else {
        return model::REFERENCE_CAPTION.to_owned();
    };
    let session = &participant.session;
    let mut roles: Vec<&str> = Vec::new();
    if participant.main {
        roles.push("MAIN");
    }
    roles.extend(participant.roles.iter().map(String::as_str).filter(|role| !role.is_empty()));
    let roles = if roles.is_empty() { session.flavor.clone() } else { roles.join(" · ") };
    format!("{} · {roles} · {} · read-only · ⏎ opens its Chat", session.native_id, session.selector())
}

fn plain_session_cells(guides: &[Guide], mark: &str, title: &str, glyph: &str, width: usize) -> String {
    let body_width = width.saturating_sub(STATUS_CELLS + 1);
    let guide_text = plain_guides(guides, width);
    let room = body_width.saturating_sub(cells(&guide_text) + model::MARK_CELLS + 1);
    let lead = format!("{guide_text}{mark} {}", truncate_cells(title, room));
    let pad = " ".repeat(body_width.saturating_sub(cells(&lead)) + 1);
    format!("{lead}{pad}{glyph}")
}

fn disclosure_hit(guides: &[Guide], col: usize, width: usize) -> bool {
    let Some(own) = guides.len().checked_sub(1) else {
        return false;
    };
    own < max_guides(width) && (own * GUIDE_CELLS..(own + 1) * GUIDE_CELLS).contains(&col)
}

fn plain_guides(guides: &[Guide], width: usize) -> String {
    let shown = guides.len().min(max_guides(width));
    let mut text = String::with_capacity(shown * GUIDE_CELLS);
    for (at, guide) in guides.iter().take(shown).enumerate() {
        text.push_str(match guide {
            Guide::Blank => "  ",
            Guide::Quiet if at == 0 => "  ",
            Guide::Quiet | Guide::Live => "│ ",
        });
    }
    text
}

fn styled_guides(guides: &[Guide], text: &str, width: usize, live_style: Style) -> String {
    let shown = guides.len().min(max_guides(width));
    let lead = shown * GUIDE_CELLS;
    if cells(text) <= lead {
        return style_pairs(guides, text, cells(text), live_style);
    }
    let head = truncate_cells(text, lead);
    let tail: String = text.chars().skip(head.chars().count()).collect();
    format!("{}{tail}", style_pairs(guides, &head, lead, live_style))
}

fn style_pairs(guides: &[Guide], text: &str, width: usize, live_style: Style) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    for (level, guide) in guides.iter().enumerate() {
        if level * GUIDE_CELLS >= width {
            break;
        }
        let pair: String = chars.by_ref().take(GUIDE_CELLS).collect();
        if pair.is_empty() {
            break;
        }
        out.push_str(&match guide {
            Guide::Blank => pair,
            Guide::Quiet => palette::styled(&pair, Style::Border),
            Guide::Live => palette::styled(&pair, live_style),
        });
    }
    out.extend(chars);
    out
}

fn max_guides(width: usize) -> usize {
    width.saturating_sub(STATUS_CELLS + 1 + model::MARK_CELLS + 1 + TITLE_MIN) / GUIDE_CELLS
}

fn passing_glyph(session: &Session) -> Option<&'static str> {
    if model::is_opening(session) {
        Some(OPENING_GLYPH)
    } else if model::is_closing(session) {
        Some(CLOSING_GLYPH)
    } else if model::is_exited(session) {
        Some(EXITED_GLYPH)
    } else {
        None
    }
}

fn mark_style(mark: Mark) -> Style {
    Style::Status(crate::status_style::native(mark))
}

fn quiet_rail_cells(line: &str, rails: usize, quiet: Style, cursor: bool) -> String {
    let styled = |text: &str, style| if cursor { palette::on_selection(text, style) } else { palette::styled(text, style) };
    if rails == 0 { return styled(line, quiet); }
    let end = line.char_indices().nth(rails).map_or(line.len(), |(byte, _)| byte);
    let (lead, text) = line.split_at(end);
    format!("{}{}", styled(lead, Style::Border), styled(text, quiet))
}

fn quiet_heading(label: &str, quiet: Style, count: usize, collapsed: bool, nerd: bool, width: usize) -> String {
    let line = heading_cells(label, quiet, count, collapsed, Mark::Unknown, nerd, false, width);
    let plain = crate::paint::ansi_strip(&line);
    let glyph = sidebar_icon(Mark::Unknown, nerd);
    let body = plain.strip_suffix(glyph).unwrap_or(&plain);
    format!("{}{}", quiet_rail_cells(body, 1, quiet, false), palette::styled(glyph, mark_style(Mark::Unknown)))
}

const HOST_ROW: &str = "\u{1}";

fn host_row(name: &str) -> String {
    format!("{HOST_ROW}{name}")
}

fn row_host(key: &str) -> Option<&str> {
    key.strip_prefix(HOST_ROW)
}

fn is_direct_ox(id: &SessionId) -> bool {
    matches!(
        (id.provider.as_str(), id.flavor.as_str()),
        ("ox", "ox-cli" | "ox-child") | ("oxv1", "oxv1-cli" | "oxv1-child" | "oxv1-task")
    )
}

fn session_of(root: &LiveRoot) -> SessionId {
    let (provider, flavor) = if root.generation == "v1" { ("oxv1", "oxv1-cli") } else { ("ox", "ox-cli") };
    SessionId::new(provider, flavor, &root.session_id)
}

fn matched_session_of(tree: &Tree, root: &LiveRoot) -> SessionId {
    let id = session_of(root);
    if root.generation == "v1" && tree.session(&id).is_none() && !tree.is_grouped(&id) {
        let agent = SessionId::new("oxv1", "oxv1-child", &root.session_id);
        if tree.session(&agent).is_some() {
            return agent;
        }
    }
    id
}

fn root_mark(root: &LiveRoot, own: bool, tail: &str) -> Mark {
    if own {
        return Mark::This;
    }
    match root.activity.as_deref().unwrap_or(tail) {
        "working" => Mark::Working,
        "blocked" | "waiting" => Mark::Blocked,
        "ended" => Mark::Ended,
        "interrupted" => Mark::Interrupted,
        _ => Mark::Idle,
    }
}

fn root_status(root: &LiveRoot, own: bool, parked: bool, tail: &str) -> String {
    if own {
        return "this painter".to_owned();
    }
    if root.legacy {
        return "stale".to_owned();
    }
    if root.attached && !parked {
        return "attached".to_owned();
    }
    match root.activity.as_deref().unwrap_or(tail) {
        "working" => "working".to_owned(),
        "blocked" => "blocked".to_owned(),
        "ended" => "ended".to_owned(),
        "interrupted" => "interrupted".to_owned(),
        "waiting" => "waiting".to_owned(),
        _ => "idle".to_owned(),
    }
}

use lib_presentation::navigation::short_id;

fn tell_terminals_apart(tree: &mut Tree) {
    let reached: BTreeSet<SessionId> = tree
        .groups
        .iter()
        .filter(|group| !group.archived)
        .flat_map(|group| group.nodes.iter().map(|node| &node.session))
        .chain(&tree.ungrouped)
        .filter(|id| model::is_terminal(&id.provider))
        .filter(|id| !tree.hidden_terminals.contains(id))
        .cloned()
        .collect();
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for session in reached.iter().filter_map(|id| tree.session(id)) {
        *named.entry(model::title_of(session)).or_default() += 1;
    }
    for id in &reached {
        if let Some(session) = tree.sessions.get_mut(id) {
            let title = model::title_of(session);
            if named.get(&title).copied().unwrap_or(0) > 1 {
                session.title = format!("{title} {}", short_id(&id.native_id));
            }
        }
    }
}

pub(crate) fn root_name(cwd: &str) -> &str {
    Path::new(cwd)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(cwd)
}


type StyleMark = (u64, crate::theme::Appearance, bool, bool);

fn style_mark() -> StyleMark {
    (crate::theme::presentation().2, crate::theme::status_appearance(), crate::color256::truecolor(), crate::color256::plain())
}

