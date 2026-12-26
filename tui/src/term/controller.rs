use super::*;
#[cfg(feature = "work-model")]
#[path = "controller_work_model_design.rs"]
mod work_model_design_controller;
#[cfg(feature = "work-model")]
#[path = "work_context.rs"]
pub(super) mod work_context;
#[cfg(feature = "work-model")]
#[path = "controller_work_model_live.rs"]
mod work_model_live_controller;
use super::frame::drain_resizes;
#[path = "controller_bound.rs"]
mod bound_controller;
#[path = "controller_commands.rs"]
mod provider_commands;
#[path = "controller_setup.rs"]
mod setup_controller;
#[path = "controller_controls.rs"]
mod runtime_controls;
#[path = "controller_activity.rs"]
mod activity_controller;
#[path = "prompt_echo.rs"]
mod prompt_echo;
#[path = "delivery_failure.rs"]
mod delivery_failure;
#[path = "controller_create.rs"]
mod create_controller;
#[path = "controller_new.rs"]
mod new_controller;
#[path = "controller_list.rs"]
mod list_controller;
#[path = "controller_workzone.rs"]
mod workzone_controller;
#[path = "controller_task_children.rs"]
mod task_children_controller;
#[path = "controller_composer.rs"]
mod composer_controller;
#[path = "controller_notes.rs"]
mod notes_controller;
#[path = "controller_paste.rs"]
mod paste_controller;
#[path = "controller_plan.rs"]
mod plan_controller;
#[path = "controller_side_question.rs"]
mod side_question_controller;
#[path = "controller_queue_editor.rs"]
mod queue_editor_controller;
#[path = "controller_references.rs"]
mod reference_controller;
#[path = "controller_role.rs"]
mod role_controller;
#[path = "controller_display.rs"]
mod display_controller;
#[path = "controller_ui_extensions.rs"]
mod ui_extension_controller;
#[path = "controller_card_design.rs"]
mod card_design_controller;
#[path = "controller_card_fold.rs"]
mod card_fold_controller;
#[path = "controller_turn.rs"]
mod turn_controller;
#[path = "controller_packs.rs"]
mod packs_controller;
#[path = "controller_native.rs"]
mod native_controller;
#[path = "controller_selection.rs"]
mod session_selection;
#[path = "controller_workspace.rs"]
mod workspace_controller;
#[path = "recent_sessions.rs"]
mod recent_sessions;
#[path = "unheld_terminals.rs"]
mod unheld_terminals;
#[path = "past_questions.rs"]
mod past_questions;
#[path = "session_family.rs"]
mod session_family;
#[path = "canonical_save.rs"]
pub(crate) mod canonical_save;
#[path = "controller_window.rs"]
mod window_controller;
#[path = "controller_follow.rs"]
mod follow_controller;
use super::side_zone::Hit;
use super::sides::{Side, SliceId, ZoneHit};
use crate::selector::Item;
use crate::terminal_source::CloseEffect;
use session_selection::{
    Drafts, PreparedSession, RootSnapshot, Selection, SelectionTarget, SessionKey,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum CommandHit {
    Arm,
    Chord(super::leader::Chord),
    Model,
}

struct CommandTargets {
    prefix: String,
    armed: bool,
    hits: Vec<(std::ops::Range<usize>, CommandHit)>,
}

#[derive(Clone, Copy)]
pub(crate) enum ZoneEvent {
    Click(ZoneHit),
    Mark { hit: ZoneHit, range: bool },
    Context(ZoneHit),
    Scroll { id: SliceId, delta: i8 },
    Key { id: SliceId, key: KeyEvent },
}

#[derive(Debug, Clone)]
struct RenderingLedger {
    projected_stream_gen: u64,
    last_projected_at: Instant,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CloseRequest {
    session: crate::sidebar::SessionId,
    effect: CloseEffect,
}

impl Default for RenderingLedger {
    fn default() -> Self {
        Self {
            projected_stream_gen: 0,
            last_projected_at: Instant::now(),
        }
    }
}

struct ParkedRoot {
    session: crate::sidebar::SessionId,
    socket: Option<PathBuf>,
    client: RuntimeClient,
    profile: ox_protocol::ui::HostProfile,
    transcript: Transcript,
    catalog: plugins::Catalog,
    commands: Vec<slash::SlashItem>,
    history: History,
    paged: Option<crate::history::PagedCursor>,
    runtime_bin: PathBuf,
    scroll: usize,
}

pub(super) struct PendingRootStart {
    pub(super) group: Option<String>,
    pub(super) prompt: Option<String>,
    pub(super) model: Option<String>,
    pub(super) reasoning: Option<String>,
}

impl PendingRootStart {
    fn chosen(args: &mut Vec<String>) -> Option<Self> {
        let at = args.iter().position(|argument| matches!(argument.as_str(), "--model" | "--thinking"))?;
        let chosen = args.split_off(at);
        let of = |flag: &str| chosen.iter().position(|argument| argument == flag).and_then(|at| chosen.get(at + 1)).cloned();
        Some(Self { group: None, prompt: None, model: of("--model"), reasoning: of("--thinking") })
    }
}

struct UiLoop {
    session_view: bool,
    recovering_draft: Option<SessionKey>,
    #[cfg(feature = "work-model")]
    work_model_design: Option<work_model_design_controller::Mounted>,
    #[cfg(feature = "work-model")]
    work_model_source: Option<Box<dyn crate::work_model_source::Provider>>,
    #[cfg(feature = "work-model")]
    work_body: Option<monolex_model_core::Rect>,
    #[cfg(feature = "work-model")]
    work_background: bool,
    #[cfg(feature = "work-model")]
    work_ended: bool,
    #[cfg(feature = "work-model")]
    work_input_sent: bool,
    #[cfg(feature = "work-model")]
    work_deferred_history: Option<Result<crate::native_surface::HistoryText, String>>,
    _glyph_scope:crate::glyphs::Scope,
    ui_extensions: ui_extension_controller::State,
    notes: crate::composer_notes::Host,
    note_drafts: std::collections::BTreeMap<SessionKey, String>,
    note_sent: Option<(String, u64, usize)>,
    note_reason: Option<String>,
    frontend: crate::frontend_control::Driver,
    activity: crate::activity::Status,
    terminal_input: crate::terminal_input::Input,
    closing_effects: std::collections::BTreeMap<crate::sidebar::SessionId, CloseEffect>,
    client: RuntimeClient,
    profile: ox_protocol::ui::HostProfile,
    transcript: Transcript,
    input: LineEditor,
    overlay: Option<Overlay>,
    workzone_picker: Option<crate::workzone_packs::Snapshot>,
    composer_picker: Option<crate::composer_packs::Snapshot>,
    plan_review: Option<plan_controller::Review>,
    side_question: Option<side_question_controller::Question>,
    queue_editor:Option<queue_editor_controller::Editor>,
    card_fold:Option<card_fold_controller::Picker>,
    turn_selection:turn_controller::State,
    card_picker: Option<card_design_controller::Picker>,
    packs_manager: Option<packs_controller::Manager>,
    card_scroll_hold: Option<card_design_controller::ScrollHold>,
    palette: Option<SlashPalette>,
    login_providers: Option<Vec<crate::login::LoginRow>>,
    catalog: plugins::Catalog,
    commands: Vec<slash::SlashItem>,
    history: History,
    paged: Option<crate::history::PagedCursor>,
    scroll: usize,
    last_escape: Option<Instant>,
    last_sigint: Option<Instant>,
    dirty: bool,
    prev_frame: Vec<String>,
    prev_body: usize,
    prev_keys: Vec<String>,
    prev_size: (u16, u16),
    view: super::Viewport,
    sides: super::sides::Sides,
    sidebar: Option<crate::sidebar::panel::SidebarPanel>,
    source: Box<dyn crate::sidebar::SidebarSource>,
    watch: Option<crate::watch_panel::WatchPanel>,
    leader: super::leader::Leader,
    composer_keys: crate::composer_keys::Resolved,
    auto_chat: bool,
    folded: bool,
    cover: Option<Cover>,
    refocus_sidebar: bool,
    list_keys: list_controller::ListKeys,
    prev_folded_cells: usize,
    prev_right_reopen: std::ops::Range<usize>,
    prev_command: Option<CommandTargets>,
    prev_footer_rows: Vec<usize>,
    selection: Option<Selection>,
    closing_notice: Option<String>,
    arrival: Option<crate::commands::Transition>,
    continuing: bool,
    tasks_after_open: bool,
    answer_after_open: bool,
    reopening: bool,
    starting: bool,
    sought: Option<String>,
    read_instead: Option<(crate::sidebar::SessionId, Option<(String, String)>)>,
    held_elsewhere: Option<(String, Instant)>,
    company_after_open: Option<(String, String, Option<crate::login::LoginRow>)>,
    cleanup: crate::rpc::Cleanup,
    drafts: Drafts,
    ready: std::collections::VecDeque<Event>,
    held_input: std::collections::VecDeque<Event>,
    hold_active: bool,
    pastes: paste_controller::Pastes,
    role_child_held: Option<String>,
    held_makes: std::collections::VecDeque<Box<dyn FnOnce(&mut UiLoop)>>,
    dropped: Option<(String, Instant)>,
    typed_at: Option<Instant>,
    commands_ended: std::sync::mpsc::Receiver<super::custom_command::Ended>,
    commands_ending: std::sync::mpsc::Sender<super::custom_command::Ended>,
    loop_wake: Option<crate::terminal_source::Wake>,
    source_actions: std::collections::VecDeque<Asked>,
    memo_drafts: std::collections::BTreeMap<MemoKey, String>,
    section_memo_edit: Option<crate::sidebar::SectionMemo>,
    roots_snapshot: RootSnapshot,
    role_child: Option<crate::role_child::Panel>,
    management: Option<management_controller::Management>,
    management_drafts: std::collections::BTreeMap<crate::management::DraftKey,String>,
    management_form_drafts: std::collections::BTreeMap<crate::management::DraftKey, crate::management::form::Draft>,
    management_pending:Option<(management_controller::ActionToken,crate::management::Action)>,
    management_uncertain: Vec<(management_controller::ActionToken, crate::management::Action)>,
    management_notice:Option<String>,
    native: Option<Box<dyn crate::terminal_source::TerminalSurface>>,
    terminal_split: Option<native_controller::TerminalSplit>,
    native_frame: Option<crate::native_surface::SurfaceFrame>,
    outer_focus: Option<bool>,
    grant_watch: Option<(&'static str, &'static str, Instant)>,
    last_input: Instant,
    follow_said: Option<String>,
    tty: native_controller::Tty,
    saves: canonical_save::Saves,
    recent: recent_sessions::Recent,
    unheld: unheld_terminals::Screen,
    questions: past_questions::Screen,
    family: session_family::State,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    workspace_sources: workspace_controller::State,
    native_setup: crate::native_runtime_setup::NativeOxSetup,
    setup_native: bool,
    runtimes_return: Option<Overlay>,
    opening_views: std::collections::BTreeSet<String>,
    opening_runtimes: Option<String>,
    bound: Option<bound_controller::Bound>,
    parked_chats: Vec<(SessionKey, bound_controller::Bound)>,
    parked_roots: Vec<ParkedRoot>,
    #[cfg(feature = "work-model")]
    parked_work_socket: Option<PathBuf>,
    pending_root_start: Option<PendingRootStart>,
    resuming: Option<crate::sidebar::SessionId>,
    resume_review: Option<crate::sidebar::SessionId>,
    changed_review: bool,
    review_prompt: Option<bound_controller::ResumePrompt>,
    creating: bool,
    create_review: Option<create_controller::CreateReview>,
    create_chooser: Option<create_controller::CreateChooser>,
    create_context_pending: Option<create_controller::ContextPending>,
    offer_step: Option<create_controller::OfferStep>,
    new_session: Option<new_controller::NewSession>,
    new_harness_group:Option<String>,
    creating_group:Option<String>,
    making: std::collections::VecDeque<Instant>,
    display: Option<crate::display::DisplaySession>,
    cached_windows: std::collections::HashMap<String, bound_controller::CachedWindow>,
    explicit_tty: std::collections::BTreeSet<String>,
    view_revision: u64,
    conversation: Option<display_controller::Conversation>,
    display_next: Instant,
    content_geometry: Option<compose::ContentGeometry>,
    surfaces: crate::host_surfaces::HostSurfaces,
    sides_painted: u64,
    relisted: Instant,
    zone_basis: Option<super::render::ZoneBasis>,
    breath_owed: Option<u64>,
    prev_scrollbar: Option<compose::Scrollbar>,
    prev_rail: bool,
    prev_soft_wraps: Vec<bool>,
    prev_prefix_cells: Vec<usize>,
    prev_source_suffixes: Vec<String>,
    prev_tabs: Vec<Vec<crate::ui::layout::TabCell>>,
    prev_source_maps: Vec<Option<crate::ui::mapped_text::RowMap>>,
    prev_response_sources: Vec<Option<std::sync::Arc<str>>>,
    select: MouseSelect,
    select_clear_at: Option<Instant>,
    prev_overlay: compose::OverlayHits,
    right_clicks: std::collections::HashSet<Option<crate::sidebar::SessionId>>,
    passthrough: Option<lib_terminal_io::event::KeyModifiers>,
    history_shown: Option<window_controller::HistoryShown>,
    change_reading: Option<(String, u64)>,
    change_shown: Option<(String, u64)>,
    spent: Option<MouseButton>,
    menu_object: Option<MenuObject>,
    acting_on: Option<MenuObject>,
    divider_press: Option<(Side, Instant)>,
    sidebar_press: Option<SidebarPress>,
    runtime_bin: PathBuf,
    device: device::Device,
    configured_mode: device::Mode,
    overlay_from_scroll: bool,
    parked: Option<device::Device>,
    pending: std::collections::VecDeque<Event>,
    rendering_ledger: RenderingLedger,
    last_work_anim: Instant,
    notifier: crate::notify::Notifier,
    notified_reads: u64,
    divider_drag: Option<Side>,
    initial_view_asked: bool,
    initial_view_loaded: bool,
    restore_view: Option<crate::sidebar::WindowView>,
    initial_view_cancelled: bool,
    bind_generation: u64,
    pending_bind: Option<crate::terminal_source::OpenRequest>,
    resume_face: Option<String>,
    taken_back: Option<(crate::sidebar::SessionId, String)>,
    view_said: bool,
    said_view: Option<crate::sidebar::WindowView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    token: crate::sidebar::PendingToken,
    marks: bool,
    memo: Option<(MemoKey, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum MemoKey {
    Group(String),
    Node(String, String, crate::sidebar::SessionId),
    Section(String),
}
const SECTION_MEMO_EDITOR: &str = "ungrouped-memo-editor";

#[derive(Debug, PartialEq, Eq)]
enum HeldControl {
    Cancel,
    Interrupt,
    Discard,
    Quit,
    Hold,
    Ignore,
}

fn typeahead(event: &Event) -> bool {
    match event {
        Event::Key(key) => key.kind != KeyEventKind::Release,
        Event::Paste(_) => true,
        _ => false,
    }
}

const DROPPED_KEPT: Duration = Duration::from_secs(4);
const TYPING_RESTS: Duration = Duration::from_secs(2);
const RELIST_IN_A_TURN: Duration = Duration::from_millis(500);
const HOLDER_WAIT: Duration = Duration::from_secs(10);

fn work_frame_due(frame: Option<Duration>, last: Instant, now: Instant) -> bool {
    frame.is_some_and(|interval| now.saturating_duration_since(last) >= interval)
}

const REST: Duration = Duration::from_millis(500);

fn rest(frame: Option<Duration>) -> Duration {
    frame.map_or(REST, |frame| frame.min(REST))
}

fn held_control(
    event: &Event,
    draft_empty: bool,
    held_empty: bool,
    last_sigint: Option<Instant>,
    now: Instant,
) -> HeldControl {
    if !typeahead(event) {
        return HeldControl::Ignore;
    }
    let Event::Key(key) = event else {
        return HeldControl::Hold;
    };
    let ctrl = key.modifiers == lib_terminal_io::event::KeyModifiers::CONTROL;
    match key.code {
        KeyCode::Esc => HeldControl::Cancel,
        KeyCode::Char('u') if ctrl => HeldControl::Discard,
        KeyCode::Char('c') if ctrl && super::input::double_escape_hits(now, last_sigint) => {
            HeldControl::Quit
        }
        KeyCode::Char('c') if ctrl => HeldControl::Interrupt,
        KeyCode::Char('d') if ctrl && draft_empty && held_empty => HeldControl::Quit,
        KeyCode::Char('d') if ctrl => HeldControl::Cancel,
        _ => HeldControl::Hold,
    }
}

use super::is_terminal_disconnect_str;

impl Drop for UiLoop {
    fn drop(&mut self) {
        self.cancel_recent_on_shutdown();
        self.shutdown_ui_extensions();
        self.cancel_workspace_selection();
        if self.device.ensure_output().is_err() { self.tty.abandon_output(); }
        self.selection = None;
        if let Some(mut bound) = self.bound.take() {
            if let Some(mut native) = self.native.take() {
                native.detach();
            }
            bound.chat.close();
        }
        self.client.retire(&self.cleanup);
    }
}

pub(super) const ENTRY_MASTHEAD: &str = "no session open · ⏎ on a sidebar row opens it · New starts one · ctrl+d quit";

const ROW_MENU_TITLE: &str = "session";
const GROUP_HISTORY_TITLE: &str = "group history";
const TTY_MENU_TITLE: &str = "terminal";
const CLEAR_PROMPT_SELECTION: &str = "/prompt-current";

#[derive(Clone, Copy, Debug)]
struct Cover {
    menu: Menu,
    opened: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Menu {
    Sidebar,
    Panel,
}

#[derive(Clone, Copy, Debug)]
struct SidebarPress {
    hit: ZoneHit,
    from: Option<usize>,
    dragging: bool,
}
const SIDEBAR_VERBS: &str = "/sidebar open · select · resume · group · group-selection · new-group · clear-selection · add · also · indent · outdent · flatten · remove · ungroup · archive · rename · clear-name · memo · purpose · details · history · history-older · move-up · move-down · forget · keep · hide · hidden · mount · restore · close · close-group · save-conversation · save-turn · save-group · save-md · save-md-open · save-md-to · save-md-over · copy-md · save-output · resume-ai · sessions · closed · reopen-closed · resume-session · open-session · hidden-terminals · show-terminal · history-change · add-reference · remove-reference · move-terminal-up · move-terminal-down";
const HIDDEN_GROUPS_TITLE: &str = "Hidden groups";
const NOTHING_MARKED: &str = "mark chats with Space or a modifier click, then Group selection";
const GONE_ROW: &str = "The row this menu was opened on has moved or gone; nothing was changed";
const GONE_TERMINAL: &str = "The terminal this menu was opened over is no longer on screen; nothing was done";

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuObject {
    Row(crate::sidebar::panel::Target),
    Terminal {
        key: Option<crate::sidebar::SessionId>,
        row: Option<crate::sidebar::SessionId>,
    },
    Turn {
        key: Option<crate::sidebar::SessionId>,
        row: Option<crate::sidebar::SessionId>,
        record: canonical_core::record::CanonicalRecordIdV1,
    },
}

#[derive(Clone, Copy, Debug, Default)]
struct MenuFacts<'a> {
    read_only: bool,
    groups: &'a [crate::sidebar::model::Group],
    resumable: bool,
    continues: bool,
    marked: usize,
    owned: bool,
    terminals: usize,
    renamable: bool,
    kept: &'a [crate::sidebar::SessionId],
    managed: bool,
    close_effect: CloseEffect,
    detached: usize,
    stopping: usize,
    named: bool,
    linked: bool,
    record: bool,
    ox_openable: bool,
    ox_live: bool,
    ox_own: bool,
    loose_rows: &'a [crate::sidebar::SessionId],
    references: &'a [String],
}

fn close_group_noun(total: usize, detached: usize, stopping: usize) -> &'static str {
    if detached == 0 && stopping == 0 { "terminals" }
    else if detached == total { "conversation views" }
    else { "sessions" }
}

fn close_group_label(total: usize, detached: usize, stopping: usize) -> &'static str {
    match close_group_noun(total, detached, stopping) {
        "terminals" => "Close its terminals",
        "conversation views" => "Close its conversation views",
        _ => "Close its sessions",
    }
}

fn stop_group_message(label: &str, total: usize, detached: usize, stopping: usize) -> String {
    let terminated = total - detached - stopping;
    let counted = |count, singular: &str, plural: &str| format!("{count} {}", if count == 1 { singular } else { plural });
    let mut parts = Vec::new();
    if terminated > 0 { parts.push(counted(terminated, "terminal", "terminals")); }
    parts.push(counted(stopping, "session", "sessions"));
    if detached > 0 { parts.push(counted(detached, "conversation view", "conversation views")); }
    let last = parts.pop().expect("a stopping session is counted");
    let objects = if parts.is_empty() { last } else { format!("{} and {last}", parts.join(", ")) };
    let work = if terminated == 0 { "Session work stops" } else { "Terminal and session work stops" };
    let kept = if detached == 0 { "" } else { "; work in conversation views is kept" };
    format!("Close {objects} in {label}? {work}{kept}. Conversation history is kept.")
}

fn row_menu_items(target: &crate::sidebar::panel::Target, facts: &MenuFacts<'_>) -> (String, Vec<Item>) {
    let (title, mut items) = target_menu_items(target, facts);
    let organized = !matches!(
        target,
        crate::sidebar::panel::Target::Reference { .. } | crate::sidebar::panel::Target::Participant { .. }
    );
    if facts.marked > 0 && organized {
        let mut selection = Vec::new();
        if !facts.read_only {
            selection.push(menu_row("Group selection", "/sidebar group-selection"));
        }
        selection.push(menu_row("Clear selection", "/sidebar clear-selection"));
        items.splice(0..0, selection);
    }
    (title, items)
}

fn target_menu_items(target: &crate::sidebar::panel::Target, facts: &MenuFacts<'_>) -> (String, Vec<Item>) {
    use crate::sidebar::panel::Target;
    let read_only = facts.read_only;
    match target {
        Target::Heading { group: None, label } => (label.clone(), Vec::new()),
        Target::Heading { group, label } => {
            let found = group
                .as_deref()
                .and_then(|id| facts.groups.iter().position(|other| other.id == id));
            let archived = found.is_some_and(|at| facts.groups[at].archived);
            let mut items = Vec::new();
            if !archived && !read_only {
                items.push(menu_row("Rename group", "/sidebar rename"));
                if found.is_some() {
                    items.push(menu_row("Edit memo", "/sidebar memo"));
                }
            }
            items.push(menu_row("Group details", "/sidebar details"));
            if !read_only {
                items.push(menu_row("Group history", "/sidebar history"));
            }
            if let Some(at) = found.filter(|_| !read_only) {
                if at > 0 {
                    items.push(menu_row("Move group up", "/sidebar move-up"));
                }
                if at + 1 < facts.groups.len() {
                    items.push(menu_row("Move group down", "/sidebar move-down"));
                }
                items.push(menu_row("Hide", "/sidebar hide"));
                items.push(if archived {
                    menu_row("Restore", "/sidebar restore")
                } else {
                    menu_row("Ungroup", "/sidebar ungroup")
                });
                if !archived {
                    items.push(menu_row("Archive group", "/sidebar archive"));
                }
            }
            if found.is_some_and(|at| !archived && !facts.groups[at].nodes.is_empty()) && (!read_only || facts.record) {
                items.push(menu_row(canonical_save::SAVE_GROUP, "/sidebar save-group"));
            }
            if facts.terminals > 0 {
                items.push(menu_row(close_group_label(facts.terminals, facts.detached, facts.stopping), "/sidebar close-group"));
            }
            (label.clone(), items)
        }
        Target::Session { group, node, session } => {
            let mut items = Vec::new();
            if facts.owned || facts.resumable || facts.ox_openable {
                items.push(menu_row("Open", "/sidebar open"));
            }
            if !read_only {
                items.push(menu_row("Select chat", "/sidebar select"));
            }
            if facts.resumable {
                items.push(menu_row("Resume in a terminal", "/sidebar resume"));
            }
            if facts.continues {
                items.push(menu_row("Continue in another harness", "/sidebar continue"));
            }
            if facts.ox_live && !facts.ox_own {
                items.push(menu_row("Watch in side panel", "/sidebar watch"));
            }
            if !read_only && facts.renamable {
                items.push(menu_row("Rename", "/sidebar rename"));
                if facts.named {
                    items.push(menu_row("Clear name", "/sidebar clear-name"));
                }
            }
            if facts.linked {
                items.push(menu_row("Copy link", "/sidebar copy-link"));
            }
            if facts.record {
                items.push(menu_row(canonical_save::SAVE_CONVERSATION, "/sidebar save-conversation"));
            } else if facts.owned && crate::sidebar::model::is_terminal(&session.provider) {
                items.push(menu_row("Save output as MD", "/sidebar save-output"));
            }
            if !read_only {
                if group.is_some() && node.is_some() {
                    items.push(menu_row("Edit memo", "/sidebar memo"));
                }
                items.push(menu_row("Create group with this chat", "/sidebar group"));
                if group.is_none()
                    && !facts.kept.contains(session)
                    && !crate::sidebar::model::is_terminal(&session.provider)
                {
                    items.push(menu_row("Keep in Sessions", "/sidebar keep"));
                }
                let word = if group.is_some() { "Move to" } else { "Add to" };
                for other in facts
                    .groups
                    .iter()
                    .filter(|other| !other.archived && group.as_deref() != Some(other.id.as_str()))
                {
                    items.push(menu_row(
                        &format!("{word} {}", other.label),
                        &format!("/sidebar add {}", other.id),
                    ));
                }
                if node.is_some() {
                    items.push(menu_row("Indent", "/sidebar indent"));
                    items.push(menu_row("Outdent", "/sidebar outdent"));
                    items.push(menu_row("Move subtree up", "/sidebar move-up"));
                    items.push(menu_row("Move subtree down", "/sidebar move-down"));
                    items.push(menu_row("Flatten subtree", "/sidebar flatten"));
                    items.push(menu_row("Remove entry and promote children", "/sidebar remove"));
                    for other in facts.groups.iter().filter(|other| {
                        !other.archived
                            && group.as_deref() != Some(other.id.as_str())
                            && !other.nodes.iter().any(|placed| &placed.session == session)
                    }) {
                        items.push(menu_row(
                            &format!("Also add to {}", other.label),
                            &format!("/sidebar also {}", other.id),
                        ));
                    }
                }
                if let Some(at) = facts.kept.iter().position(|kept| kept == session).filter(|_| group.is_none()) {
                    if at > 0 {
                        items.push(menu_row("Move session up", "/sidebar move-up"));
                    }
                    if at + 1 < facts.kept.len() {
                        items.push(menu_row("Move session down", "/sidebar move-down"));
                    }
                    items.push(menu_row("Remove saved entry", "/sidebar forget"));
                }
            }
            let runs = crate::sidebar::model::is_terminal(&session.provider) || facts.owned;
            if !read_only && group.is_none() && runs && facts.loose_rows.contains(session) {
                if !facts.kept.contains(session) {
                    let terminal = crate::sidebar::model::is_terminal(&session.provider);
                    let section: Vec<&crate::sidebar::SessionId> = facts
                        .loose_rows
                        .iter()
                        .filter(|row| crate::sidebar::model::is_terminal(&row.provider) == terminal)
                        .collect();
                    let at = section.iter().position(|row| *row == session).unwrap_or_default();
                    if at > 0 {
                        items.push(menu_row(window_controller::MOVE_TERMINAL_UP, "/sidebar move-terminal-up"));
                    }
                    if at + 1 < section.len() {
                        items.push(menu_row(window_controller::MOVE_TERMINAL_DOWN, "/sidebar move-terminal-down"));
                    }
                }
                items.push(menu_row(window_controller::HIDE_TERMINAL, "/sidebar hide"));
            }
            if facts.managed {
                items.push(menu_row(facts.close_effect.label(), "/sidebar close"));
            } else if facts.ox_live {
                items.push(menu_row("Stop live root", "/sidebar stop"));
            }
            (ROW_MENU_TITLE.to_owned(), items)
        }
        Target::Reference { id, label } => {
            let mut items = Vec::new();
            if !read_only {
                if let Some(at) = facts.references.iter().position(|mounted| mounted == id) {
                    if at > 0 {
                        items.push(menu_row(window_controller::MOVE_REFERENCE_UP, "/sidebar move-up"));
                    }
                    if at + 1 < facts.references.len() {
                        items.push(menu_row(window_controller::MOVE_REFERENCE_DOWN, "/sidebar move-down"));
                    }
                    items.push(menu_row(window_controller::REMOVE_REFERENCE, "/sidebar remove-reference"));
                }
            }
            (label.clone(), items)
        }
        Target::Participant { .. } => {
            (window_controller::PARTICIPANT_TITLE.to_owned(), vec![menu_row("Open", "/sidebar open")])
        }
    }
}

const GRANT_WATCH: Duration = Duration::from_secs(180);

fn grant_on(grants: &crate::terminal_source::ProgramGrants, grant: &str) -> bool {
    match grant {
        "full-disk" => grants.full_disk_access,
        "screen-recording" => grants.screen_recording,
        "accessibility" => grants.accessibility,
        _ => false,
    }
}

fn program_grant_items(grants: Option<&crate::terminal_source::ProgramGrants>) -> Vec<Item> {
    let mut items: Vec<Item> = [
        ("Full Disk Access", "settings full-disk", "programs read every folder, other apps' data too", "Enter adds Monolex PTY"),
        ("Screen & System Audio Recording", "ask screen-recording", "programs capture the screen and its sound", "Enter asks macOS"),
        ("Accessibility", "ask accessibility", "programs click and type in other apps", "Enter asks macOS"),
    ]
    .into_iter()
    .map(|(label, action, lets, enter)| {
        let grant = action.split_whitespace().last().unwrap_or_default();
        Item {
            value: format!("/program-grants {action}"),
            label: label.to_owned(),
            description: match grants.map(|grants| grant_on(grants, grant)) {
                Some(true) => format!("Allowed · {lets}"),
                Some(false) => format!("Not allowed · {lets} · {enter}"),
                None => format!("Not known · {lets} · {enter}"),
            },
            ..Item::default()
        }
    })
    .collect();
    if let Some(bundle) = grants.filter(|grants| !grants.full_disk_access).and_then(|grants| grants.bundle.as_deref()) {
        items.push(Item {
            value: "/program-grants copy-path".to_owned(),
            label: "Copy Monolex PTY's path".to_owned(),
            description: format!("for the list's + and ⇧⌘G when you do not drag · {bundle}"),
            ..Item::default()
        });
    }
    items
}

fn menu_row(label: &str, value: &str) -> Item {
    Item {
        value: value.to_owned(),
        label: label.to_owned(),
        tone: match value {
            "/sidebar close" | "/sidebar close-group" | "/sidebar stop" => crate::selector::ItemTone::Destructive,
            "/sidebar remove" | "/sidebar forget" | "/sidebar remove-reference"
            | "/sidebar flatten" | "/sidebar ungroup" | "/sidebar archive" => crate::selector::ItemTone::Caution,
            _ => crate::selector::ItemTone::Normal,
        },
        ..Item::default()
    }
}

pub(super) fn run(
    runtime_bin: Option<&Path>,
    extra: &[String],
    mode: device::Mode,
    source: Box<dyn crate::sidebar::SidebarSource>,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
    session_view: bool,
) -> Result<i32, String> {
    let (fresh, ordinary) = crate::fresh_startup::take_flag(extra)?;
    let fresh = fresh.map(|path| crate::fresh_startup::Launch::read(&path)).transpose()?;
    let (new, mut ordinary): (Vec<String>, Vec<String>) = ordinary.into_iter().partition(|argument| argument == "--new");
    let start = PendingRootStart::chosen(&mut ordinary);
    let holding = ordinary.iter().position(|argument| argument == "--session")
        .and_then(|at| Some((at + 1, crate::sessions::holding_conversation(ordinary.get(at + 1)?)?)));
    if let Some((at, journal)) = &holding {
        ordinary[*at] = journal.to_string_lossy().into_owned();
    }
    let mut frame = EntryFrame::open_for(mode, &[ENTRY_MASTHEAD])?;
    let initial = match if fresh.is_some() { Ok(None) } else { crate::live::named_client(runtime_bin, &ordinary) } {
        Ok(client) => client,
        Err(error) => {
            frame.transcript.show_error(&error);
            None
        }
    };
    let fresh = fresh.map(Some).or((!new.is_empty() && initial.is_none()).then_some(None));
    run_shell(runtime_bin, initial, fresh, start, holding.is_some(), mode, frame, source, terminals, control, session_view)
}

pub(super) fn run_client(
    runtime_bin: Option<&Path>,
    client: RuntimeClient,
    mode: device::Mode,
    source: Box<dyn crate::sidebar::SidebarSource>,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
    session_view: bool,
) -> Result<i32, String> {
    let frame = EntryFrame::open_for(mode, &[ENTRY_MASTHEAD])?;
    run_shell(runtime_bin, Some(client), None, None, false, mode, frame, source, terminals, control, session_view)
}

pub(super) enum Exit {
    Code(i32),
    Disconnected(String),
}

fn run_shell(
    runtime_bin: Option<&Path>,
    mut candidate: Option<RuntimeClient>,
    mut fresh: Option<Option<crate::fresh_startup::Launch>>,
    mut start: Option<PendingRootStart>,
    mut tasks: bool,
    mode: device::Mode,
    mut frame: EntryFrame,
    mut source: Box<dyn crate::sidebar::SidebarSource>,
    mut terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
    session_view: bool,
) -> Result<i32, String> {
    let mut frontend = crate::frontend_control::Driver::default();
    frontend.control = control;
    let mut workspace_sources = workspace_controller::State::take(&mut *terminals);
    #[cfg(feature = "work-model")]
    let mut work_model_source = terminals.take_work_model();
    #[cfg(feature = "work-model")]
    let mut work_model = None;
    let cleanup = crate::rpc::Cleanup::default();
    let mut drafts = Drafts::default();
    let mut role_handoff = None;
    let mut create_context_handoff = None;
    let mut management_handoff = management_controller::Handoff::default();
    let mut pending_terminal_requests = std::collections::VecDeque::new();
    let mut ui_extensions = ui_extension_controller::State::default();
    let bin = runtime_bin.unwrap_or(Path::new(""));
    let mut reopen: Option<String> = None;
    let mut recovering_draft = None;
    let mut observe = None;
    loop {
        for notice in cleanup.poll() {
            frame.transcript.show_status(&notice);
        }
        let prepared = match candidate.take() {
            Some(mut client) => {
                #[cfg(unix)]
                if !client.supports_interactive_view() {
                    client.retire(&cleanup);
                    frame.transcript.show_error(
                        "Host has no persistent socket; use --once for stdio-only hosts",
                    );
                    continue;
                }
                client.prepare_ui(cleanup.clone());
                match PreparedSession::load(bin, client) {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        frame.transcript.show_error(&error);
                        cleanup.poll();
                        continue;
                    }
                }
            }
            None => PreparedSession::unattached(bin, std::mem::take(&mut frame.transcript)),
        };
        #[cfg(not(unix))]
        let prepared = {
            let mut prepared = prepared;
            if !prepared.client.is_unattached() && !prepared.client.is_persistent() {
                prepared.transcript.show_status(
                    "Local stdio session: closing this view stops its runtime; saved history can be resumed.",
                );
            }
            prepared
        };
        let unattached = prepared.client.is_unattached();
        let mut ui = UiLoop::new(prepared, source, cleanup.clone());
        ui.session_view = session_view;
        ui.recovering_draft = recovering_draft.take();
        ui.frontend = frontend;
        ui.outer_focus = ui.frontend.state.as_ref().and_then(|state| state.focused);
        ui.terminals = terminals;
        ui.ui_extensions = std::mem::take(&mut ui_extensions);
        ui.workspace_sources = workspace_sources;
        #[cfg(feature = "work-model")]
        {
            ui.work_model_source = work_model_source;
            ui.work_model_design = work_model;
        }
        ui.drafts = drafts;
        ui.restore_management_handoff(management_handoff);
        ui.restore_role_handoff(role_handoff);
        ui.create_context_pending = create_context_handoff;
        ui.making = std::mem::take(&mut pending_terminal_requests);
        let key = ui.draft_key();
        ui.drafts.restore(&key, &mut ui.input);
        if mode.is_normal_buffer() {
            ui.transcript.tools_expanded = true;
        }
        ui.configured_mode = mode;
        ui.device = frame.into_device();
        if session_view {
            if unattached {
                ui.transcript.clear_header();
                if fresh.is_none() && ui.recovering_draft.is_none() {
                    ui.pick_session("");
                }
            }
        } else {
            ui.auto_open_sidebar();
            if unattached {
                ui.open_sidebar_for_entry();
            }
        }
        if std::mem::take(&mut tasks) && !unattached && ui.management.is_none() {
            ui.open_management();
        }
        if let Some(launch) = fresh.take() {
            ui.pending_root_start = start.take();
            ui.begin_selection(SelectionTarget::New { bin: bin.to_path_buf(), cwd: None, launch });
        } else if let Some(start) = start.take().filter(|_| !unattached) {
            ui.apply_pending_root_start(start)?;
        }
        if let Some(session) = reopen.take() {
            ui.begin_selection(SelectionTarget::Reopen { bin: bin.to_path_buf(), session });
        }
        if let Some(path) = observe.take() {
            ui.begin_selection(SelectionTarget::Observe { path });
        }
        match ui.run() {
            Ok(Exit::Code(code)) => {
                cleanup.close();
                return Ok(code);
            }
            Err(error) if is_terminal_disconnect_str(&error) => {
                cleanup.close();
                return Ok(0);
            }
            Err(error) => {
                cleanup.close();
                return Err(error);
            }
            Ok(Exit::Disconnected(error)) => {
                if session_view {
                    recovering_draft = Some(ui.draft_key());
                    observe = ui.client.socket_path().map(Path::to_path_buf);
                }
                reopen = (!session_view && !bin.as_os_str().is_empty()
                    && ui.profile.has(ox_protocol::ui::Capability::HostSessionReopenV1)
                    && uuid::Uuid::parse_str(&ui.profile.session.id).is_ok())
                    .then(|| ui.profile.session.id.clone());
                ui.selection = None;
                management_handoff = ui.take_management_handoff(true);
                role_handoff = ui.take_role_handoff();
                create_context_handoff = ui.take_create_context_handoff();
                let step_cancelled = ui.offer_step.take().map(|step| step.cancelled_by_restart());
                ui.new_session = None;
                ui.terminals.cancel_new_session_options();
                pending_terminal_requests = std::mem::take(&mut ui.making);
                ui.unbind();
                ui.ui_extensions.release_view();
                ui_extensions = std::mem::take(&mut ui.ui_extensions);
                ui.observe_frontend();
                ui.fail_frontend_transient("Runtime disconnected before presentation adoption");
                frontend = std::mem::take(&mut ui.frontend);
                ui.close_native();
                ui.drop_host_surfaces();
                ui.transcript.clear_busy();
                ui.transcript.show_error(&if session_view {
                    format!("Runtime disconnected: {error}. Open a session with /resume.")
                } else if reopen.is_some() {
                    format!("Runtime disconnected: {error}. Reading this session again; Esc stops, and a row or New works now.")
                } else {
                    format!("Runtime disconnected: {error}. Pick a row in the sidebar, or New to start one.")
                });
                ui.drafts.save(ui.draft_key(), &ui.input);
                drafts = std::mem::take(&mut ui.drafts);
                source = std::mem::replace(
                    &mut ui.source, Box::new(crate::sidebar::source::NoSource),
                );
                terminals = std::mem::replace(
                    &mut ui.terminals, Box::new(crate::terminal_source::NoTerminals),
                );
                workspace_sources = std::mem::take(&mut ui.workspace_sources);
                #[cfg(feature = "work-model")]
                {
                    work_model = ui.work_model_design.take();
                    work_model_source = ui.work_model_source.take();
                }
                let device = std::mem::replace(&mut ui.device, idle_device());
                frame = EntryFrame::from_device(device, std::mem::take(&mut ui.transcript));
                if let Some(notice) = step_cancelled {
                    frame.transcript.show_warning(&notice);
                }
                if !ui.ready.is_empty() || !ui.pending.is_empty() || !ui.held_input.is_empty() {
                    frame.transcript.show_warning("Pending input discarded after runtime disconnect");
                }
            }
        }
    }
}

const NO_CHAT: &str = "This terminal has no attributable AI session.";

const NO_RESUME: &str = "Nothing here can resume this session in a terminal";

fn entry_transcript() -> Transcript {
    let mut transcript = Transcript::default();
    transcript.load_look();
    if crate::hotkeys::editorial_shell() {
        let profile=RuntimeClient::unattached(std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned()).profile().clone();
        crate::hotkeys::paint_header(&mut transcript,&profile);
    } else { transcript.record(std::iter::once(crate::hotkeys::logo()).chain([ENTRY_MASTHEAD.to_owned(), crate::hotkeys::entry_keys()].into_iter().filter(|line| !line.is_empty()))); }
    transcript
}

fn idle_device() -> device::Device {
    device::Device::Sticky {
        held: false,
        terminal_hold: None,
        inset: 0,
        source: device::InsetSource::None,
    }
}

fn content_of<'a>(
    native: Option<&'a crate::native_surface::SurfaceFrame>,
    tty: bool,
    chat: Option<&'a display_controller::Conversation>,
    waiting: Option<&'a [String]>,
) -> Option<compose::ContentView<'a>> {
    native
        .map(compose::ContentView::Native)
        .or_else(|| waiting.filter(|_| tty).map(compose::ContentView::Document))
        .or_else(|| chat.map(|chat| compose::ContentView::Conversation(chat.transcript(), chat.stamp())))
        .or_else(|| waiting.map(compose::ContentView::Document))
}

impl UiLoop {
    pub(super) fn current_ox_flavor(&self) -> &'static str {
        if self.profile.host.generation == "v1" { "oxv1-cli" } else { "ox-cli" }
    }

    pub(super) fn current_ox_provider(&self) -> &'static str {
        if self.profile.host.generation == "v1" { "oxv1" } else { "ox" }
    }

    pub(super) fn active_session(&self) -> Option<crate::sidebar::SessionId> {
        self.bound_row().or_else(|| {
            (!self.client.is_unattached() && !self.transcript.session_id.is_empty()).then(|| {
                self.sidebar
                    .as_ref()
                    .and_then(crate::sidebar::panel::SidebarPanel::on_screen)
                    .filter(|id| id.native_id == self.transcript.session_id)
                    .unwrap_or_else(|| {
                        crate::sidebar::SessionId::new(
                            self.current_ox_provider(),
                            self.current_ox_flavor(),
                            &self.transcript.session_id,
                        )
                    })
            })
        })
    }

    pub(super) fn local_ox_root_bin(&self, offer: &str) -> Option<PathBuf> {
        if !self.workspace_local_roots()
            || self.terminals.offer_requires_choices(offer)
            || offer.starts_with("harness:")
            || offer.starts_with("sdk:")
            || offer.contains("worktree")
        {
            return None;
        }
        let provider = self.terminals.offer_provider(offer)?;
        crate::live::bin_for_provider(&provider, &self.runtime_bin)
    }

    fn observe_frontend(&mut self) {
        use crate::frontend_control::FrontendState;
        if self.frontend.control.is_none() { return; }
        let local=self.workspace_local_roots();
        let session = local.then(||self.bound.as_ref().map(|bound| bound.session.clone())
            .or_else(|| self.sidebar.as_ref().and_then(crate::sidebar::panel::SidebarPanel::on_screen))
            .or_else(|| (!self.client.is_unattached() && !self.transcript.session_id.is_empty())
                .then(|| crate::sidebar::SessionId::new(self.current_ox_provider(), self.current_ox_flavor(), &self.transcript.session_id)))).flatten();
        self.frontend.observe(FrontendState {
            revision: 0, session,
            view: if self.native.is_some() { crate::sidebar::ViewMode::Tty } else { crate::sidebar::ViewMode::Chat },
            focused: self.outer_focus, focus_generation: 0,
            pending: self.workspace_sources.pending.is_some() || self.selection.is_some() || self.pending_bind.is_some() || !self.making.is_empty() || self.frontend.pending.is_some()
                || self.create_review.is_some() || self.offer_step.is_some() || self.create_context_pending.is_some(),
            read_only: !local || self.workspace_sources.pending.is_some() || self.source.read_only() || self.window_kept_elsewhere().is_some()
                || self.bound.as_ref().is_some_and(|bound| bound.stored) || self.preview_only(),
            sessions_visible: local && self.sidebar.as_ref().is_some_and(|panel| !panel.is_folded()),
            history_group: self.history_shown.as_ref().filter(|_| local && self.overlay.as_ref()
                .is_some_and(|overlay| overlay.title == GROUP_HISTORY_TITLE)).map(|shown| shown.group.clone()),
        });
    }

    fn complete_frontend(&mut self, outcome: crate::frontend_control::FrontendOutcome) {
        let Some(pending) = self.frontend.pending.take() else { return; };
        self.observe_frontend();
        self.frontend.complete(pending.command_id, outcome);
    }

    fn reject_frontend(&mut self, reason: impl Into<String>) {
        self.complete_frontend(crate::frontend_control::FrontendOutcome::Rejected { reason: reason.into() });
    }

    fn fail_frontend_transient(&mut self, reason: &str) {
        self.cancel_unsubmitted_create_review();
        if let Some(crate::frontend_control::Pending { effect: crate::frontend_control::Effect::Options { discarded, .. }
            | crate::frontend_control::Effect::DirectoryOffer { discarded }, .. }) = self.frontend.pending.as_mut() {
            *discarded = true;
        } else if !matches!(self.frontend.pending.as_ref().map(|p| &p.effect), Some(crate::frontend_control::Effect::Create { admitted: true })) {
            self.reject_frontend(reason);
        }
        self.frontend.pairing = None;
    }

    fn poll_frontend(&mut self) -> Result<(), String> {
        use crate::frontend_control::{Effect, FrontendAction as Action, FrontendOutcome as Outcome, Pairing, Pending, Preparation};
        if self.frontend.control.is_none() { return Ok(()); }
        self.settle_frontend();
        self.observe_frontend();
        for _ in 0..8 {
            let free = self.workspace_sources.pending.is_none() && self.frontend.pending.is_none() && self.making.is_empty();
            let held = if free { self.frontend.held.pop_front() } else { None };
            let Some(request) = held.or_else(|| self.frontend.control.as_mut().and_then(|control| control.poll())) else { break; };
            if (self.workspace_sources.pending.is_some() || !self.making.is_empty())
                && !matches!(request.action, Action::CancelPreparation) {
                self.frontend.held.push_back(request);
                continue;
            }
            if !self.workspace_local_roots() {
                self.frontend.complete(request.command_id, Outcome::Rejected { reason: "Local frontend cannot act on this workspace source; return to the local workspace".into() });
                continue;
            }
            if matches!(request.action, Action::CancelPreparation) {
                if let Some(preview) = self.frontend.prepared.take().and_then(|prepared| prepared.preview) {
                    self.terminals.cancel_create_preparation(&preview);
                }
                if let Some(Pending { effect: Effect::Options { discarded, .. } | Effect::DirectoryOffer { discarded }, .. }) = self.frontend.pending.as_mut() {
                    *discarded = true;
                }
                self.frontend.complete(request.command_id, Outcome::Applied);
                continue;
            }
            if self.frontend.pending.is_some() {
                self.frontend.held.push_back(request);
                continue;
            }
            let command_id = request.command_id;
            match request.action {
                #[cfg(feature = "work-model-design")]
                Action::WorkModelDesignIntent { intent } => {
                    let outcome=match self.work_model_control_intent(intent){Ok(())=>Outcome::Applied,Err(reason)=>Outcome::Rejected{reason}};
                    self.frontend.complete(command_id,outcome);
                }
                #[cfg(feature = "work-model-design")]
                Action::OpenWorkModelDesign => {
                    let outcome = match self.open_work_model_design() {
                        Ok(()) => Outcome::Applied,
                        Err(reason) => Outcome::Rejected { reason },
                    };
                    self.frontend.complete(command_id, outcome);
                }
                Action::OfferDirectory { choice } => {
                    if self.source.read_only() || self.frontend.prepared.is_some() || self.create_context_pending.is_some()
                        || self.create_review.is_some() || self.offer_step.is_some() || self.create_chooser.is_some() || !self.making.is_empty() {
                        self.frontend.complete(command_id, Outcome::Rejected { reason: "Native create already owns the request slot".into() }); continue;
                    }
                    self.terminals.read_offers();
                    match self.terminals.begin_directory_offer(&choice) {
                        Ok(()) => self.frontend.pending = Some(Pending { command_id, effect: Effect::DirectoryOffer { discarded: false } }),
                        Err(reason) => self.frontend.complete(command_id, Outcome::Rejected { reason }),
                    }
                }
                Action::PrepareDirectoryCreate { offer, directory_token } => {
                    if self.source.read_only()
                        || self.create_review.is_some() || self.create_context_pending.is_some() || self.create_chooser.is_some()
                        || self.offer_step.is_some() || !self.making.is_empty() {
                        self.frontend.complete(command_id, Outcome::Rejected { reason: "Native review or read-only presentation owns the slot".into() }); continue;
                    }
                    if let Some(preview) = self.frontend.prepared.take().and_then(|prepared| prepared.preview) {
                        self.terminals.cancel_create_preparation(&preview);
                    }
                    let result = if self.terminals.directory_offers(&directory_token).iter().any(|o| o.name == offer) {
                        self.terminals.preview_directory_create(&offer, &directory_token)
                    } else { Err("Exact directory offer is absent".into()) };
                    match result {
                        Ok(preview) => {
                            self.frontend.prepared = Some(Preparation { offer, context: None, preview: Some(preview.clone()), directory_token: Some(directory_token) });
                            self.frontend.complete(command_id, Outcome::Prepared { preview: Some(preview) });
                        },
                        Err(reason) => self.frontend.complete(command_id, Outcome::Rejected { reason }),
                    }
                }
                Action::BeginDirectoryCreate { offer, directory_token, preview, policy } => {
                    self.frontend.pending = Some(Pending { command_id, effect: Effect::Create { admitted: false } });
                    if self.source.read_only() || !self.bind_admitted()
                        || self.create_review.is_some() || self.create_context_pending.is_some() || self.offer_step.is_some() || self.create_chooser.is_some() {
                        self.reject_frontend("Native directory create admission is unavailable"); continue;
                    }
                    if !self.frontend.prepared.as_ref().is_some_and(|p| p.offer == offer && p.context.is_none()
                        && p.directory_token.as_ref() == Some(&directory_token) && p.preview.as_ref() == Some(&preview)) {
                        self.reject_frontend("Directory create differs from its exact retained owner preview"); continue;
                    }
                    self.frontend.prepared = None;
                    match policy {
                        crate::frontend_control::DirectoryReviewPolicy::NativeReview => {
                            if let Err(reason) = self.frontend_create_review(&offer, None, preview) { self.reject_frontend(reason); }
                            else if let Some(pending) = self.frontend.pending.as_ref() { self.frontend.complete(pending.command_id.clone(), Outcome::AwaitingUser); }
                        },
                        crate::frontend_control::DirectoryReviewPolicy::OwnerAuthorizedStartup => {
                            let (cols, rows) = self.native_size();
                            match self.terminals.begin_create_reviewed(&offer, None, &preview, cols, rows) {
                                Ok(()) => { self.creating = true; self.making.push_back(Instant::now()); },
                                Err(reason) => self.reject_frontend(reason),
                            }
                        },
                    }
                    self.settle_frontend();
                }
                Action::SelectSession(session) => {
                    self.frontend.pending = Some(Pending { command_id, effect: Effect::Select(session.clone()) });
                    if !self.bind_admitted() { self.reject_frontend("Current owner refuses a session switch"); continue; }
                    self.open_sidebar_for_entry();
                    let owned = &self.terminals;
                    let open = self.sidebar.as_mut().and_then(|panel|
                        panel.request_open(&session, &mut self.sides, &mut self.transcript, &|id| owned.owns(id)));
                    if open.is_none() { self.reject_frontend("Session row cannot be opened (missing, held, stale or unavailable)"); continue; }
                    self.sidebar_request(open)?;
                    self.settle_frontend();
                }
                Action::ShowSessions => {
                    self.show_sidebar();
                    self.observe_frontend();
                    let adopted = self.sidebar.as_ref().is_some_and(|panel|
                        !panel.is_folded() && self.sides.focused() == Some(panel.slice()));
                    self.frontend.complete(command_id, if adopted { Outcome::Applied }
                        else { Outcome::Rejected { reason: "Sessions sidebar unavailable".into() } });
                }
                Action::ShowHistory { group_id } => {
                    let known = self.sidebar.as_ref().is_some_and(|panel| panel.tree().groups.iter().any(|group| group.id == group_id));
                    if !known { self.frontend.complete(command_id, Outcome::Rejected { reason: "Exact history group is absent from the accepted tree".into() }); continue; }
                    match self.source.begin_history(&group_id, None) {
                        Ok(token) => {
                            self.history_shown = None;
                            self.source_actions.push_back(Asked { token, marks: false, memo: None });
                            self.frontend.pending = Some(Pending { command_id, effect: Effect::History { group: group_id, token } });
                            self.dirty = true;
                        }
                        Err(reason) => self.frontend.complete(command_id, Outcome::Rejected { reason }),
                    }
                }
                Action::ReadCreateOptions { session } => {
                    if self.create_context_pending.is_some() || self.create_review.is_some() || self.offer_step.is_some()
                        || self.create_chooser.is_some() || !self.making.is_empty() || self.frontend.prepared.is_some() {
                        self.frontend.complete(command_id, Outcome::Rejected { reason: "Create or context read already owns the request slot".into() }); continue;
                    }
                    self.terminals.read_offers();
                    match session {
                        None => {
                            let offers = crate::new_presentation::ordered(self.terminals.as_ref(),self.terminals.offers());
                            self.frontend.complete(command_id, Outcome::CreateOptions { offers, context: None });
                        }
                        Some(session) if self.terminals.owns(&session) => match self.terminals.begin_create_context(&session) {
                            Ok(()) => self.frontend.pending = Some(Pending { command_id, effect: Effect::Options { session, discarded: false } }),
                            Err(reason) => self.frontend.complete(command_id, Outcome::Rejected { reason }),
                        },
                        Some(_) => self.frontend.complete(command_id, Outcome::Rejected { reason: "Exact source session is no longer owned".into() }),
                    }
                }
                Action::PrepareCreate { offer, context } => {
                    if self.create_review.is_some() || self.create_context_pending.is_some() || self.create_chooser.is_some()
                        || self.offer_step.is_some() || !self.making.is_empty() {
                        self.frontend.complete(command_id, Outcome::Rejected { reason: "Native create or context read already owns the slot".into() }); continue;
                    }
                    if let Some(preview) = self.frontend.prepared.take().and_then(|prepared| prepared.preview) {
                        self.terminals.cancel_create_preparation(&preview);
                    }
                    let result = self.validate_frontend_create(&offer, context.as_ref()).and_then(|()|
                        self.terminals.preview_create(&offer, context.as_ref()));
                    match result {
                        Ok(preview) => {
                            self.frontend.prepared = Some(Preparation { offer, context, preview: preview.clone(), directory_token: None });
                            self.frontend.complete(command_id, Outcome::Prepared { preview });
                        }
                        Err(reason) => self.frontend.complete(command_id, Outcome::Rejected { reason }),
                    }
                }
                Action::BeginCreate { offer, context, preview } => {
                    self.frontend.pending = Some(Pending { command_id, effect: Effect::Create { admitted: false } });
                    if let Err(reason) = self.validate_frontend_create(&offer, context.as_ref()) { self.reject_frontend(reason); continue; }
                    if !self.bind_admitted() { self.reject_frontend("Create admission refused by current owner"); continue; }
                    if self.create_review.is_some() || self.create_chooser.is_some() || self.offer_step.is_some() || self.create_context_pending.is_some() {
                        self.reject_frontend("Native create review already owns the UI"); continue;
                    }
                    let prepared = self.frontend.prepared.as_ref();
                    if preview.is_some() || prepared.is_some() {
                        let exact = prepared.is_some_and(|p| p.offer == offer && p.context == context && p.preview == preview && p.directory_token.is_none());
                        if !exact { self.reject_frontend("Create does not match the exact retained preparation"); continue; }
                    }
                    self.frontend.prepared = None;
                    if let Some(preview) = preview {
                        if let Err(reason) = self.frontend_create_review(&offer, context, preview) { self.reject_frontend(reason); }
                    } else if let Some(context) = context {
                        let captured = self.terminals.offers_in(&context).into_iter().find(|item| item.name == offer).expect("validated offer");
                        if !self.review_create_captured(captured, Some(context.clone())) {
                            let (cols, rows) = self.native_size();
                            match self.terminals.begin_create_in(&offer, &context, cols, rows) {
                                Ok(()) => { self.creating = true; self.making.push_back(Instant::now()); }
                                Err(reason) => self.reject_frontend(reason),
                            }
                        }
                    } else { self.place_new(); self.begin_create(&offer); }
                    if self.create_review.is_some() || self.offer_step.is_some() || self.create_chooser.is_some() {
                        if let Some(pending) = self.frontend.pending.as_ref() {
                            self.frontend.complete(pending.command_id.clone(), Outcome::AwaitingUser);
                        }
                    }
                    self.settle_frontend();
                }
                Action::ConfirmPresentationBinding { pairing_id, candidate_label, expiry } => {
                    let bounded = |text: &str| !text.chars().any(char::is_control);
                    if !bounded(&pairing_id) || !bounded(&candidate_label) || expiry <= Instant::now()
                        || expiry.saturating_duration_since(Instant::now()) > Duration::from_secs(300)
                        || self.overlay.is_some() || self.create_review.is_some() || self.offer_step.is_some()
                        || self.management.is_some() || self.role_child.is_some() || self.create_context_pending.is_some()
                        || self.create_chooser.is_some() || self.selection.is_some() || !self.making.is_empty() {
                        self.frontend.complete(command_id, Outcome::Rejected { reason: "Pairing challenge expired, invalid or native UI occupied".into() }); continue;
                    }
                    self.frontend.pairing = Some(Pairing { pairing_id, label: candidate_label, expiry,
                        revision: self.frontend.revision(),
                        focus_generation: self.frontend.state.as_ref().map_or(0, |state| state.focus_generation),
                        painted: false });
                    self.frontend.pending = Some(Pending { command_id, effect: Effect::Pairing });
                    if let Some(pending) = self.frontend.pending.as_ref() {
                        self.frontend.complete(pending.command_id.clone(), Outcome::AwaitingUser);
                    }
                    self.dirty = true;
                }
                Action::CancelPreparation => unreachable!(),
            }
            self.observe_frontend();
        }
        self.poll_frontend_options();
        Ok(())
    }

    fn poll_frontend_options(&mut self) {
        use crate::frontend_control::{Effect, FrontendOutcome};
        if let Some(Effect::DirectoryOffer { discarded }) = self.frontend.pending.as_ref().map(|p| &p.effect) {
            let discarded = *discarded;
            let Some(result) = self.terminals.poll_directory_offer() else { return; };
            if discarded { self.complete_frontend(FrontendOutcome::Cancelled); return; }
            match result {
                Ok(mut offer) => {
                    offer.offers=crate::new_presentation::ordered(self.terminals.as_ref(),offer.offers);
                    self.complete_frontend(FrontendOutcome::DirectoryOffered { offer });
                },
                Err(reason) => self.reject_frontend(reason),
            }
            return;
        }
        let Some(Effect::Options { session, discarded }) = self.frontend.pending.as_ref().map(|p| &p.effect) else { return; };
        let session = session.clone();
        let discarded = *discarded || !self.terminals.owns(&session);
        let Some(result) = self.terminals.poll_create_context() else { return; };
        if discarded { self.complete_frontend(FrontendOutcome::Cancelled); return; }
        match result {
            Ok(context) if context.target.provider == session.provider && context.target.flavor == session.flavor
                && context.target.session_id == session.native_id && self.terminals.can_create_in(&context) => {
                let offers = crate::new_presentation::ordered(self.terminals.as_ref(),self.terminals.offers_in(&context));
                self.complete_frontend(FrontendOutcome::CreateOptions { offers, context: Some(context) });
            }
            Ok(_) => self.reject_frontend("Owner returned a different or unsupported source context"),
            Err(reason) => self.reject_frontend(reason),
        }
    }

    fn validate_frontend_create(&self, offer: &str, context: Option<&crate::terminal_source::CreateContext>) -> Result<(), String> {
        let offers = match context {
            Some(context) if self.terminals.can_create_in(context) => self.terminals.offers_in(context),
            Some(_) => return Err("Captured create context is unavailable".into()),
            None => self.terminals.offers(),
        };
        if offers.iter().any(|item| item.name == offer) { Ok(()) }
        else { Err("Exact create offer is unavailable".into()) }
    }

    fn settle_frontend(&mut self) {
        use crate::frontend_control::{Effect, FrontendOutcome};
        if self.frontend.pairing.as_ref().is_some_and(|pairing|
            pairing.expiry <= Instant::now() || pairing.revision != self.frontend.revision()) {
            self.frontend.pairing = None;
            self.reject_frontend("Presentation pairing expired or selection changed");
            self.dirty = true;
        }
        let Some(pending) = self.frontend.pending.as_mut() else { return; };
        match &mut pending.effect {
            Effect::Select(session) => {
                let actual = self.bound.as_ref().map(|bound| bound.session.clone())
                    .or_else(|| self.sidebar.as_ref().and_then(crate::sidebar::panel::SidebarPanel::on_screen));
                if actual.as_ref() == Some(session) && self.selection.is_none() {
                    self.complete_frontend(FrontendOutcome::Applied);
                } else if self.selection.is_none() { self.reject_frontend("Requested session was not adopted"); }
            }
            Effect::Create { admitted } => {
                if !self.making.is_empty() { *admitted = true; }
                else if !*admitted && self.create_review.is_none() && self.offer_step.is_none() && self.create_chooser.is_none() {
                    self.reject_frontend("Create review cancelled or create was not admitted");
                }
            }
            Effect::History { .. } | Effect::Pairing | Effect::Options { .. } | Effect::DirectoryOffer { .. } => {},
        }
    }

    fn frontend_created(&mut self, result: &Result<crate::sidebar::SessionId, String>) {
        use crate::frontend_control::{Effect, FrontendOutcome};
        if !matches!(self.frontend.pending.as_ref().map(|p| &p.effect), Some(Effect::Create { .. })) { return; }
        match result {
            Ok(session) if self.bound.as_ref().is_some_and(|bound| !bound.stored && &bound.session == session) =>
                self.complete_frontend(FrontendOutcome::Applied),
            Ok(session) => self.complete_frontend(FrontendOutcome::CreatedNotAdopted { session: session.clone(),
                reason: format!("Terminal {} exists but its presentation was not adopted", session.selector()) }),
            Err(reason) => self.reject_frontend(reason.clone()),
        }
    }

    fn frontend_pairing_rows(&mut self) -> Option<Vec<String>> {
        let (width, height) = self.create_review_geometry(&self.footer_chrome());
        let pairing = self.frontend.pairing.as_mut()?;
        let lines = ["Confirm this presentation".to_owned(), pairing.label.clone(),
            format!("Pairing: {}", pairing.pairing_id), "Enter confirms this window · Esc cancels".into()];
        let rows: Vec<String> = lines.iter().flat_map(|line| crate::paint::wrap_cols(line, width.max(1))).collect();
        pairing.painted = width >= 24 && height >= rows.len();
        Some(rows.into_iter().take(height).collect())
    }

    fn frontend_pairing_event(&mut self, event: Event) {
        if matches!(event, Event::Resize(..)) {
            if let Some(pairing) = self.frontend.pairing.as_mut() { pairing.painted = false; }
            self.dirty = true;
        }
        let Event::Key(key) = event else { return; };
        if key.kind == KeyEventKind::Release { return; }
        if key.code == KeyCode::Esc {
            self.frontend.pairing = None;
            self.complete_frontend(crate::frontend_control::FrontendOutcome::Cancelled);
        } else if key.code == KeyCode::Enter {
            self.observe_frontend();
            let accepted = self.frontend.pairing.as_ref().is_some_and(|pairing|
                pairing.painted && pairing.expiry > Instant::now() && pairing.revision == self.frontend.revision()
                    && self.frontend.state.as_ref().is_some_and(|state| state.focus_generation > pairing.focus_generation))
                && self.outer_focus == Some(true);
            if accepted {
                self.frontend.pairing = None;
                self.complete_frontend(crate::frontend_control::FrontendOutcome::Applied);
            }
        }
        self.dirty = true;
    }

    fn new(
        prepared: PreparedSession,
        source: Box<dyn crate::sidebar::SidebarSource>,
        cleanup: crate::rpc::Cleanup,
    ) -> Self {
        let PreparedSession {
            mut client,
            profile,
            mut transcript,
            catalog,
            commands,
            history,
            paged,
            runtime_bin,
        } = prepared;
        let glyph_scope=crate::glyphs::bind(profile.has(ox_protocol::ui::Capability::NerdFontV1));
        transcript.refresh_glyphs();
        client.finish_preparation();
        transcript.editorial_resources = crate::editorial::is_ox(&profile);
        transcript.editorial_startup = crate::editorial::is_ox(&profile) && !transcript.has_conversation();
        crate::hotkeys::refresh_header(&mut transcript, &profile);
        if !crate::editorial::is_ox(&profile) && profile.header.is_empty() {
            crate::changelog::maybe_startup(&mut transcript);
        }
        let (design, diagnostic) = crate::card_designs::load_committed();
        transcript.set_card_design(design);
        if let Some(diagnostic) = diagnostic { transcript.show_warning(&diagnostic); }
        let (commands_ending, commands_ended) = std::sync::mpsc::channel();
        let composer=crate::composer_packs::capture();
        crate::composer_style::set(composer.effective().cloned());
        crate::hotkeys::refresh_header(&mut transcript,&profile);
        for problem in composer.diagnostics(){transcript.show_warning(problem);}
        let leader=crate::settings::leader();
        let composer_keys=crate::composer_keys::Resolved::configured(&leader);
        Self {
            session_view: false,
            recovering_draft: None,
            #[cfg(feature = "work-model")]
            work_model_design: None,
            #[cfg(feature = "work-model")]
            work_model_source: None,
            #[cfg(feature = "work-model")]
            work_body: None,
            #[cfg(feature = "work-model")]
            work_background: false,
            #[cfg(feature = "work-model")]
            work_ended: false,
            #[cfg(feature = "work-model")]
            work_input_sent: false,
            #[cfg(feature = "work-model")]
            work_deferred_history: None,
            ui_extensions: Default::default(),
            notes: crate::composer_notes::Host::new(crate::settings::composer_notes()),
            note_drafts: Default::default(),
            note_sent: None,
            note_reason: None,
            frontend: Default::default(),
            terminal_input: Default::default(),
            activity: crate::activity::Status::with_runtime(crate::resolve_runtime_bin().unwrap_or_default()),
            client,
            profile,
            transcript,
            input: LineEditor::default(),
            overlay: None,
            workzone_picker: None,
            _glyph_scope:glyph_scope,
            composer_picker: None,
            plan_review: None,
            side_question: None,
            queue_editor:None,
            card_fold:None,
            turn_selection:Default::default(),
            card_picker: None,
            packs_manager: None,
            card_scroll_hold: None,
            palette: None,
            login_providers: None,
            catalog,
            commands,
            history,
            paged,
            scroll: 0,
            last_escape: None,
            last_sigint: None,
            dirty: true,
            prev_frame: Vec::new(),
            prev_body: 0,
            prev_keys: Vec::new(),
            prev_size: (0, 0),
            view: super::Viewport::standard(80, 24),
            sides: super::sides::Sides::default(),
            sidebar: None,
            source,
            watch: None,
            leader,
            composer_keys,
            auto_chat: crate::settings::auto_chat(),
            folded: crate::settings::roots_folded(),
            cover: None,
            refocus_sidebar: false,
            list_keys: Default::default(),
            prev_folded_cells: 0,
            prev_right_reopen: 0..0,
            prev_command: None,
            prev_footer_rows: Vec::new(),
            surfaces: crate::host_surfaces::HostSurfaces::default(),
            sides_painted: 0,
            relisted: Instant::now(),
            zone_basis: None,
            breath_owed: None,
            prev_scrollbar: None,
            prev_rail: false,
            prev_soft_wraps: Vec::new(),
            prev_prefix_cells: Vec::new(),
            prev_source_suffixes: Vec::new(),
            prev_tabs: Vec::new(),
            prev_source_maps: Vec::new(),
            prev_response_sources: Vec::new(),
            select: MouseSelect::default(),
            select_clear_at: None,
            prev_overlay: compose::OverlayHits::default(),
            right_clicks: std::collections::HashSet::new(),
            passthrough: crate::settings::right_click_passthrough_modifier().unwrap_or(None),
            history_shown: None,
            change_reading: None,
            change_shown: None,
            spent: None,
            menu_object: None,
            acting_on: None,
            divider_press: None,
            sidebar_press: None,
            selection: None,
            closing_notice: None,
            arrival: None,
            continuing: false,
            tasks_after_open: false,
            answer_after_open: false,
            reopening: false,
            starting: false,
            sought: None,
            read_instead: None,
            held_elsewhere: None,
            company_after_open: None,
            cleanup,
            drafts: Drafts::default(),
            ready: Default::default(),
            held_input: Default::default(),
            hold_active: false,
            pastes: Default::default(),
            role_child_held: None,
            held_makes: Default::default(),
            dropped: None,
            typed_at: None,
            commands_ended,
            commands_ending,
            loop_wake: None,
            source_actions: Default::default(),
            memo_drafts: Default::default(),
            section_memo_edit: None,
            roots_snapshot: RootSnapshot::new(),
            role_child: None,
            management: None,
            management_drafts: Default::default(),
            management_form_drafts: Default::default(),
            management_pending:None,management_notice:None,
            closing_effects: Default::default(),
            management_uncertain: Vec::new(),
            native: None,
            terminal_split: None,
            native_frame: None,
            outer_focus: None,
            grant_watch: None,
            last_input: Instant::now(),
            follow_said: None,
            tty: Default::default(),
            saves: canonical_save::Saves::default(),
            recent: recent_sessions::Recent::default(),
            unheld: Default::default(),
            questions: Default::default(),
            family: session_family::State::default(),
            terminals: Box::new(crate::terminal_source::NoTerminals),
            workspace_sources: Default::default(),
            native_setup: crate::native_runtime_setup::NativeOxSetup::new(),
            setup_native: false,
            runtimes_return: None,
            opening_views: Default::default(),
            opening_runtimes: None,
            bound: None,
            parked_chats: Vec::new(),
            parked_roots: Vec::new(),
            #[cfg(feature = "work-model")]
            parked_work_socket: None,
            pending_root_start: None,
            resuming: None,
            resume_review: None,
            changed_review: false,
            review_prompt: None,
            creating: false,
            create_review: None,
            create_chooser: None,
            create_context_pending: None,
            new_harness_group:None,
            creating_group:None,
            offer_step: None,
            new_session: None,
            making: Default::default(),
            display: None,
            cached_windows: std::collections::HashMap::new(),
            explicit_tty: std::collections::BTreeSet::new(),
            view_revision: 0,
            conversation: None,
            display_next: Instant::now() + Duration::from_secs(1),
            content_geometry: None,
            runtime_bin,
            device: device::Device::Sticky {
                held: false,
                terminal_hold: None,
                inset: 0,
                source: device::InsetSource::None,
            },
            configured_mode: device::Mode::Sticky,
            overlay_from_scroll: false,
            parked: None,
            pending: std::collections::VecDeque::new(),
            rendering_ledger: RenderingLedger::default(),
            last_work_anim: Instant::now(),
            notifier: crate::notify::Notifier::default(),
            notified_reads: 0,
            divider_drag: None,
            initial_view_asked: false,
            initial_view_loaded: false,
            restore_view: None,
            initial_view_cancelled: false,
            bind_generation: 0,
            pending_bind: None,
            resume_face: None,
            taken_back: None,
            view_said: false,
            said_view: None,
        }
    }

    fn check_stream_commit_gate(&mut self, now: Instant) {
        if self
            .transcript
            .has_unprojected_stream(self.rendering_ledger.projected_stream_gen)
        {
            let elapsed = now.saturating_duration_since(self.rendering_ledger.last_projected_at);
            if elapsed >= crate::settings::stream_gate_duration() || !self.transcript.streaming {
                self.transcript.flush_deltas();
                self.rendering_ledger.projected_stream_gen = self.transcript.stream_generation;
                self.rendering_ledger.last_projected_at = now;
                self.dirty = true;
            }
        } else if !self.transcript.has_pending_stream() {
            self.rendering_ledger.projected_stream_gen = self.transcript.stream_generation;
        }
    }

    fn run(&mut self) -> Result<Exit, String> {
        if let Some(waker) = event::poll_waker() {
            let (landed, ended) = (waker.clone(), waker.clone());
            self.terminals.set_wake(std::sync::Arc::new(move || {
                let _ = waker.wake();
            }));
            self.source.set_wake(std::sync::Arc::new(move || {
                let _ = landed.wake();
            }));
            self.loop_wake = Some(std::sync::Arc::new(move || {
                let _ = ended.wake();
            }));
        }
        if let Some(wake) = self.loop_wake.as_ref() {
            crate::rpc::set_wake(wake.clone());
            self.roots_snapshot.set_wake(wake.clone());
            self.notes.set_wake(wake.clone());
        }
        if let (Some(provider), Some(wake)) = (self.workspace_sources.provider.as_mut(), self.loop_wake.as_ref()) {
            provider.set_wake(wake.clone());
        }
        #[cfg(feature = "work-model")]
        self.start_work_model_source();
        if let (Some(control), Some(wake)) = (self.frontend.control.as_mut(), self.loop_wake.as_ref()) {
            control.set_wake(wake.clone());
        }
        crate::theme::set_runtime_facts(self.terminals.runtime_display());
        crate::theme::start_watcher(self.loop_wake.clone());
        self.observe_frontend();
        let key_diagnostics:Vec<_>=self.leader.key_diagnostics().iter().chain(self.composer_keys.diagnostics.iter()).collect();
        if let Some(first) = key_diagnostics.first() {
            let more = key_diagnostics.len() - 1;
            let more = if more > 0 { format!(" (+{more} more in /hotkeys)") } else { String::new() };
            self.transcript.show_status(&format!("Settings {first}{more}"));
        }
        if let Err(reason) = crate::settings::right_click_passthrough_modifier() {
            self.transcript.show_warning(&format!("Settings {reason}"));
        }
        self.commit_settled()?;
        if let Err(error) = self.draw() {
            if is_terminal_disconnect_str(&error) {
                return Ok(Exit::Code(0));
            }
            return Err(error);
        }
        self.sync_cursor_style();
        self.dirty = false;
        loop {
            self.device.ensure_output()?;
            if self.transcript.editorial_startup && !self.transcript.editorial_loaded && crate::editorial::ready()
                && self.input.is_empty() && !self.transcript.has_conversation() && self.overlay.is_none() {
                self.transcript.editorial_loaded = true;
                crate::hotkeys::refresh_header(&mut self.transcript, &self.profile);
                self.dirty = true;
            }
            if crate::theme::previewing() && !self.overlay.as_ref().is_some_and(crate::selector::Overlay::is_theme_picker) { crate::theme::cancel_preview(); }
            if let Some(update) = crate::theme::poll_watcher() {
                if update.changed {
                    self.transcript.refresh_code_theme();
                    crate::hotkeys::refresh_header(&mut self.transcript, &self.profile);
                    self.transcript.refresh_tool_cards();
                    self.refresh_create_order();
                    self.refresh_navigation_overlay();
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.restyle(&mut self.sides);
                    }
                    self.prev_frame.clear();
                    self.dirty = true;
                }
                if let Some(problem) = update.problem { self.transcript.show_error(&problem); self.dirty = true; }
            }
            for notice in self.cleanup.poll() {
                self.transcript.show_status(&notice);
                self.dirty = true;
            }
            self.poll_source_action()?;
            self.poll_runtime_plugins();
            self.poll_runtime_manage();
            self.poll_card_design_picker();
            self.poll_packs();
            self.poll_runtime_setup()?;
            self.poll_workspace_sources();
            self.poll_terminal_split();
            #[cfg(feature = "work-model")]
            self.poll_work_model_source();
            self.poll_frontend()?;
            self.poll_after_navigation()?;
            self.poll_role_child();
            self.poll_plan_review();
            self.poll_turn_selection();
            self.poll_side_question();
            self.poll_management();
            self.poll_native();
            self.poll_cwd();
            self.poll_display();
            self.poll_parked_roots();
            self.refresh_conversation();
            self.poll_surface_later();
            self.poll_list_keys()?;
            self.poll_ui_extensions();
            self.poll_pastes();
            self.poll_notes();
            self.poll_created();
            self.poll_held_makes();
            self.poll_continued();
            self.poll_create_context();
            self.poll_offer_step();
            self.poll_new_session_options();
            self.poll_saves();
            self.device.ensure_output()?;
            self.poll_recent()?;
            self.poll_unheld();
            self.poll_questions();
            self.poll_family()?;
            self.poll_commands();
            self.keep_resume_on_state_row();
            self.report_view();
            self.report_looking();
            if self.workspace_local_roots() {
                if let Some(error) = self.roots_snapshot.poll() {
                    self.transcript.show_warning(&format!("Root discovery stale: {error}"));
                    self.dirty = true;
                }
            }
            if let Err(error) = self.drain_runtime() {
                if !self.retain_bound_after_root_disconnect(&error) {
                    return Ok(Exit::Disconnected(error));
                }
            }
            if self.commit_settled()? {
                self.dirty = true;
            }
            if self.transcript.has_header()
                && self.transcript.header_step != crate::hotkeys::first_step(&self.transcript, &self.profile) {
                crate::hotkeys::refresh_header(&mut self.transcript, &self.profile);
                self.dirty = true;
            }
            if let Some(company) = self.transcript.choose_model_of.take() {
                let wanted = std::mem::take(&mut self.transcript.wanted_model);
                if self.client.is_unattached() {
                    let typed = self.transcript.typed_key.take();
                    self.start_default_root();
                    self.company_after_open = self.selection.is_some().then_some((company, wanted, typed));
                } else {
                    self.apply_action(KeyAction::PickModel(wanted))?;
                    if let Some(overlay) = self.overlay.as_mut() { overlay.set_browser_category(&company); }
                }
            }
            if crate::model_picker::poll(&mut self.transcript, &mut self.overlay, Instant::now()) {
                self.dirty = true;
            }
            if poll_asking(&mut self.client, &mut self.transcript, &mut self.overlay)? {
                self.dirty = true;
            }
            if self.dirty {
                if let Some(overlay) = self.overlay.as_mut() {
                    overlay.model_scope(&self.transcript);
                }
            }
            self.ready
                .extend(self.terminal_input.expired(Instant::now()));
            if let Some(event) = self.ready.pop_front().filter(|event| !self.typed_before_keys_moved(event)) {
                if typeahead(&event) { self.typed_at = Some(Instant::now()); }
                match self.dispatch(event) {
                    Ok(Some(code)) => return Ok(Exit::Code(code)),
                    Ok(None) => {}
                    Err(error) if error == crate::rpc::UNATTACHED => {
                        self.transcript.show_warning(&error);
                        self.dirty = true;
                    }
                    Err(error) if error.starts_with("rpc ") => {
                        if !self.retain_bound_after_root_disconnect(&error) {
                            return Ok(Exit::Disconnected(error));
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
            self.poll_selection()?;
            self.settle_frontend();
            self.observe_frontend();
            let work_frame = self.transcript.work_next_frame();
            let work_cadence = self.transcript.work_cadence_frame();
            let animate = [work_frame, self.sides.next_frame(), self.bound_loading_frame()]
                .into_iter()
                .flatten()
                .min();
            if !self.transcript.streaming {
                self.refresh_offers();
            }
            if !self.transcript.streaming || self.relisted.elapsed() >= RELIST_IN_A_TURN {
                self.relisted = Instant::now();
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.relist(
                        &mut self.sides,
                        self.source.as_mut(),
                        self.roots_snapshot.rows(),
                    );
                    self.dirty |= panel.refresh_announcement(&self.sides, &mut self.transcript);
                    let agents = panel.agents_at_work().filter(|_| self.bound.is_none());
                    self.dirty |= self.transcript.set_agents(agents);
                }
                self.follow_holder()?;
            }
            if !self.transcript.streaming {
                self.send_window_edits();
                self.say_sidebar_read();
                self.notify_turns();
                self.poll_prepared_bind();
                self.bind_initial_view();
                self.refresh_bound_path();
                if let Some(panel) = self.watch.as_mut() {
                    panel.tick(&mut self.sides);
                }
            }
            self.poll_activity();
            if let Some(code) = self.follow_turn() {
                return Ok(Exit::Code(code));
            }
            let before = self.sides.generation();
            if let Some(panel) = self.sidebar.as_mut() {
                panel.animate_status(&mut self.sides, self.outer_focus == Some(false));
            }
            let after = self.sides.generation();
            if after != before && before == self.sides_painted && !self.dirty {
                self.breath_owed = Some(after);
            } else if after != self.sides_painted {
                self.dirty = true;
            }
            if self.leader.expire(Instant::now()) {
                self.dirty = true;
            }
            if self.select_clear_at.is_some_and(|at| Instant::now() >= at) {
                self.select_clear_at = None;
                if !self.select.is_dragging() {
                    self.select.clear();
                    self.prev_frame.clear();
                }
                self.dirty = true;
            }
            let held = super::receipt::held(Instant::now());
            let wait = if (self.dirty && held.is_none()) || self.breath_owed.is_some() || !self.ready.is_empty() {
                Duration::ZERO
            } else if self.transcript.streaming
                || self.terminal_input.pending()
                || self.selection.is_some()
                || self.native.as_ref().is_some_and(|native| !native.wakes())
                || self.owes_a_response()
                || !self.ready.is_empty()
            {
                Duration::from_millis(16)
            } else {
                rest(animate)
            };
            let wait = held.map_or(wait, |left| wait.min(left));
            let wait = match self.leader.remaining(Instant::now()) {
                Some(left) => wait.min(left),
                None => wait,
            };
            let wait = match self.pastes.quiet_for(Instant::now()) {
                Some(left) => wait.min(left),
                None => wait,
            };
            let wait = match self.select_clear_at {
                Some(at) => wait.min(at.saturating_duration_since(Instant::now())),
                None => wait,
            };
            let wait = self.list_rests().map_or(wait, |left| wait.min(left));
            let wait = match self.autoscroll_tick(Instant::now()) {
                Some(next) => wait.min(next.saturating_duration_since(Instant::now())),
                None => wait,
            };
            let event = match self.pending.pop_front() {
                Some(event) => Some(event),
                None => match event::poll(wait) {
                    Ok(true) => match event::read() {
                        Ok(event) => Some(event),
                        Err(error) if is_terminal_disconnect_io(&error) => {
                            return Ok(Exit::Code(0))
                        }
                        Err(error) if terminal_input_refused(&error) => {
                            report_terminal_input_refusal(&mut self.transcript, &error);
                            self.dirty = true;
                            None
                        }
                        Err(error) => return Err(error.to_string()),
                    },
                    Ok(false) => None,
                    Err(error) if is_terminal_disconnect_io(&error) => return Ok(Exit::Code(0)),
                    Err(error) if terminal_input_refused(&error) => {
                        report_terminal_input_refusal(&mut self.transcript, &error);
                        self.dirty = true;
                        None
                    }
                    Err(error) => return Err(error.to_string()),
                },
            };
            if let Some(event) = event {
                if !matches!(event, Event::FocusGained | Event::FocusLost) {
                    self.last_input = Instant::now();
                }
                self.ready
                    .extend(self.terminal_input.push(event, Instant::now()));
            }
            let now = Instant::now();
            if self.transcript.expire_work_notice() {
                self.say_still_looking();
                self.dirty = true;
            }
            if work_frame_due(work_cadence, self.last_work_anim, now) {
                self.last_work_anim = now;
                self.refresh_task_clock_views();
                self.dirty = true;
            }
            self.check_stream_commit_gate(now);
            if let Some(breath) = self.breath_owed.take() {
                if !self.dirty && self.sides.generation() == breath {
                    match self.draw_breath() {
                        Ok(true) => {}
                        Ok(false) => self.dirty = true,
                        Err(error) if is_terminal_disconnect_str(&error) => return Ok(Exit::Code(0)),
                        Err(error) => return Err(error),
                    }
                } else {
                    self.dirty = true;
                }
            }
            if self.dirty && super::receipt::held(Instant::now()).is_none() {
                let drawn = crate::settings::within_frame(|| {
                    self.resize_native();
                    self.draw_frame()
                });
                if let Err(error) = drawn {
                    if is_terminal_disconnect_str(&error) {
                        return Ok(Exit::Code(0));
                    }
                    return Err(error);
                }
                self.sync_cursor_style();
                self.dirty = false;
                #[cfg(unix)]
                super::receipt::ask();
            }
        }
    }

    fn auto_open_sidebar(&mut self) {
        if !crate::settings::roots_panel_auto() || self.sidebar.is_some() {
            return;
        }
        let own = self.own_socket();
        let rows = self.frame_rows();
        let local_roots = self.workspace_local_roots();
        self.sidebar = Some(crate::sidebar::panel::SidebarPanel::open_scoped(
            &mut self.sides,
            rows,
            self.watch.is_some(),
            own.as_deref(),
            self.leader.mark(),
            local_roots,
        ));
        self.read_sidebar();
        self.sidebar_opened();
        if self.folded {
            if let Some(panel) = self.sidebar.as_mut() {
                panel.fold(&mut self.sides);
            }
        }
    }

    fn frame_rows(&self) -> usize {
        self.device
            .viewport(self.sides.widths())
            .map_or(usize::from(self.view.rows), |view| usize::from(view.rows))
    }

    fn read_sidebar(&mut self) {
        let roots = self.roots_snapshot.rows();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.reread(&mut self.sides, self.source.as_mut(), roots);
        }
        self.send_window_edits();
        self.say_sidebar_read();
    }


    fn say_sidebar_read(&mut self) {
        if let Some(error) = self
            .sidebar
            .as_mut()
            .and_then(crate::sidebar::panel::SidebarPanel::take_read_notice)
        {
            self.transcript
                .show_status(&format!("Sidebar: {error} · r in the sidebar reads it again"));
            self.dirty = true;
        }
    }

    fn notify_turns(&mut self) {
        let Some(panel) = self.sidebar.as_mut() else {
            return;
        };
        if panel.tree().revalidating { return; }
        if panel.reads() == self.notified_reads {
            return;
        }
        self.notified_reads = panel.reads();
        let turned = self.notifier.observe(panel.tree(), panel.on_screen().as_ref());
        let delivery = crate::settings::notify();
        let bell = crate::settings::notify_bell();
        if turned.is_empty() || (delivery == crate::notify::Delivery::Off && !bell) {
            return;
        }
        panel.set_notified(turned.first().map(|turned| turned.session.clone()));
        let chord = self.attention_chord();
        let label = turned.first().map(|turned| self.runtime_label(&turned.session)).unwrap_or_default();
        let Some(line) = crate::notify::toast(&turned, &label, chord.as_deref()) else {
            return;
        };
        let mut bytes = Vec::new();
        if delivery != crate::notify::Delivery::Off {
            self.transcript.show_status(&line);
            self.dirty = true;
        }
        if delivery == crate::notify::Delivery::Terminal {
            bytes.extend(crate::notify::osc9(&line, std::env::var_os("TMUX").is_some()));
        }
        if bell {
            bytes.extend_from_slice(crate::notify::BELL);
        }
        crate::notify::emit(&bytes);
    }

    fn report_view(&mut self) {
        if !self.initial_view_asked || self.sidebar.as_ref().is_some_and(|panel| panel.reads() == 0) {
            return;
        }
        let view = self.active_session().map(|bound| crate::sidebar::WindowView {
            bound,
            mode: if self.native.is_some() { crate::sidebar::ViewMode::Tty } else { crate::sidebar::ViewMode::Chat },
        });
        if self.view_said && self.said_view == view {
            return;
        }
        self.source.viewed(view.clone());
        self.view_said = true;
        self.said_view = view;
    }

    fn keep_taken_back(&mut self, session: crate::sidebar::SessionId, said: &str) {
        let warning = crate::palette::styled(&format!("{said} · [ Resume ] tries again"), crate::palette::Style::Stopped);
        self.transcript.show_status(&warning);
        self.taken_back = Some((session, warning));
        self.dirty = true;
    }

    fn keep_resume_on_state_row(&mut self) {
        if let Some(session) = self.resuming.clone() {
            self.taken_back = None;
            let phase = self
                .sidebar
                .as_ref()
                .and_then(|panel| panel.tree().session(&session))
                .and_then(crate::sidebar::model::resuming_phase)
                .map(str::to_owned);
            let face = phase.map_or_else(
                || bound_controller::RESUMING.to_owned(),
                |phase| format!("Resuming in a terminal · {phase}"),
            );
            if self.transcript.work_notice().is_none() || self.resume_face.as_deref() != Some(face.as_str()) {
                self.transcript.show_status(&face);
                self.resume_face = Some(face);
                self.dirty = true;
            }
            return;
        }
        self.resume_face = None;
        let Some((session, warning)) = &self.taken_back else {
            return;
        };
        if self.bound.as_ref().is_none_or(|bound| &bound.session != session) {
            self.taken_back = None;
            return;
        }
        if self.transcript.work_notice().is_none() {
            self.transcript.show_status(warning);
            self.dirty = true;
        }
    }

    fn bind_initial_view(&mut self) {
        if self.initial_view_asked || self.initial_view_cancelled || self.pending_bind.is_some()
            || self.sidebar.as_ref().is_none_or(|panel| panel.reads() == 0 || panel.tree().revalidating) {
            return;
        }
        if !self.initial_view_loaded {
            self.restore_view = self.source.initial_view();
            self.initial_view_loaded = true;
        }
        if self.restore_view.as_ref().is_some_and(|view| !self.terminals.restore_ready(&view.bound)) { return; }
        self.initial_view_asked = true;
        let Some(view) = self.restore_view.take() else {
            return;
        };
        let busy = self.bound.is_some()
            || self.create_review.is_some() || self.create_chooser.is_some()
            || self.create_context_pending.is_some() || self.offer_step.is_some()
            || !self.client.is_unattached()
            || self.selection.is_some()
            || self.hold_active
            || self.creating
            || self.resuming.is_some();
        if busy {
            return;
        }
        if !self.terminals.owns(&view.bound) {
            if self.workspace_local_roots()
                && matches!(
                    (view.bound.provider.as_str(), view.bound.flavor.as_str()),
                    ("ox", "ox-cli") | ("oxv1", "oxv1-cli")
                )
            {
                self.continue_root(view.bound, false);
                self.reopening = self.selection.is_some();
            }
            return;
        }
        let key = view.bound.selector();
        match view.mode {
            crate::sidebar::ViewMode::Tty => {
                self.explicit_tty.insert(key);
            }
            crate::sidebar::ViewMode::Chat => {
                self.explicit_tty.remove(&key);
            }
        }
        self.bind(view.bound);
    }

    fn attention_chord(&self) -> Option<String> {
        self.leader
            .key_of("open_notification_target")
            .map(|key| format!("{} {key}", self.leader.label()))
    }

    fn retry_sidebar(&mut self) {
        let queued = self.source.retry();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.retrying(&mut self.sides);
        }
        if !queued {
            self.read_sidebar();
        }
        self.dirty = true;
    }

    fn own_socket(&self) -> Option<PathBuf> {
        self.client.socket_path().map(Path::to_path_buf)
    }

    fn selection_copy_text(&self) -> Option<String> {
        if self.native.is_some() && self.select.ends().is_some() {
            if let Some(text) = self.held_copy_text() {
                return Some(text);
            }
        }
        let sel = super::selection::clip_to_body(self.select.bounds(), self.prev_body);
        super::selection::selection_text_sources(
            &self.prev_frame,
            &self.prev_soft_wraps,
            &self.prev_prefix_cells,
            &self.prev_source_suffixes,
            &self.prev_tabs,
            &self.prev_source_maps,
            &self.prev_response_sources,
            sel,
        )
    }

    fn switch_device(&mut self, mode: device::Mode, committed: usize) -> Result<(), String> {
        let already = match (&self.device, mode) {
            (device::Device::Sticky { .. }, device::Mode::Sticky) => true,
            (device::Device::Scroll(_), device::Mode::Scroll) => true,
            (device::Device::Inline(_), device::Mode::Inline) => true,
            _ => false,
        };
        if already {
            return Ok(());
        }
        self.device.release();
        self.device = device::Device::open(mode, committed)?;
        self.note_witness();
        self.prev_frame.clear();
        self.dirty = true;
        Ok(())
    }

    fn note_witness(&mut self) {
        if let Some(reason) = self.device.take_witness_notice() {
            self.transcript
                .show_status(&format!("resize witness off: {reason}"));
        }
    }

    fn park_device(&mut self) -> Result<(), String> {
        self.device.ensure_output()?;
        self.device.release();
        let sticky = device::Device::open(device::Mode::Sticky, 0)?;
        let displaced = std::mem::replace(&mut self.device, sticky);
        if matches!(displaced, device::Device::Inline(_)) {
            self.parked = Some(displaced);
        }
        self.prev_frame.clear();
        self.dirty = true;
        Ok(())
    }

    fn commit_settled(&mut self) -> Result<bool, String> {
        self.device.ensure_output()?;
        if self.native.is_some() || self.display.is_some() || self.waiting_rows().is_some() {
            return Ok(false);
        }
        let view = self.device.viewport(self.sides.widths())?;
        match &mut self.device {
            device::Device::Scroll(scroll) => scroll.commit_if_settled(view, &mut self.transcript),
            device::Device::Inline(inline) => inline.commit_if_settled(view, &mut self.transcript),
            device::Device::Sticky { .. } => Ok(false),
        }
    }

    fn footer_chrome(&self) -> compose::FooterChrome {
        compose::FooterChrome {
            command: true,
            folded: self.sidebar.is_some() && self.sidebar_out_of_sight(),
            source: self.workspace_source_label(),
            right_folded: self.view.right_zone().width == 0 || !self.ui_extensions.open,
            draft_empty: self.input.is_empty(),
            hint: self.leader.armed().then(|| {
                crate::hotkeys::leader_hints(
                    &self.leader,
                    self.leader_destination(),
                    self.native.is_some().then(|| (self.leader.literal(), self.leader.mark())),
                    !self.session_view,
                )
            }),
            button: self.view_button(),
            tty: self.native.is_some(),
            tty_unread: self.tty.lasting_words(),
            leader: self.leader.label().to_owned(),
            placeholder: self.bound_placeholder().or_else(|| {
                (self.session_view && self.client.is_unattached()).then(|| "/resume to choose a session".into())
            }),
            cwd: self.bound.as_ref().and_then(|bound| bound.path.clone()),
            status: self.bound_status(),
            selection: self.pending_selection_label(),
            delivery_notice:self.delivery_failure_notice(),
            notes: self.note_paint(),
        }
    }

    fn capture_command_targets(&mut self, chrome: &compose::FooterChrome) {
        self.prev_command = chrome.command.then(|| {
            let offset = compose::command_offset(self.view.main_width(), chrome);
            let room = compose::command_room(self.view.main_width(), chrome).saturating_sub(offset);
            let hits = if chrome.hint.is_some() {
                let (_, targets) = crate::hotkeys::leader_hint_layout(&self.leader,
                    self.leader_destination(), self.native.is_some().then(|| (self.leader.literal(), self.leader.mark())),
                    !self.session_view);
                targets.into_iter().enumerate().filter_map(|(index, (mut range, chord))| {
                    if index == 0 { range.end = range.end.min(room); }
                    (range.start < range.end && range.end <= room)
                        .then_some((range.start + offset..range.end + offset, CommandHit::Chord(chord)))
                }).collect()
            } else if let Some(selection) = chrome.selection.as_ref().filter(|_| !chrome.tty) {
                let start = offset + if self.transcript.hide_tool_activity { crate::paint::cells("tools hidden · ") } else { 0 };
                let end = start + crate::paint::cells(selection).min(room);
                vec![(start..end, CommandHit::Model)]
            } else {
                (chrome.draft_empty && chrome.selection.is_none())
                    .then(|| compose::hint_face(&chrome.leader, room))
                    .flatten()
                    .map(|face| vec![(offset..offset + crate::paint::cells(&face), CommandHit::Arm)])
                    .unwrap_or_default()
            };
            CommandTargets { prefix: self.leader.label().to_owned(), armed: self.leader.armed(), hits }
        });
    }

    fn command_hit(&self, row: usize, col: usize) -> Option<CommandHit> {
        (self.prev_footer_rows.last() == Some(&row)).then_some(())?;
        self.prev_command.as_ref()?.hits.iter().find(|(range, _)| range.contains(&col)).map(|(_, hit)| hit.clone())
    }

    fn press_command(&mut self, hit: CommandHit) -> Result<Option<i32>, String> {
        self.leader.expire(Instant::now());
        self.dirty = true;
        if !self.prev_command.as_ref().is_some_and(|painted| painted.prefix == self.leader.label() && painted.armed == self.leader.armed()) {
            return Ok(None);
        }
        match hit {
            CommandHit::Arm => { self.leader.arm_from_pointer(Instant::now()); Ok(None) }
            CommandHit::Chord(chord) => { self.leader.cancel(); self.leader_chord(chord) }
            CommandHit::Model => { self.leader.cancel(); self.editor_key(KeyEvent::new(KeyCode::Char('l'), lib_terminal_io::event::KeyModifiers::CONTROL)) }
        }
    }

    fn owes_a_response(&self) -> bool {
        #[cfg(feature = "work-model")]
        if self.work_model_owes_response() { return true; }
        self.terminal_split.is_some() || self.transcript.asking.is_some() || self.management_owes_response()||self.bound.as_ref().is_some_and(bound_controller::Bound::owes_a_reply)||self.saves.owes_a_reply()
            || self.recent.owes_a_reply()
            || self.unheld.waiting
            || self.questions.waiting
            || self.family.owes_a_reply()
            || self.ui_extensions.child_preview.as_ref().is_some_and(|preview| preview.waiting())
            || (self.loop_wake.is_none() && self.pastes.unread())
            || self.tty_owes_a_reply()
            || self.native_setup.owes_response()
    }

    fn leader_destination(&self) -> Option<&'static str> {
        self.view_button()
            .filter(|_| self.bound.is_some())
            .filter(|button| button.label != compose::BUTTON_BUSY)
            .map(|button| button.label)
    }

    fn view_button(&self) -> Option<compose::ViewButton> {
        if let Some(bound) = &self.bound {
            if bound.stored {
                if !self.resumes_in_a_terminal(&bound.session) {
                    return Some(compose::ViewButton { label: compose::BUTTON_CHAT_ONLY, enabled: false });
                }
                return Some(bound_controller::stored_button(
                    self.resuming.as_ref() == Some(&bound.session),
                ));
            }
            if !self.terminals.can_observe_native(&bound.session) {
                return Some(compose::ViewButton { label: compose::BUTTON_CHAT_ONLY, enabled: false });
            }
            if self.native.is_some() && self.native_frame.is_some() && self.preview_available() {
                return Some(compose::ViewButton { label: "Preview", enabled: true });
            }
            return Some(bound_controller::bound_button(
                self.native.is_some(),
                self.native_frame.is_none(),
                bound.link.as_ref(),
            ));
        }
        None
    }

    fn button_request(&self, row: usize, col: usize) -> bool {
        self.prev_footer_rows.last() == Some(&row)
            && self.view_button().is_some()
            && compose::button_hit(compose::view_button_width(self.view.main_width(), &self.footer_chrome()), col)
    }

    fn on_estimate(&self, row: usize, col: usize) -> bool {
        let Some(line) = self.transcript.activity_line().filter(|_| self.prev_footer_rows.contains(&row)) else { return false; };
        let painted = self.prev_frame.get(row).map(|text| crate::paint::strip_ansi(text)).unwrap_or_default();
        painted.find(&line.text).is_some_and(|at| {
            let start = crate::paint::cells(&painted[..at]);
            (start.saturating_sub(1)..=start + crate::paint::cells(&line.text)).contains(&col)
        })
    }

    fn press_view_button(&mut self) -> Result<(), String> {
        self.dirty = true;
        if self.bound.is_some() {
            self.press_bound_button();
            return Ok(());
        }
        if !self.client.is_unattached() {
            self.transcript
                .show_status("Direct OX surface — native Chat & TUI unified.");
            return Ok(());
        }
        self.transcript
            .show_status("This session has no terminal of its own — Chat only.");
        Ok(())
    }

    fn reset_display(&mut self) {
        self.reset_card_design_owner();
        self.ui_extensions.child_preview = None;
        self.display = None;
        self.conversation = None;
        self.transcript.restore_task_workzone();
        self.display_next = Instant::now();
    }

    fn draw_breath(&mut self) -> Result<bool, String> {
        crate::settings::within_frame(|| self.draw_breath_frame())
    }

    fn draw_breath_frame(&mut self) -> Result<bool, String> {
        let Some(basis) = self.zone_basis.as_ref() else { return Ok(false) };
        if self.transcript.pending_terminal_copy.is_some()
            || self.prev_frame.is_empty() || self.prev_keys.len() != basis.rows() {
            return Ok(false);
        }
        if self.device.viewport(self.sides.widths())? != self.view {
            return Ok(false);
        }
        super::render::draw_zone_cells(self.view, &self.sides, basis, &mut self.prev_keys, &mut std::io::stdout())?;
        let painted = std::mem::replace(&mut self.sides_painted, self.sides.generation());
        self.ui_extension_sides_moved(painted, self.sides_painted);
        Ok(true)
    }

    fn draw(&mut self) -> Result<(), String> {
        crate::settings::within_frame(|| self.draw_frame())
    }

    fn draw_frame(&mut self) -> Result<(), String> {
        let result=self.paint_frame();
        if result.is_ok() && self.opening_runtimes.as_ref().is_some_and(|source| source == &self.workspace_sources.current_key().unwrap_or_default())
            && self.overlay.as_ref().is_some_and(|overlay| overlay.kind == Kind::Runtimes)
            && !self.runtime_view_hidden() {
            self.terminals.opening_view_shown();
            if let Some(source) = self.opening_runtimes.take() { self.opening_views.insert(source); }
        }
        #[cfg(feature = "work-model")]
        if result.is_ok(){self.work_model_painted();}
        result
    }

    fn managing(&self) -> bool {
        self.bound_interaction_open() || self.frontend.pairing.is_some() || self.create_context_waiting() || self.offer_step.is_some() || self.create_chooser.is_some() || self.create_review.is_some() || self.management.is_some() || self.role_child.as_ref().is_some_and(|p| !p.dismissed)
    }

    fn paint_frame(&mut self) -> Result<(), String> {
        self.zone_basis = None;
        self.device.flush_terminal_copy(&mut self.transcript)?;
        self.keep_dropped();
        self.settle_cover()?;
        self.view = self.device.viewport(self.sides.widths())?;
        self.layout_ui_extension();
        self.view = self.device.viewport(self.sides.widths())?;
        self.ui_extension_allocation_notice();
        self.resize_card_comparison();
        #[cfg(feature = "work-model")]
        self.layout_work_model_sidebar();
        let rows = usize::from(self.view.rows);
        let watch = self.watch.is_some();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.resize(&mut self.sides, rows, watch);
            panel.paint_focus(&mut self.sides);
        }
        self.sides_painted = self.sides.generation();
        let chrome = self.footer_chrome();
        self.capture_command_targets(&chrome);
        self.prev_folded_cells = compose::command_offset(self.view.main_width(), &chrome);
        self.prev_right_reopen = compose::right_reopen_range(self.view.main_width(), &chrome);
        self.refresh_conversation();
        self.restore_card_scroll_hold();
        self.prepare_navigation_rail();
        let management_rows = self.bound_interaction_rows(&chrome).or_else(|| self.create_context_rows()).or_else(|| self.offer_step_rows(&chrome)).or_else(|| self.create_chooser_rows(&chrome)).or_else(|| self.create_review_rows(&chrome)).or_else(|| self.role_child_rows(&chrome)).or_else(|| self.management_rows_for_frame(&chrome));
        let pairing_rows = self.frontend_pairing_rows();
        let management_rows = pairing_rows.or(management_rows);
        let waiting = self.waiting_rows();
        #[cfg(feature = "work-model")]
        let design_canvas = self.work_model_canvas(&chrome)?;
        let native = native_controller::native_view(self.native_frame.as_ref(), &self.tty);
        let managing=self.managing();
        let paint_input=if managing{""}else{self.input.as_str()};
        let paint_cursor=if managing{0}else{self.input.cursor};
        let paint_overlay = if managing { None } else {
            self.overlay.as_ref().or_else(|| self.ui_extensions.child_preview.as_ref()
                .filter(|_| self.view.right_zone().width == 0).map(|preview| &preview.overlay))
        };
        let paint_palette=if managing{None}else{self.palette.as_ref()};
        let content = management_rows.as_deref().map(compose::ContentView::Document).or_else(|| content_of(
            native.as_deref(),
            self.native.is_some(),
            self.conversation.as_ref(),
            waiting.as_deref(),
        )).or_else(||(self.bound.is_none()&&self.turn_selection.root_preview()
            &&matches!(&self.device,device::Device::Scroll(_)|device::Device::Inline(_)))
            .then_some(compose::ContentView::TurnPreview(&self.transcript)));
        #[cfg(feature = "work-model")]
        let content = if managing { content } else { design_canvas.as_ref().map(compose::ContentView::WorkModel).or(content) };
        let painted_chat = matches!(content, Some(compose::ContentView::Conversation(..)));
        if let device::Device::Scroll(scroll) = &mut self.device {
            if let Some(content) = content {
                scroll.paint_content(
                    self.view,
                    &self.sides,
                    &self.transcript,
                    paint_input,
                    paint_cursor,
                    paint_overlay,
                    paint_palette,
                    crate::settings::autocomplete_max_visible(),
                    &chrome,
                    content,
                    &mut self.scroll,
                )?;
                self.content_geometry = Some(scroll.content_geometry());
                if painted_chat { self.deepen_bound_window(); }
                return Ok(());
            }
            return scroll.paint(
                self.view,
                &self.sides,
                &self.transcript,
                paint_input,
                paint_cursor,
                paint_overlay,
                paint_palette,
                crate::settings::autocomplete_max_visible(),
                &chrome,
            );
        }
        if let device::Device::Inline(inline) = &mut self.device {
            if let Some(content) = content {
                inline.paint_content(
                    self.view,
                    &self.sides,
                    &self.transcript,
                    paint_input,
                    paint_cursor,
                    paint_overlay,
                    paint_palette,
                    crate::settings::autocomplete_max_visible(),
                    &chrome,
                    content,
                    &mut self.scroll,
                )?;
                self.content_geometry = Some(inline.content_geometry());
                if painted_chat { self.deepen_bound_window(); }
                return Ok(());
            }
            return inline.paint(
                self.view,
                &self.sides,
                &self.transcript,
                paint_input,
                paint_cursor,
                paint_overlay,
                paint_palette,
                crate::settings::autocomplete_max_visible(),
                &chrome,
            );
        }
        let has_content = content.is_some();
        let passive_preview = if managing || paint_overlay.is_some() || paint_palette.is_some() { None } else { self.ui_extension_preview().cloned() };
        let geometry = super::render::draw_content(
            self.view,
            &self.sides,
            &self.transcript,
            paint_input,
            paint_overlay,
            paint_palette,
            paint_cursor,
            !managing,
            &mut self.scroll,
            &mut self.prev_frame,
            &mut self.prev_size,
            &mut self.prev_scrollbar,
            &mut self.prev_rail,
            &mut self.prev_soft_wraps,
            &mut self.prev_prefix_cells,
            &mut self.prev_source_suffixes,
            &mut self.prev_tabs,
            &mut self.prev_source_maps,
            &mut self.prev_response_sources,
            &mut self.prev_body,
            &mut self.prev_keys,
            &mut self.prev_footer_rows,
            &mut self.prev_overlay,
            if managing{None}else{self.select.bounds()},
            &chrome,
            content,
            passive_preview.as_ref(),
            self.ui_extensions.rail.as_mut(),
            Some(&mut self.zone_basis),
            &mut std::io::stdout(),
        )?;
        self.content_geometry = has_content.then_some(geometry);
        if painted_chat { self.deepen_bound_window(); }
        self.ui_extension_painted();
        self.card_design_frame_painted();
        Ok(())
    }

    fn drop_host_surfaces(&mut self) {
        crate::host_surfaces::Surfaces {
            table: &mut self.surfaces,
            sides: &mut self.sides,
        }
        .clear(&mut self.transcript);
    }

    fn drain_runtime(&mut self) -> Result<(), String> {
        if let Ok(Some(status)) = self.client.try_wait() {
            self.transcript.clear_busy();
            self.transcript
                .show_error(&format!("runtime rpc exited {status}"));
            self.drop_host_surfaces();
            self.prev_frame.clear();
            self.draw()?;
            return Err("runtime rpc exited".into());
        }
        for _ in 0..128 {
            let Some(line) = self.client.try_stderr() else {
                break;
            };
            self.transcript.paint_runtime_stderr(&line);
            self.prev_frame.clear();
            self.dirty = true;
        }
        let root_scroll=if let Some(panel)=self.role_child.as_mut().filter(|p| !p.dismissed){&mut panel.saved_scroll}else if let Some(panel)=self.management.as_mut(){&mut panel.scroll}else{&mut self.scroll};
        match super::runtime_events::drain_rpc_with_setup(
            &mut self.client,
            &mut self.transcript,
            root_scroll,
            &mut self.dirty,
            &mut self.prev_frame,
            crate::host_surfaces::Surfaces {
                table: &mut self.surfaces,
                sides: &mut self.sides,
            },
            self.paged.as_mut(),
            Some(&mut self.native_setup),
        ) {
            Ok(()) => {
                for text in self.transcript.take_replay_users() {
                    self.history.push(&text);
                }
                if let Some((generation, draft)) = self.transcript.navigation_refresh.take() {
                    let notice = self.transcript.navigation_notice.take();
                    if generation == self.transcript.session_generation {
                        refresh_state(&mut self.client, &mut self.transcript)?;
                        self.paged = crate::history::replay(
                            &mut self.client,
                            &mut self.transcript,
                            &self.profile,
                        )?;
                        if let Some(notice) = notice { self.transcript.show_status(&notice); }
                        if self.input.is_empty() {
                            self.input.set(draft);
                        } else if !draft.is_empty() {
                            self.history.push(&draft);
                        }
                        self.history.reset_browse();
                        for text in self.transcript.take_replay_users() {
                            self.history.push(&text);
                        }
                        self.scroll = 0;
                        self.prev_frame.clear();
                        self.dirty = true;
                    }
                }
                if self.profile.has(Capability::Resources)
                    && (self.transcript.skill_catalog.generation
                        != Some(self.transcript.session_generation)
                        || self.transcript.template_catalog.generation
                            != Some(self.transcript.session_generation))
                {
                    crate::resource_catalog::request(
                        &mut self.client,
                        &mut self.transcript,
                        false,
                    )?;
                }
                let skills_changed = std::mem::take(&mut self.transcript.skill_catalog.dirty);
                let templates_changed = std::mem::take(&mut self.transcript.template_catalog.dirty);
                if skills_changed || templates_changed {
                    self.catalog.skills = self
                        .transcript
                        .skill_catalog
                        .entries
                        .iter()
                        .map(|(name, path)| plugins::Resource {
                            name: name.clone(),
                            path: path.clone(),
                        })
                        .collect();
                    self.catalog.prompts = self
                        .transcript
                        .template_catalog
                        .entries
                        .iter()
                        .map(|(name, path)| plugins::Resource {
                            name: name.clone(),
                            path: path.clone(),
                        })
                        .collect();
                    self.commands = crate::resource_catalog::command_items(
                        &self.catalog,
                        &self.transcript,
                        &self.profile,
                    );
                    plugins::paint_startup(&mut self.transcript, &self.catalog, &self.profile);
                    self.palette = None;
                    self.dirty = true;
                }
                Ok(())
            }
            Err(error) => {
                self.transcript.clear_busy();
                self.transcript.show_error(&error);
                self.drop_host_surfaces();
                self.prev_frame.clear();
                let _ = self.draw();
                Err(error)
            }
        }
    }

    fn dispatch(&mut self, event: Event) -> Result<Option<i32>, String> {
        let had_overlay = self.overlay.is_some();
        let outcome = self.dispatch_event(event)?;
        if outcome.is_some() {
            return Ok(outcome);
        }
        let has_overlay = self.overlay.is_some();
        if !had_overlay && has_overlay {
            #[cfg(feature = "work-model")]
            self.work_model_cancel_preview("Native menu opened; layout preview cancelled");
            if self.device.is_scroll() {
                self.overlay_from_scroll = true;
                self.park_device()?;
            }
        } else if had_overlay && !has_overlay {
            self.overlay_closed()?;
        }
        Ok(None)
    }

    fn overlay_closed(&mut self) -> Result<(), String> {
        self.cancel_recent_updates();
        self.cancel_closed_new_session();
        self.native_control_overlay_closed();
        self.transcript.model_picker = None;
        self.menu_object = None;
        let from_scroll = std::mem::take(&mut self.overlay_from_scroll);
        let target = self.configured_mode;
        let parked = self.parked.take();
        match (target, parked) {
            (device::Mode::Inline, Some(inline)) => {
                self.device.release();
                self.device = inline;
                self.device.resume_from_overlay()?;
                self.note_witness();
                self.prev_frame.clear();
                self.dirty = true;
            }
            (target, parked) => {
                let committed = match target {
                    device::Mode::Scroll if from_scroll => match &parked {
                        Some(device::Device::Inline(inline)) => inline.settled_lines(),
                        _ => self.transcript.lines().len(),
                    },
                    device::Mode::Inline if from_scroll => self.transcript.lines().len(),
                    _ => 0,
                };
                drop(parked);
                self.switch_device(target, committed)?;
            }
        }
        Ok(())
    }

    fn dispatch_event(&mut self, event: Event) -> Result<Option<i32>, String> {
        #[cfg(feature = "work-model")]
        if let Event::Key(key) = &event {
            if key.kind == KeyEventKind::Release && self.work_model_key_release(*key) { return Ok(None); }
        }
        if let Event::Key(key) = &event {
            if key.kind != KeyEventKind::Release && self.overlay.is_none() && self.ui_extension_toggle(*key) { return Ok(None); }
        }
        if matches!(event, Event::Resize(..)) { self.ui_extensions.invalidate_paint(); }
        if self.overlay.is_none() && self.child_preview_event(&event) { return Ok(None); }
        if self.overlay.as_ref().is_some_and(|overlay| matches!(overlay.kind, Kind::RuntimeSetup | Kind::Key)) {
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => return self.overlay_key(key),
                Event::Paste(mut text) => {
                    if let Some(overlay) = self.overlay.as_mut() { overlay.push_filter(&text); }
                    zeroize::Zeroize::zeroize(&mut text);
                    self.dirty = true; return Ok(None);
                },
                Event::Mouse(mut mouse) => {
                    if self.device.owns_mouse() { if let Some(top) = self.device.top_row() {
                        if mouse.row >= top { mouse.row -= top; return self.overlay_mouse(mouse); }
                    } }
                    return Ok(None);
                },
                Event::Resize(..) | Event::FocusGained | Event::FocusLost => {},
                _ => return Ok(None),
            }
        }
        if self.resume_review.is_some() && self.overlay.is_none() && matches!(&event, Event::Key(key)
            if key.kind != KeyEventKind::Release && key.code == KeyCode::Esc) {
            self.resume_review = None;
            self.review_prompt = None;
            self.transcript.show_status("Resume cancelled. Your draft is kept.");
            self.dirty = true;
            return Ok(None);
        }
        if self.pending_bind.is_some() && matches!(&event, Event::Key(key)
            if key.kind != KeyEventKind::Release && (key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c') && key.modifiers.contains(lib_terminal_io::event::KeyModifiers::CONTROL)))) {
            self.cancel_prepared_bind();
            self.transcript.show_status("Opening cancelled");
            return Ok(None);
        }
        if matches!(event, Event::Resize(..)) {
            self.invalidate_create_review();
            if let Some(panel) = self.role_child.as_ref() { panel.invalidate_view(); }
        }
        if let Event::FocusGained | Event::FocusLost = event {
            let gained = matches!(event, Event::FocusGained);
            self.outer_focus = Some(gained);
            self.observe_frontend();
            if !gained {
                self.release_gesture();
            } else {
                self.grant_returned();
            }
            self.send_focus(gained);
            return Ok(None);
        }
        if self.frontend.pairing.is_some() {
            self.frontend_pairing_event(event);
            return Ok(None);
        }
        if self.create_context_waiting() {
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if key.code == KeyCode::Esc { self.discard_create_context(); }
                    return Ok(None);
                }
                Event::Resize(..) => {},
                _ => return Ok(None),
            }
        }
        if self.offer_step.is_some() {
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => return self.offer_step_key(key),
                Event::Resize(..) => {},
                _ => return Ok(None),
            }
        }
        if self.create_chooser.is_some() {
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => return self.create_chooser_key(key),
                Event::Resize(..) => {},
                _ => return Ok(None),
            }
        }
        if self.create_review.is_some() {
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => return self.create_review_key(key),
                Event::Resize(..) => {},
                _ => return Ok(None),
            }
        }
        if self.role_child.as_ref().is_some_and(|p| !p.dismissed) {
            match event {
                Event::Key(key) if key.kind != KeyEventKind::Release => return self.role_child_key(key),
                Event::Resize(..) => {},
                _ => return Ok(None),
            }
        }

        if self.bound_interaction_open() {
            return self.bound_interaction_event(event);
        }
        if self.management.is_some() {
            match event { Event::Key(key) if key.kind != KeyEventKind::Release => return self.management_key(key), Event::Paste(text)=>{self.management_paste(text);return Ok(None);}, Event::Mouse(mut mouse)=>{if self.device.owns_mouse(){if let Some(top)=self.device.top_row(){if mouse.row>=top{mouse.row-=top;self.management_mouse(mouse);}}}return Ok(None);},Event::Resize(..) => {self.invalidate_management_hits();}, _ => return Ok(None) }
        }
        let browsing_pending = self.pending_bind.is_some()
            && self.sidebar.as_ref().is_some_and(|panel| match &event {
                Event::Key(KeyEvent { code: KeyCode::Up | KeyCode::Down | KeyCode::Left
                    | KeyCode::Right | KeyCode::Home | KeyCode::End | KeyCode::PageUp
                    | KeyCode::PageDown | KeyCode::Enter, .. }) => self.sides.focused() == Some(panel.slice()) || self.list_steps(&event),
                Event::Mouse(mouse) => self.device.top_row().and_then(|top| mouse.row.checked_sub(top))
                    .and_then(|row| match self.view.hit(mouse.column, row) {
                        Hit::LeftZone { row, col } => self.sides.hit(Side::Left, usize::from(row), usize::from(col)),
                        Hit::RightZone { row, col } => self.sides.hit(Side::Right, usize::from(row), usize::from(col)),
                        _ => None,
                    }).is_some_and(|hit| hit.id == panel.slice()),
                _ => false,
            });
        let road_question = self.overlay.as_ref().is_some_and(|menu| menu.in_scope(bound_controller::RELEASE_TERMINAL)
            || menu.in_scope(bound_controller::RESUME_PLACEMENT) || menu.in_scope(bound_controller::RESUME_DESTINATIONS));
        let transition = !road_question && !matches!(event, Event::Resize(..)) && !self.list_steps(&event)
            && (self.selection.is_some()
                || (self.pending_bind.is_some() && !browsing_pending)
                || self.hold_active
                || self.creating
                || self.resuming.is_some()
                || self.resume_prompt_pending()
                || (self.native.is_some() && self.native_frame.is_none() && self.tty.unreadable().is_none()));
        if transition && self.leader.expire(Instant::now()) {
            self.dirty = true;
        }
        let leader = transition
            && matches!(&event, Event::Key(key) if key.kind != KeyEventKind::Release
                && (self.leader.armed() || self.leader.prefix_matches(*key)));
        if leader {
            self.cancel_transition();
            self.dirty = true;
        } else if transition {
            if let Event::Key(key) = &event {
                if self.native_frame.is_some()
                    && key.kind != KeyEventKind::Release
                    && key.modifiers == lib_terminal_io::event::KeyModifiers::CONTROL
                    && key.code == KeyCode::Char('c')
                {
                    self.native_key(*key);
                    return Ok(None);
                }
            }
            let now = Instant::now();
            match held_control(
                &event,
                self.input.is_empty(),
                self.held_input.is_empty(),
                self.last_sigint,
                now,
            ) {
                HeldControl::Quit => return Ok(Some(self.quit())),
                HeldControl::Ignore => return Ok(None),
                HeldControl::Cancel | HeldControl::Interrupt => {
                    if matches!(&event, Event::Key(key) if key.code == KeyCode::Char('c')) {
                        self.last_sigint = Some(now);
                    }
                    self.cancel_transition();
                }
                HeldControl::Discard => {
                    self.selection = None;
                    self.end_terminal_transition();
                    if self.native_frame.is_none() {
                        self.close_native();
                    }
                    self.held_input.clear();
                    self.hold_active = false;
                    self.transcript
                        .show_status("Buffered transition input explicitly discarded");
                }
                HeldControl::Hold => {
                    self.hold_event(event);
                }
            }
            self.dirty = true;
            return Ok(None);
        }
        #[cfg(feature = "work-model")]
        if matches!(event, Event::Resize(..)) { self.work_model_cancel_preview("Viewport changed"); }
        let Some(event) = self.hold_for_paste(event) else { return Ok(None) };
        match event {
            Event::Resize(..) => {
                drain_resizes(&mut self.pending, |error| report_terminal_input_refusal(&mut self.transcript, error))?;
                self.device.resize_now()?;
                self.resize_native();
                self.note_witness();
                let view = self.device.viewport(self.sides.widths())?;
                let rows = usize::from(view.rows);
                let watch = self.watch.is_some();
                let sides = &mut self.sides;
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.resize(sides, rows, watch);
                }
                self.prev_frame.clear();
                self.dirty = true;
            }
            Event::Paste(text) => {
                let query = self.sidebar.as_mut().filter(|panel| {
                    self.sides.focused() == Some(panel.slice()) && panel.query_open()
                });
                if self.overlay.is_none() && query.is_some() {
                    query.unwrap().paste_query(&text, &mut self.sides);
                    self.dirty = true;
                    return Ok(None);
                }
                if self.overlay.is_none() {
                    let held = self.write_to_rested(&Event::Paste(text.clone()))?;
                    self.give_arrows_back();
                    if held { return Ok(None); }
                }
                #[cfg(feature = "work-model")]
                if self.overlay.is_none() && self.sides.focused().is_none() && self.work_model_paste(&text) { return Ok(None); }
                if self.overlay.is_none() && self.native.is_some() {
                    self.native_paste(text);
                    return Ok(None);
                }
                if self.overlay.is_none() { self.sides.focus(None); }
                apply_paste_in(
                    &text,
                    &mut self.input,
                    self.overlay.as_mut(),
                    &mut self.history,
                    self.bound.is_none().then(||Path::new(&self.transcript.cwd)),
                );
                self.refresh_palette();
                self.dirty = true;
            }
            Event::Mouse(mouse) if self.device.owns_mouse() => {
                if let Some(top) = self.device.top_row() {
                    if mouse.row >= top {
                        let mut mouse = mouse;
                        mouse.row -= top;
                        if let Some(code) = self.mouse(mouse)? {
                            return Ok(Some(code));
                        }
                    }
                }
            }
            Event::Key(key) if key.kind == KeyEventKind::Release => {
                if self.overlay.is_none()
                    && self.sides.focused().is_none()
                    && !self.tty.copy_active()
                    && !self.leader.armed()
                {
                    if let Some(bytes) = self.native_frame.as_ref().and_then(|frame| {
                        crate::native_surface::encode_key(key, frame.modes, frame.keyboard_flags)
                    }) {
                        self.native_input(bytes);
                    }
                }
            }
            Event::Key(key)
                if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat =>
            {
                if self.management.is_some() { return self.management_key(key); }
                if self.overlay.is_some() {
                    return self.overlay_key(key);
                }
                let verdict = self.leader.press(key, Instant::now());
                match verdict {
                    super::leader::Verdict::Passthrough => {}
                    super::leader::Verdict::Armed => {
                        self.dirty = true;
                        return Ok(None);
                    }
                    super::leader::Verdict::Chord(chord) => return self.leader_chord(chord),
                }
                if self.list_key(key)? { return Ok(None); }
                if !self.zone_key(key)? {
                    #[cfg(feature = "work-model")]
                    if let Some(result)=self.work_model_key(key) { return result; }
                    if self.native.is_some() {
                        if !self.tty_copy_key(key)? {
                            self.native_key(key);
                        }
                        return Ok(None);
                    }
                    return self.editor_key(key);
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn mouse(&mut self, mut mouse: lib_terminal_io::event::MouseEvent) -> Result<Option<i32>, String> {
        if self.spend_release(mouse.kind) {
            return Ok(None);
        }
        if matches!(mouse.kind, MouseEventKind::Down(_)) { self.give_arrows_back(); }
        if self.turn_mouse(mouse) {return Ok(None);}
        if self.gesture_held()
            && matches!(mouse.kind, MouseEventKind::Down(_) | MouseEventKind::Drag(_) | MouseEventKind::Up(_))
        {
            let (col, row) = self.view.clamp_to_main(mouse.column, mouse.row);
            self.gesture_mouse(mouse, col, row);
            return Ok(None);
        }
        #[cfg(feature = "work-model")]
        if self.work_model_held_mouse(mouse) { return Ok(None); }
        if self.overlay.as_ref().is_some_and(|overlay| overlay.browser_state().is_some()) {
            let side_hit = match self.view.hit(mouse.column, mouse.row) {
                Hit::LeftZone { row, col } => Some((Side::Left, row, col)),
                Hit::RightZone { row, col } => Some((Side::Right, row, col)),
                _ => None,
            };
            if let Some((side, row, col)) = side_hit {
                if matches!(mouse.kind, MouseEventKind::Down(_)) {
                    self.overlay = None;
                    self.menu_object = None;
                    self.refocus_sidebar = false;
                    self.transcript.model_picker = None;
                    self.new_session = None;
                    self.terminals.cancel_new_session_options();
                    self.dirty = true;
                }
                self.zone_mouse(side, row, col, mouse.kind, mouse.modifiers)?;
                return Ok(None);
            }
        }
        if self.overlay.is_some() {
            return self.overlay_mouse(mouse);
        }
        self.ui_extension_hover(&mouse);
        if self.sidebar_press.is_some()
            && matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left))
        {
            return self.sidebar_drag(mouse).map(|()| None);
        }
        if self.rail_held()
            && matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left))
        {
            let (_, row) = self.view.clamp_to_main(mouse.column, mouse.row);
            self.tty_rail_mouse(row, mouse.kind);
            return Ok(None);
        }
        if self.select.is_dragging()
            && matches!(
                mouse.kind,
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
            )
        {
            let (col, row) = self.view.clamp_to_main(mouse.column, mouse.row);
            if self.native.is_some() {
                self.edge_scroll(mouse.kind, mouse.row, col);
            }
            mouse.column = col;
            mouse.row = row;
            return self.main_mouse(mouse).map(|()| None);
        }
        if matches!(mouse.kind, MouseEventKind::Down(_)) && self.leader.pointer_armed() {
            let on_command = matches!(self.view.hit(mouse.column, mouse.row), Hit::Main { row, col }
                if self.command_hit(usize::from(row), usize::from(col)).is_some());
            if !on_command { self.leader.cancel(); self.dirty = true; }
        }
        if self.divider_mouse(mouse) {
            return Ok(None);
        }
        if self.navigation_rail_mouse(&mouse) { return Ok(None); }
        #[cfg(feature = "work-model")]
        if self.work_model_mouse(mouse) { return Ok(None); }
        match self.view.hit(mouse.column, mouse.row) {
            Hit::Main { row, col } => {
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left | MouseButton::Right))
                    && self.sides.focused().is_some()
                    && !self.on_right_reopen(usize::from(row), usize::from(col))
                    && !self.on_reopen_mark(usize::from(row), usize::from(col))
                {
                    self.sides.focus(None);
                    self.ui_extensions.focus_requested = false;
                    self.dirty = true;
                }
                if let MouseEventKind::Down(button) = mouse.kind {
                    if self.on_right_reopen(usize::from(row), usize::from(col)) {
                        self.spend_the_release(button);
                        if button == MouseButton::Left { self.set_right_panel_open(true); }
                        return Ok(None);
                    }
                    if button == MouseButton::Left && self.on_estimate(usize::from(row), usize::from(col)) {
                        self.spend_the_release(button);
                        self.open_jev_connection();
                        return Ok(None);
                    }
                    if let Some(hit) = self.command_hit(usize::from(row), usize::from(col)) {
                        self.spend_the_release(button);
                        return if button == MouseButton::Left { self.press_command(hit) } else { Ok(None) };
                    }
                }
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right))
                    && self.on_reopen_mark(usize::from(row), usize::from(col))
                {
                    self.spend_the_release(MouseButton::Right);
                    return Ok(None);
                }
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right))
                    && self.button_request(usize::from(row), usize::from(col))
                {
                    if self.bound.as_ref().is_some_and(|bound| !bound.stored) {
                        self.open_terminal_menu(None);
                    } else {
                        self.open_current_row_menu();
                    }
                    return Ok(None);
                }
                if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                    if self.expand_composer_chip(usize::from(row),usize::from(col)) {
                        self.spend_the_release(MouseButton::Left);return Ok(None);
                    }
                    if self.button_request(usize::from(row), usize::from(col)) {
                        return self.press_view_button().map(|()| None);
                    }
                    if self.on_reopen_mark(usize::from(row), usize::from(col)) {
                        self.spend_the_release(MouseButton::Left);
                        self.toggle_fold();
                        return Ok(None);
                    }
                }
                mouse.row = row;
                mouse.column = col;
                self.main_mouse(mouse)?;
            }
            Hit::Rail { row } if self.native.is_some() => {
                self.tty_rail_mouse(row, mouse.kind);
            }
            Hit::Rail { .. } => match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.card_scroll_wheel_intent(false);
                    self.scroll = self.scroll.saturating_add(1);
                    self.dirty = true;
                }
                MouseEventKind::ScrollDown => {
                    self.card_scroll_wheel_intent(true);
                    self.scroll = self.scroll.saturating_sub(1);
                    self.dirty = true;
                }
                _ => {}
            },
            Hit::LeftZone { row, col } => {
                self.zone_mouse(Side::Left, row, col, mouse.kind, mouse.modifiers)?;
            }
            Hit::RightZone { row, col } => {
                self.zone_mouse(Side::Right, row, col, mouse.kind, mouse.modifiers)?;
            }
            Hit::Outside => {}
        }
        Ok(None)
    }

    fn expand_composer_chip(&mut self,row:usize,col:usize)->bool {
        if self.native.is_some()||self.preview_only()||self.overlay.is_some(){return false;}
        let width=self.view.main_width();let height=usize::from(self.view.rows);
        let work=compose::work_rectangle(&self.transcript,self.input.as_str(),self.input.cursor,None,self.palette.as_ref(),
            crate::settings::autocomplete_max_visible(),width,height,&self.footer_chrome());
        let (offset,count)=work.view.areas.draft;
        let top=height.saturating_sub(work.view.height)+offset;
        if row<top||row>=top+count||count==0{return false;}
        let layout=crate::work::draft::layout(self.input.as_str(),width);
        let (start,_)=layout.visible(count,layout.caret(self.input.cursor));
        let index=layout.index_at(start+row-top,col);
        if !self.input.expand_atom_at(index){return false;}
        self.history.reset_browse();self.palette=None;self.dirty=true;true
    }

    fn overlay_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent) -> Result<Option<i32>, String> {
        #[cfg(feature = "work-model")]
        if let Some(result) = self.work_modal_mouse(mouse) { return result; }
        let none = lib_terminal_io::event::KeyModifiers::NONE;
        let main = self.view.hit(mouse.column, mouse.row);
        let on_main = matches!(main, Hit::Main { .. });
        let row = usize::from(mouse.row);
        let browser_target = match main {
            Hit::Main { col, .. } => self.prev_overlay.browser_at(usize::from(col), row).cloned(),
            _ => None,
        };
        let item = on_main.then(|| self.prev_overlay.item_at(row)).flatten();
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(None);
        };
        if overlay.browser_state().is_some() && !overlay.detail_open() {
            match mouse.kind {
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if on_main => {
                    overlay.browser_scroll(browser_target.as_ref(), if mouse.kind == MouseEventKind::ScrollUp { -1 } else { 1 });
                    self.dirty = true;
                }
                MouseEventKind::Moved | MouseEventKind::Drag(MouseButton::Left) => {
                    if let Some(target) = browser_target.as_ref() { overlay.browser_pointer(target, false); self.dirty = true; }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(target) = browser_target.as_ref() {
                        let key = overlay.browser_pointer(target, true);
                        self.dirty = true;
                        self.spend_the_release(MouseButton::Left);
                        if let Some(key) = key { return self.overlay_key(key); }
                    } else if !(on_main && self.prev_overlay.covers(row)) {
                        self.spend_the_release(MouseButton::Left);
                        return self.overlay_key(KeyEvent::new(KeyCode::Char('c'), lib_terminal_io::event::KeyModifiers::CONTROL));
                    }
                }
                _ => {}
            }
            return Ok(None);
        }
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let key = if matches!(mouse.kind, MouseEventKind::ScrollUp) { KeyCode::Up } else { KeyCode::Down };
                return self.overlay_key(KeyEvent::new(key,none));
            }
            MouseEventKind::Moved | MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(index) = item {
                    if overlay.highlight(index) {
                        if overlay.is_theme_picker() {
                            if let Err(error)=crate::theme::preview_name(&overlay.selected_value()) {self.transcript.show_error(&error);}
                        }
                        self.dirty = true;
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(index) = item {
                    overlay.highlight(index);
                    if overlay.is_theme_picker() {
                        if let Err(error)=crate::theme::preview_name(&overlay.selected_value()) {self.transcript.show_error(&error);}
                        self.dirty=true; self.spend_the_release(MouseButton::Left); return Ok(None);
                    }
                    self.spend_the_release(MouseButton::Left);
                    return self.overlay_key(KeyEvent::new(KeyCode::Enter, none));
                }
                if !(on_main && self.prev_overlay.covers(row)) {
                    self.spend_the_release(MouseButton::Left);
                    return self.overlay_key(KeyEvent::new(KeyCode::Esc, none));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn sidebar_stands_on(&self, side: Side) -> bool {
        self.sidebar.as_ref().is_some_and(|panel| panel.side() == side && !panel.is_folded())
    }

    fn divider_at(&self, mouse: lib_terminal_io::event::MouseEvent) -> Option<Side> {
        if mouse.row >= self.view.rows {
            return None;
        }
        let left = self.view.left_zone();
        if left.width > 0
            && mouse.column == left.start.saturating_add(left.width)
            && self.sidebar_stands_on(Side::Left)
        {
            return Some(Side::Left);
        }
        let right = self.view.right_zone();
        (right.width > 0
            && mouse.column.saturating_add(1) == right.start
            && (self.sidebar_stands_on(Side::Right) || self.ui_extensions.open))
            .then_some(Side::Right)
    }

    fn dragged_width(&self, side: Side, column: u16) -> usize {
        use super::side_zone::{LEFT_GUTTER, MAIN_MIN_WITH_ZONES, RIGHT_GUTTER};
        match side {
            Side::Left => {
                let zone = self.view.left_zone();
                let widest = usize::from(self.view.cols).saturating_sub(
                    usize::from(zone.start) + LEFT_GUTTER + self.view.side.right + MAIN_MIN_WITH_ZONES,
                );
                usize::from(column.saturating_sub(zone.start)).min(widest)
            }
            Side::Right => {
                let zone = self.view.right_zone();
                let end = usize::from(zone.start) + usize::from(zone.width);
                let widest = end.saturating_sub(self.view.side.left + MAIN_MIN_WITH_ZONES + RIGHT_GUTTER);
                end.saturating_sub(usize::from(column) + 1).min(widest)
            }
        }
    }

    fn set_side_width(&mut self, side: Side, width: usize) {
        if self.sidebar_stands_on(side) {
            if let Some(panel) = self.sidebar.as_mut() {
                panel.set_width(&mut self.sides, width);
            }
        }
        if side == Side::Right && self.ui_extensions.open {
            self.set_right_panel_width(width);
        }
    }

    fn keep_side_width(&mut self, side: Side, kept: &str) {
        if self.sidebar_stands_on(side) {
            if let Some(width) = self.sidebar.as_ref().map(crate::sidebar::panel::SidebarPanel::width) {
                match crate::settings::set_sidebar_width(width) {
                    Ok(()) => self.transcript.show_status(&format!("Sidebar width {width} · {kept}")),
                    Err(error) => self.transcript.show_warning(&format!("Sidebar width not kept: {error}")),
                }
            }
        }
        if side == Side::Right {
            self.keep_right_panel_width(kept);
        }
        self.dirty = true;
    }

    fn divider_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent) -> bool {
        let on = self.divider_at(mouse);
        match mouse.kind {
            MouseEventKind::Down(button @ (MouseButton::Right | MouseButton::Middle)) if on.is_some() => {
                self.spend_the_release(button);
                true
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let now = Instant::now();
                let again = on.filter(|side| {
                    self.divider_press.is_some_and(|(pressed, last)| {
                        pressed == *side && now.saturating_duration_since(last) <= super::selection::MULTI_CLICK
                    })
                });
                self.divider_press = on.filter(|_| again.is_none()).map(|side| (side, now));
                if let Some(side) = again {
                    let width = match side {
                        Side::Left => crate::settings::SIDEBAR_WIDTH_DEFAULT,
                        Side::Right => crate::settings::RIGHT_SIDEBAR_WIDTH_DEFAULT,
                    };
                    self.set_side_width(side, width);
                    self.keep_side_width(side, "the default, kept in settings");
                    self.divider_drag = None;
                    return true;
                }
                self.divider_drag = on;
                on.is_some()
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(side) = self.divider_drag else { return false };
                let width = self.dragged_width(side, mouse.column);
                self.set_side_width(side, width);
                true
            }
            MouseEventKind::Up(MouseButton::Left) => {
                let Some(side) = self.divider_drag.take() else { return false };
                self.keep_side_width(side, "kept in settings");
                true
            }
            _ => false,
        }
    }

    fn zone_rows(&self) -> usize {
        match &self.device {
            device::Device::Sticky { .. } => usize::from(self.view.rows),
            device::Device::Scroll(scroll) => scroll.zone_rows_painted(),
            device::Device::Inline(inline) => inline.zone_rows_painted(),
        }
    }

    fn on_reopen_mark(&self, row: usize, col: usize) -> bool {
        self.sidebar.is_some() && self.prev_footer_rows.last() == Some(&row) && col < self.prev_folded_cells
    }

    fn on_right_reopen(&self, row: usize, col: usize) -> bool {
        self.prev_footer_rows.last() == Some(&row) && self.prev_right_reopen.contains(&col)
    }

    fn zone_mouse(
        &mut self,
        side: Side,
        row: u16,
        col: u16,
        kind: MouseEventKind,
        modifiers: lib_terminal_io::event::KeyModifiers,
    ) -> Result<(), String> {
        use lib_terminal_io::event::KeyModifiers as M;
        if side == Side::Right && self.ui_extensions.open
            && self.sides.chrome_hit(side, usize::from(row), usize::from(col), self.zone_rows()).is_some()
        {
            if let MouseEventKind::Down(button) = kind {
                self.spend_the_release(button);
                if button == MouseButton::Left && usize::from(col) < ui_extension_controller::RIGHT_FOLD_CELLS {
                    self.set_right_panel_open(false);
                }
            }
            return Ok(());
        }
        if matches!(kind, MouseEventKind::Down(MouseButton::Left))
            && self
                .sides
                .chrome_hit(side, usize::from(row), usize::from(col), self.zone_rows())
                .is_some()
        {
            let request = self
                .sidebar
                .as_ref()
                .and_then(|panel| panel.chrome_request(usize::from(col)));
            self.spend_the_release(MouseButton::Left);
            self.sidebar_request(request)?;
            return Ok(());
        }
        let Some(hit) = self.sides.hit_at(side, usize::from(row), usize::from(col),self.zone_rows()) else {
            return Ok(());
        };
        if self.ui_extensions.owns_slice(hit.id) {
            match kind {
                MouseEventKind::Down(MouseButton::Left) => { self.ui_extension_event(ZoneEvent::Click(hit)); }
                MouseEventKind::ScrollUp => { self.ui_extension_event(ZoneEvent::Scroll { id:hit.id,delta:-1 }); }
                MouseEventKind::ScrollDown => { self.ui_extension_event(ZoneEvent::Scroll { id:hit.id,delta:1 }); }
                _=>{}
            }
            return Ok(());
        }
        let sidebar = self.sidebar.as_ref().is_some_and(|panel| panel.slice() == hit.id);
        match kind {
            MouseEventKind::Down(MouseButton::Left)
                if sidebar && modifiers.intersects(M::SHIFT | M::CONTROL | M::ALT | M::SUPER) =>
            {
                self.sides.focus(Some(hit.id));
                self.zone_event(ZoneEvent::Mark { hit, range: modifiers.contains(M::SHIFT) })?;
            }
            MouseEventKind::Down(MouseButton::Left) if sidebar => {
                let sides = &mut self.sides;
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.press(sides, hit.row);
                }
                let from = self.sidebar.as_ref().and_then(|panel| panel.drag_source(hit.row));
                #[cfg(feature = "work-model")]
                self.work_model_press(hit.row);
                self.sidebar_press = Some(SidebarPress { hit, from, dragging: false });
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.sides.focus(Some(hit.id));
                self.zone_event(ZoneEvent::Click(hit))?;
            }
            MouseEventKind::Down(MouseButton::Right) if sidebar => {
                self.sides.focus(Some(hit.id));
                self.zone_event(ZoneEvent::Context(hit))?;
            }
            MouseEventKind::ScrollUp => self.zone_event(ZoneEvent::Scroll {
                id: hit.id,
                delta: -1,
            })?,
            MouseEventKind::ScrollDown => self.zone_event(ZoneEvent::Scroll {
                id: hit.id,
                delta: 1,
            })?,
            _ => {}
        }
        Ok(())
    }

    fn sidebar_drag(&mut self, mouse: lib_terminal_io::event::MouseEvent) -> Result<(), String> {
        let Some(mut press) = self.sidebar_press else {
            return Ok(());
        };
        let over = match self.view.hit(mouse.column, mouse.row) {
            Hit::LeftZone { row, col } => self.sides.hit(Side::Left, usize::from(row), usize::from(col)),
            Hit::RightZone { row, col } => self.sides.hit(Side::Right, usize::from(row), usize::from(col)),
            _ => None,
        }
        .filter(|hit| hit.id == press.hit.id)
        .map(|hit| hit.row);
        match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(from) = press.from {
                    if press.dragging || over != Some(press.hit.row) {
                        press.dragging = true;
                        let sides = &mut self.sides;
                        if let Some(panel) = self.sidebar.as_mut() {
                            panel.drag_over(sides, from, over);
                        }
                        self.dirty = true;
                    }
                }
                self.sidebar_press = Some(press);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.sidebar_press = None;
                let (Some(from), true) = (press.from, press.dragging) else {
                    self.zone_event(ZoneEvent::Click(press.hit))?;
                    self.list_pressed();
                    return Ok(());
                };
                let sides = &mut self.sides;
                let Some(panel) = self.sidebar.as_mut() else {
                    return Ok(());
                };
                let drop = panel.drag_over(sides, from, over);
                let (carried, marked) = (panel.carried(from), panel.marked_at(from));
                panel.drag_end(sides);
                self.dirty = true;
                let steps = match drop {
                    crate::sidebar::panel::Landing::Siblings(steps) => steps,
                    crate::sidebar::panel::Landing::Into { group, .. } => {
                        self.place_dropped(group, None, None, carried, marked);
                        return Ok(());
                    }
                    crate::sidebar::panel::Landing::Before { group, parent, node, .. } => {
                        self.place_dropped(group, parent, Some(node), carried, marked);
                        return Ok(());
                    }
                    crate::sidebar::panel::Landing::Nowhere | crate::sidebar::panel::Landing::Said(_) => 0,
                };
                let Some(panel) = self.sidebar.as_mut() else {
                    return Ok(());
                };
                let sides = &mut self.sides;
                if steps == 0 {
                    return Ok(());
                }
                panel.cursor_to_index(sides, from);
                let verb = if steps < 0 { "move-up" } else { "move-down" };
                for _ in 0..steps.unsigned_abs() {
                    self.sidebar_verb(verb, "");
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn zone_event(&mut self, event: ZoneEvent) -> Result<(), String> {
        if self.ui_extension_event(event) { return Ok(()); }
        let id = match &event {
            ZoneEvent::Click(hit) | ZoneEvent::Context(hit) | ZoneEvent::Mark { hit, .. } => hit.id,
            ZoneEvent::Scroll { id, .. } | ZoneEvent::Key { id, .. } => *id,
        };
        if let Some(panel) = self.sidebar.as_mut().filter(|panel| panel.slice() == id) {
            let terminals = &self.terminals;
            let request = panel.event_with(&mut self.sides, &mut self.transcript, event, &|session| {
                terminals.owns(session)
            });
            self.send_window_edits();
            return self.sidebar_request(request);
        }
        if let Some(panel) = self.watch.as_mut().filter(|panel| panel.slice() == id) {
            panel.event(&mut self.sides, &mut self.transcript, event);
            return Ok(());
        }
        if let Some(surface) = self.surfaces.owner(id) {
            let intent = crate::host_surfaces::surface_event(surface.to_owned(), &event);
            self.client.send(intent)?;
        }
        Ok(())
    }

    fn multi_click(&mut self, row: u16, col: u16, clicks: u8) -> bool {
        let (rows, soft_wraps): (&[String], &[bool]) = match &self.native_frame {
            Some(frame) if self.native.is_some() => (&frame.rows, &frame.soft_wraps),
            _ => (&self.prev_frame, &self.prev_soft_wraps),
        };
        let at = usize::from(row);
        let Some(line) = rows.get(at) else {
            return false;
        };
        let span = if clicks == 2 {
            super::selection::word_bounds(line, usize::from(col)).map(|(from, to)| (at, from, at, to))
        } else {
            let (first, last) = super::selection::line_rows(soft_wraps, at, rows.len());
            let width = crate::paint::cells(&rows[last]);
            (width > 0).then(|| (first, 0, last, width - 1))
        };
        let Some((from_row, from_col, to_row, to_col)) = span else {
            return false;
        };
        let cell = |row: usize, col: usize| CellPos {
            row: u16::try_from(row).unwrap_or(u16::MAX),
            col: u16::try_from(col).unwrap_or(u16::MAX),
        };
        self.select.select_span(cell(from_row, from_col), cell(to_row, to_col));
        true
    }

    fn main_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent) -> Result<(), String> {
        if self.native.is_some() && self.native_mouse(mouse) {
            return Ok(());
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Right) if self.native.is_some() => {
                self.open_terminal_menu(Some((mouse.row, mouse.column)));
                self.spend_the_release(MouseButton::Right);
            }
            MouseEventKind::Down(MouseButton::Right) if self.bound.is_some() && self.display.is_some() => {
                self.open_terminal_menu(Some((mouse.row, mouse.column)));
                self.spend_the_release(MouseButton::Right);
            }
            MouseEventKind::Down(MouseButton::Right) => {
                if let Some(Some(source)) = self.prev_response_sources.get(usize::from(mouse.row)) {
                    self.overlay = Some(Overlay::detail_history(
                        std::sync::Arc::clone(source),
                        self.transcript.response_history(),
                    ));
                    self.select.clear();
                    self.dirty = true;
                } else if self.active_session().is_some() {
                    self.open_current_row_menu();
                    self.spend_the_release(MouseButton::Right);
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if self.native.is_some() => {}
            MouseEventKind::ScrollUp => {
                self.card_scroll_wheel_intent(false);
                self.scroll = self.scroll.saturating_add(1);
                self.dirty = true;
            }
            MouseEventKind::ScrollDown => {
                self.card_scroll_wheel_intent(true);
                self.scroll = self.scroll.saturating_sub(1);
                self.dirty = true;
            }
            MouseEventKind::Down(MouseButton::Left) if self.overlay.is_none() => {
                self.select_clear_at = None;
                let plain = (mouse.modifiers - lib_terminal_io::event::KeyModifiers::SHIFT).is_empty();
                let clicks = self.select.press_count(mouse.row, mouse.column, Instant::now(), plain);
                if clicks > 1 && self.multi_click(mouse.row, mouse.column, clicks) {
                    if self.native.is_some() {
                        self.hold_rows();
                    }
                    self.prev_frame.clear();
                    self.dirty = true;
                    return Ok(());
                }
                let url = if self.native.is_some() {
                    None
                } else {
                    self.prev_frame
                        .get(usize::from(mouse.row))
                        .and_then(|line| osc8_href_at_column(line, usize::from(mouse.column)))
                };
                self.select.down(mouse.row, mouse.column, url);
                if self.native.is_some() {
                    self.hold_rows();
                }
                self.prev_frame.clear();
                self.dirty = true;
            }
            MouseEventKind::Drag(MouseButton::Left) if self.overlay.is_none() => {
                self.select.drag(mouse.row, mouse.column);
                self.prev_frame.clear();
                self.dirty = true;
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.select.up(mouse.row, mouse.column);
                if self.overlay.is_none() {
                    if let Some(url) = self.select.click_url(mouse.row, mouse.column) {
                        open_url(url);
                        self.select.clear();
                        self.prev_frame.clear();
                        self.dirty = true;
                    } else if crate::settings::copy_on_select() {
                        if let Some(text) = self.selection_copy_text() {
                            copy_selection_text(&mut self.transcript, &text)?;
                            if self.native.is_some() {
                                if self.select.is_span() {
                                    self.select_clear_at = Some(Instant::now() + super::selection::COPY_HIGHLIGHT);
                                } else {
                                    self.select.clear();
                                }
                            }
                        }
                        self.prev_frame.clear();
                        self.dirty = true;
                    } else {
                        self.prev_frame.clear();
                        self.dirty = true;
                    }
                } else {
                    self.prev_frame.clear();
                    self.dirty = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn zone_key(&mut self, key: KeyEvent) -> Result<bool, String> {
        let Some(id) = self.sides.focused() else {
            return Ok(false);
        };
        let global = key
            .modifiers
            .contains(lib_terminal_io::event::KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('d'));
        if global {
            return Ok(false);
        }
        if self.ui_extensions.owns_slice(id) {
            if !self.ui_extension_owns_key(key) {
                self.ui_extensions.invalidate_paint();
                self.ui_extensions.focus_requested = false;
                self.sides.focus(None);
                self.dirty = true;
                return Ok(false);
            }
            self.ui_extension_event(ZoneEvent::Key { id, key });
            return Ok(true);
        }
        let query = self
            .sidebar
            .as_ref()
            .is_some_and(|panel| panel.slice() == id && panel.query_open());
        if key.code == KeyCode::Esc && !query {
            if self.source_pending() && self.sidebar.as_ref().is_some_and(|panel| panel.slice() == id) {
                self.cancel_pending_source();
                return Ok(true);
            }
            if let Some(panel) = self
                .sidebar
                .as_mut()
                .filter(|panel| panel.slice() == id && panel.has_marks())
            {
                panel.clear_marks(&mut self.sides);
                self.transcript.show_status("Selection cleared");
                self.dirty = true;
                return Ok(true);
            }
            self.sides.focus(None);
            return Ok(true);
        }
        let painters_own = self
            .sidebar
            .as_ref()
            .is_some_and(|panel| panel.slice() == id)
            || self.watch.as_ref().is_some_and(|panel| panel.slice() == id);
        let command = key.code == KeyCode::Char('/') && crate::hotkeys::editorial_shell()
            && self.sidebar.as_ref().is_some_and(|panel| panel.slice() == id && panel.no_session_to_find());
        if painters_own && (command || !crate::entry::panel_owns_with_query(key, query)) {
            self.sides.focus(None);
            return Ok(false);
        }
        self.zone_event(ZoneEvent::Key { id, key })?;
        Ok(true)
    }

    fn refresh_navigation_overlay(&mut self) {
        if !self.overlay.as_ref().is_some_and(|overlay|overlay.navigation_source().is_some()) {return;}
        let (items,detail)=self.new_configuration();
        if let Some(overlay)=self.overlay.as_mut() {overlay.refresh_navigation(items,detail);}
    }

    fn new_configuration(&self)->(Vec<crate::selector::Item>,String) {
        if let Some(panel)=self.sidebar.as_ref() {return panel.new_configuration();}
        let mut rows=self.terminals.offers().iter().map(|offer|(offer.label.clone(),self.terminals.offer_presentation(&offer.name))).collect::<Vec<_>>();
        rows.extend(crate::live::offered_hosts().into_iter().enumerate().map(|(index,(name,_))| {
            let descriptor=crate::terminal_source::OfferPresentation {key:crate::new_presentation::host_key(&name),group:Some("hosts".into()),rank:u16::try_from(index).unwrap_or(u16::MAX)};
            (name,Some(descriptor))
        }));
        crate::new_presentation::configuration(&rows)
    }

    #[allow(clippy::too_many_lines)]
    fn overlay_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        #[cfg(feature = "work-model")]
        if let Some(result) = self.work_modal_key(key) { return result; }
        if self.task_children_key(key) {return Ok(None);}
        if self.turn_key(key) {return Ok(None);}
        if self.card_fold_key(key) {return Ok(None);}
        if self.restored_queue_key(key) {return Ok(None);}
        if self.plan_review_key(key) {return Ok(None);}
        if self.composer_pack_key(key) {return Ok(None);}
        if self.card_design_key(key) { return Ok(None); }
        if self.packs_key(key) { return Ok(None); }
        let current = self.overlay.as_mut().expect("active overlay");
        match current.handle(key) {
            OverlayAction::RuntimeSetup(request) => self.runtime_setup_request(request)?,
            OverlayAction::RuntimeSetupSubmitSecret => self.runtime_setup_secret(),
            OverlayAction::ShowRuntimePlugins => { self.open_runtime_plugins(); }
            OverlayAction::RefreshRuntimePlugins => {
                if let Err(error) = self.terminals.begin_runtime_plugins_refresh() {
                    current.runtime_plugin_notice(&error);
                } else if let Some(catalog) = self.terminals.runtime_plugins() {
                    current.accept_runtime_plugins(catalog);
                }
                self.dirty = true;
            }
            OverlayAction::RuntimePlugin(request) => {
                if let Err(error) = self.terminals.begin_runtime_plugin_action(request) {
                    current.runtime_plugin_notice(&error);
                } else if let Some(catalog) = self.terminals.runtime_plugins() {
                    current.accept_runtime_plugins(catalog);
                }
                self.dirty = true;
            }
            OverlayAction::Runtimes(request) => {
                let request = match request {
                    crate::terminal_source::RuntimeManageRequest::Install { runtime, installer, .. } => {
                        let (cols, rows) = self.native_size();
                        crate::terminal_source::RuntimeManageRequest::Install { runtime, installer, cols, rows }
                    }
                    other => other,
                };
                if !self.close_lost_runtimes() {
                    if let Some(current) = self.overlay.as_mut() {
                        if let Err(error) = self.terminals.begin_runtime_manage(request) {
                            current.runtimes_notice(&error);
                        } else if let Some(list) = self.terminals.runtime_manage() {
                            current.accept_runtimes(list);
                        }
                    }
                }
                self.dirty = true;
            }
            OverlayAction::RuntimeAct { runtime, act } => if !self.close_lost_runtimes() { self.runtime_act(runtime, act); },
            OverlayAction::BrowserStep(runtime) => { self.open_runtimes(Some(runtime)); },
            OverlayAction::StarModel(model) => {
                let name = crate::paint::short_model(model.split_once('/').map_or(&*model, |(_, id)| id));
                let said = current.star(&model).map_or_else(|error| error, |added|
                    if added { format!("{name} · {} cycles starred models",
                        crate::composer_keys::display_action(crate::composer_keys::Action::CycleModel)) }
                    else if current.browser_view().is_some_and(|view| !view.filters.iter().any(|filter| filter.id=="starred")) {
                        "All models are in the cycle again".into()
                    } else { format!("{name} removed from the cycle") });
                current.model_status(&said);
                self.dirty = true;
            }
            OverlayAction::TryModel(model) => {
                let target = crate::login::AuthTarget::from_client(&mut self.client);
                let said = format!("Trying {model}…");
                current.model_status(&match Asking::trial(&self.runtime_bin, model, target.as_ref()) {
                    Ok(asking) => { self.transcript.asking = Some(asking); said }
                    Err(error) => error,
                });
                self.dirty = true;
            }
            OverlayAction::Label { entry_id, label } => {
                match crate::session_commands::label_entry(
                    &mut self.client,
                    &mut self.transcript,
                    &entry_id,
                    &label,
                ) {
                    Ok(()) => {
                        current.apply_tree_label(&entry_id, &label);
                        self.transcript.show_status("Entry label set");
                    }
                    Err(error) => self.transcript.show_error(&error),
                }
                self.dirty = true;
            }
            OverlayAction::Redraw => self.dirty = true,
            OverlayAction::Cancel => {
                if current.in_scope("prompt-settings") {
                    self.overlay = None;
                    self.native_control_overlay_closed();
                    self.dirty = true;
                    return Ok(None);
                }
                if current.in_scope(bound_controller::RESUME_PLACEMENT) || current.in_scope(bound_controller::RESUME_DESTINATIONS) {
                    self.resume_review = None;
                    self.review_prompt = None;
                }
                if current.in_scope(bound_controller::RELEASE_TERMINAL) {
                    if let Some((_, offer)) = current.selected_value().split_once(':') {
                        let _ = self.terminals.answer_release(offer, false);
                    }
                    self.transcript.show_status("The close is still pending.");
                }
                if current.in_scope(SECTION_MEMO_EDITOR) {
                    if let Some(expected) = self.section_memo_edit.take() { self.memo_drafts.remove(&MemoKey::Section(expected.scope)); }
                }
                if let Some(bound) = self.bound.as_mut() { bound.commands.native.native_control_discovery_cancelled(); }
                if current.in_scope(workzone_controller::SCOPE) { self.workzone_picker = None; }
                if current.kind == Kind::RuntimeSetup {
                    let binding = current.runtime_setup_binding();
                    self.detach_runtime_setup(binding);
                    let back = self.runtimes_return.take();
                    self.overlay = self.settle_runtimes(back); self.menu_object = None; self.dirty = true;
                    return Ok(None);
                }
                if self.new_session.is_some() && current.in_scope(new_controller::SCOPE) { self.new_session_back(); return Ok(None); }
                if self.workspace_sources.picker { self.workspace_sources.cancel(); }
                crate::theme::cancel_preview();
                let parent = current.take_parent();
                let message = current.cancel_status.clone();
                let change = current.title == window_controller::GROUP_CHANGE_TITLE;
                if let Some(parent) = parent {
                    self.overlay = self.settle_runtimes(Some(parent)); self.refresh_navigation_overlay(); self.dirty = true; return Ok(None);
                }
                if let Some(message) = message {
                    self.transcript.show_status(&message);
                }
                self.overlay = None;
                self.menu_object = None;
                if change {
                    self.history_again();
                }
                self.dirty = true;
            }
            OverlayAction::Apply { id, value } => {
                if id == "presentation-packs" { self.open_packs(); return Ok(None); }
                if id == "card-design" { self.open_card_design_picker(); return Ok(None); }
                if id == "skills" {
                    let parent = std::mem::replace(current, crate::commands::skills_overlay(&self.transcript));
                    current.set_parent(parent);
                    self.dirty = true;
                    return Ok(None);
                }
                if id == "skills-persist" {
                    match crate::commands::persist_skills(&value, &self.transcript) {
                        Ok(summary) => {
                            let mut parent = current.take_parent();
                            if let Some(parent) = parent.as_mut() { parent.accept_setting_value("skills", &summary); }
                            self.overlay = parent;
                            self.transcript.show_status("Skill selection saved; the next request uses it");
                        }
                        Err(error) => self.transcript.show_error(&error),
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if id == "appearance-composer-packs" {self.open_composer_picker();return Ok(None);}
                if id.starts_with("appearance-") {
                    match id.as_str() {
                        "appearance-workzone-packs" => {
                            let snapshot = crate::workzone_packs::capture();
                            let parent = std::mem::replace(current, workzone_controller::picker(&snapshot));
                            current.set_parent(parent);
                            self.workzone_picker = Some(snapshot);
                        }
                        "appearance-picker" => {
                            let picker = crate::selector::Overlay::theme_picker();
                            if let Err(error) = crate::theme::preview_name(&picker.selected_value()) { self.transcript.show_error(&error); }
                            let parent=std::mem::replace(current,picker);
                            current.set_parent(parent);
                        }
                        "appearance-preview" => {
                            if let Err(error) = crate::theme::preview_name(&value) { self.transcript.show_error(&error); }
                        }
                        "appearance-save" => match crate::theme::save_preview() {
                            Ok(()) => {
                                let mut parent=current.take_parent();
                                if let Some(parent)=parent.as_mut() { if let Some(value)=crate::theme::selection_setting("theme") {parent.accept_setting_value("theme",&value);} }
                                self.overlay=parent; self.transcript.show_status("Native appearance saved");
                            }
                            Err(error) => self.transcript.show_error(&error),
                        },
                        "appearance-inspect" | "appearance-colors" => {
                            let parent=std::mem::replace(current,crate::selector::Overlay::appearance_inspect());
                            current.set_parent(parent);
                        }
                        "appearance-runtime-colors" => {
                            let parent=std::mem::replace(current,crate::selector::Overlay::appearance_detail("Runtime colors",crate::theme::runtime_inspect()));
                            current.set_parent(parent);
                        }
                        "appearance-navigation" => {
                            let (items,detail)=if let Some(panel)=self.sidebar.as_ref() {panel.new_configuration()} else {
                                let mut rows=self.terminals.offers().iter().map(|offer|(offer.label.clone(),self.terminals.offer_presentation(&offer.name))).collect::<Vec<_>>();
                                rows.extend(crate::live::offered_hosts().into_iter().enumerate().map(|(index,(name,_))| {
                                    let descriptor=crate::terminal_source::OfferPresentation {key:crate::new_presentation::host_key(&name),group:Some("hosts".into()),rank:u16::try_from(index).unwrap_or(u16::MAX)};
                                    (name,Some(descriptor))
                                }));
                                crate::new_presentation::configuration(&rows)
                            };
                            let parent=std::mem::replace(current,crate::selector::Overlay::navigation(items,detail));current.set_parent(parent);
                        }
                        "appearance-new-inspect" => {
                            let detail=current.navigation_source().unwrap_or("No stable New descriptors are loaded").to_owned();
                            let parent=std::mem::replace(current,crate::selector::Overlay::appearance_detail("Inspect New order",detail));current.set_parent(parent);
                        }
                        "appearance-rank-save" => match current.save_rank(&value) {
                            Ok(())=> {
                                self.overlay=current.take_parent();
                                self.transcript.show_status("New rank saved");
                                if let Some(problem)=crate::theme::load() {self.transcript.show_error(&problem);}
                                crate::theme::reload();
                                self.refresh_navigation_overlay();self.refresh_create_order();
                                if let Some(panel)=self.sidebar.as_mut() {panel.restyle(&mut self.sides);}
                            }
                            Err(error)=>self.transcript.show_error(&error),
                        },
                        "appearance-reload" => { crate::theme::reload(); self.transcript.show_status("Reloading native appearance"); }
                        _ => {}
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if let Some(provider) = id.strip_prefix("ai-background:") {
                    if let Err(error) = self.terminals.set_background_automatic(provider, value == "Automatic") {
                        self.transcript.show_error(&error);
                    }
                    if let Some(setting) = self.terminals.background_settings().iter().find(|s| s.provider == provider) {
                        current.accept_setting_value(&id, if setting.automatic { "Automatic" } else { "Original" });
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if id == "jev-connection" {
                    self.open_jev_connection();
                    return Ok(None);
                }
                if id == "resume-rename" && crate::session_commands::native_picker(self.client.profile()) {
                    match crate::session_commands::rename_native_selected(&mut self.client, &mut self.transcript, &value) {
                        Ok(name) => {
                            if let Some((session, _)) = value.split_once('\t') {
                                current.apply_native_resume_name(session, &name);
                            }
                            current.set_resume_status("Session renamed");
                        }
                        Err(error) => current.set_resume_status(&format!("Failed to rename: {error}")),
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if let Err(error)=apply_setting_rpc(&mut self.client,&mut self.transcript,&id,&value) {
                    current.setting_failed(&id);self.transcript.show_error(&error);self.dirty=true;return Ok(None);
                }
                current.setting_applied(&id);
                if id == "display-language" {
                    crate::hotkeys::refresh_header(&mut self.transcript, &self.profile);
                }
                if id == "native-detach" {
                    self.leader = crate::settings::leader();
                }
                if id == "auto-chat" {
                    self.auto_chat = value == crate::settings::AUTO_CHAT_ON;
                }
                if matches!(id.as_str(), "jev-status" | "status-icons") {
                    if crate::glyphs::refresh() {
                        self.transcript.refresh_glyphs();
                        self.prev_frame.clear();
                        if let Some(panel) = self.sidebar.as_mut() {
                            panel.set_status_icons(&mut self.sides, crate::settings::nerd_status_icons());
                            panel.restyle(&mut self.sides);
                        }
                    }
                    self.activity.configure(crate::settings::jev_status(), crate::settings::nerd_status_icons());
                }
                if id == "status-icons" {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.set_status_icons(&mut self.sides, crate::settings::nerd_status_icons());
                        panel.restyle(&mut self.sides);
                    }
                }
                if id == "status-animation" {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.set_status_animation(&mut self.sides, crate::settings::status_animation());
                    }
                }
                if id == "sidebar-width" {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.set_width(&mut self.sides, crate::settings::sidebar_width());
                    }
                }
                if matches!(id.as_str(), "right-sidebar-width" | "right-sidebar-mode") {
                    self.ui_extensions.apply_settings();
                }
                if matches!(id.as_str(), "sidebar-badge-style" | "sidebar-single-runtime" | "sidebar-empty-memo" | "sidebar-scrollbar" | "sidebar-folder-colors") {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.restyle(&mut self.sides);
                    }
                }
                if id == "sidebar-left-gap" {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.set_left_gap(&mut self.sides, crate::settings::sidebar_left_gap());
                    }
                }
                if id == "sidebar-machines" {
                    self.workspace_sources.list = crate::settings::sidebar_machines();
                    self.workspace_sources.relist = true;
                }
                if id == "sidebar-machines-view" {
                    self.workspace_sources.view = crate::sidebar::sources::View::parse(&crate::settings::sidebar_machines_view());
                    self.workspace_sources.relist = true;
                }
                if matches!(id.as_str(), "theme" | "color-depth" | "new-compact") {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.restyle(&mut self.sides);
                    }
                    self.prev_frame.clear();
                }
                if id == "tui-mode" {
                    self.configured_mode = match value.as_str() {
                        "scroll" => device::Mode::Scroll,
                        "inline" => device::Mode::Inline,
                        _ => device::Mode::Sticky,
                    };
                }
                if id == "scroll-mouse" {
                    self.device.apply_mouse_setting()?;
                }
                if id == "autocompact" {
                    current.accept_setting_value(
                        &id,
                        &self.transcript.auto_compaction_enabled().to_string(),
                    );
                } else if id == "auto-retry" {
                    current
                        .accept_setting_value(&id, &self.transcript.auto_retry_enabled.to_string());
                } else if matches!(id.as_str(), "steering-mode" | "follow-up-mode") {
                    let all = if id == "steering-mode" {
                        self.transcript.steering_all
                    } else {
                        self.transcript.follow_up_all
                    };
                    current.accept_setting_value(&id, if all { "all" } else { "one-at-a-time" });
                } else if id == "transport" {
                    current.accept_setting_value(&id, &self.transcript.transport);
                } else if id == "http-idle-timeout" {
                    current.accept_setting_value(&id, &self.transcript.http_timeout_display());
                } else if id == "model-thinking" {
                    current.accept_model_defaults(&self.transcript.saved_defaults);
                } else if matches!(id.as_str(), "stream-fps" | "spinner-interval-ms") {
                    current.accept_setting_value(&id, &value);
                }
                if id == "native-detach" {
                    self.refresh_composer_keys();
                }
                #[cfg(feature = "work-model")]
                if id == "classic-layout" {
                    self.work_model_classic();
                }
                self.dirty = true;
            }
            OverlayAction::Copy { text } => {
                if current.is_detail() {
                    let result = crate::commands::write_clipboard(text.as_deref().unwrap_or(""))
                        .and_then(|request| self.device.copy(request));
                    current.detail_copy_result(result);
                } else {
                    copy_selected_overlay(&mut self.transcript, text.as_deref())?;
                }
                self.dirty = true;
            }
            OverlayAction::Delete { path } => {
                match crate::session_commands::delete_selected(
                    &mut self.client,
                    &mut self.transcript,
                    &path,
                ) {
                    Ok(message) => {
                        current.apply_resume_delete(&path);
                        current.set_resume_status(&message);
                    }
                    Err(error) => {
                        let verb = if crate::session_commands::native_picker(self.client.profile()) { "archive" } else { "delete" };
                        current.set_resume_status(&format!("Failed to {verb}: {error}"));
                    }
                }
                self.dirty = true;
            }
            OverlayAction::Reveal { value } => {
                let chat = self.conversation.as_ref()
                    .filter(|_| self.native.is_none() && self.display.is_some());
                let transcript = chat.map_or(&self.transcript, |chat| chat.transcript());
                if let Some(index) = current.reveal_search(transcript, &value) {
                    let view = self.device.viewport(self.sides.widths())?;
                    let mut scroll = self.scroll;
                    let frame = match chat {
                        Some(chat) => compose::compose_paint_content(
                            &self.transcript,
                            self.input.as_str(),
                            self.input.cursor,
                            Some(current),
                            None,
                            &mut scroll,
                            view,
                            crate::settings::autocomplete_max_visible(),
                            &compose::FooterChrome::default(),
                            compose::ContentView::Conversation(chat.transcript(), chat.stamp()),
                            "hidden",
                        ),
                        None => compose::compose_paint(
                            &self.transcript,
                            self.input.as_str(),
                            self.input.cursor,
                            Some(current),
                            None,
                            &mut scroll,
                            view,
                            crate::settings::autocomplete_max_visible(),
                            &compose::FooterChrome::default(),
                        ),
                    };
                    self.card_scroll_hold = None;
                    self.scroll = frame.scroll_for_line(transcript, index);
                } else {
                    current.refresh_search(transcript);
                }
                self.dirty = true;
            }
            OverlayAction::Confirm { value, persist } => {
                if current.in_scope(crate::browse::SESSION_PICKER) {
                    let choice = crate::browse::session_choice(current, &value);
                    self.overlay = None;
                    match choice {
                        crate::browse::Choice::Attach(path) => {
                            if let Some(index) = self.parked_roots.iter().position(|parked| parked.socket.as_deref() == Some(path.as_path())) {
                                if let Err(error) = self.restore_parked_root(index, false) {
                                    self.transcript.show_warning(&error);
                                }
                            } else {
                                self.begin_selection(SelectionTarget::Attach { path });
                            }
                        }
                        crate::browse::Choice::Resume(session) => {
                            let bin = self.runtime_bin.clone();
                            self.begin_selection(SelectionTarget::Continue { bin, session, row: None });
                        }
                        crate::browse::Choice::Quit => {}
                    }
                    return Ok(None);
                }
                if current.in_scope(bound_controller::RELEASE_TERMINAL) {
                    self.overlay = None;
                    let (verb, offer) = value.split_once(':').unwrap_or_default();
                    match self.terminals.answer_release(offer, verb == "release") {
                        Ok(()) if verb == "release" => self.transcript.show_status("Checking the result of Let go."),
                        Ok(()) => self.transcript.show_status("The close is still pending."),
                        Err(reason) => self.transcript.show_warning(&reason),
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if current.in_scope(bound_controller::RESUME_PLACEMENT) {
                    self.overlay = None;
                    if let Ok((review, choice)) = serde_json::from_str::<(String, String)>(&value) {
                        self.confirm_resume_placement(&review, &choice);
                    } else {
                        self.resume_review = None;
                        self.review_prompt = None;
                        self.transcript.show_warning("This choice is unavailable. Choose Resume again.");
                    }
                    return Ok(None);
                }
                if current.in_scope(bound_controller::RESUME_DESTINATIONS) {
                    self.confirm_resume_destination(&value);
                    return Ok(None);
                }
                if current.in_scope(workzone_controller::SCOPE) {
                    let result = lib_presentation::workzone::PackRef::parse(&value)
                        .map_err(|error| error.to_string())
                        .and_then(|reference| self.workzone_picker.as_ref()
                            .ok_or_else(|| "Reopen Workzone packs before saving".to_owned())?
                            .save(&reference));
                    match result {
                        Ok(snapshot) => {
                            let message = format!("Workzone pack saved: {} {}", snapshot.effective().name, snapshot.effective().version);
                            let mut parent = current.take_parent();
                            if let Some(parent) = parent.as_mut() {
                                parent.accept_setting_value("appearance-workzone-packs",
                                    &format!("{} {}", snapshot.effective().name, snapshot.effective().version));
                            }
                            self.overlay = parent;
                            self.workzone_picker = None;
                            self.transcript.show_status(&message);
                            self.prev_frame.clear();
                        }
                        Err(error) => self.transcript.show_error(&error),
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if value == recent_sessions::MORE_NAMED { self.show_all_named(); return Ok(None); }
                if current.in_scope(unheld_terminals::SCOPE) { self.pick_unheld(&value); return Ok(None); }
                if current.in_scope(past_questions::SCOPE) { self.pick_question(&value); return Ok(None); }
                if current.in_scope(past_questions::ANSWERS) { self.pick_answer(&value); return Ok(None); }
                if current.in_scope(new_controller::LAUNCHER_SCOPE) { self.choose_new_runtime(&value); return Ok(None); }
                if current.in_scope(new_controller::LAUNCHER_START_SCOPE) {
                    self.start_new_launcher_choice(&value);
                    return Ok(None);
                }
                if self.new_session.is_some() && current.in_scope(new_controller::SCOPE) { self.new_session_confirm(&value); return Ok(None); }
                if let Some(key)=value.strip_prefix("appearance-rank:").filter(|_|current.navigation_source().is_some()) {
                    match crate::selector::Overlay::rank_editor(key,&current.selected_rank()) {
                        Ok(editor)=> {let parent=std::mem::replace(current,editor);current.set_parent(parent);}
                        Err(error)=>self.transcript.show_error(&error),
                    }
                    self.dirty=true;return Ok(None);
                }
                if value=="appearance-new-inspect" && current.navigation_source().is_some() {
                    let detail=current.navigation_source().unwrap_or("No stable New descriptors are loaded").to_owned();
                    let parent=std::mem::replace(current,crate::selector::Overlay::appearance_detail("Inspect New order",detail));current.set_parent(parent);
                    self.dirty=true;return Ok(None);
                }
                let kind = current.kind;
                if matches!(kind, Kind::Login | Kind::Logout | Kind::Key) {
                    match current.company(&value) {
                        Some(row) if kind == Kind::Login => sign_in_to(
                            &self.runtime_bin,
                            &mut self.client,
                            &mut self.transcript,
                            &mut self.overlay,
                            row,
                            &mut self.prev_frame,
                            &mut self.dirty,
                            &mut self.device,
                        )?,
                        Some(row) => {
                            self.overlay = None;
                            run_logout_child(
                                &self.runtime_bin,
                                &mut self.client,
                                &mut self.transcript,
                                Some(&row),
                                &mut self.prev_frame,
                                &mut self.dirty,
                                &mut self.device,
                            )?;
                        }
                        None => submit_sign_in(
                            &self.runtime_bin,
                            &mut self.client,
                            &mut self.transcript,
                            &mut self.overlay,
                        )?,
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if kind == Kind::Model && value == crate::selector::browser_adapters::ANOTHER_COMPANY {
                    let wanted = current.browser_state().map(|state| state.query.clone()).unwrap_or_default();
                    let previous = self.overlay.take();
                    self.apply_action(KeyAction::PickLogin(wanted))?;
                    if let Some(previous) = previous {
                        if let Some(next) = self.overlay.as_mut() { next.set_parent(previous); }
                        else { self.overlay = Some(previous); }
                    }
                    return Ok(None);
                }
                let cancel = current.cancel_status.clone();
                let previous = self.overlay.take();
                let mut exit = None;
                if matches!(kind, Kind::Confirm | Kind::StopRoot) && value.is_empty() {
                    if let Some(message) = cancel {
                        self.transcript.show_status(&message);
                    }
                } else if kind == Kind::Confirm && value.starts_with("workspace-stop:") {
                    let directory = PathBuf::from(value.trim_start_matches("workspace-stop:"));
                    self.service_action(crate::sidebar::ServiceAction::Stop {
                        confirmed_directory: directory,
                    });
                } else if let Some(named) = value
                    .strip_prefix(bound_controller::CLOSE_TERMINALS)
                    .filter(|_| kind == Kind::Confirm)
                {
                    match serde_json::from_str::<Vec<CloseRequest>>(named) {
                        Ok(requests) if requests.iter().all(|request| self.terminals.close_effect(&request.session) == request.effect) => {
                            self.close_terminals(&requests.into_iter().map(|request| request.session).collect::<Vec<_>>());
                        },
                        Ok(_) => self.transcript.show_warning("The close effect changed; review the current view again"),
                        Err(error) => self.transcript.show_error(&format!("Close terminal: {error}")),
                    }
                } else if kind == Kind::Confirm && value.starts_with("/sidebar ") {
                    self.acting_on = self.menu_object.take();
                    let ran = self.run_command_line(&value);
                    self.acting_on = None;
                    exit = ran?;
                } else if kind == Kind::StopRoot {
                    match crate::live::shutdown(Path::new(&value)) {
                        Ok(()) => self.transcript.show_status("Root stopped"),
                        Err(error) => self.transcript.show_error(&error),
                    }
                    if let Some(watch) = self.watch.take() {
                        watch.close(&mut self.sides);
                    }
                } else if kind == Kind::Help {
                    self.input.clear();
                    self.input.insert_str(&value);
                    self.history.reset_browse();
                } else if matches!(kind, Kind::Menu | Kind::Input) {
                    self.acting_on = self.menu_object.take();
                    let ran = self.run_command_line(&value);
                    self.acting_on = None;
                    exit = ran?;
                } else if kind == Kind::Host {
                    if !value.is_empty() {
                        match crate::live::declared_bin(&value) {
                            Some(bin) => self.start_root(bin),
                            None => self
                                .transcript
                                .show_warning(&format!("no host declared as {value}")),
                        }
                    }
                } else if kind == Kind::Jev {
                    self.jev_action(&value)?;
                } else {
                    let picked = confirm_pick(
                        &mut self.client,
                        &mut self.transcript,
                        kind,
                        &value,
                        persist,
                    );
                    let picked = match picked {
                        Err(reason) if kind == Kind::Model => {
                            self.overlay = previous;
                            if let Some(overlay)=self.overlay.as_mut() { overlay.model_status(&reason); }
                            self.dirty = true;
                            return Ok(None);
                        }
                        other => other?,
                    };
                    match picked {
                        crate::commands::PickOutcome::Restore(text) => {
                            self.input.set(text);
                            self.history.reset_browse();
                        }
                        crate::commands::PickOutcome::Offer(text) => {
                            if self.input.is_empty() {
                                self.input.set(text);
                                self.history.reset_browse();
                            }
                        }
                        crate::commands::PickOutcome::Overlay(next) => self.overlay = Some(next),
                        crate::commands::PickOutcome::Reconnect(transition) => self.open_transition(transition),
                        crate::commands::PickOutcome::None => {}
                    }
                }
                for text in self.transcript.take_replay_users() {
                    self.history.push(&text);
                }
                self.dirty = true;
                if let Some(code) = exit {
                    return Ok(Some(code));
                }
            }
        }
        if self.overlay.is_none() && self.refocus_sidebar {
            self.refocus_sidebar = false;
            if let Some(slice) = self
                .sidebar
                .as_ref()
                .map(crate::sidebar::panel::SidebarPanel::slice)
            {
                self.sides.focus(Some(slice));
            }
        }
        Ok(None)
    }

    fn apply_action(&mut self, action: KeyAction) -> Result<(), String> {
        if self.session_view && matches!(action, KeyAction::PickResume) {
            self.pick_session("");
            return Ok(());
        }
        if let KeyAction::RestoredQueue(items)=action {self.open_restored_queue(items);return Ok(());}
        if matches!(action, KeyAction::PasteClipboard) { self.paste_clipboard(); return Ok(()); }
        if self.native_control_action(&action) { return Ok(()); }
        if self.bound.is_some() {
            let line = match &action {
                KeyAction::PickModel(_) => Some("/model"),
                KeyAction::PickThinking => Some("/thinking"),
                KeyAction::PickHelp => Some("/help"),
                KeyAction::Menu => Some("/menu"),
                _ => None,
            };
            if let Some(line) = line { self.bound_command(line, false); return Ok(()); }
            if matches!(action, KeyAction::PickSettings) {
                self.overlay = Some(crate::commands::settings_overlay(&self.transcript, &self.profile));
                if let Some(overlay)=self.overlay.as_mut(){overlay.accept_setting_value("appearance-composer-packs",&crate::composer_style::label());}
                self.dirty = true;
                return Ok(());
            }
        }
        if matches!(action, KeyAction::PickSettings) {
            apply_key_action(action, &self.runtime_bin, &mut self.client, &mut self.overlay,
                &mut self.transcript, &mut self.input, &mut self.dirty, &mut self.prev_frame, &mut self.device)?;
            if let Some(overlay)=self.overlay.as_mut(){overlay.accept_setting_value("appearance-composer-packs",&crate::composer_style::label());}
            if self.terminals.runtime_plugins().is_some() {
                if let Some(overlay) = self.overlay.as_mut() { overlay.offer_runtime_plugins(); }
            }
            return Ok(());
        }
        if let KeyAction::PickModel(filter) = &action {
            apply_key_action(
                KeyAction::PickModel(filter.clone()), &self.runtime_bin, &mut self.client,
                &mut self.overlay, &mut self.transcript, &mut self.input, &mut self.dirty,
                &mut self.prev_frame, &mut self.device,
            )?;
            let result = crate::model_picker::begin(&mut self.client, &mut self.transcript);
            if let Some(overlay) = self.overlay.as_mut() {
                overlay.model_status(if result.is_ok() { "Refreshing models…" }
                    else { "Could not refresh; showing cached models." });
            }
            self.dirty = true;
            return Ok(());
        }
        if let KeyAction::Reconnect(transition) = action {
            self.open_transition(transition);
            return Ok(());
        }
        if let KeyAction::RoleChild(task) = action { self.open_role_child(task); return Ok(()); }
        if matches!(action, KeyAction::Management) { self.open_management(); return Ok(()); }
        if matches!(action, KeyAction::ToggleRoots) {
            self.toggle_fold();
            return Ok(());
        }
        if matches!(action, KeyAction::NewRoot) {
            self.new_root();
            return Ok(());
        }
        if matches!(action, KeyAction::SendInNewRoot) {
            self.start_default_root();
            self.continuing = self.selection.is_some();
            return Ok(());
        }
        if matches!(action, KeyAction::Menu) {
            self.open_menu();
            return Ok(());
        }
        if let KeyAction::Sidebar { verb, text } = action {
            self.sidebar_verb(&verb, &text);
            return Ok(());
        }
        if matches!(action, KeyAction::ToggleWatch) {
            if let Some(panel) = self.watch.take() {
                panel.close(&mut self.sides);
                let rows = self.frame_rows();
                let sides = &mut self.sides;
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.resize(sides, rows, false);
                }
                return Ok(());
            }
            self.watch_cursor_root();
            return Ok(());
        }
        apply_key_action(
            action,
            &self.runtime_bin,
            &mut self.client,
            &mut self.overlay,
            &mut self.transcript,
            &mut self.input,
            &mut self.dirty,
            &mut self.prev_frame,
            &mut self.device,
        )
    }

    fn leader_chord(&mut self, chord: super::leader::Chord) -> Result<Option<i32>, String> {
        #[cfg(feature = "work-model")]
        if self.work_model_chord(&chord) { return Ok(None); }
        match chord {
            #[cfg(feature = "work-model")]
            super::leader::Chord::EditLayout => { self.transcript.show_status("The Work layout is not available in this workspace"); }
            super::leader::Chord::Fold => self.toggle_fold(),
            super::leader::Chord::Focus => {
                if self.sidebar_out_of_sight() {
                    self.toggle_fold();
                } else {
                    self.focus_sidebar();
                }
            }
            super::leader::Chord::Source => self.leader_source(),
            super::leader::Chord::New => self.new_root(),
            super::leader::Chord::Menu => self.open_menu(),
            super::leader::Chord::Help => self.apply_action(KeyAction::PickHelp)?,
            super::leader::Chord::Native => self.press_view_button()?,
            super::leader::Chord::Session(step) => {
                let terminals = &self.terminals;
                let request = self.sidebar.as_mut().and_then(|panel| {
                    panel.step_session(&mut self.sides, &mut self.transcript, step, &|session| terminals.owns(session))
                });
                self.send_window_edits();
                if self.sidebar.is_none() {
                    let label = self.leader.label();
                    self.transcript
                        .show_status(&format!("The sidebar is not open: {label} b opens it"));
                }
                self.sidebar_request(request)?;
            }
            super::leader::Chord::CopyMode => self.open_copy_mode(),
            super::leader::Chord::EditHistory => self.edit_history(),
            super::leader::Chord::ReopenClosed => self.reopen_closed(),
            super::leader::Chord::SplitRight => self.split_terminal(crate::terminal_source::SplitAxis::Horizontal),
            super::leader::Chord::SplitDown => self.split_terminal(crate::terminal_source::SplitAxis::Vertical),
            super::leader::Chord::ResizeSidebar(delta) => {
                if self.right_panel_focused() {
                    self.step_right_panel_width(-delta);
                } else if let Some(panel) = self.sidebar.as_mut() {
                    let current = panel.width() as isize;
                    let next = (current + delta)
                        .clamp(
                            crate::settings::SIDEBAR_WIDTH_MIN as isize,
                            crate::settings::SIDEBAR_WIDTH_MAX as isize,
                        ) as usize;
                    panel.set_width(&mut self.sides, next);
                    let _ = crate::settings::set_sidebar_width(next);
                    self.transcript.show_status(&format!("Sidebar width {next}"));
                }
            }
            super::leader::Chord::SendText(text) => {
                if self.native.is_some() {
                    self.native_typed(text.into_bytes());
                }
            }
            super::leader::Chord::Command(index) => self.run_command(index),
            super::leader::Chord::Literal => {
                if self.native.is_some() {
                    self.native_typed(vec![self.leader.byte()]);
                } else {
                    let (label, key) = (self.leader.label(), self.leader.literal());
                    self.transcript
                        .show_status(&format!("{label} {key} sends {label} to a TTY, and none is on screen"));
                }
            }
            super::leader::Chord::Cancel => {}
            super::leader::Chord::Unknown(key) => {
                let label = self.leader.label();
                self.transcript.show_status(&format!(
                    "{label} {key}: no such chord · {}",
                    self.leader.chord_keys()
                ));
            }
        }
        self.dirty = true;
        Ok(None)
    }

    pub(super) fn covers(&self, menu: Menu) -> bool {
        self.cover.is_some_and(|cover| cover.menu == menu)
    }

    pub(super) fn narrow(&self) -> bool {
        use super::side_zone::ZoneWidths;
        let (side, width) = self.sidebar.as_ref()
            .map_or_else(|| (Side::Left, crate::settings::sidebar_width()), |panel| (panel.side(), panel.width()));
        let zones = match side {
            Side::Left => ZoneWidths { left: width, ..ZoneWidths::default() },
            Side::Right => ZoneWidths { right: width, ..ZoneWidths::default() },
        };
        self.device.viewport(zones).is_ok_and(|view| view.zones() == ZoneWidths::default())
    }

    pub(super) fn sidebar_out_of_sight(&self) -> bool {
        self.sidebar.as_ref().is_none_or(crate::sidebar::panel::SidebarPanel::is_folded)
            || (self.narrow() && !self.covers(Menu::Sidebar))
    }

    pub(super) fn cover_sidebar(&mut self) {
        self.close_cover();
        let opened = self.sidebar.as_ref().is_none_or(crate::sidebar::panel::SidebarPanel::is_folded);
        if self.sidebar.is_none() {
            let folded = self.folded;
            self.open_sidebar(false);
            self.folded = folded;
        }
        if let Some(panel) = self.sidebar.as_mut() {
            panel.unfold(&mut self.sides);
        }
        self.cover = Some(Cover { menu: Menu::Sidebar, opened });
        self.focus_sidebar();
        self.dirty = true;
    }

    pub(super) fn close_cover(&mut self) {
        let Some(cover) = self.cover.take() else { return };
        self.sides.set_cover(None);
        match cover.menu {
            Menu::Sidebar => {
                if cover.opened {
                    if let Some(watch) = self.watch.take() {
                        watch.close(&mut self.sides);
                    }
                }
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.set_cover(&mut self.sides, None);
                    if cover.opened { panel.fold(&mut self.sides); }
                }
            }
            Menu::Panel if cover.opened => self.set_right_panel_open(false),
            Menu::Panel => self.put_right_panel_away(),
        }
        self.sides.focus(None);
        self.dirty = true;
    }

    fn settle_cover(&mut self) -> Result<(), String> {
        let Some(cover) = self.cover else {
            if self.sidebar_out_of_sight()
                && self.sidebar.as_ref().is_some_and(|panel| self.sides.focused() == Some(panel.slice()))
            {
                self.sides.focus(None);
            }
            return Ok(());
        };
        let (side, beside, held) = match cover.menu {
            Menu::Sidebar => {
                let side = self.sidebar.as_ref().map_or(Side::Left, crate::sidebar::panel::SidebarPanel::side);
                (side, !self.narrow(), self.sides.focused_on(side))
            }
            Menu::Panel => (Side::Right, self.right_panel_room() > 0,
                self.sides.focused_on(Side::Right) || self.ui_extensions.focus_requested),
        };
        let aside = self.overlay.is_some() || self.managing();
        if beside || (!aside && !held) {
            self.close_cover();
            return Ok(());
        }
        let cols = usize::from(self.device.viewport(self.sides.widths())?.cols);
        self.sides.set_cover((!aside).then_some((side, cols)));
        if let Some(panel) = self.sidebar.as_mut().filter(|_| cover.menu == Menu::Sidebar) {
            panel.set_cover(&mut self.sides, (!aside).then_some(cols));
        }
        Ok(())
    }

    fn toggle_fold(&mut self) {
        if self.session_view {
            self.pick_session("");
            return;
        }
        if self.covers(Menu::Sidebar) {
            self.close_cover();
            return;
        }
        if self.narrow() {
            self.cover_sidebar();
            return;
        }
        self.close_cover();
        match self
            .sidebar
            .as_ref()
            .map(crate::sidebar::panel::SidebarPanel::is_folded)
        {
            None => self.open_sidebar(true),
            Some(true) => {
                let sides = &mut self.sides;
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.unfold(sides);
                }
                self.folded = false;
                self.focus_sidebar();
            }
            Some(false) => {
                if let Some(watch) = self.watch.take() {
                    watch.close(&mut self.sides);
                }
                let sides = &mut self.sides;
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.fold(sides);
                }
                self.folded = true;
                self.sides.focus(None);
            }
        }
    }

    fn open_sidebar(&mut self, take_keyboard: bool) {
        let own = self.own_socket();
        let rows = self.frame_rows();
        let watch = self.watch.is_some();
        let leader = self.leader.mark();
        self.sidebar = Some(crate::sidebar::panel::SidebarPanel::open(
            &mut self.sides,
            rows,
            watch,
            own.as_deref(),
            leader,
        ));
        self.read_sidebar();
        self.sidebar_opened();
        self.folded = false;
        if take_keyboard {
            self.focus_sidebar();
        }
    }

    fn focus_sidebar(&mut self) {
        let Some(slice) = self
            .sidebar
            .as_ref()
            .map(crate::sidebar::panel::SidebarPanel::slice)
        else {
            return;
        };
        self.sides.focus(Some(slice));
        if let Some(panel) = self.sidebar.as_ref() {
            panel.announce(&mut self.transcript);
        }
    }

    fn sidebar_request(
        &mut self,
        request: Option<crate::sidebar::panel::Request>,
    ) -> Result<(), String> {
        use crate::sidebar::panel::Request;
        let local_new = matches!(&request, Some(Request::New))
            && self.sidebar.as_ref().is_some_and(|panel| panel.tree().workspace_sections);
        if !local_new && matches!(&request, Some(Request::Bind(_) | Request::Stored(_) | Request::Attach(_) | Request::Continue(_)
            | Request::New | Request::Start(_) | Request::Create(_) | Request::CreateHere(_)
            | Request::AppOpen(_))) {
            self.initial_view_cancelled = true;
            self.cancel_prepared_bind();
            self.close_cover();
        }
        match request {
            Some(Request::Attach(socket)) => self.switch_to_root(&socket),
            Some(Request::Continue(session)) => self.continue_root(session, false),
            Some(Request::Tasks(open)) => {
                let here = matches!(*open, Request::Here);
                self.sidebar_request(Some(*open))?;
                if here {
                    if self.management.is_none() { self.open_management(); }
                } else {
                    self.tasks_after_open = self.selection.is_some();
                }
            }
            Some(Request::Watch(socket)) => self.watch_root(&socket),
            Some(Request::Stop) => self.ask_to_stop_cursor_root(),
            Some(Request::New) => self.new_root(),
            Some(Request::Menu) => {
                self.open_menu();
                self.refocus_sidebar = true;
            }
            Some(Request::Fold) => self.toggle_fold(),
            Some(Request::Edit(edit)) => {
                self.apply_sidebar_edit(&edit);
            }
            Some(Request::RowMenu) => self.open_row_menu(),
            Some(Request::Start(name)) => match crate::live::declared_bin(&name) {
                Some(bin) => self.start_root(bin),
                None => self
                    .transcript
                    .show_warning(&format!("no host declared as {name}")),
            },
            Some(Request::Here) => self.enter_current(),
            Some(Request::Stored(session)) => self.bind_stored(session),
            Some(Request::Bind(session)) => self.bind(session),
            Some(Request::AppOpen(id)) => self.begin_app(&id),
            Some(Request::AppClose(id)) => self.begin_app_close(&id),
            Some(Request::Create(offer)) => { self.place_new(); self.begin_create(&offer); }
            Some(Request::OpenNew) => self.open_new_launcher(),
            Some(Request::CreateHere(session)) => self.begin_context_from_row(session),
            Some(Request::Retry) => self.retry_sidebar(),
            Some(Request::GroupSelection) => self.sidebar_verb("group-selection", ""),
            Some(Request::Memo) => self.sidebar_verb("memo", ""),
            Some(Request::Structure { anchor, act }) => {
                #[cfg(feature = "work-model")]
                self.work_model_structure_request(&anchor, act);
                #[cfg(not(feature = "work-model"))]
                let _ = (anchor, act);
            }
            Some(request @ (Request::Source { .. } | Request::OpenLastKnown { .. } | Request::Machines | Request::CancelSource | Request::SourcesView
                | Request::Arrange | Request::WorkspaceMenu { .. } | Request::TagMenu { .. } | Request::MachineMenu { .. } | Request::MoveMachine { .. })) => {
                self.sidebar_source_request(request);
            }
            None => {}
        }
        Ok(())
    }

    fn enter_current(&mut self) {
        self.unbind();
        self.sides.focus(None);
        self.dirty = true;
    }

    pub(super) fn open_sidebar_for_entry(&mut self) {
        if self.session_view {
            return;
        }
        if self.narrow() {
            if self.sidebar.is_none() { self.open_sidebar(false); }
            self.dirty = true;
            return;
        }
        if self
            .sidebar
            .as_ref()
            .map_or(true, crate::sidebar::panel::SidebarPanel::is_folded)
        {
            self.toggle_fold();
        }
        self.focus_sidebar();
        if self.workspace_local_roots() { self.arrows_to_list(); }
        self.dirty = true;
    }

    fn show_sidebar(&mut self) {
        if self.session_view || !self.narrow() {
            self.open_sidebar_for_entry();
        } else if self.sidebar_out_of_sight() {
            self.cover_sidebar();
        }
    }

    fn pick_session(&mut self, filter: &str) {
        self.overlay = Some(crate::browse::session_picker(filter));
        self.dirty = true;
    }

    fn cursor_to_new_section(&mut self) -> bool {
        if self.sidebar_out_of_sight() {
            self.toggle_fold();
        }
        let sides = &mut self.sides;
        let transcript = &mut self.transcript;
        let Some(panel) = self.sidebar.as_mut() else {
            return false;
        };
        if !panel.cursor_to_new(sides, transcript) {
            return false;
        }
        let slice = panel.slice();
        self.sides.focus(Some(slice));
        self.dirty = true;
        true
    }

    fn send_window_edits(&mut self) {
        let Some(panel) = self.sidebar.as_mut() else {
            return;
        };
        let edits = panel.take_window_edits();
        for edit in edits {
            let _ = self.source.begin_apply(&crate::sidebar::Edit::Window(edit));
        }
    }

    fn apply_sidebar_edit(&mut self, edit: &crate::sidebar::Edit) -> bool {
        self.submit_sidebar_edit(edit, false)
    }

    fn place_dropped(
        &mut self,
        group: String,
        parent: Option<String>,
        before: Option<String>,
        sessions: Vec<crate::sidebar::SessionId>,
        marks: bool,
    ) {
        if sessions.is_empty() {
            return;
        }
        self.submit_sidebar_edit(&crate::sidebar::Edit::Place { group, sessions, parent, before }, marks);
    }

    fn submit_sidebar_edit(&mut self, edit: &crate::sidebar::Edit, marks: bool) -> bool {
        self.dirty = true;
        match self.source.begin_apply(edit) {
            Ok(token) => {
                let ahead = self.source_actions.len();
                self.source_actions.push_back(Asked { token, marks, memo: None });
                self.transcript.show_status(&if ahead == 0 {
                    "Sidebar edit pending; awaiting owner readback".to_owned()
                } else {
                    format!("Sidebar edit queued behind {ahead}; awaiting owner readback")
                });
                true
            }
            Err(error) => {
                self.transcript.show_warning(&error);
                false
            }
        }
    }

    fn hidden_verb(&mut self, verb: &str, text: &str) {
        self.dirty = true;
        let Some(panel) = self.sidebar.as_ref() else {
            self.transcript.show_warning("the sidebar is not open");
            return;
        };
        let hidden = panel.hidden_groups();
        if verb == "hidden" {
            if hidden.is_empty() {
                self.transcript.show_status("No hidden groups");
                return;
            }
            let items = hidden
                .iter()
                .map(|group| {
                    let label = if group.archived {
                        format!("{} · {}", group.label, crate::sidebar::model::ARCHIVED)
                    } else {
                        group.label.clone()
                    };
                    menu_row(&label, &format!("/sidebar mount {}", group.id))
                })
                .collect();
            self.overlay = Some(Overlay::menu(HIDDEN_GROUPS_TITLE, items));
            self.menu_object = None;
            self.sides.focus(None);
            self.refocus_sidebar = true;
            return;
        }
        let id = text.trim();
        if !hidden.iter().any(|group| group.id == id) {
            self.transcript
                .show_warning(&format!("no hidden group {id:?}: {HIDDEN_GROUPS_TITLE} lists them"));
            return;
        }
        let edit = crate::sidebar::Edit::Window(crate::sidebar::WindowEdit::Mount { group: id.to_owned() });
        self.apply_sidebar_edit(&edit);
    }

    fn selection_verb(&mut self, verb: &str, text: &str) {
        let Some(panel) = self.sidebar.as_mut() else {
            self.transcript.show_warning("the sidebar is not open");
            return;
        };
        self.dirty = true;
        if verb == "clear-selection" {
            panel.clear_marks(&mut self.sides);
            self.transcript.show_status("Selection cleared");
            return;
        }
        let sessions = panel.marked_sessions();
        if sessions.is_empty() {
            self.transcript.show_warning(NOTHING_MARKED);
        } else if text.is_empty() {
            let count = sessions.len();
            self.overlay = Some(Overlay::input(
                "Group selection",
                "/sidebar group-selection ",
                "",
                &format!("Name the group for the {count} marked · Enter groups them · Esc cancels"),
            ));
            self.menu_object = None;
            self.sides.focus(None);
        } else {
            self.submit_sidebar_edit(
                &crate::sidebar::Edit::GroupSessions {
                    id: crate::sidebar::source::fresh_id(),
                    label: text.to_owned(),
                    sessions,
                },
                true,
            );
        }
    }

    fn open_current_row_menu(&mut self) {
        let target = self
            .sidebar
            .as_ref()
            .and_then(crate::sidebar::panel::SidebarPanel::this_target);
        match target {
            Some(target) => self.open_row_menu_for(target),
            None => self.open_menu(),
        }
    }

    fn group_terminals(&self, group: &str) -> Vec<crate::sidebar::SessionId> {
        let nodes = self
            .sidebar
            .as_ref()
            .and_then(|panel| panel.group(group))
            .map(|group| group.nodes.iter().map(|node| node.session.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        self.owned_terminals(&nodes)
    }

    fn open_row_menu(&mut self) {
        let Some(target) = self
            .sidebar
            .as_ref()
            .and_then(crate::sidebar::panel::SidebarPanel::cursor_target)
        else {
            return;
        };
        self.open_row_menu_for(target);
    }

    fn open_row_menu_for(&mut self, target: crate::sidebar::panel::Target) {
        let groups = self
            .sidebar
            .as_ref()
            .map_or_else(Vec::new, |panel| panel.groups().to_vec());
        let marked = self
            .sidebar
            .as_ref()
            .map_or(0, |panel| panel.marked_sessions().len());
        let session = match &target {
            crate::sidebar::panel::Target::Session { session, .. } => Some(session.clone()),
            crate::sidebar::panel::Target::Heading { .. }
            | crate::sidebar::panel::Target::Reference { .. }
            | crate::sidebar::panel::Target::Participant { .. } => None,
        };
        let owned = session.as_ref().is_some_and(|session| self.terminals.owns(session));
        let managed = session.as_ref().is_some_and(|session| self.terminals.manages(session));
        let resumable = session.as_ref().is_some_and(|session| owned && self.terminals.reviews_resume(session)
            || !owned && self.stored_session(session));
        let continues = session.as_ref().is_some_and(|session| self.terminals.continues(session));
        let renamable = managed;
        let effects: Vec<_> = match &target {
            crate::sidebar::panel::Target::Heading { group: Some(group), .. } => self.group_terminals(group).iter()
                .map(|session| self.terminals.close_effect(session)).collect(),
            _ => Vec::new(),
        };
        let terminals = effects.len();
        let detached = effects.iter().filter(|effect| **effect == CloseEffect::Detach).count();
        let stopping = effects.iter().filter(|effect| **effect == CloseEffect::StopSession).count();
        let close_effect = session.as_ref().map_or(CloseEffect::Terminate, |session| self.terminals.close_effect(session));
        let kept = self.sidebar.as_ref().map_or_else(Vec::new, |panel| panel.tree().kept.clone());
        let named = session
            .as_ref()
            .and_then(|session| self.sidebar.as_ref()?.tree().session(session))
            .is_some_and(|session| session.named);
        let linked = session.as_ref().is_some_and(|session| self.link_to(session).is_some());
        let record = match &target {
            crate::sidebar::panel::Target::Session { session, .. } => self.has_record(session),
            crate::sidebar::panel::Target::Heading { group: Some(id), .. } => self
                .sidebar
                .as_ref()
                .and_then(|panel| panel.group(id))
                .is_some_and(|group| group.nodes.iter().any(|node| self.has_record(&node.session))),
            _ => false,
        };
        let ox_openable = session
            .as_ref()
            .is_some_and(|session| {
                matches!((session.provider.as_str(), session.flavor.as_str()),
                    ("ox", "ox-cli" | "ox-child") | ("oxv1", "oxv1-cli" | "oxv1-child" | "oxv1-task"))
            });
        let ox_live = session
            .as_ref()
            .is_some_and(|session| self.sidebar.as_ref().and_then(|panel| panel.live_root(session)).is_some());
        let ox_own = session
            .as_ref()
            .is_some_and(|session| self.sidebar.as_ref().is_some_and(|panel| panel.is_own_root(session)));
        let (loose_rows, references) = self.sidebar.as_ref().map_or_else(
            || (Vec::new(), Vec::new()),
            |panel| (panel.loose_rows(), panel.references().iter().map(|reference| reference.id.clone()).collect()),
        );
        let facts = MenuFacts {
            read_only: self.source.read_only(),
            groups: &groups,
            resumable,
            continues,
            marked,
            owned,
            terminals,
            renamable,
            kept: &kept,
            managed,
            close_effect,
            detached,
            stopping,
            named,
            linked,
            record,
            ox_openable,
            ox_live,
            ox_own,
            loose_rows: &loose_rows,
            references: &references,
        };
        let (title, mut items) = row_menu_items(&target, &facts);
        if let Some(session) = session.as_ref().filter(|session| self.terminals.supports_family(session)) {
            items.push(menu_row("Session family…", &session_family::family_menu_value(session, None)));
        }
        #[cfg(feature = "work-model")]
        if let Some(session) = session.as_ref().filter(|session| self.work_model_offers_row(session)) {
            let value = serde_json::to_string(session).unwrap_or_default();
            items.push(menu_row("Show in the Work layout", &format!("/work-model-row show {value}")));
            items.push(menu_row("Work layout: every session side by side", &format!("/work-model-row spread {value}")));
            items.push(menu_row("Work layout: move or tag this session…", &format!("/work-model-row menu {value}")));
        }
        if items.is_empty() {
            self.open_menu();
            return;
        }
        self.overlay = Some(Overlay::menu(&title, items));
        self.menu_object = Some(MenuObject::Row(target));
        self.sides.focus(None);
        self.refocus_sidebar = true;
        self.dirty = true;
    }

    #[allow(clippy::too_many_lines)]
    fn sidebar_verb(&mut self, verb: &str, text: &str) {
        if self.session_view && matches!(verb, "open" | "find") {
            self.pick_session(text);
            return;
        }
        use crate::sidebar::panel::Target;
        use crate::sidebar::ServiceAction;
        use crate::sidebar::{Edit, WindowEdit};
        let object = self.acting_on.take();
        if self.tty_verb(verb, text, object.as_ref()) {
            return;
        }
        if self.recent_verb(verb, text) {
            return;
        }
        if self.save_verb(verb, text, object.as_ref()) {
            return;
        }
        if self.window_verb(verb, text) {
            return;
        }
        match verb {
            "services" => {
                self.open_services();
                return;
            }
            "service-refresh" => {
                self.service_action(ServiceAction::Refresh);
                return;
            }
            "service-start" => {
                self.service_action(ServiceAction::Start);
                return;
            }
            "service-restart-host" => {
                self.service_action(ServiceAction::RestartHost);
                return;
            }
            "service-operation" => {
                if let Some(operation_id) = self.source.services().operation_id {
                    self.service_action(ServiceAction::InspectOperation { operation_id });
                } else {
                    self.transcript
                        .show_warning("No retained service operation");
                    self.dirty = true;
                }
                return;
            }
            "service-stop" => {
                let snapshot = self.source.services();
                if let Some(directory) = snapshot.directory {
                    self.overlay = Some(Overlay::yes_no("Stop workspace service", &format!("Stop Headless AND its dedicated PTY job at {}? Terminal sessions may be interrupted.", directory.display()), &format!("workspace-stop:{}", directory.display())));
                    self.dirty = true;
                }
                return;
            }
            _ => {}
        }
        if verb == "find" {
            self.show_sidebar();
            if let Some(panel) = self.sidebar.as_mut() {
                panel.open_search(&mut self.sides, &mut self.transcript);
            }
            self.dirty = true;
            return;
        }
        if verb == "new-group" {
            self.new_group(text);
            return;
        }
        if verb == "history-older" {
            let mut words = text.split_whitespace();
            match (words.next(), words.next().and_then(|before| before.parse::<u64>().ok())) {
                (Some(group), Some(before)) => self.show_group_history_page(group, Some(before)),
                _ => self.transcript.show_warning("say which page: /sidebar history-older <group id> <revision>"),
            }
            self.dirty = true;
            return;
        }
        if matches!(verb, "group-selection" | "clear-selection") {
            self.selection_verb(verb, text);
            return;
        }
        if matches!(verb, "hidden" | "mount") {
            self.hidden_verb(verb, text);
            return;
        }
        let Some(panel) = self.sidebar.as_ref() else {
            self.transcript.show_warning("the sidebar is not open");
            return;
        };
        let asked_for = object.clone();
        let target = match object {
            Some(MenuObject::Row(target)) => {
                if !panel.holds(&target) {
                    self.transcript.show_warning(GONE_ROW);
                    if verb == "memo-save" {
                        self.ask_name("Edit memo", "memo-save", text,
                            "Target changed · draft kept · Esc cancels", MenuObject::Row(target));
                        self.overlay = self.overlay.take().map(Overlay::allow_empty_input);
                        self.refocus_sidebar = true;
                    }
                    self.dirty = true;
                    return;
                }
                target
            }
            Some(MenuObject::Terminal { key, row } | MenuObject::Turn { key, row, .. }) => {
                match row.filter(|_| key == self.tty_key()) {
                    Some(session) => Target::Session { group: None, node: None, session },
                    None => {
                        self.transcript.show_warning(GONE_TERMINAL);
                        self.dirty = true;
                        return;
                    }
                }
            }
            None => {
                let Some(target) = panel.cursor_target() else {
                    self.transcript
                        .show_warning("no row under the sidebar's cursor");
                    return;
                };
                target
            }
        };
        let asked_for = asked_for.unwrap_or_else(|| MenuObject::Row(target.clone()));
        if self.refused_on_reference(verb, &target) {
            return;
        }
        let Some(panel) = self.sidebar.as_ref() else {
            return;
        };
        let title_of = |session: &crate::sidebar::SessionId| {
            panel.session_title(session).unwrap_or_else(|| session.native_id.clone())
        };
        match verb {
            "resume" => {
                match &target {
                    Target::Session { session, .. } if self.terminals.owns(session) && self.terminals.reviews_resume(session)
                        || self.stored_session(session) && !self.terminals.owns(session) => {
                        self.resume_stored(session.clone());
                    }
                    _ => {
                        self.transcript.show_warning(NO_RESUME);
                        self.dirty = true;
                    }
                }
                return;
            }
            "continue" => {
                match &target {
                    Target::Session { session, .. } if self.terminals.continues(session) => {
                        self.start_continue(session.clone());
                    }
                    _ => {
                        self.transcript.show_warning("This row has no conversation to copy into another harness.");
                        self.dirty = true;
                    }
                }
                return;
            }
            "select" => {
                let sides = &mut self.sides;
                let transcript = &mut self.transcript;
                if let Some(panel) = self.sidebar.as_mut() {
                    if panel.cursor_to_target(&target, sides) {
                        panel.select_cursor(sides, transcript);
                    } else {
                        transcript.show_warning(crate::sidebar::panel::FILTERED);
                    }
                }
                self.send_window_edits();
            }
            "open" => {
                let terminals = &self.terminals;
                let sides = &mut self.sides;
                let transcript = &mut self.transcript;
                let mut shown = true;
                let request = self.sidebar.as_mut().and_then(|panel| {
                    shown = panel.cursor_to_target(&target, sides);
                    shown
                        .then(|| panel.open_at_cursor(sides, transcript, &|session| terminals.owns(session)))
                        .flatten()
                });
                if !shown {
                    self.transcript.show_warning(crate::sidebar::panel::FILTERED);
                }
                self.send_window_edits();
                if request.is_some() {
                    self.refocus_sidebar = false;
                }
                if let Err(error) = self.sidebar_request(request) {
                    self.transcript.show_warning(&error);
                }
                self.dirty = true;
                return;
            }
            "watch" => {
                let shown = self.sidebar.as_mut().is_some_and(|panel| panel.cursor_to_target(&target, &mut self.sides));
                if shown {
                    self.refocus_sidebar = false;
                    self.watch_cursor_root();
                } else {
                    self.transcript.show_warning(crate::sidebar::panel::FILTERED);
                }
                self.dirty = true;
                return;
            }
            "stop" => {
                let shown = self.sidebar.as_mut().is_some_and(|panel| panel.cursor_to_target(&target, &mut self.sides));
                if shown {
                    self.refocus_sidebar = false;
                    self.ask_to_stop_cursor_root();
                } else {
                    self.transcript.show_warning(crate::sidebar::panel::FILTERED);
                }
                self.dirty = true;
                return;
            }
            "group" => {
                let Target::Session { session, .. } = &target else {
                    self.transcript
                        .show_warning("a group is made from a chat, not a heading");
                    return;
                };
                if text.is_empty() {
                    let suggested = title_of(session);
                    self.ask_name(
                        "Create group with this chat",
                        "group",
                        &suggested,
                        "Name the group · Enter creates it · Esc cancels",
                        asked_for,
                    );
                    return;
                }
                self.apply_sidebar_edit(&Edit::CreateGroup {
                    id: crate::sidebar::source::fresh_id(),
                    label: text.to_owned(),
                    first: Some(session.clone()),
                });
            }
            "add" => {
                let Target::Session { session, .. } = &target else {
                    self.transcript
                        .show_warning("a chat is added to a group, not a heading");
                    return;
                };
                let group = text.trim();
                if group.is_empty() {
                    self.transcript
                        .show_warning("say which group: /sidebar add <group id>");
                    return;
                }
                if panel.group(group).is_none() {
                    self.transcript
                        .show_warning(&format!("no group {group:?} in the sidebar"));
                    return;
                }
                self.apply_sidebar_edit(&Edit::Add {
                    group: group.to_owned(),
                    session: session.clone(),
                    parent: None,
                });
            }
            "also" => {
                let Target::Session { group: Some(_), session, .. } = &target else {
                    self.transcript
                        .show_warning("a chat in a group is also added to another; this one is in none");
                    return;
                };
                let group = text.trim();
                let Some(other) = panel.group(group) else {
                    self.transcript.show_warning(&format!("no group {group:?} in the sidebar"));
                    return;
                };
                if other.nodes.iter().any(|node| &node.session == session) {
                    self.transcript
                        .show_warning(&format!("{} holds this chat already", other.label));
                    return;
                }
                self.apply_sidebar_edit(&Edit::AlsoAdd { group: group.to_owned(), session: session.clone() });
            }
            "remove" => {
                let Target::Session { group: Some(group), node: Some(node), .. } = target else {
                    self.transcript.show_warning("this chat is in no group");
                    return;
                };
                self.apply_sidebar_edit(&Edit::Remove { group, node });
            }
            "forget" => {
                let Target::Session { group: None, session, .. } = target else {
                    self.transcript.show_warning("only a saved loose entry is removed from the window");
                    return;
                };
                if !panel.tree().kept.contains(&session) {
                    self.transcript
                        .show_warning("not a saved entry: it stands here because a terminal runs it");
                    return;
                }
                self.apply_sidebar_edit(&Edit::Window(WindowEdit::Forget { session }));
            }
            "keep" => {
                let Target::Session { group: None, session, .. } = target else {
                    self.transcript.show_warning("only a loose chat is kept in Sessions; a grouped one stands in its group");
                    return;
                };
                if panel.tree().kept.contains(&session) {
                    self.transcript.show_status("already kept in Sessions");
                    return;
                }
                self.apply_sidebar_edit(&Edit::Window(WindowEdit::Keep { session }));
            }
            "indent" | "outdent" | "flatten" => {
                let Target::Session {
                    group: Some(group),
                    node: Some(node),
                    ..
                } = target
                else {
                    self.transcript.show_warning("this chat is in no group");
                    return;
                };
                let action = match verb {
                    "indent" => crate::sidebar::NodeAction::Indent,
                    "outdent" => crate::sidebar::NodeAction::Outdent,
                    _ => crate::sidebar::NodeAction::Flatten,
                };
                self.apply_sidebar_edit(&Edit::Node {
                    group,
                    node,
                    action,
                });
            }
            "ungroup" => match target {
                Target::Heading {
                    group: Some(group), ..
                } => {
                    self.apply_sidebar_edit(&Edit::Ungroup { id: group });
                }
                Target::Session {
                    group: Some(group),
                    node: Some(node),
                    ..
                } => {
                    self.apply_sidebar_edit(&Edit::Remove { group, node });
                }
                _ => self
                    .transcript
                    .show_warning("Ungrouped is not a group, and this chat is in none"),
            },
            "rename" => match target {
                Target::Heading {
                    group: Some(group),
                    label,
                } => {
                    if text.is_empty() {
                        self.ask_name("Rename group", "rename", &label, "Enter renames it · Esc cancels", asked_for);
                        return;
                    }
                    let purpose = panel
                        .group(&group)
                        .map(|group| group.purpose.clone())
                        .unwrap_or_default();
                    self.apply_sidebar_edit(&Edit::RenameGroup {
                        id: group,
                        label: text.to_owned(),
                        purpose,
                    });
                }
                Target::Session { session, .. } => {
                    if text.is_empty() {
                        let title = title_of(&session);
                        self.ask_name("Rename terminal", "rename", &title, "Enter renames it · Esc cancels", asked_for);
                        return;
                    }
                    self.apply_sidebar_edit(&Edit::RenameSession {
                        session,
                        title: text.to_owned(),
                    });
                }
                Target::Heading { group: None, .. } => {
                    self.transcript
                        .show_warning("Ungrouped is not a group, and has no label to change");
                }
                Target::Reference { .. } | Target::Participant { .. } => {
                    self.transcript.show_warning("a collaboration reference keeps its source's names");
                }
            },
            "clear-name" => match target {
                Target::Session { session, .. } => {
                    self.apply_sidebar_edit(&Edit::ClearSessionName { session });
                }
                Target::Heading { .. } | Target::Reference { .. } | Target::Participant { .. } => {
                    self.transcript.show_warning("only a terminal's name is cleared");
                }
            },
            "copy-link" => {
                let Target::Session { session, .. } = &target else { return };
                let Some(link) = self.link_to(session) else { return };
                match crate::commands::write_clipboard(&link).and_then(|request| self.device.copy(request)) {
                    Ok(crate::clipboard::CopyOutcome::Native) => self.transcript.show_status("Link copied"),
                    Ok(crate::clipboard::CopyOutcome::TerminalSent) => self.transcript.show_status(crate::clipboard::TERMINAL_SENT),
                    Err(error) => self.transcript.show_warning(&format!("Not copied: {error}")),
                }
            }
            "purpose" | "memo" | "memo-save" => {
                if matches!(&target, Target::Heading { group: None, .. }) && verb != "purpose" {
                    self.edit_ungrouped_memo(verb, text, asked_for);
                    return;
                }
                let key = match &target {
                    Target::Heading { group: Some(group), .. } => MemoKey::Group(group.clone()),
                    Target::Session { group: Some(group), node: Some(node), session } if verb != "purpose" => MemoKey::Node(group.clone(), node.clone(), session.clone()),
                    _ => {
                        self.transcript.show_warning("Only a group or grouped session has a memo");
                        return;
                    }
                };
                let group_id = match &key {
                    MemoKey::Group(group) | MemoKey::Node(group, ..) => group,
                    MemoKey::Section(_) => return,
                };
                let Some(current) = panel.group(group_id).cloned() else {
                    self.transcript.show_warning("Memo group is missing");
                    return;
                };
                if text.is_empty() && verb != "memo-save" {
                    let memo = verb == "memo";
                    let stored = match &key {
                        MemoKey::Group(_) => current.purpose.clone(),
                        MemoKey::Node(group, node, _) => panel.tree().node_memos.get(group)
                            .and_then(|notes| notes.get(node)).cloned().unwrap_or_default(),
                        MemoKey::Section(_) => return,
                    };
                    let draft = self.memo_drafts.get(&key).cloned().filter(|_| memo).unwrap_or(stored);
                    self.ask_name(
                        if memo { "Edit memo" } else { "Edit purpose" },
                        if memo { "memo-save" } else { "purpose" },
                        &draft,
                        if memo { "Enter saves · empty clears · Esc cancels" }
                        else { "Enter saves it · - leaves the group none · Esc cancels" },
                        asked_for,
                    );
                    if memo { self.overlay = self.overlay.take().map(Overlay::allow_empty_input); }
                    self.refocus_sidebar = true;
                    return;
                }
                let purpose = if verb == "purpose" && text.trim() == "-" { String::new() } else { text.to_owned() };
                if verb == "memo-save" {
                    self.memo_drafts.insert(key.clone(), purpose.clone());
                }
                let edit = match &key {
                    MemoKey::Group(_) => Edit::RenameGroup { id: current.id, label: current.label, purpose: purpose.clone() },
                    MemoKey::Node(group, node, _) => Edit::SetNodeMemo { group: group.clone(), node: node.clone(), text: purpose.clone() },
                    MemoKey::Section(_) => return,
                };
                let accepted = self.apply_sidebar_edit(&edit);
                if verb == "memo-save" {
                    if accepted {
                        if let Some(asked) = self.source_actions.back_mut() {
                            asked.memo = Some((key, purpose));
                        }
                    } else {
                        self.reopen_memo(&key);
                    }
                }
            }
            "move-terminal-up" | "move-terminal-down" => {
                match self.terminal_move(&target, verb == "move-terminal-up") {
                    Ok(edit) => {
                        self.apply_sidebar_edit(&Edit::Window(edit));
                    }
                    Err(said) => self.transcript.show_warning(said),
                }
                self.dirty = true;
                return;
            }
            "move-up" | "move-down" => {
                let up = verb == "move-up";
                if let Some(step) = self.reference_move(&target, up) {
                    match step {
                        Ok(edit) => {
                            self.apply_sidebar_edit(&Edit::Window(edit));
                        }
                        Err(said) => self.transcript.show_warning(said),
                    }
                    self.dirty = true;
                    return;
                }
                let edit = match target {
                    Target::Heading { group: Some(group), .. } => Edit::Window(WindowEdit::Move { group, up }),
                    Target::Session { group: Some(group), node: Some(node), .. } => Edit::Node {
                        group,
                        node,
                        action: if up { crate::sidebar::NodeAction::Up } else { crate::sidebar::NodeAction::Down },
                    },
                    Target::Session { group: None, session, .. } if panel.tree().kept.contains(&session) => {
                        Edit::Window(WindowEdit::ShiftLoose { session, up })
                    }
                    Target::Session { .. } => {
                        self.transcript
                            .show_warning("not a saved entry: only the window's kept loose entries move");
                        return;
                    }
                    Target::Heading { group: None, .. } | Target::Reference { .. } | Target::Participant { .. } => {
                        self.transcript
                            .show_warning("the window's order and what it shows are a group's");
                        return;
                    }
                };
                self.apply_sidebar_edit(&edit);
            }
            "hide" => {
                if let Some(hide) = self.terminal_hide(&target) {
                    match hide {
                        Ok(edit) => {
                            self.apply_sidebar_edit(&Edit::Window(edit));
                        }
                        Err(said) => self.transcript.show_warning(said),
                    }
                    self.dirty = true;
                    return;
                }
                let Target::Heading { group: Some(group), .. } = target else {
                    self.transcript
                        .show_warning("the window's order and what it shows are a group's");
                    return;
                };
                self.apply_sidebar_edit(&Edit::Window(WindowEdit::Hide { group }));
            }
            "restore" => {
                let Some(group) = (match &target {
                    Target::Heading { group: Some(group), .. } => panel.group(group).filter(|group| group.archived),
                    _ => None,
                }) else {
                    self.transcript.show_warning("only an archived group is restored");
                    return;
                };
                let id = group.id.clone();
                self.apply_sidebar_edit(&Edit::Restore { id });
            }
            "archive" => {
                let Some(group) = (match &target {
                    Target::Heading { group: Some(group), .. } => panel.group(group),
                    _ => None,
                }) else {
                    self.transcript.show_warning("only a group is archived");
                    return;
                };
                if group.archived {
                    self.transcript.show_status("already archived; Restore brings it back");
                    return;
                }
                let id = group.id.clone();
                self.apply_sidebar_edit(&Edit::Archive { id });
            }
            "close" => {
                let Target::Session { session, .. } = &target else {
                    self.transcript
                        .show_warning("a terminal is closed from its own row");
                    return;
                };
                if !self.terminals.owns(session) {
                    self.transcript
                        .show_warning("no terminal of this window runs this chat");
                    return;
                }
                if !self.terminals.manages(session) {
                    self.transcript
                        .show_warning("this terminal is another workspace's: it is closed there");
                    return;
                }
                let title = title_of(session);
                let sessions = [session.clone()];
                let effect = self.terminals.close_effect(session);
                let message = match effect {
                    CloseEffect::Terminate => format!("Close the terminal running {title}? What runs in it ends."),
                    CloseEffect::Detach => format!("Close the view of {title}? The conversation and any running work are kept. Reopen it from Sessions."),
                    CloseEffect::StopSession => format!("Close the session for {title}? Any running work stops; conversation history is kept."),
                };
                self.ask_to_close_terminals(&sessions, effect.label(), &message);
                return;
            }
            "close-group" => {
                let Target::Heading {
                    group: Some(group),
                    label,
                } = &target
                else {
                    self.transcript
                        .show_warning("only a group's terminals close together");
                    return;
                };
                let sessions = self.group_terminals(group);
                let effects: Vec<_> = sessions.iter().map(|session| self.terminals.close_effect(session)).collect();
                let detached = effects.iter().filter(|effect| **effect == CloseEffect::Detach).count();
                let stopping = effects.iter().filter(|effect| **effect == CloseEffect::StopSession).count();
                let message = match (sessions.len(), detached, stopping) {
                    (0, _, _) => {
                        self.transcript.show_warning(&format!(
                            "no terminal of this window runs a chat in {label}"
                        ));
                        return;
                    }
                    (count, kept, stopping) if stopping > 0 => stop_group_message(label, count, kept, stopping),
                    (1, 1, _) => format!("Close the conversation view in {label}? Its conversation and any running work are kept."),
                    (count, kept, _) if count == kept => format!("Close the {count} conversation views in {label}? Their conversations and any running work are kept."),
                    (1, 0, _) => format!("Close the terminal in {label}? What runs in it ends; the group keeps its chats."),
                    (count, 0, _) => format!(
                        "Close the {count} terminals in {label}? What runs in them ends; the group keeps its chats."
                    ),
                    (count, kept, _) => format!("Close {} terminals and {kept} conversation views in {label}? Terminal work ends; conversation work is kept. The group keeps its chats.", count - kept),
                };
                self.ask_to_close_terminals(&sessions, close_group_label(sessions.len(), detached, stopping), &message);
                return;
            }
            "details" => {
                let Target::Heading {
                    group: Some(group),
                    label,
                } = target
                else {
                    self.transcript.show_warning("only a group has details");
                    return;
                };
                let read_only = self.source.read_only();
                let line = panel.group(&group).map_or_else(
                    || format!("{label} · no details"),
                    |group| {
                        let detail = if !group.purpose.is_empty() {
                            group.purpose.clone()
                        } else if group.id.starts_with('/') {
                            crate::sidebar::model::tilde(&group.id)
                        } else {
                            "no purpose".to_owned()
                        };
                        if read_only && group.revision == 0 {
                            format!("{} · {detail} · {} sessions", group.label, group.nodes.len())
                        } else {
                            format!("{} · {detail} · r{} · {} sessions", group.label, group.revision, group.nodes.len())
                        }
                    },
                );
                self.transcript.show_status(&line);
            }
            "history" => {
                let Target::Heading {
                    group: Some(group), ..
                } = target
                else {
                    self.transcript.show_warning("only a group has a history");
                    return;
                };
                self.show_group_history(&group);
            }
            "remove-reference" => {
                let Target::Reference { id, .. } = target else {
                    self.transcript
                        .show_warning("only a collaboration reference is removed from this window");
                    return;
                };
                self.apply_sidebar_edit(&Edit::Window(WindowEdit::DetachReference { id }));
            }
            other => {
                let named = if other.is_empty() {
                    String::new()
                } else {
                    format!("{other}: ")
                };
                self.transcript
                    .show_warning(&format!("{named}{SIDEBAR_VERBS}"));
            }
        }
        self.dirty = true;
    }

    fn ask_name(&mut self, title: &str, verb: &str, text: &str, hint: &str, object: MenuObject) {
        self.overlay = Some(Overlay::input(title, &format!("/sidebar {verb} "), text, hint));
        self.menu_object = Some(object);
        self.sides.focus(None);
        self.dirty = true;
    }

    fn edit_ungrouped_memo(&mut self, verb: &str, text: &str, object: MenuObject) {
        let Some(current) = self.sidebar.as_ref().and_then(|panel| panel.tree().ungrouped_memo.clone()) else {
            self.transcript.show_warning("Ungrouped memo is unavailable from this workspace");
            return;
        };
        let key = MemoKey::Section(current.scope.clone());
        if verb != "memo-save" {
            let draft = self.memo_drafts.get(&key).cloned().unwrap_or_else(|| current.text.clone());
            self.section_memo_edit = Some(current);
            self.ask_name("Ungrouped memo", "memo-save", &draft,
                "Enter saves · empty clears · Esc cancels", object);
            self.overlay = self.overlay.take().map(|overlay| overlay.allow_empty_input().scoped_to(SECTION_MEMO_EDITOR));
            self.refocus_sidebar = true;
            return;
        }
        self.memo_drafts.insert(key.clone(), text.to_owned());
        let Some(expected) = self.section_memo_edit.clone() else {
            self.transcript.show_warning("The workspace changed; reopen its memo before saving");
            return;
        };
        if text.len() > 4096 {
            self.transcript.show_warning("A memo is at most 4096 bytes of UTF-8");
            self.reopen_memo(&key);
            return;
        }
        let edit = crate::sidebar::Edit::SetSectionMemo {
            scope: expected.scope, expected_revision: expected.revision, text: text.into(),
        };
        if self.apply_sidebar_edit(&edit) {
            if let Some(asked) = self.source_actions.back_mut() { asked.memo = Some((key, text.into())); }
        } else { self.reopen_memo(&key); }
    }

    fn reopen_memo(&mut self, key: &MemoKey) {
        if self.overlay.is_some() { return; }
        let Some(text) = self.memo_drafts.get(key).cloned() else { return; };
        let target = match key {
            MemoKey::Group(id) => crate::sidebar::panel::Target::Heading { group: Some(id.clone()),
                label: self.sidebar.as_ref().and_then(|panel| panel.group(id)).map(|group| group.label.clone()).unwrap_or_default() },
            MemoKey::Node(group, node, session) => crate::sidebar::panel::Target::Session {
                group: Some(group.clone()), node: Some(node.clone()), session: session.clone(),
            },
            MemoKey::Section(scope) => {
                if !self.sidebar.as_ref().and_then(|panel| panel.tree().ungrouped_memo.as_ref())
                    .is_some_and(|memo| &memo.scope == scope) { return; }
                crate::sidebar::panel::Target::Heading { group: None, label: "Ungrouped".into() }
            },
        };
        self.ask_name("Edit memo", "memo-save", &text,
            "Save failed · draft kept · Enter retries · Esc cancels",
            MenuObject::Row(target));
        self.overlay = self.overlay.take().map(|overlay| {
            let overlay = overlay.allow_empty_input();
            if matches!(key, MemoKey::Section(_)) { overlay.scoped_to(SECTION_MEMO_EDITOR) } else { overlay }
        });
        self.refocus_sidebar = true;
    }

    fn window_kept_elsewhere(&self) -> Option<String> {
        self.sidebar.as_ref().and_then(|panel| panel.tree().record_elsewhere.clone())
    }

    fn show_group_history(&mut self, group: &str) {
        self.history_shown = None;
        self.show_group_history_page(group, None);
    }

    fn show_group_history_page(&mut self, group: &str, before: Option<u64>) {
        match self.source.begin_history(group, before) {
            Ok(token) => {
                self.source_actions.push_back(Asked { token, marks: false, memo: None });
                self.transcript.show_status("Group history loading");
            }
            Err(error) => self.transcript.show_warning(&error),
        }
        self.dirty = true;
    }

    fn history_landed(&mut self, group: String, before: Option<u64>, page: crate::sidebar::HistoryPage) {
        if before.is_none() && page.rows.is_empty() {
            self.transcript.show_status("No group history");
            return;
        }
        let mut shown = match self.history_shown.take() {
            Some(shown) if before.is_some() && shown.group == group => shown,
            _ => window_controller::HistoryShown::of(group),
        };
        let first_new = shown.len();
        shown.take_page(page);
        let mut overlay = shown.overlay();
        if before.is_some() {
            overlay.highlight(first_new);
        }
        self.overlay = Some(overlay);
        self.history_shown = Some(shown);
        self.sides.focus(None);
        self.refocus_sidebar = true;
    }

    fn new_group(&mut self, text: &str) {
        self.dirty = true;
        let label = text.trim();
        if label.is_empty() {
            self.overlay = Some(Overlay::input(
                "New group",
                "/sidebar new-group ",
                "",
                "Name the group · Enter makes it · Esc cancels",
            ));
            self.menu_object = None;
            self.sides.focus(None);
            return;
        }
        self.apply_sidebar_edit(&crate::sidebar::Edit::CreateGroup {
            id: crate::sidebar::source::fresh_id(),
            label: label.to_owned(),
            first: None,
        });
    }

    fn poll_source_action(&mut self) -> Result<(), String> {
        let had_overlay = self.overlay.is_some();
        while let Some(completion) = self.source.poll_action() {
            use crate::sidebar::SourceCompletion;
            match completion {
                SourceCompletion::Management {token,result} => {self.management_completion(token,result);continue;}
                SourceCompletion::ManagementAction {token,result} => {self.management_action_completion(token,result);continue;}
                _=>{}
            }
            let token = match &completion {
                SourceCompletion::Management { token, .. }
                | SourceCompletion::ManagementAction { token, .. }
                | SourceCompletion::Applied { token, .. }
                | SourceCompletion::History { token, .. }
                | SourceCompletion::Service { token, .. }
                | SourceCompletion::GroupAt { token, .. } => *token,
            };
            let Some(at) = self.source_actions.iter().position(|asked| asked.token == token) else {
                continue;
            };
            let asked = self.source_actions.remove(at).expect("the position was found");
            match completion {
                SourceCompletion::Management {..} | SourceCompletion::ManagementAction {..} => {},
                SourceCompletion::Applied { result, .. } => match result {
                    Ok(()) => {
                        if let Some((group, text)) = &asked.memo {
                            if self.memo_drafts.get(group) == Some(text) { self.memo_drafts.remove(group); }
                        }
                        if asked.marks {
                            if let Some(panel) = self.sidebar.as_mut() {
                                panel.clear_marks(&mut self.sides);
                            }
                        }
                        self.transcript
                            .show_status("Sidebar owner accepted edit; refreshing snapshot");
                        self.right_clicks_accepted(asked.token);
                    }
                    Err(error) => {
                        self.transcript.show_warning(&error);
                        if let Some((group, _)) = &asked.memo { self.reopen_memo(group); }
                    }
                },
                SourceCompletion::History { token, group, before, result } => {
                    let requested = matches!(self.frontend.pending.as_ref().map(|p| &p.effect),
                        Some(crate::frontend_control::Effect::History { group: wanted, token: asked })
                            if wanted == &group && *asked == token);
                    match result {
                        Ok(mut page) => {
                            if requested && before.is_none() && page.rows.is_empty() {
                                page.rows.push("No group history".into());
                                page.revisions.clear();
                            }
                            self.history_landed(group.clone(), before, page);
                            if requested {
                                if self.overlay.is_some() && self.history_shown.as_ref().is_some_and(|shown| shown.group == group) {
                                    self.complete_frontend(crate::frontend_control::FrontendOutcome::Applied);
                                } else { self.reject_frontend("Requested history view was not adopted"); }
                            }
                        }
                        Err(error) => {
                            self.transcript.show_warning(&error);
                            if requested { self.reject_frontend(error); }
                        }
                    }
                },
                SourceCompletion::Service { result, .. } => match result {
                    Ok(_snapshot) => self.open_services(),
                    Err(error) => self.transcript.show_warning(&error),
                },
                SourceCompletion::GroupAt { group, revision, result, .. } => self.change_landed(group, revision, result),
            }
            self.dirty = true;
        }
        if !had_overlay && self.overlay.is_some() && self.device.is_scroll() {
            self.overlay_from_scroll = true;
            self.park_device()?;
        }
        Ok(())
    }

    fn new_root(&mut self) {
        if !self.workspace_local_roots() || self.sidebar.as_ref().is_some_and(|panel| panel.tree().workspace_sections) {
            self.open_new_launcher();
            return;
        }
        if self.cursor_to_new_section() {
            if self.sidebar.as_ref().is_some_and(|panel| panel.tree().workspace_sections) { self.open_new_launcher(); }
            return;
        }
        let offered = crate::new_presentation::hosts(crate::live::offered_hosts());
        if offered.len() < 2 {
            self.start_default_root();
            return;
        }
        self.overlay = Some(Overlay::hosts(&offered));
        self.sides.focus(None);
        self.dirty = true;
    }

    fn start_default_root(&mut self) {
        let bin = crate::settings::hosts()
            .default_host()
            .map_or_else(|| self.runtime_bin.clone(), |host| host.bin.clone());
        self.start_root(bin);
    }

    pub(super) fn start_root(&mut self, bin: PathBuf) {
        self.begin_selection(SelectionTarget::New { bin, cwd: None, launch: None });
    }

    pub(super) fn continue_root(&mut self, session: crate::sidebar::SessionId, send: bool) {
        if self.bound.is_none()
            && !self.client.is_unattached()
            && self.transcript.session_id == session.native_id
            && self.current_ox_provider() == session.provider
        {
            if send {
                let device = self.device.info();
                if let Ok(action) = submit_line(
                    &mut self.input,
                    &mut self.client,
                    &mut self.transcript,
                    &mut self.scroll,
                    &mut self.history,
                    &mut self.catalog,
                    &mut self.commands,
                    &self.profile,
                    device,
                    self.view,
                ) {
                    let _ = self.apply_action(action);
                }
            }
            self.dirty = true;
            return;
        }
        if let Some(index) = self
            .parked_roots
            .iter()
            .position(|parked| parked.session.provider == session.provider && parked.session.native_id == session.native_id)
        {
            if let Err(error) = self.restore_parked_root(index, send) {
                self.transcript.show_warning(&error);
            }
            return;
        }
        let bin = crate::live::own_bin(&self.runtime_bin);
        let child = crate::sessions::holding_conversation(&session.native_id).is_some();
        self.begin_selection(SelectionTarget::Continue { bin, session: session.native_id.clone(), row: Some(session) });
        self.continuing = send && self.selection.is_some();
        self.tasks_after_open = child && self.selection.is_some();
    }

    fn tmux_keys(&mut self, said: &str) {
        let mut words = said.split_whitespace();
        if words.next() == Some("add") {
            if let (Some(action), Some(key)) = (words.next(), words.next()) {
                match crate::settings::add_key(action, key) {
                    Ok(()) => {
                        self.leader = crate::settings::leader();
                        self.refresh_composer_keys();
                        self.transcript.show_status(&format!("Added {key} to {}", crate::tmux_keys::action_words(action)));
                    }
                    Err(error) => {
                        self.transcript.show_error(&format!("The key was not added: {error}"));
                        return;
                    }
                }
            }
        }
        let Some((path, text)) = crate::tmux_keys::config() else {
            self.transcript.show_warning("No tmux settings file here (~/.tmux.conf or ~/.config/tmux/tmux.conf)");
            return;
        };
        let mut leader = crate::settings::leader();
        let current = crate::settings::keys();
        let items = crate::tmux_keys::read(&text)
            .into_iter()
            .map(|row| {
                let label = format!("{} {}", row.key, row.command);
                let (Some(action), Some(keys)) = (row.action, row.keys) else {
                    return Item { value: "/tmux-keys".into(), label, description: row.why.unwrap_or_default(), ..Item::default() };
                };
                let words = crate::tmux_keys::action_words(action);
                let now = leader.key_of(action).unwrap_or_else(|| "unbound".into());
                let added = current.as_ref().and_then(|table| table.get(action)).is_some_and(|value| match value {
                    serde_json::Value::String(text) => *text == keys,
                    serde_json::Value::Array(items) => items.iter().any(|item| item.as_str() == Some(keys.as_str())),
                    _ => false,
                });
                let holder = leader.action_on(&keys);
                if holder == Some(action) {
                    let said = if added { "added" } else { "already" };
                    return Item { value: "/tmux-keys".into(), label, description: format!("{words} · {said} {keys}"), ..Item::default() };
                }
                let mut candidate = crate::settings::leader_with_keys(&crate::settings::keys_with(current.as_ref(), action, &keys));
                let note = if candidate.action_on(&keys) == Some(action) {
                    holder.map(|other| format!("{keys} moves from {other} to {action}"))
                } else {
                    candidate.key_diagnostics().iter().find(|said| !leader.key_diagnostics().contains(said)).cloned()
                        .or_else(|| holder.map(|other| format!("{keys} stays with {other}")))
                };
                let description = match (added, note) {
                    (true, Some(note)) => format!("{words} · added {keys} · {note}"),
                    (true, None) => format!("{words} · added {keys}"),
                    (false, Some(note)) => format!("{words} · now {now} · {note}"),
                    (false, None) => format!("{words} · now {now} · Enter adds {keys}"),
                };
                Item { value: format!("/tmux-keys add {action} {keys}"), label, description, ..Item::default() }
            })
            .collect();
        self.overlay = Some(Overlay::menu(&format!("Keys from {}", path.display()), items));
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }

    fn program_grants(&mut self, said: &str) {
        let mut words = said.split_whitespace();
        let (verb, grant) = (words.next(), words.next());
        if verb == Some("copy-path") {
            match self.terminals.read_program_grants(None) {
                Ok(Some(crate::terminal_source::ProgramGrants { bundle: Some(bundle), .. })) => {
                    let copied = std::process::Command::new("/usr/bin/pbcopy").stdin(std::process::Stdio::piped()).spawn().and_then(|mut child| {
                        if let Some(mut input) = child.stdin.take() {
                            std::io::Write::write_all(&mut input, bundle.as_bytes())?;
                        }
                        child.wait()
                    });
                    match copied {
                        Ok(status) if status.success() => self.transcript.show_status("Monolex PTY's path is copied: + under the Full Disk Access list, ⇧⌘G, paste, Return, Open"),
                        Ok(status) => self.transcript.show_error(&format!("The path was not copied: {status}")),
                        Err(error) => self.transcript.show_error(&format!("The path was not copied: {error}")),
                    }
                }
                Ok(_) => self.transcript.show_warning("This host's terminal daemon does not name Monolex PTY's path"),
                Err(error) => self.transcript.show_error(&error),
            }
            self.dirty = true;
            return;
        }
        if let (Some(verb @ ("settings" | "ask")), Some(grant)) = (verb, grant) {
            let (grant, pane, label) = match grant {
                "full-disk" => ("full-disk", "Privacy_AllFiles", "Full Disk Access"),
                "screen-recording" => ("screen-recording", "Privacy_ScreenCapture", "Screen & System Audio Recording"),
                "accessibility" => ("accessibility", "Privacy_Accessibility", "Accessibility"),
                _ => {
                    self.transcript.show_warning("Name one: full-disk, screen-recording or accessibility");
                    return;
                }
            };
            let grants = match self.terminals.read_program_grants((verb == "ask").then_some(grant)) {
                Ok(grants) => grants,
                Err(error) => {
                    self.transcript.show_warning(&error);
                    None
                }
            };
            if grants.as_ref().is_some_and(|grants| grant_on(grants, grant)) {
                self.transcript.show_status(&format!("Monolex PTY has {label}"));
                self.dirty = true;
                return;
            }
            let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
            match std::process::Command::new("/usr/bin/open").arg(url).status() {
                Ok(status) if status.success() => {
                    let said = match (grant, grants.and_then(|grants| grants.bundle)) {
                        ("full-disk", Some(bundle)) => {
                            let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(&bundle).status();
                            format!("Drag Monolex PTY from Finder into the {label} list, then turn its switch on")
                        }
                        ("full-disk", None) => format!("Add Monolex PTY to the {label} list with its + button, then turn its switch on"),
                        _ => format!("Turn on Monolex PTY's switch in the {label} list"),
                    };
                    self.transcript.show_status(&said);
                    self.grant_watch = Some((grant, label, Instant::now()));
                }
                Ok(status) => self.transcript.show_error(&format!("System Settings did not open: {status}")),
                Err(error) => self.transcript.show_error(&format!("System Settings did not open: {error}")),
            }
            self.dirty = true;
            return;
        }
        match self.terminals.read_program_grants(None) {
            Ok(grants) => {
                self.overlay = Some(Overlay::menu("What macOS lets these terminals do · Monolex PTY", program_grant_items(grants.as_ref())));
                self.menu_object = None;
                self.sides.focus(None);
            }
            Err(error) => self.transcript.show_error(&error),
        }
        self.dirty = true;
    }

    fn grant_returned(&mut self) {
        let Some((grant, label, since)) = self.grant_watch else { return };
        if since.elapsed() > GRANT_WATCH {
            self.grant_watch = None;
            return;
        }
        if let Ok(Some(grants)) = self.terminals.read_program_grants(None) {
            if grant_on(&grants, grant) {
                self.grant_watch = None;
                self.transcript.show_status(&format!("Monolex PTY has {label}"));
            } else {
                self.transcript.show_status(&format!("Monolex PTY does not have {label} yet"));
            }
            self.dirty = true;
        }
    }

    fn open_runtime_plugins(&mut self) {
        let Some(mut catalog) = self.terminals.runtime_plugins() else {
            self.transcript.show_warning("This product does not manage runtime plugins");
            self.dirty = true;
            return;
        };
        if !catalog.busy {
            if let Err(error) = self.terminals.begin_runtime_plugins_refresh() { catalog.notice = error; }
            else if let Some(current) = self.terminals.runtime_plugins() { catalog = current; }
        }
        self.overlay = Some(Overlay::runtime_plugins(catalog));
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }

    fn poll_runtime_plugins(&mut self) {
        if let Some(catalog) = self.terminals.poll_runtime_plugins() {
            if let Some(overlay) = self.overlay.as_mut() {
                self.dirty |= overlay.accept_runtime_plugins(catalog);
            }
        }
    }

    pub(super) fn open_runtimes(&mut self, at: Option<String>) -> bool {
        let Some(mut list) = self.terminals.runtime_manage() else {
            self.transcript.show_warning("Runtimes are not listed here");
            self.dirty = true;
            return false;
        };
        if !list.busy {
            if let Err(error) = self.terminals.begin_runtime_manage(
                crate::terminal_source::RuntimeManageRequest::Refresh { fresh: true }) { list.notice = error; }
            else if let Some(current) = self.terminals.runtime_manage() { list = current; }
        }
        let mut overlay = Overlay::runtimes(list, at.clone());
        if at.is_some() || self.overlay.as_ref().is_some_and(|overlay| overlay.in_scope(new_controller::LAUNCHER_SCOPE)) {
            if let Some(previous) = self.overlay.take() { overlay.set_parent(previous); }
        }
        self.overlay = Some(overlay);
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
        true
    }

    fn poll_runtime_manage(&mut self) {
        let update = self.terminals.poll_runtime_manage();
        if let Some(session) = update.as_ref().and_then(|list| list.open.clone()) {
            if self.overlay.as_ref().is_none_or(|overlay| overlay.kind == Kind::Runtimes) && !self.runtime_view_hidden() {
                self.overlay = None;
                self.menu_object = None;
                self.cancel_closed_new_session();
                self.bind(session);
                self.dirty = true;
            }
        }
        match update {
            Some(list) => if let Some(overlay) = self.overlay.as_mut() { self.dirty |= overlay.accept_runtimes(list); },
            None => if self.overlay.as_ref().is_some_and(Overlay::runtimes_busy)
                && self.close_lost_runtimes() && self.overlay.is_none() {
                if let Err(error) = self.overlay_closed() { self.transcript.show_error(&error); }
            },
        }
        let source = self.workspace_sources.current_key().unwrap_or_default();
        if !self.opening_views.contains(&source) {
            match self.terminals.opening_view() {
                crate::terminal_source::OpeningView::None => { self.opening_views.insert(source); },
                crate::terminal_source::OpeningView::Pending => {},
                crate::terminal_source::OpeningView::Runtimes => {
                    if self.overlay.is_none() && !self.runtime_view_hidden() {
                        if let Some(mut list) = self.terminals.runtime_manage() {
                            let introduction = format!("02 found these AI runtimes on {}. Enter sets one up. The menu keeps Runtimes…", list.machine);
                            list.notice = if list.notice.is_empty() { introduction } else { format!("{introduction}\n{}", list.notice) };
                            self.overlay = Some(Overlay::runtimes(list, None));
                            self.sides.focus(None);
                            self.opening_runtimes = Some(source);
                            self.dirty = true;
                        }
                    }
                }
            }
        }
    }

    fn runtime_view_hidden(&self) -> bool {
        self.palette.is_some() || self.bound_interaction_open() || self.frontend.pairing.is_some()
            || self.create_context_waiting() || self.offer_step.is_some() || self.create_chooser.is_some()
            || self.create_review.is_some() || self.management.is_some() || self.role_child.as_ref().is_some_and(|child| !child.dismissed)
    }

    fn close_lost_runtimes(&mut self) -> bool {
        if self.overlay.as_ref().is_none_or(|overlay| overlay.kind != Kind::Runtimes)
            || self.terminals.runtime_manage().is_some() {
            return false;
        }
        let lost = self.overlay.take();
        self.overlay = self.settle_runtimes(lost);
        self.dirty = true;
        true
    }

    fn settle_runtimes(&mut self, overlay: Option<Overlay>) -> Option<Overlay> {
        let mut overlay = overlay;
        loop {
            match overlay {
                Some(mut current) if current.kind == Kind::Runtimes => match self.terminals.runtime_manage() {
                    Some(list) => {
                        current.accept_runtimes(list);
                        return Some(current);
                    }
                    None => {
                        self.transcript.show_warning("Runtimes are not listed here");
                        overlay = current.take_parent();
                    }
                },
                other => return other,
            }
        }
    }

    fn runtime_act(&mut self, runtime: String, act: crate::terminal_source::RuntimeManageAct) {
        use crate::terminal_source::{RuntimeManageAct, RuntimeManageRequest};
        match act {
            RuntimeManageAct::Start { offer } => self.choose_new_runtime(&offer),
            RuntimeManageAct::AdapterDetails { plugin } => {
                let previous = self.overlay.take();
                self.open_runtime_plugins();
                match self.overlay.as_mut() {
                    Some(overlay) => {
                        overlay.show_runtime_plugin(&plugin);
                        if let Some(previous) = previous { overlay.set_parent(previous); }
                    }
                    None => self.overlay = previous,
                }
            }
            RuntimeManageAct::SignIn { runtime } => {
                let previous = self.overlay.take();
                let opened = self.open_runtime_setup(crate::runtime_setup::RuntimeSetupRequest::Open {
                    runtime: Some(runtime), selected: None, role: None });
                if opened { self.runtimes_return = previous; }
                else if self.overlay.is_none() { self.overlay = previous; }
            }
            RuntimeManageAct::Plan { installer } => {
                let asked = self.terminals.begin_runtime_manage(RuntimeManageRequest::Plan { runtime: runtime.clone(), installer: installer.clone() });
                if let Some(overlay) = self.overlay.as_mut() {
                    match asked {
                        Err(error) => overlay.runtimes_notice(&error),
                        Ok(()) => {
                            overlay.runtimes_review(runtime, installer);
                            if let Some(list) = self.terminals.runtime_manage() { overlay.accept_runtimes(list); }
                        },
                    }
                }
            }
        }
        self.dirty = true;
    }

    fn open_menu(&mut self) {
        let mut items = Vec::new();
        if self.native.is_none() && self.bound.as_ref().is_some_and(|bound| !bound.stored && bound.chat.supports_prompt_selection()) {
            items.push(menu_row("Model · Next message", "/pick-message-model"));
            if self.drafts.selection.is_some() {
                items.push(menu_row("Use current model settings", CLEAR_PROMPT_SELECTION));
            }
        } else if self.bound.is_none() && self.native.is_none() && !self.client.is_unattached() {
            items.push(menu_row("Model · This chat", "/model"));
            items.push(menu_row("Thinking level", "/thinking"));
            items.push(menu_row("Connections · Sign in", "/login"));
        }
        if self.bound.is_some() && !self.terminals.offers().is_empty() {
            items.push(menu_row("Change harness · New Chat", "/change-harness"));
        }
        if let Some(bound)=&self.bound {
            let targets=bound.prompt_targets();
            if !targets.is_empty() {
                items.push(Item{label:"Message queue".into(),value:"/prompt-targets".into(),
                    description:format!("{} pending · View original settings",targets.len()),..Default::default()});
            }
        }
        #[cfg(feature = "work-model")]
        if !crate::settings::classic_layout() {
            if let Some(model) = self.work_model_design.as_ref().filter(|_| self.work_model_at_home()) {
                items.push(if model.session.enabled || model.session.live.is_none() {
                    menu_row("Work layout…", "/work-model menu")
                } else {
                    menu_row("Show the Work layout", "/work-model {\"action\":\"toggle\"}")
                });
            }
        }
        if self.workspace_sources.provider.is_some() {
            items.push(menu_row("Machines…", "/workspace-sources"));
        }
        if self.root_native_setup_available() && self.terminals.runtime_setup().is_none() {
            items.push(menu_row("Runtime setup…", "/runtime"));
        }
        if self.terminals.runtime_manage().is_some() {
            items.push(menu_row("Runtimes…", "/runtimes"));
        } else if let Some(catalog) = self.terminals.runtime_setup() {
            if let Some(offer) = self.sidebar.as_ref().and_then(|panel| panel.cursor_offer()) {
                if let Some(runtime) = catalog.runtimes.iter().find(|runtime| runtime.offers.iter().any(|key| key == offer)) {
                    items.push(menu_row(&format!("{} setup…", runtime.label), &format!("/runtime {}", runtime.key)));
                }
            }
            items.push(menu_row("Runtime setup…", "/runtime"));
        }
        if self.terminals.runtime_plugins().is_some() {
            items.push(menu_row("AI runtime plugins", "/runtime-plugins"));
        }
        if !self.terminals.background_settings().is_empty() {
            items.push(menu_row("AI backgrounds", "/ai-backgrounds"));
        }
        if self.terminals.program_grants() {
            items.push(menu_row("What macOS lets these terminals do…", "/program-grants"));
        }
        if !self.source.read_only() {
            items.push(menu_row("New group", "/sidebar new-group"));
        }
        if self.terminals.lists_recent() {
            items.push(menu_row(recent_sessions::RESUME_AI_SESSION, "/sidebar resume-ai"));
            items.push(menu_row(recent_sessions::SESSIONS, "/sidebar sessions"));
        }
        if self.terminals.keeps_questions() {
            items.push(menu_row(past_questions::QUESTIONS, "/sidebar questions"));
        }
        if self.terminals.shows_unheld_menu() {
            items.push(menu_row(unheld_terminals::TITLE, "/sidebar unheld"));
        }
        if self.source.services().directory.is_some() {
            items.push(menu_row(
                "Workspace services (sidebar footer)",
                "/sidebar services",
            ));
        }
        if self.sidebar.as_ref().is_some_and(|panel| !panel.hidden_terminals().is_empty()) {
            items.push(menu_row(window_controller::HIDDEN_TERMINALS_TITLE, "/sidebar hidden-terminals"));
        }
        if self
            .sidebar
            .as_ref()
            .is_some_and(|panel| !panel.hidden_groups().is_empty())
        {
            items.push(menu_row(HIDDEN_GROUPS_TITLE, "/sidebar hidden"));
        }
        if self.reference_addable() {
            items.push(menu_row(window_controller::ADD_REFERENCE, "/sidebar add-reference"));
        }
        if self.terminals.offers().is_empty() && self.source.read_only() {
            items.push(menu_row("New session", "/new-root"));
            items.push(menu_row("Find in sidebar", "/sidebar find"));
        }
        if crate::tmux_keys::config().is_some() {
            items.push(menu_row("Bring keys from tmux…", "/tmux-keys"));
        }
        items.extend(crate::help::menu_items());
        let summary = self.active_session().and_then(|id|self.sidebar.as_ref().map(|panel|panel.session_label(&id)))
            .filter(|name|!name.is_empty()).or_else(||self.workspace_source_label()).unwrap_or_else(||"Current workspace".into());
        let view=crate::selector::browser_adapters::controls(summary,&items);
        self.overlay = Some(Overlay::menu(&format!("{} menu", crate::hotkeys::product_name()), items).with_browser(view));
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }

    fn open_services(&mut self) {
        let snapshot = self.source.services();
        let mut items: Vec<Item> = snapshot
            .lines()
            .iter()
            .map(|line| menu_row(line, ""))
            .collect();
        items.push(menu_row(
            "Refresh exact workspace service",
            "/sidebar service-refresh",
        ));
        if snapshot.operation_id.is_some() {
            items.push(menu_row(
                "Inspect retained operation (no repeat)",
                "/sidebar service-operation",
            ));
        }
        items.push(menu_row(
            "Start workspace service",
            "/sidebar service-start",
        ));
        items.push(menu_row(
            "Restart Headless only (preserve PTY)",
            "/sidebar service-restart-host",
        ));
        items.push(menu_row(
            "Stop both dedicated jobs…",
            "/sidebar service-stop",
        ));
        self.overlay = Some(Overlay::menu("Workspace services", items));
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }

    fn service_action(&mut self, action: crate::sidebar::ServiceAction) {
        match self.source.begin_service(action) {
            Ok(token) => {
                self.source_actions.push_back(Asked { token, marks: false, memo: None });
                self.transcript
                    .show_status("Service operation pending; effect is not yet confirmed");
            }
            Err(error) => self.transcript.show_warning(&error),
        }
        self.dirty = true;
    }

    fn poll_after_navigation(&mut self) -> Result<(), String> {
        if self.transcript.pending_navigation.is_some() { return Ok(()); }
        if let Some(command) = self.transcript.after_navigation.pop_front() {
            self.run_command_line(&command)?;
            return Ok(());
        }
        let Some(revision) = self.transcript.send_after_navigation.take() else { return Ok(()); };
        if revision != self.input.content_revision { return Ok(()); }
        let action = submit_line(&mut self.input, &mut self.client, &mut self.transcript, &mut self.scroll,
            &mut self.history, &mut self.catalog, &mut self.commands, &self.profile, self.device.info(), self.view)?;
        if !matches!(action, KeyAction::Quit) { self.apply_action(action)?; }
        self.dirty = true;
        Ok(())
    }

    fn run_command_line(&mut self, command: &str) -> Result<Option<i32>, String> {
        if command == "/sidebar unheld" {
            self.read_unheld(false);
            return Ok(None);
        }
        if command == "/sidebar questions" {
            self.read_questions();
            return Ok(None);
        }
        #[cfg(feature = "work-model")]
        if self.work_model_command(command) { return Ok(None); }
        if command=="/prompt-targets" {
            let mut rows=self.bound.as_ref().map(|bound|bound.prompt_targets()).unwrap_or_default();
            if rows.is_empty(){rows.push("No messages waiting".into());}
            if let Some(next)=&self.drafts.selection {rows.push(format!("Next draft  {}",next.label()));}
            self.overlay=Some(Overlay::editorial("Message queue",rows.join("\n\n")));
            self.dirty=true;
            return Ok(None);
        }
        if command=="/pick-message-model" {
            self.apply_action(KeyAction::PickModel(String::new()))?;
            return Ok(None);
        }
        if command=="/change-harness" {
            self.native_control_overlay_closed();
            self.change_harness();
            return Ok(None);
        }
        if self.turn_command(command) {return Ok(None);}
        if self.card_fold_command(command) {return Ok(None);}
        if self.queue_editor_command(command) {return Ok(None);}
        if self.plan_command(command) {return Ok(None);}
        if self.side_question_command(command) {return Ok(None);}
        if matches!(command.trim(),"/reload"|"/hotkeys") {
            if crate::glyphs::refresh(){self.refresh_glyphs();}
            self.leader=crate::settings::leader();
            self.refresh_composer_keys();
        }
        if self.runtime_setup_command(command, false) { return Ok(None); }
        if self.workspace_source_command(command) || self.question_command(command) { return Ok(None); }
        if self.native_control_token(command) { return Ok(None); }
        if self.bound_command(command, false) { return Ok(None); }
        if let Some(data) = command.strip_prefix("/sidebar session-family-menu ") {
            if self.transcript.pending_navigation.is_some() {
                self.transcript.after_navigation.push_back(command.to_owned());
                self.transcript.show_status("Held · it runs when the branch summary ends. Escape cancels the summary.");
            } else if let Ok((anchor, cursor)) = serde_json::from_str::<(crate::sidebar::SessionId, Option<String>)>(data) {
                self.ask_family_exact(anchor, cursor.as_deref());
            } else {
                self.transcript.show_warning("Select a native session first");
            }
            return Ok(None);
        }
        for verb in ["resume-session", "open-session", "open-session-source"] {
            if let Some(text) = command.strip_prefix(&format!("/sidebar {verb} ")) {
                if self.transcript.pending_navigation.is_some() {
                    self.transcript.after_navigation.push_back(command.to_owned());
                    self.transcript.show_status("Held · it runs when the branch summary ends. Escape cancels the summary.");
                    return Ok(None);
                }
                self.recent_verb(verb, text);
                return Ok(None);
            }
        }
        if command == "/runtime-plugins" {
            self.open_runtime_plugins();
            return Ok(None);
        }
        if let Some(said) = command.strip_prefix("/program-grants") {
            self.program_grants(said);
            return Ok(None);
        }
        if let Some(said) = command.strip_prefix("/tmux-keys") {
            self.tmux_keys(said);
            return Ok(None);
        }
        if command == "/ai-backgrounds" {
            let items = self.terminals.background_settings().into_iter().map(|setting| Item {
                value: format!("ai-background:{}", setting.provider),
                label: setting.label,
                description: if setting.automatic { "Automatic" } else { "Original" }.into(),
                choices: vec!["Automatic".into(), "Original".into()],
                help: setting.help,
                ..Item::default()
            }).collect();
            let mut overlay = Overlay::settings(items);
            overlay.title = "AI backgrounds".into();
            self.overlay = Some(overlay);
            self.menu_object = None;
            self.sides.focus(None);
            self.dirty = true;
            return Ok(None);
        }
        let draft = self.input.clone();
        self.input.set(command.to_owned());
        let device = self.device.info();
        let mut menus = History {
            entries: Vec::new(),
            index: None,
            draft: String::new(),
            ..Default::default()
        };
        let action = submit_line(
            &mut self.input,
            &mut self.client,
            &mut self.transcript,
            &mut self.scroll,
            &mut menus,
            &mut self.catalog,
            &mut self.commands,
            &self.profile,
            device,
            self.view,
        )?;
        self.input.restore_draft(draft);
        self.history.reset_browse();
        match action {
            KeyAction::Quit => Ok(Some(self.quit())),
            action => {
                self.apply_action(action)?;
                Ok(None)
            }
        }
    }

    fn watch_cursor_root(&mut self) {
        let socket = self
            .sidebar
            .as_ref()
            .and_then(crate::sidebar::panel::SidebarPanel::cursor_root)
            .map(|root| root.socket.clone());
        match socket {
            Some(socket) => self.watch_root(&socket),
            None => self.transcript
                .show_warning("put the sidebar's cursor on a living ox root first"),
        }
    }

    fn follow_holder(&mut self) -> Result<(), String> {
        use crate::sidebar::panel::Request;
        let Some((name, until)) = self.held_elsewhere.as_ref() else {
            return Ok(());
        };
        let late = Instant::now() >= *until;
        let root = self.sidebar.as_ref().and_then(|panel| panel.root_named(name))
            .filter(|root| root.attached || late);
        let request = root.map(|root| if root.attached { Request::Watch(root.socket.clone()) } else { Request::Attach(root.socket.clone()) });
        if request.is_none() && !late {
            return Ok(());
        }
        self.held_elsewhere = None;
        if request.is_none() {
            self.transcript.show_warning("The conversation is open somewhere else and did not answer");
            self.dirty = true;
        }
        self.sidebar_request(request)
    }

    fn watch_root(&mut self, socket: &Path) {
        if let Some(previous) = self.watch.take() {
            previous.close(&mut self.sides);
        }
        let Some(panel) = self.sidebar.as_ref() else {
            return;
        };
        let side = panel.side();
        let Some(root) = panel.root_at(socket) else {
            return;
        };
        self.watch = Some(crate::watch_panel::WatchPanel::open(&mut self.sides, root, side));
        let rows = self.frame_rows();
        let sides = &mut self.sides;
        if let Some(panel) = self.sidebar.as_mut() {
            panel.resize(sides, rows, true);
        }
    }

    fn switch_to_root(&mut self, socket: &Path) {
        if self.own_socket().as_deref() == Some(socket) {
            self.transcript.show_status("Already on this exact root");
            self.dirty = true;
            return;
        }
        if let Some(index) = self
            .parked_roots
            .iter()
            .position(|parked| parked.socket.as_deref() == Some(socket))
        {
            if let Err(error) = self.restore_parked_root(index, false) {
                self.transcript.show_warning(&error);
            }
            return;
        }
        self.begin_selection(SelectionTarget::Attach { path: socket.to_path_buf() });
    }

    fn ask_to_stop_cursor_root(&mut self) {
        let Some(root) = self
            .sidebar
            .as_ref()
            .and_then(crate::sidebar::panel::SidebarPanel::cursor_root)
        else {
            return;
        };
        let row = crate::entry::RootRow::of(root);
        self.overlay = Some(Overlay::stop_root(
            &row.name,
            &root.socket.to_string_lossy(),
        ));
        self.sides.focus(None);
        self.dirty = true;
    }

    fn quit(&mut self) -> i32 {
        self.retire_parked_roots();
        self.shutdown_ui_extensions();
        self.device.close(&self.transcript)
    }

    fn selection_admitted(&mut self) -> bool {
        if self.client.owns_fresh_stdio() {
            self.transcript.show_warning("This keyed fresh view owns its stdio publisher; switching is unavailable. Quit closes this view.");
            self.dirty = true;
            return false;
        }
        let reason = if self.selection.is_some() {
            Some("Selection already opening; Esc cancels")
        } else if self.hold_active {
            Some("Buffered input held; Ctrl+U explicitly discards it")
        } else {
            None
        };
        if let Some(reason) = reason {
            self.transcript.show_warning(reason);
            self.dirty = true;
            false
        } else {
            true
        }
    }

    fn reconnect_session(&mut self, target: ox_protocol::ui::SessionReconnect) {
        self.begin_selection(SelectionTarget::Attach { path: PathBuf::from(&target.socket_path) });
    }

    fn open_transition(&mut self, transition: crate::commands::Transition) {
        self.reconnect_session(transition.target.clone());
        if self.selection.is_some() {
            self.arrival = Some(transition);
        }
    }

    fn tab_session(&self, target: &SelectionTarget) -> Option<crate::sidebar::SessionId> {
        let (provider, flavor, native) = match target {
            SelectionTarget::Observe { .. } => return None,
            SelectionTarget::Attach { path } => {
                let root = self.sidebar.as_ref()?.root_at(path)?;
                match (root.host.as_str(), root.generation.as_str()) {
                    ("ox-runtime", "v0") => ("ox", "ox-cli", &root.session_id),
                    ("oxv1-client", "v1") => ("oxv1", "oxv1-cli", &root.session_id),
                    _ => return None,
                }
            }
            SelectionTarget::Reopen { session, .. } => (self.current_ox_provider(), if self.profile.host.generation == "v1" { "oxv1-cli" } else { "ox-cli" }, session),
            SelectionTarget::Continue { row: Some(row), .. } => return Some(row.clone()),
            SelectionTarget::Continue { session, .. } => ("oxv1", "oxv1-cli", session),
            SelectionTarget::New { .. } | SelectionTarget::Remote { .. } => return None,
        };
        Some(crate::sidebar::SessionId::new(provider, flavor, native))
    }

    fn open_in_a_tab(&mut self, target: &SelectionTarget) -> bool {
        if let Some(session) = self.tab_session(target) {
            self.begin_resume(session);
            return true;
        }
        if !matches!(target, SelectionTarget::New { .. }) {
            return false;
        }
        let offered = [("oxv1", "oxv1-cli"), ("ox", "ox-cli")].into_iter().find_map(|(provider, flavor)| {
            self.terminals.offer_for_runtime(&crate::sidebar::RuntimeKey { provider: provider.into(), flavor: flavor.into() })
        });
        let Some(offer) = offered else { return false };
        self.place_new();
        self.begin_create(&offer);
        true
    }

    fn begin_selection(&mut self, target: SelectionTarget) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() {
            if let Some(session) = self.tab_session(&target) {
                if self.work_model_design.as_ref().is_some_and(|m| {
                    m.session.live.as_ref().is_some_and(|live| {
                        live.rows.values().any(|row| row == &session)
                            || live.bindings.values().any(|binding| binding.session == session)
                    })
                }) {
                    self.work_model_choose(session);
                    return;
                }
            }
        }
        if !self.workspace_local_roots() && !matches!(target, SelectionTarget::Remote { .. }) {
            if self.open_in_a_tab(&target) {
                return;
            }
            self.transcript.show_warning("Select the local workspace to open a local runtime root");
            self.dirty = true;
            return;
        }
        if !self.selection_admitted() {
            return;
        }
        self.arrival = None;
        self.continuing = false;
        self.tasks_after_open = false;
        self.answer_after_open = false;
        self.reopening = false;
        self.starting = self.client.is_unattached() && matches!(target, SelectionTarget::New { .. });
        self.read_instead = match &target {
            SelectionTarget::Remote { session, source, .. } => Some((session.clone(), source.clone())),
            _ => None,
        };
        self.held_elsewhere = None;
        self.sought = match &target {
            SelectionTarget::Continue { session, .. } => Some(session.clone()),
            SelectionTarget::Attach { path } => Some(path.to_string_lossy().into_owned()),
            _ => None,
        };
        self.company_after_open = None;
        while let Some(event) = self.ready.pop_front() {
            self.hold_event(event);
        }
        let mut resizes = std::collections::VecDeque::new();
        while let Some(event) = self.pending.pop_front() {
            if matches!(event, Event::Resize(..)) {
                resizes.push_back(event);
            } else {
                self.hold_event(event);
            }
        }
        self.pending = resizes;
        self.selection = Some(Selection::begin(
            target,
            self.runtime_bin.clone(),
            self.cleanup.clone(),
            self.session_view,
        ));
        self.overlay = None;
        self.transcript
            .show_status("Opening exact session; Esc cancels. Typeahead will be held.");
        self.dirty = true;
    }

    fn poll_selection(&mut self) -> Result<(), String> {
        if !self.ready.is_empty() || !self.pending.is_empty() || self.terminal_input.pending() {
            return Ok(());
        }
        let Some(result) = self.selection.as_ref().and_then(Selection::poll) else {
            return Ok(());
        };
        let result = result.and_then(|recorded| recorded.materialize());
        self.selection = None;
        let arrival = self.arrival.take();
        match result {
            Err(error) => {
                self.continuing = false;
                self.tasks_after_open = false;
                let answering = std::mem::take(&mut self.answer_after_open);
                self.company_after_open = None;
                self.pending_root_start = None;
                let held = !self.reopening
                    && (error == crate::rpc::ATTACHED || error.contains(ox_protocol::session::LIVE_WRITER_REFUSAL));
                if let Some((session, source)) = self.read_instead.take() {
                    self.read_stored(session, source);
                    self.release_held(bound_controller::STORED_CHAT);
                } else if let Some(name) = self.sought.take().filter(|_| held) {
                    self.held_elsewhere = Some((name, Instant::now() + HOLDER_WAIT));
                    self.transcript.show_status(if answering { "Open in another window · answer it there" } else { "" });
                    self.release_held("The conversation is open in another window");
                } else if self.reopening {
                    const LAST_CLOSED: &str = "The last conversation did not open · pick one in the list";
                    self.transcript.show_status(LAST_CLOSED);
                    self.release_held(LAST_CLOSED);
                } else {
                    let words = format!("Selection failed: {error}; current session retained");
                    if self.bound.is_some() {
                        self.transcript.show_status(&words);
                    } else {
                        self.transcript.show_warning(&words);
                    }
                    self.release_held("Selection failed");
                }
            }
            Ok(mut next) => {
                let message = std::mem::take(&mut self.continuing).then(|| std::mem::take(&mut self.input));
                self.drafts.save(self.draft_key(), &self.input);
                self.device.hand_on()?;
                next.client.finish_preparation();
                if let Err(error) = next.confirm_selection() {
                    if let Some(message) = message { self.input = message; }
                    self.transcript.show_warning(&format!("Selection confirmation failed: {error}; current session retained"));
                    self.release_held("Session selection was not confirmed");
                    self.dirty = true;
                    return Ok(());
                }
                self.finish_unbind();
                self.close_native();
                next.client.finish_preparation();
                self.drop_host_surfaces();
                if let Some(watch) = self.watch.take() {
                    watch.close(&mut self.sides);
                }
                let keep_previous = !self.client.is_unattached()
                    && !self.transcript.session_id.is_empty()
                    && self.transcript.session_id != next.transcript.session_id
                    && self.workspace_local_roots();
                if keep_previous {
                    let previous_session = self.active_session().unwrap_or_else(|| {
                        crate::sidebar::SessionId::new(
                            self.current_ox_provider(),
                            self.current_ox_flavor(),
                            &self.transcript.session_id,
                        )
                    });
                    let previous_socket = self.own_socket();
                    let previous = ParkedRoot {
                        session: previous_session,
                        socket: previous_socket,
                        client: std::mem::replace(&mut self.client, next.client),
                        profile: std::mem::replace(&mut self.profile, next.profile),
                        transcript: std::mem::replace(&mut self.transcript, next.transcript),
                        catalog: std::mem::replace(&mut self.catalog, next.catalog),
                        commands: std::mem::replace(&mut self.commands, next.commands),
                        history: std::mem::replace(&mut self.history, next.history),
                        paged: std::mem::replace(&mut self.paged, next.paged),
                        runtime_bin: std::mem::replace(&mut self.runtime_bin, next.runtime_bin),
                        scroll: self.scroll,
                    };
                    self.store_parked_root(previous);
                } else {
                    self.client.retire(&self.cleanup);
                    self.client = next.client;
                    self.profile = next.profile;
                    self.transcript = next.transcript;
                    self.catalog = next.catalog;
                    self.commands = next.commands;
                    self.history = next.history;
                    self.paged = next.paged;
                    self.runtime_bin = next.runtime_bin;
                }
                let current_id = self.transcript.session_id.clone();
                let current_provider = self.current_ox_provider();
                self.parked_roots.retain(|parked| {
                    parked.session.native_id != current_id || parked.session.provider != current_provider
                });
                self.login_providers = None;
                self.recovering_draft = None;
                self.frontend.adopted();
                if let Some(words) = self.closing_notice.take() {
                    self.transcript.show_warning(&words);
                }
                self.reset_card_design_owner();
                self.display = None;
                self.conversation = None;
                self.display_next = Instant::now() + Duration::from_secs(1);
                self.content_geometry = None;
                let draft_key = self.draft_key();
                self.drafts.restore(&draft_key, &mut self.input);
                if let Some(text) = arrival.as_ref().and_then(|arrival| arrival.editor.clone()) {
                    self.input.set(text);
                }
                self.scroll = 0;
                self.overlay = None;
                self.palette = None;
                self.select.clear();
                self.last_escape = None;
                self.last_sigint = None;
                self.prev_frame.clear();
                self.prev_response_sources.clear();
                self.prev_footer_rows.clear();
                self.rendering_ledger = RenderingLedger::default();
                let own = self.own_socket();
                if let Some(panel) = self.sidebar.as_mut() {
                    panel.set_current_root(own.as_deref(), &mut self.sides);
                }
                self.sync_parked_roots_sidebar();
                self.refresh_palette();
                self.sides.focus(None);
                self.refocus_sidebar = false;
                if self.starting {
                    self.ready.extend(self.held_input.drain(..));
                } else {
                    self.write_what_was_typed();
                }
                self.release_held("Session opened");
                if let Some(arrival) = arrival {
                    if let Some(line) = arrival.record {
                        self.transcript.record([line]);
                    }
                    if let Some(status) = arrival.status {
                        self.transcript.show_status(&status);
                    }
                    if arrival.compact {
                        self.client.send(ox_protocol::ui::Intent::Compact { custom_instructions: None })?;
                    }
                }
                if let Some((company, wanted, typed)) = self.company_after_open.take()
                    .filter(|(company, _, _)| self.transcript.models.iter().any(|(listed, _)| listed == company))
                {
                    self.transcript.choose_model_of = Some(company);
                    self.transcript.wanted_model = wanted;
                    self.transcript.typed_key = typed;
                }
                let start = self.pending_root_start.take();
                if let Some(message) = message {
                    self.input = message;
                    let device = self.device.info();
                    let action = submit_line(
                        &mut self.input,
                        &mut self.client,
                        &mut self.transcript,
                        &mut self.scroll,
                        &mut self.history,
                        &mut self.catalog,
                        &mut self.commands,
                        &self.profile,
                        device,
                        self.view,
                    )?;
                    self.apply_action(action)?;
                }
                if let Some(start) = start {
                    self.apply_pending_root_start(start)?;
                }
                if std::mem::take(&mut self.tasks_after_open) && self.management.is_none() {
                    self.open_management();
                }
                #[cfg(feature = "work-model")]
                if let Some(session) = self.active_session() {
                    self.work_model_choose(session);
                }
            }
        }
        self.dirty = true;
        Ok(())
    }

    fn sync_parked_roots_sidebar(&mut self) {
        let sockets: Vec<PathBuf> = self
            .parked_roots
            .iter()
            .filter_map(|parked| parked.socket.clone())
            .collect();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.set_parked_roots(sockets, &mut self.sides);
        }
    }

    fn store_parked_root(&mut self, mut parked: ParkedRoot) {
        parked.client.tell_view(false);
        if let Some(existing) = self.parked_roots.iter().position(|item| {
            item.session.provider == parked.session.provider
                && item.session.native_id == parked.session.native_id
        }) {
            let mut old = self.parked_roots.remove(existing);
            old.client.retire(&self.cleanup);
        }
        self.parked_roots.push(parked);
    }

    pub(super) fn park_current_root(&mut self) -> bool {
        if self.client.owns_fresh_stdio() {
            self.transcript.show_warning("This keyed fresh view cannot detach its owned stdio publisher; quit the view explicitly.");
            self.dirty = true;
            return false;
        }
        if self.client.is_unattached() {
            return true;
        }
        if self.transcript.session_id.is_empty() || !self.workspace_local_roots() {
            return self.retire_root();
        }
        self.drafts.save(self.draft_key(), &self.input);
        self.input.clear();
        let handed = self.device.hand_on();
        self.drop_host_surfaces();
        let session = self.active_session().unwrap_or_else(|| {
            crate::sidebar::SessionId::new(
                self.current_ox_provider(),
                self.current_ox_flavor(),
                &self.transcript.session_id,
            )
        });
        let socket = self.own_socket();
        let next = PreparedSession::unattached(&self.runtime_bin, entry_transcript());
        let parked = ParkedRoot {
            session,
            socket,
            client: std::mem::replace(&mut self.client, next.client),
            profile: std::mem::replace(&mut self.profile, next.profile),
            transcript: std::mem::replace(&mut self.transcript, next.transcript),
            catalog: std::mem::replace(&mut self.catalog, next.catalog),
            commands: std::mem::replace(&mut self.commands, next.commands),
            history: std::mem::replace(&mut self.history, next.history),
            paged: std::mem::replace(&mut self.paged, next.paged),
            runtime_bin: std::mem::replace(&mut self.runtime_bin, next.runtime_bin),
            scroll: self.scroll,
        };
        self.store_parked_root(parked);
        self.login_providers = None;
        self.reset_card_design_owner();
        self.scroll = 0;
        self.palette = None;
        self.last_escape = None;
        self.last_sigint = None;
        self.prev_frame.clear();
        self.prev_response_sources.clear();
        self.rendering_ledger = RenderingLedger::default();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.set_current_root(None, &mut self.sides);
        }
        self.sync_parked_roots_sidebar();
        if let Err(error) = handed {
            self.transcript.show_warning(&error);
        }
        self.dirty = true;
        true
    }

    fn restore_parked_root(&mut self, index: usize, send: bool) -> Result<(), String> {
        let message = send.then(|| std::mem::take(&mut self.input));
        let parked = self.parked_roots.remove(index);
        self.drafts.save(self.draft_key(), &self.input);
        self.device.hand_on()?;
        self.finish_unbind();
        self.close_native();
        self.drop_host_surfaces();
        if let Some(watch) = self.watch.take() {
            watch.close(&mut self.sides);
        }
        let keep_previous = !self.client.is_unattached()
            && !self.transcript.session_id.is_empty()
            && self.transcript.session_id != parked.transcript.session_id
            && self.workspace_local_roots();
        if keep_previous {
            let previous_session = self.active_session().unwrap_or_else(|| {
                crate::sidebar::SessionId::new(
                    self.current_ox_provider(),
                    self.current_ox_flavor(),
                    &self.transcript.session_id,
                )
            });
            let previous_socket = self.own_socket();
            let previous = ParkedRoot {
                session: previous_session,
                socket: previous_socket,
                client: std::mem::replace(&mut self.client, parked.client),
                profile: std::mem::replace(&mut self.profile, parked.profile),
                transcript: std::mem::replace(&mut self.transcript, parked.transcript),
                catalog: std::mem::replace(&mut self.catalog, parked.catalog),
                commands: std::mem::replace(&mut self.commands, parked.commands),
                history: std::mem::replace(&mut self.history, parked.history),
                paged: std::mem::replace(&mut self.paged, parked.paged),
                runtime_bin: std::mem::replace(&mut self.runtime_bin, parked.runtime_bin),
                scroll: self.scroll,
            };
            self.store_parked_root(previous);
        } else {
            self.client.retire(&self.cleanup);
            self.client = parked.client;
            self.profile = parked.profile;
            self.transcript = parked.transcript;
            self.catalog = parked.catalog;
            self.commands = parked.commands;
            self.history = parked.history;
            self.paged = parked.paged;
            self.runtime_bin = parked.runtime_bin;
        }
        self.login_providers = None;
        self.recovering_draft = None;
        self.frontend.adopted();
        self.reset_card_design_owner();
        self.display = None;
        self.conversation = None;
        self.display_next = Instant::now() + Duration::from_secs(1);
        self.content_geometry = None;
        let draft_key = self.draft_key();
        self.drafts.restore(&draft_key, &mut self.input);
        self.scroll = parked.scroll;
        self.overlay = None;
        self.palette = None;
        self.select.clear();
        self.last_escape = None;
        self.last_sigint = None;
        self.prev_frame.clear();
        self.prev_response_sources.clear();
        self.prev_footer_rows.clear();
        self.rendering_ledger = RenderingLedger::default();
        self.client.tell_view(true);
        let own = self.own_socket();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.set_current_root(own.as_deref(), &mut self.sides);
        }
        self.sync_parked_roots_sidebar();
        self.refresh_palette();
        self.sides.focus(None);
        self.refocus_sidebar = false;
        if let Some(message) = message {
            self.input = message;
            let device = self.device.info();
            let action = submit_line(
                &mut self.input,
                &mut self.client,
                &mut self.transcript,
                &mut self.scroll,
                &mut self.history,
                &mut self.catalog,
                &mut self.commands,
                &self.profile,
                device,
                self.view,
            )?;
            self.apply_action(action)?;
        }
        self.dirty = true;
        Ok(())
    }

    fn poll_parked_roots(&mut self) {
        let mut changed = false;
        let mut index = 0;
        while index < self.parked_roots.len() {
            let dead = {
                let parked = &mut self.parked_roots[index];
                if matches!(parked.client.try_wait(), Ok(Some(_))) {
                    true
                } else {
                    for _ in 0..32 {
                        let Some(line) = parked.client.try_stderr() else { break; };
                        parked.transcript.paint_runtime_stderr(&line);
                    }
                    super::runtime_events::drain_rpc_background(
                        &mut parked.client,
                        &mut parked.transcript,
                        &mut parked.scroll,
                        parked.paged.as_mut(),
                    )
                    .is_err()
                }
            };
            if dead {
                let mut removed = self.parked_roots.remove(index);
                removed.client.retire(&self.cleanup);
                changed = true;
            } else {
                index += 1;
            }
        }
        if changed {
            self.sync_parked_roots_sidebar();
        }
    }

    #[cfg(feature = "work-model")]
    fn hand_root_to_work(&mut self, session: &crate::sidebar::SessionId) -> Option<ParkedRoot> {
        if self.client.is_unattached() || self.transcript.session_id != session.native_id {
            return None;
        }
        let socket = self.own_socket();
        if !self.park_current_root() {
            return None;
        }
        let index = self.parked_roots.iter().position(|parked| parked.session.native_id == session.native_id)?;
        let mut root = self.parked_roots.remove(index);
        root.client.tell_view(true);
        self.sync_parked_roots_sidebar();
        self.parked_work_socket = socket;
        Some(root)
    }

    pub(super) fn retire_parked_roots(&mut self) {
        if self.parked_roots.is_empty() {
            return;
        }
        for mut parked in self.parked_roots.drain(..) {
            parked.client.retire(&self.cleanup);
        }
        self.sync_parked_roots_sidebar();
    }

    fn apply_pending_root_start(&mut self, start: PendingRootStart) -> Result<(), String> {
        if let Some(group) = start.group {
            if let Some(session) = self.active_session() {
                self.place_new_harness_chat(group, session);
            }
        }
        match crate::commands::chosen_at_start(&self.transcript.models, start.model, start.reasoning) {
            Ok(Some(chosen)) => {
                let _ = self.client.send(chosen);
                let _ = self.client.send(ox_protocol::ui::Intent::GetState);
            }
            Ok(None) => {}
            Err(reason) => self.transcript.show_warning(&format!("{reason}; /model shows the list")),
        }
        if let Some(prompt) = start.prompt {
            if self.input.is_empty() {
                self.input.set(prompt);
                let device = self.device.info();
                let action = submit_line(
                    &mut self.input,
                    &mut self.client,
                    &mut self.transcript,
                    &mut self.scroll,
                    &mut self.history,
                    &mut self.catalog,
                    &mut self.commands,
                    &self.profile,
                    device,
                    self.view,
                )?;
                self.apply_action(action)?;
            }
        }
        Ok(())
    }

    fn retire_root(&mut self) -> bool {
        if self.client.owns_fresh_stdio() {
            self.transcript.show_warning("This keyed fresh view cannot detach its owned stdio publisher; quit the view explicitly.");
            self.dirty = true;
            return false;
        }
        if self.client.is_unattached() {
            return true;
        }
        self.drafts.save(self.draft_key(), &self.input);
        self.input.clear();
        let handed = self.device.hand_on();
        self.drop_host_surfaces();
        let next = PreparedSession::unattached(&self.runtime_bin, entry_transcript());
        self.client.retire(&self.cleanup);
        self.client = next.client;
        self.login_providers = None;
        self.profile = next.profile;
        self.transcript = next.transcript;
        self.reset_card_design_owner();
        self.catalog = next.catalog;
        self.commands = next.commands;
        self.history = next.history;
        self.paged = next.paged;
        self.runtime_bin = next.runtime_bin;
        self.scroll = 0;
        self.palette = None;
        self.last_escape = None;
        self.last_sigint = None;
        self.prev_frame.clear();
        self.prev_response_sources.clear();
        self.rendering_ledger = RenderingLedger::default();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.set_current_root(None, &mut self.sides);
        }
        if let Err(error) = handed {
            self.transcript.show_warning(&error);
        }
        self.dirty = true;
        true
    }

    fn refresh_palette(&mut self) {
        self.palette = if self.overlay.is_none() {
            self.current_suggestions()
        } else {
            None
        };
    }

    fn retain_bound_after_root_disconnect(&mut self, error: &str) -> bool {
        if self.bound.is_none() {
            return false;
        }
        let role = self.take_role_handoff();
        self.restore_role_handoff(role);
        self.discard_create_context();
        let management = self.take_management_handoff(true);
        self.restore_management_handoff(management);
        self.selection = None;
        self.client.retire(&self.cleanup);
        let next = PreparedSession::unattached(&self.runtime_bin, Transcript::default());
        self.client = next.client;
        self.login_providers = None;
        self.profile = next.profile;
        self.catalog = next.catalog;
        self.commands = next.commands;
        self.transcript.clear_busy();
        self.transcript.show_warning(&format!(
            "Root connection disconnected: {error}; bound Chat and pending prompt receipt retained"
        ));
        self.release_held("Root disconnected");
        self.dirty = true;
        true
    }

    fn draft_key(&self) -> SessionKey {
        if let Some(key) = &self.recovering_draft {
            return key.clone();
        }
        if let Some(identity) = self.bound.as_ref().and_then(|bound| bound.source_identity.as_ref()) {
            return self.workspace_draft_key(SessionKey::BoundSource(identity.clone()));
        }
        if let Some(session) = self.bound_row() {
            return self.workspace_draft_key(SessionKey::bound(session));
        }
        self.workspace_draft_key(SessionKey::of(
            &self.profile,
            self.display
                .as_ref()
                .and_then(|display| display.accepted_window())
                .map(|window| &window.session),
            self.own_socket(),
        ))
    }

    fn hold_event(&mut self, event: Event) {
        if !typeahead(&event) {
            return;
        }
        self.hold_active = true;
        let bytes = |event: &Event| match event {
            Event::Paste(text) => text.len(),
            _ => 32,
        };
        let used: usize = self.held_input.iter().map(bytes).sum();
        if self.held_input.len() >= 1024 || used.saturating_add(bytes(&event)) > 1024 * 1024 {
            self.transcript.show_status(
                "Opening; input buffer full — further keys are dropped, not sent",
            );
        } else {
            self.held_input.push_back(event);
            self.transcript.show_status(&if self.selection.is_some() {
                "Opening; what you type waits for its composer".to_owned()
            } else {
                format!("Opening; {} keys held — they are dropped when it opens, never sent", self.held_input.len())
            });
        }
    }

    fn cancel_transition(&mut self) {
        self.cancel_prepared_bind();
        self.selection = None;
        let made = self.end_terminal_transition();
        if self.native_frame.is_none() {
            self.close_native();
        }
        if !self.release_held("Cancelled") && made {
            self.transcript.show_status("Cancelled");
        }
    }

    pub(super) fn release_held(&mut self, what: &str) -> bool {
        if !self.hold_active && self.held_input.is_empty() {
            return false;
        }
        let dropped = self.held_input.len();
        self.held_input.clear();
        self.hold_active = false;
        if dropped == 0 {
            self.transcript.show_status(what);
        } else {
            let count = format!("{dropped} keys typed meanwhile were dropped, not sent");
            self.transcript.show_status(&format!("{what}; {count}"));
            self.dropped = Some((count, Instant::now()));
        }
        self.dirty = true;
        true
    }

    fn keep_dropped(&mut self) {
        let Some((count, said)) = &self.dropped else {
            return;
        };
        if said.elapsed() >= DROPPED_KEPT {
            self.dropped = None;
            return;
        }
        let shown = match self.transcript.work_notice() {
            Some(notice) if notice.contains(count.as_str()) => return,
            Some(notice) => format!("{notice} · {count}"),
            None => count.clone(),
        };
        self.transcript.show_status(&shown);
    }

    fn refresh_glyphs(&mut self) {
        self.transcript.refresh_glyphs();
        self.activity.configure(crate::settings::jev_status(),crate::settings::nerd_status_icons());
        if let Some(panel)=self.sidebar.as_mut(){panel.set_status_icons(&mut self.sides,crate::settings::nerd_status_icons());panel.restyle(&mut self.sides);}
        self.prev_frame.clear();self.dirty=true;
    }

    fn editor_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        let key=if self.palette.is_none()&&self.input.jump.is_none() {
            use crate::composer_keys::{Action,Route};
            match self.composer_keys.route(key) {
                Route::Disabled=>return Ok(None),
                Route::Action(Action::Redo,_)=>{self.input.redo();self.history.reset_browse();self.dirty=true;return Ok(None);},
                Route::Action(Action::ToggleTools,_)=>{
                    self.transcript.set_tools_hidden(!self.transcript.hide_tool_activity);
                    self.dirty=true;return Ok(None);
                },
                Route::Action(_,key)|Route::Pass(key)=>key,
            }
        } else {key};
        if self.note_key(key) {self.dirty=true;return Ok(None);}
        if key.code==KeyCode::Up&&key.modifiers==lib_terminal_io::event::KeyModifiers::ALT
            &&self.bound.is_none()&&self.native.is_none()
            &&self.drafts.queued.get(&self.draft_key()).is_some_and(|rows|!rows.is_empty()) {
            self.open_restored_queue(Vec::new());return Ok(None);
        }
        if self.native.is_none()&&self.bound.is_none()&&self.palette.is_none() {
            if key.modifiers.is_empty()&&matches!(key.code,KeyCode::Tab|KeyCode::Right)&&self.input.is_empty()
                &&self.client.profile().has(ox_protocol::ui::Capability::PredictionV1)
                &&self.client.profile().has(ox_protocol::ui::Capability::Prompt) {
                if let Some(text)=self.transcript.take_prediction() {
                    self.input.insert_str(&text);self.history.reset_browse();self.dirty=true;return Ok(None);
                }
            }
            self.transcript.set_prediction(None);
        }
        if key.code==KeyCode::Enter&&key.modifiers.is_empty()&&self.palette.is_none() {
            let line=self.input.submission_text();
            if self.task_children_command(&line) {self.input.clear();return Ok(None);}
            if self.turn_command(&line)||self.card_fold_command(&line) {self.input.clear();return Ok(None);}
            if self.queue_editor_command(&line) {self.input.clear();return Ok(None);}
            if self.plan_command(&line) {self.input.clear();return Ok(None);}
            if self.side_question_command(&line) {self.input.clear();return Ok(None);}
            if self.notes_command(&line) {self.input.clear();return Ok(None);}
        }
        if key.code==KeyCode::Enter&&key.modifiers.is_empty()&&matches!(self.input.as_str().trim(),"/reload"|"/hotkeys") {
            if crate::glyphs::refresh(){self.refresh_glyphs();}
            self.leader=crate::settings::leader();
            self.refresh_composer_keys();
        }
        self.card_scroll_key_intent(key);
        if self.preview_only() && key.code == KeyCode::Enter && key.modifiers.is_empty() {
            let line = self.input.submission_text();
            if self.runtime_setup_command(&line, true) { return Ok(None); }
        }
        if self.preview_only() {
            self.palette = None;
            if key.code == KeyCode::Enter
                || key.code == KeyCode::Char('c') && key.modifiers.contains(lib_terminal_io::event::KeyModifiers::CONTROL) {
                self.transcript.show_status("Preview is read-only · return to TTY to type");
                self.dirty = true;
                return Ok(None);
            }
        }
        if key.code == KeyCode::Enter && key.modifiers.is_empty()
            && self.input.as_str().trim() == "/respond"
            && self.bound.as_ref().is_some_and(|bound|bound.interactions.waiting()) {
            self.palette=None;
            self.input.clear();
            self.open_bound_interaction();
            return Ok(None);
        }
        if self.conversation_key(key)? {
            return Ok(None);
        }
        if self.native.is_none() && self.palette.is_none() && self.selection_copy_text().is_none()
            && key.code == KeyCode::Char('c') && key.modifiers == lib_terminal_io::event::KeyModifiers::CONTROL
            && !super::input::double_escape_hits(Instant::now(), self.last_sigint) {
            let drafted = !self.input.is_empty();
            if let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored && !(drafted && bound.commands.native.typed())) {
                let result = match bound.commands.native.reviewed_cancel() {
                    Some(reviewed) => bound.chat.interrupt_reviewed(reviewed.target, reviewed.options_revision).and_then(|sent| if sent { Ok(true) }
                            else { Err("The source did not accept the reviewed cancellation request".into()) }),
                    None => bound.chat.interrupt(),
                };
                match result {
                    Ok(false) => {},
                    result => {
                        self.last_sigint = Some(Instant::now());
                        match result {
                            Ok(true) => self.transcript.show_status("Requesting cancellation..."),
                            Err(reason) => self.transcript.show_error(&reason),
                            Ok(false) => unreachable!(),
                        }
                        self.dirty = true;
                        return Ok(None);
                    },
                }
            }
        }
        if !self.preview_only() && self.bound_model_key(key) { return Ok(None); }
        if self.palette.is_none()
            && key.code == KeyCode::Enter
            && key.modifiers.is_empty()
            && self.input.char_before_cursor() != Some('\\')
        {
            let line = self.input.submission_text();
            if self.bound_command(&line, true) { return Ok(None); }
            if let Some(text) = self.bound_prompt() {
                self.submit_bound(text);
                return Ok(None);
            }
        }
        if self.accept_reference_key(key) {return Ok(None);}
        let before_completion = (self.palette.is_some() && key.code == KeyCode::Enter)
            .then(|| self.input.clone());
        let palette_action = self
            .palette
            .as_mut()
            .map(|current| handle_palette_key(key, current, &mut self.input));
        let mut skip_editor = false;
        match palette_action {
            Some(PaletteAction::Redraw) => {
                self.dirty = true;
                skip_editor = true;
            }
            Some(PaletteAction::Dismiss) => {
                self.palette = None;
                self.dirty = true;
                skip_editor = true;
            }
            Some(PaletteAction::Apply { submit }) => {
                skip_editor = true;
                let prompt = if submit { self.bound_prompt() } else { None };
                let line = self.input.submission_text();
                if submit && (self.turn_command(&line)||self.card_fold_command(&line)||self.plan_command(&line)||self.side_question_command(&line)||self.queue_editor_command(&line)) {
                    self.palette=None;self.input.clear();
                } else if submit && self.bound_command(&line, true) {
                    self.palette = None;
                } else if let Some(text) = prompt {
                    self.palette = None;
                    self.submit_bound(text);
                } else if submit {
                    self.palette = None;
                    let device = self.device.info();
                    match submit_line(
                        &mut self.input,
                        &mut self.client,
                        &mut self.transcript,
                        &mut self.scroll,
                        &mut self.history,
                        &mut self.catalog,
                        &mut self.commands,
                        &self.profile,
                        device,
                        self.view,
                    )? {
                        KeyAction::Quit => return Ok(Some(self.quit())),
                        KeyAction::KeepDraft => {
                            if let Some(before) = before_completion {
                                self.input = before;
                            }
                            self.apply_action(KeyAction::KeepDraft)?;
                        }
                        action => self.apply_action(action)?,
                    }
                } else {
                    let before = self.input.before_cursor();
                    if self.login_providers.is_none()
                        && self.bound.is_none()
                        && before.starts_with("/login ")
                    {
                        let target = crate::login::AuthTarget::from_client_route(&self.client);
                        self.login_providers =
                            crate::login::list_login_providers(&self.runtime_bin, target.as_ref()).ok().map(|(rows, _)| rows);
                    }
                    self.palette = if self.bound.is_some() { self.current_suggestions() } else {
                        slash::suggestions_in_with_login(&before, &self.commands, &self.transcript.models,
                            &self.transcript.thinking_levels, &self.completion_dir(),
                            self.login_providers.as_deref().unwrap_or_default())
                    };
                    self.dirty = true;
                }
            }
            Some(PaletteAction::Ignore) | None => {}
        }
        if !skip_editor {
            if self.bound.is_some() {
                if key.code == KeyCode::Esc {
                    if !self.input.is_empty() {
                        self.input.clear();
                        self.history.reset_browse();
                        self.palette = None;
                        self.dirty = true;
                    }
                    return Ok(None);
                }
                if key.modifiers.contains(lib_terminal_io::event::KeyModifiers::ALT)
                    && matches!(key.code, KeyCode::Up | KeyCode::Enter)
                {
                    return Ok(None);
                }
            }
            let selected = self.selection_copy_text();
            let mut profile = self.profile.clone();
            if self.bound.is_some() { profile.capabilities.clear(); profile.commands.clear(); }
            match handle_key(
                key,
                &mut self.input,
                &mut self.client,
                &mut self.transcript,
                &mut self.scroll,
                &mut self.history,
                &mut self.catalog,
                &mut self.commands,
                &profile,
                self.palette.is_some(),
                &mut self.last_escape,
                &mut self.last_sigint,
                selected.as_deref(),
                self.device.info(),
                self.view,
                self.content_geometry.as_ref().map_or(self.prev_body, |geometry| geometry.capacity).max(1),
            )? {
                KeyAction::Quit => return Ok(Some(self.quit())),
                action => self.apply_action(action)?,
            }
            if self.overlay.is_none() {
                self.palette = self.current_suggestions();
            } else {
                self.palette = None;
            }
        }
        Ok(None)
    }
}

#[path = "controller_management.rs"]
mod management_controller;
#[path = "controller_interactions.rs"]
mod interaction_controller;
