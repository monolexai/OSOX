use super::*;
use crate::copy_mode::{CopyMode, Move, Outcome};
use crate::native_surface::{ReadState, SurfaceFrame, Update, Wheel};
use crate::terminal_source::{RemoteControl, SplitAxis};

pub(super) const TAKE_CONTROL: &str = "Take control";
pub(super) const TAKE_OVER: &str = "Take control from the other client";
pub(super) const RELEASE_CONTROL: &str = "Release control";

pub(super) struct TerminalSplit {
    workspace: Option<String>,
    #[cfg(feature = "work-model")]
    work: bool,
    reply: std::sync::mpsc::Receiver<Result<crate::sidebar::SessionId, String>>,
}

pub(super) const NATIVE_OPENING: &str =
    "Opening Native; Esc cancels. Input during opening is held, never replayed.";

pub(super) const NATIVE_OPEN: &str = "Terminal open";

pub(super) const UNREADABLE_AFTER: Duration = Duration::from_secs(5);

pub(super) fn unreadable_words(reason: &str) -> String {
    format!("Terminal not readable: {reason} · retrying")
}

pub(super) fn paused_words(reason: &str) -> String {
    format!("Terminal partially readable: {reason}")
}

pub(super) fn stale_words(reason: &str) -> String {
    format!("Terminal stale: {reason} · reading it again")
}

const EMPTY_PANE: &str = "No terminal is bound to this pane";
const ORIGINAL_OPENING: &str = "Waiting for the original start to finish";
const ORIGINAL_CLOSING: &str = "The original close is in progress";
pub(super) const ENDED_KEPT: &str = "Original terminal ended; last frame retained";
const ENDED: &str = "Original terminal ended";
const READING_AGAIN: &str = "its reader stopped";

const REOPEN_FIRST: Duration = Duration::from_secs(1);
const REOPEN_MOST: Duration = Duration::from_secs(30);

fn with_reason(said: &str, reason: &str) -> String {
    if reason.is_empty() { said.to_owned() } else { format!("{said}: {reason}") }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Unread {
    Unreachable(String),
    Stale(String),
    Empty(String),
    Opening,
    Closing(String),
    Ended(bool),
}

impl Unread {
    fn source_words(&self, source: &dyn crate::terminal_source::TerminalSource, time: &str) -> Option<String> {
        let state = match self {
            Self::Stale(_) => ReadState::Stale(String::new()),
            Self::Unreachable(_) => ReadState::Unreachable(String::new()),
            Self::Ended(_) => ReadState::Ended,
            _ => return None,
        };
        source.state_words(&state, time)
    }

    pub(super) fn words(&self) -> String {
        match self {
            Self::Unreachable(reason) => unreadable_words(reason),
            Self::Stale(reason) => stale_words(reason),
            Self::Empty(reason) => with_reason(EMPTY_PANE, reason),
            Self::Opening => ORIGINAL_OPENING.to_owned(),
            Self::Closing(reason) => with_reason(ORIGINAL_CLOSING, reason),
            Self::Ended(true) => ENDED_KEPT.to_owned(),
            Self::Ended(false) => ENDED.to_owned(),
        }
    }

    fn refusal(&self) -> String {
        match self {
            Self::Unreachable(reason) => format!("Terminal not readable: {reason}"),
            Self::Stale(reason) => format!("Terminal stale: {reason}"),
            _ => self.words(),
        }
    }

    pub(super) fn reason(&self) -> &str {
        match self {
            Self::Unreachable(reason) | Self::Stale(reason) => reason.as_str(),
            Self::Empty(reason) | Self::Closing(reason) if !reason.is_empty() => reason.as_str(),
            Self::Empty(_) => EMPTY_PANE,
            Self::Closing(_) => ORIGINAL_CLOSING,
            Self::Opening => ORIGINAL_OPENING,
            Self::Ended(_) => ENDED,
        }
    }

    fn ends_on_frame(&self) -> bool {
        matches!(self, Self::Unreachable(_) | Self::Stale(_))
    }
}

fn size_words(note: crate::native_surface::SizeOwnership, clipped: bool) -> String {
    use crate::native_surface::SizeOwnership;
    let said = match note {
        SizeOwnership::Checking => "Checking who controls terminal size",
        SizeOwnership::Viewing => "Another client controls terminal size",
    };
    if clipped { format!("{said}; right edge is clipped") } else { said.to_owned() }
}

pub(super) struct Kept(String);

impl crate::terminal_source::TerminalSurface for Kept {
    fn poll(&self) -> Option<Update> { None }
    fn input(&self, _bytes: Vec<u8>) -> Result<(), String> { Err(refused(&self.0)) }
    fn protocol_input(&self, _bytes: Vec<u8>) -> Result<(), String> { Err(refused(&self.0)) }
    fn resize(&self, _cols: u16, _rows: u16) -> Result<u64, String> { Ok(0) }
    fn detach(&mut self) {}
    fn cancel(&mut self) {}
    fn wakes(&self) -> bool { true }
    fn scroll(&self, _rows: i32) -> Result<(), String> { Err(self.0.clone()) }
    fn read_history(&self) -> Result<(), String> { Err(self.0.clone()) }
    fn recover_display(&self) -> Result<(), String> { Err(self.0.clone()) }
    fn begin_cwd(&self) -> Result<(), String> { Err(self.0.clone()) }
}

const COPY_MODE_KEYS: &str =
    "Copy mode · v select · V lines · y copy · / ? search · n N next · g G top bottom · q leaves";

const WHEEL_ROWS: i32 = 3;
const KEYS_MOVED_HOLD: Duration = Duration::from_millis(1000);

fn refused(reason: &str) -> String {
    format!("Not sent: {reason}")
}

#[derive(Default)]
pub(super) struct Tty {
    stalled: Option<String>,
    unread: Option<Unread>,
    failed_at: Option<String>,
    state_notice: Option<String>,
    keys_moved_at: Option<Instant>,
    paused: Option<String>,
    size: Option<crate::native_surface::SizeOwnership>,
    said: Option<(String, Instant)>,
    drew: bool,
    reopen_at: Option<Instant>,
    rest: Duration,
    observer: u64,
    menu_of: Option<u64>,
    opened_at: Option<Instant>,
    copy: Option<CopyMode>,
    reading: bool,
    editor: bool,
    copy_all: bool,
    save_all: Option<String>,
    cursor_style: Option<u8>,
    rung: u64,
    gesture: Option<Forwarded>,
    menu_text: Option<String>,
    menu_section: Option<MenuSection>,
    rail: Option<RailDrag>,
    held: Option<HeldRows>,
    autoscroll: Option<Autoscroll>,
    sections: Option<HeldSections>,
    menu_path: Option<MenuPath>,
    path_wait: Option<PathWait>,
    cwd_read: Option<u64>,
    menu_serial: u64,
    right_clicks_asked: Option<(crate::sidebar::PendingToken, bool)>,
    uncut: Option<SurfaceFrame>,
    cut: u16,
    box_rows: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeldSections {
    start: usize,
    end: usize,
    top: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuPath {
    Open(std::path::PathBuf),
    Folder(std::path::PathBuf),
}

impl MenuPath {
    fn row(&self) -> Item {
        let label = match self {
            Self::Open(_) => "Open file or folder",
            Self::Folder(_) => "Open folder",
        };
        menu_row(label, "/sidebar tty-path")
    }
}

fn no_directory_words(reason: &str) -> String {
    format!("A relative path is not opened: the terminal's current directory is not known; {reason}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PathWait {
    menu: u64,
    named: Vec<String>,
    at: usize,
}

enum Placed {
    At(std::path::PathBuf),
    Relative(String),
}

fn placed(text: &str) -> Option<Placed> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with('/')) {
        let home = ox_protocol::paths::home_directory()?;
        return Some(Placed::At(home.join(rest.trim_start_matches('/'))));
    }
    let path = std::path::PathBuf::from(text);
    Some(if path.is_absolute() { Placed::At(path) } else { Placed::Relative(text.to_owned()) })
}

fn settle_path(named: &[String], cwd: Option<&std::path::Path>) -> Option<MenuPath> {
    let mut folder = None;
    for text in named {
        let path = match (placed(text), cwd) {
            (None, _) | (Some(Placed::Relative(_)), None) => continue,
            (Some(Placed::At(path)), _) => path,
            (Some(Placed::Relative(relative)), Some(dir)) => dir.join(relative),
        };
        if path.exists() {
            return Some(MenuPath::Open(path));
        }
        if folder.is_none() && text.contains('/') {
            folder = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty() && parent.is_dir())
                .map(|parent| MenuPath::Folder(parent.to_path_buf()));
        }
    }
    folder
}

fn path_grid(line: impl Fn(i64) -> Option<(String, bool)>, start: i64, end: i64) -> (Vec<lib_terminal_path::GridRow>, usize) {
    let wrapped = |row: i64| line(row - 1).is_some_and(|(_, goes_on)| goes_on);
    let (mut first, mut last) = (start.min(end), start.max(end));
    while wrapped(first) {
        first -= 1;
    }
    while line(last + 1).is_some() && wrapped(last + 1) {
        last += 1;
    }
    let from = if line(first - 1).is_some() { first - 1 } else { first };
    let to = if line(last + 1).is_some() { last + 1 } else { last };
    let rows = (from..=to)
        .map(|row| lib_terminal_path::GridRow {
            text: line(row).map(|(text, _)| super::selection::plain_row(&text).trim_end().to_owned()).unwrap_or_default(),
            wrapped: wrapped(row),
        })
        .collect();
    (rows, usize::try_from(first - from).unwrap_or(0))
}

#[derive(Clone, Debug, Default)]
struct HeldRows {
    top: i64,
    anchor: Option<(i64, u16)>,
    focus: Option<(i64, u16)>,
    rows: std::collections::BTreeMap<i64, (String, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Autoscroll {
    up: bool,
    col: u16,
    next: Instant,
}

const AUTOSCROLL_TICK: Duration = Duration::from_millis(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MenuSection {
    text: String,
    start: usize,
    end: usize,
}

fn right_clicks_to_program_words(passthrough: Option<lib_terminal_io::event::KeyModifiers>) -> String {
    use lib_terminal_io::event::KeyModifiers as M;
    let opens: Vec<&str> = [(M::SHIFT, "Shift"), (M::CONTROL, "Ctrl"), (M::ALT, "Alt")]
        .into_iter()
        .filter(|(modifier, _)| passthrough != Some(*modifier))
        .map(|(_, name)| name)
        .collect();
    let (last, first) = opens.split_last().map_or(("Shift", &[][..]), |(last, first)| (*last, first));
    let named = if first.is_empty() { last.to_owned() } else { format!("{} or {last}", first.join(", ")) };
    format!("Right-clicks go to the program · a right-click with {named} opens the menu")
}

const NO_SECTIONS_HELD: &str = "No sections are held; Select section holds them";

const NO_PASTED_BLOCK: &str =
    "This program does not take a pasted block, so each line would run as it came; nothing was sent — Copy it instead";

fn without_breaks(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' {
            while chars.peek().is_some_and(|next| next.is_whitespace()) {
                chars.next();
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RailDrag {
    grab: usize,
    offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Forwarded {
    button: lib_terminal_io::event::MouseButton,
    stripped: lib_terminal_io::event::KeyModifiers,
    last: (u16, u16),
    modifiers: lib_terminal_io::event::KeyModifiers,
}

impl Tty {
    pub(super) fn observe(&mut self, rows: u16, kept: bool) {
        self.opened_at = Some(Instant::now()); self.box_rows = Some(rows);
        self.stalled = None; self.paused = None; self.size = None; self.said = None;
        self.drew = false; self.reopen_at = None;
        self.gesture = None; self.rail = None; self.autoscroll = None;
        self.observer += 1;
        self.unread = kept.then(|| Unread::Stale(READING_AGAIN.into()));
    }
    #[cfg(feature = "work-model")]
    pub(super) fn observed_frame<'a>(&'a self, shown: Option<&'a SurfaceFrame>) -> Option<&'a SurfaceFrame> {
        self.uncut.as_ref().or(shown)
    }
    #[cfg(feature = "work-model")]
    pub(super) fn exchange_target(&mut self, other: &mut Self) {
        let this_style = self.cursor_style.take();
        let other_style = other.cursor_style.take();
        std::mem::swap(self, other);
        self.cursor_style = this_style;
        other.cursor_style = other_style;
    }

    pub(super) fn abandon_output(&mut self) {
        self.cursor_style = None;
    }

    pub(super) fn copy_active(&self) -> bool {
        self.copy.is_some()
    }

    pub(super) fn busy(&self) -> bool {
        self.copy.is_some() || self.reading || self.editor || self.copy_all || self.save_all.is_some()
            || self.gesture.is_some() || self.rail.is_some() || self.autoscroll.is_some()
            || self.path_wait.is_some() || self.cwd_read.is_some() || self.right_clicks_asked.is_some()
    }

    pub(super) fn unreadable(&self) -> Option<&str> {
        self.unread.as_ref().map(Unread::reason)
    }
    #[cfg(feature = "work-model")]
    pub(super) fn unread(&self) -> Option<&Unread> {
        self.unread.as_ref()
    }
    pub(super) fn unread_words(&self) -> Option<String> {
        self.unread.as_ref().map(|unread| self.state_notice.clone().unwrap_or_else(|| unread.words()))
    }
    pub(super) fn lasting_words(&self) -> Option<String> {
        self.unread_words()
            .or_else(|| self.stalled.clone())
            .or_else(|| self.paused.as_deref().map(paused_words))
    }
    pub(super) fn ended(&self) -> bool {
        matches!(self.unread, Some(Unread::Ended(_)))
    }
    pub(super) fn size_note(&self, columns: Option<u16>, shown: Option<u16>) -> Option<String> {
        let note = self.size?;
        let clipped = matches!((columns, shown), (Some(columns), Some(shown)) if columns > shown);
        Some(size_words(note, clipped))
    }
    #[cfg(feature = "work-model")]
    pub(super) fn paused(&self) -> Option<&str> {
        self.paused.as_deref()
    }
    #[cfg(feature = "work-model")]
    pub(super) fn input_refusal(&self) -> Option<String> {
        self.unread_words().or_else(|| self.stalled.clone())
    }

    fn close(&mut self) {
        self.stalled = None;
        self.unread = None;
        self.failed_at = None;
        self.state_notice = None;
        self.keys_moved_at = None;
        self.paused = None;
        self.size = None;
        self.said = None;
        self.drew = false;
        self.reopen_at = None;
        self.rest = Duration::ZERO;
        self.observer += 1;
        self.menu_of = None;
        self.opened_at = None;
        self.copy = None;
        self.reading = false;
        self.editor = false;
        self.copy_all = false;
        self.save_all = None;
        self.gesture = None;
        self.menu_text = None;
        self.menu_section = None;
        self.rail = None;
        self.held = None;
        self.autoscroll = None;
        self.sections = None;
        self.menu_path = None;
        self.path_wait = None;
        self.cwd_read = None;
        self.right_clicks_asked = None;
        self.uncut = None;
        self.cut = 0;
    }

    fn retire(&mut self) {
        self.stalled = None;
        self.paused = None;
        self.size = None;
        self.said = None;
        self.reopen_at = None;
        self.observer += 1;
        self.menu_of = None;
        self.reading = false;
        self.editor = false;
        self.copy_all = false;
        self.save_all = None;
        self.gesture = None;
        self.rail = None;
        self.autoscroll = None;
        self.path_wait = None;
        self.cwd_read = None;
        self.right_clicks_asked = None;
    }

    fn cursor_style_change(&mut self, wanted: Option<u8>) -> Option<String> {
        if wanted == self.cursor_style {
            return None;
        }
        self.cursor_style = wanted;
        crate::native_surface::cursor_style_sequence(wanted.unwrap_or(0))
    }

    fn show_cursor_style(&mut self, wanted: Option<u8>) {
        if let Some(sequence) = self.cursor_style_change(wanted) {
            let mut out = io::stdout();
            let _ = out.write_all(sequence.as_bytes());
            let _ = out.flush();
        }
    }

    fn ring(&mut self, bells: u16) {
        let _ = crate::native_surface::write_bells(&mut io::stdout(), bells);
        self.rung = self.rung.saturating_add(u64::from(bells));
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        self.show_cursor_style(None);
    }
}

pub(super) fn native_view<'a>(
    frame: Option<&'a SurfaceFrame>,
    tty: &Tty,
) -> Option<std::borrow::Cow<'a, SurfaceFrame>> {
    let frame = frame?;
    if let Some(copy) = &tty.copy {
        return Some(std::borrow::Cow::Owned(copy.paint(frame)));
    }
    let Some(label) = crate::native_surface::scroll_label(frame.scroll) else {
        return Some(std::borrow::Cow::Borrowed(frame));
    };
    let mut shown = frame.clone();
    shown.cursor = None;
    if let Some(first) = shown.rows.first_mut() {
        *first = crate::native_surface::stamp_right(first, frame.cols, &label);
    }
    Some(std::borrow::Cow::Owned(shown))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum TtyCopy {
    Copy,
    Clear,
    Pass,
}

pub(super) fn tty_copy(key: KeyEvent, copy_on_select: bool, selected: bool) -> TtyCopy {
    use lib_terminal_io::event::KeyModifiers;
    if !selected {
        return TtyCopy::Pass;
    }
    let copy_key = matches!(key.code, KeyCode::Char('c' | 'C'))
        && matches!(key.modifiers, KeyModifiers::CONTROL | KeyModifiers::SUPER);
    if copy_key && !copy_on_select {
        TtyCopy::Copy
    } else {
        TtyCopy::Clear
    }
}
impl UiLoop {
    pub(super) fn install_native(
        &mut self,
        native: Box<dyn crate::terminal_source::TerminalSurface>,
    ) {
        self.native = Some(native);
        self.native_frame = None;
        self.tty.close();
        self.select.clear();
        self.select_clear_at = None;
        self.tty.opened_at = Some(Instant::now());
        self.palette = None;
        self.sides.focus(None);
        while let Some(event) = self.ready.pop_front() {
            self.hold_event(event);
        }
        self.transcript.show_status(NATIVE_OPENING);
        self.dirty = true;
    }
    pub(super) fn native_size(&self) -> (u16, u16) {
        #[cfg(feature = "work-model")]
        if let Some(body) = self.work_body { return (body.cols, body.rows); }
        let view = self
            .device
            .viewport(self.sides.widths())
            .unwrap_or(self.view);
        let budget = if matches!(&self.device, device::Device::Scroll(_)) {
            view.live_region()
        } else {
            view.height()
        };
        let work_height = compose::native_work_height(
            view,
            &self.transcript,
            self.input.as_str(),
            self.input.cursor,
            self.palette.as_ref(),
            crate::settings::autocomplete_max_visible(),
            budget,
            &self.footer_chrome(),
        );
        let rows = budget.saturating_sub(work_height);
        (
            view.main_width().min(u16::MAX as usize) as u16,
            rows.min(u16::MAX as usize) as u16,
        )
    }
    pub(super) fn resize_native(&mut self) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() { return; }
        let (cols, rows) = self.native_size();
        if self.tty.box_rows != Some(rows) {
            self.tty.box_rows = Some(rows);
            self.refit_native();
        }
        if let Some(native) = &self.native {
            if let Err(error) = native.resize(cols, rows) {
                self.transcript.show_warning(&error);
                self.dirty = true;
            }
        }
    }
    #[cfg(feature = "work-model")]
    pub(super) fn fit_work_box(&mut self, rows: u16) {
        if self.tty.box_rows != Some(rows) {
            self.tty.box_rows = Some(rows);
            self.refit_native();
        }
    }
    pub(super) fn poll_native(&mut self) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() {
            self.park_original_native_for_work();
            return;
        }
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() {
            if let Some(path) = self.parked_work_socket.take() {
                if self.bound.is_none() && self.selection.is_none() && self.client.is_unattached() {
                    if let Some(index) = self.parked_roots.iter().position(|parked| parked.socket.as_deref() == Some(path.as_path())) {
                        if let Err(error) = self.restore_parked_root(index, false) {
                            self.transcript.show_warning(&error);
                        }
                    } else {
                        self.begin_selection(SelectionTarget::Attach { path });
                    }
                }
            }
        }
        if self.native_frame.is_none()
            && (!self.ready.is_empty() || !self.pending.is_empty() || self.terminal_input.pending())
        {
            return;
        }
        if self.native_frame.is_some() && super::receipt::held(Instant::now()).is_some() {
            return;
        }
        if self.tty.reopen_at.is_some_and(|at| Instant::now() >= at) {
            self.read_kept_again();
        }
        #[cfg(feature = "work-model")]
        let update = if self.work_body.is_some() && !self.work_background {
            self.work_deferred_history.take().map(Update::History)
        } else { None }.or_else(|| self.native.as_ref().and_then(|native| native.poll()));
        #[cfg(not(feature = "work-model"))]
        let update = self.native.as_ref().and_then(|native| native.poll());
        match update {
            Some(Update::Frame(frame)) => self.native_drew(frame),
            Some(Update::Read { frame, state }) => self.native_read(frame, state),
            Some(Update::Ended) => self.native_ended(None),
            Some(Update::Failed(error)) => self.native_failed(error),
            Some(Update::Presentation(note)) => {
                if note != self.tty.size {
                    if let Some((said, at)) = self.tty.said.take() {
                        self.transcript.withdraw_status(&said, at);
                    }
                }
                self.tty.size = note;
                self.dirty = true;
            }
            Some(Update::Stalled(Some(reason))) => {
                if self.native_frame.is_none() {
                    self.mark_unreadable(reason.clone());
                } else if self.tty.unread.is_none() {
                    self.transcript.show_status(&reason);
                }
                self.tty.stalled = Some(reason);
                self.dirty = true;
            }
            Some(Update::Stalled(None)) => {
                if let Some(reason) = self.tty.stalled.take() {
                    if self.transcript.work_notice().is_some_and(|notice| notice.starts_with(reason.as_str())) {
                        self.transcript.show_status("");
                    }
                }
                self.dirty = true;
            }
            Some(Update::History(result)) => {
                #[cfg(feature = "work-model")]
                if self.work_body.is_some() && self.work_background && self.tty.editor {
                    self.work_deferred_history = Some(result);
                    return;
                }
                self.history_read(result);
            },
            Some(Update::Notice(words)) => {
                if self.native_frame.is_none() {
                    self.mark_unreadable(words);
                } else {
                    self.transcript.show_status(&words);
                }
                self.dirty = true;
            }
            None if self.native_frame.is_none()
                && self.tty.unread.is_none()
                && self.tty.opened_at.is_some_and(|at| at.elapsed() >= UNREADABLE_AFTER) =>
            {
                self.mark_unreadable("no frame from its host".into());
            }
            None => {}
        }
        let lasting = match (self.tty.lasting_words(), self.size_note()) {
            (Some(reads), Some(size)) => Some(format!("{reads} · {size}")),
            (reads, size) => reads.or(size),
        };
        if let Some(reason) = lasting {
            if self.transcript.work_notice().is_none() {
                self.transcript.show_status(&reason);
                self.tty.said = self.transcript.status_said_at().map(|at| (reason, at));
                self.dirty = true;
            }
        }
    }

    pub(super) fn size_note(&self) -> Option<String> {
        self.tty.size?;
        let columns = self.tty.uncut.as_ref().or(self.native_frame.as_ref()).map(|frame| frame.cols);
        self.tty.size_note(columns, Some(self.native_size().0))
    }

    fn fit_box(&mut self, frame: SurfaceFrame) -> SurfaceFrame {
        let rows = match self.tty.box_rows {
            Some(rows) => rows,
            None => self.native_size().1,
        };
        match crate::native_surface::fit_rows(&frame, rows) {
            Some((shown, cut)) => {
                self.tty.cut = cut;
                self.tty.uncut = Some(frame);
                shown
            }
            None => {
                self.tty.cut = 0;
                self.tty.uncut = None;
                frame
            }
        }
    }

    fn uncut_frame(&self) -> Option<(&SurfaceFrame, i64)> {
        match &self.tty.uncut {
            Some(uncut) => Some((uncut, i64::from(self.tty.cut))),
            None => Some((self.native_frame.as_ref()?, 0)),
        }
    }

    fn refit_native(&mut self) {
        let Some(frame) = self.tty.uncut.take().or_else(|| self.native_frame.take()) else {
            return;
        };
        let frame = self.fit_box(frame);
        let cut = self.tty.cut;
        if self.tty.copy.as_mut().is_some_and(|copy| copy.refit(&frame, cut)) {
            self.read_for_copy();
        }
        self.native_frame = Some(frame);
        if self.tty.held.is_some() {
            self.keep_rows();
        }
        self.dirty = true;
    }

    fn native_drew(&mut self, frame: SurfaceFrame) {
        let first = self.native_frame.is_none();
        let fresh = !std::mem::replace(&mut self.tty.drew, true);
        let frame = self.fit_box(frame);
        let cut = self.tty.cut;
        if self.tty.copy.as_mut().is_some_and(|copy| copy.observe(&frame, cut)) {
            self.read_for_copy();
        }
        if frame.bells > 0 {
            self.tty.ring(frame.bells);
        }
        self.native_frame = Some(frame);
        if self.tty.held.is_some() {
            self.keep_rows();
        }
        let send_first_focus = first;
        #[cfg(feature = "work-model")]
        let send_first_focus = send_first_focus && !self.work_background;
        if send_first_focus {
            self.send_focus(self.outer_focus != Some(false));
        }
        if fresh && self.tty.unread.as_ref().is_some_and(Unread::ends_on_frame) {
            self.tty.unread = None;
            self.tty.failed_at = None;
            self.tty.state_notice = None;
            self.keys_back();
            self.transcript.show_status(NATIVE_OPEN);
        }
        if first && self.selection.is_none() {
            self.release_held(NATIVE_OPEN);
            if self.transcript.work_notice() == Some(NATIVE_OPENING) {
                self.transcript.show_status(NATIVE_OPEN);
            }
        }
        self.dirty = true;
    }

    fn native_ended(&mut self, last: Option<SurfaceFrame>) {
        let kept = last.is_some() || self.native_frame.is_some();
        self.retire_surface(if kept { ENDED_KEPT } else { ENDED });
        #[cfg(feature = "work-model")]
        if self.work_body.is_some() { self.work_ended = true; }
        self.lose_read(Unread::Ended(kept));
        if let Some(frame) = last {
            let frame = self.fit_box(frame);
            if frame.bells > 0 {
                self.tty.ring(frame.bells);
            }
            self.native_frame = Some(frame);
            self.tty.drew = true;
            if self.tty.held.is_some() {
                self.keep_rows();
            }
        }
    }

    fn native_failed(&mut self, error: String) {
        let reason = bound_controller::reason_words(&error);
        self.retire_surface(&unreadable_words(&reason));
        self.tty.rest = REOPEN_FIRST;
        self.tty.reopen_at = Some(Instant::now() + REOPEN_FIRST);
        self.lose_read(Unread::Unreachable(reason));
    }

    fn retire_surface(&mut self, said: &str) {
        let _ = self.retire_native_observer(Some(Box::new(Kept(said.to_owned()))));
        self.close_terminal_menu();
    }

    fn retire_native_observer(&mut self, replacement: Option<Box<dyn crate::terminal_source::TerminalSurface>>) -> Option<Update> {
        let mut departure = None;
        if let Some(mut native) = std::mem::replace(&mut self.native, replacement) {
            native.detach();
            while let Some(update) = native.poll() {
                match update {
                    Update::Notice(words) => {
                        self.transcript.show_warning(&words);
                        self.closing_notice = Some(words);
                    }
                    ended @ (Update::Ended | Update::Read { state: ReadState::Ended, .. }) => departure = Some(ended),
                    _ => {}
                }
            }
        }
        self.tty.retire();
        self.dirty = true;
        departure
    }

    #[cfg(feature = "work-model")]
    pub(super) fn park_original_native_for_work(&mut self) {
        if self.work_body.is_some() || !self.work_model_live_active() {
            return;
        }
        self.retire_parked_roots();
        if self.bound.as_ref().is_none_or(|bound| bound.stored) {
            return;
        }
        let ended = matches!(self.tty.unread, Some(Unread::Ended(_)));
        let already_unread = self.tty.unread.is_some();
        let departure = if self.native.is_some() { self.retire_native_observer(None) } else { None };
        if let Some(departure) = departure {
            let last = match departure { Update::Read { frame, .. } => frame, _ => None };
            let work_modal = self.work_model_design.as_ref().is_some_and(|m| m.modal_owner.is_some());
            let overlay = work_modal.then(|| self.overlay.take());
            self.native_ended(last);
            if let Some(overlay) = overlay { self.overlay = overlay; }
            self.native = None;
            return;
        }
        if !ended {
            self.tty.rest = self.tty.rest.max(REOPEN_FIRST);
            self.tty.reopen_at.get_or_insert_with(Instant::now);
            if !already_unread {
                self.lose_read(Unread::Stale("Original terminal view is paused while Work is shown".into()));
            }
        }
    }

    fn read_kept_again(&mut self) {
        self.tty.reopen_at = None;
        let Some(session) = self.bound.as_ref().filter(|bound| !bound.stored).map(|bound| bound.session.clone()) else {
            return;
        };
        let (cols, rows) = self.native_size();
        match self.terminals.open(&session, cols, rows) {
            Ok(surface) => {
                self.native = Some(surface);
                self.tty.observe(rows, self.native_frame.is_some());
            }
            Err(error) => {
                self.tty.rest = (self.tty.rest * 2).clamp(REOPEN_FIRST, REOPEN_MOST);
                self.tty.reopen_at = Some(Instant::now() + self.tty.rest);
                self.lose_read(Unread::Unreachable(bound_controller::reason_words(&error)));
            }
        }
        self.dirty = true;
    }

    fn native_read(&mut self, frame: Option<SurfaceFrame>, state: ReadState) {
        if state == ReadState::Ended {
            return self.native_ended(frame);
        }
        if let Some(frame) = frame {
            self.native_drew(frame);
        }
        match state {
            ReadState::Ready => {
                self.read_again();
                self.tty.paused = None;
            }
            ReadState::Partial(reason) => {
                self.read_again();
                if self.tty.paused.as_ref() != Some(&reason) {
                    self.transcript.show_status(&paused_words(&reason));
                    self.tty.paused = Some(reason);
                }
            }
            ReadState::Unreachable(reason) => self.lose_read(Unread::Unreachable(reason)),
            ReadState::Stale(reason) => self.lose_read(Unread::Stale(reason)),
            ReadState::Empty(reason) => self.lose_read(Unread::Empty(reason)),
            ReadState::Opening => self.lose_read(Unread::Opening),
            ReadState::Closing(reason) => self.lose_read(Unread::Closing(reason)),
            ReadState::Ended => {}
        }
        self.dirty = true;
    }

    fn lose_read(&mut self, unread: Unread) {
        self.tty.paused = None;
        if self.tty.unread.as_ref() == Some(&unread) {
            return;
        }
        let now = || chrono::Local::now().format("%H:%M").to_string();
        let time = match unread {
            Unread::Ended(_) => now(),
            Unread::Stale(_) | Unread::Unreachable(_) => self.tty.failed_at.get_or_insert_with(now).clone(),
            _ => String::new(),
        };
        self.tty.state_notice = unread.source_words(self.terminals.as_ref(), &time);
        let said = self.tty.state_notice.clone().unwrap_or_else(|| unread.words());
        let refusal = unread.refusal();
        let first = self.tty.unread.replace(unread).is_none();
        let released = first && self.native_frame.is_none() && self.release_held(&said);
        if !released && !self.native_hidden_by_layout() {
            self.transcript.show_status(&said);
        }
        if first {
            let owned = self.sides.focused().is_none();
            self.keys_to_sidebar();
            if owned && self.sides.focused().is_some() {
                self.tty.keys_moved_at = Some(Instant::now());
                let queued = self.ready.len();
                self.ready.retain(|event| !matches!(event, Event::Key(_) | Event::Paste(_)));
                if self.ready.len() != queued && !self.native_hidden_by_layout() {
                    self.transcript.show_status(&refused(&refusal));
                }
            }
        }
        self.dirty = true;
    }

    pub(super) fn typed_before_keys_moved(&mut self, event: &Event) -> bool {
        let typed = match event {
            Event::Paste(_) => true,
            Event::Key(key) => key.kind != KeyEventKind::Release
                && !key.modifiers.contains(lib_terminal_io::event::KeyModifiers::CONTROL),
            _ => false,
        };
        if !typed || !self.tty.keys_moved_at.is_some_and(|at| at.elapsed() < KEYS_MOVED_HOLD) {
            return false;
        }
        self.refuse_unreadable()
    }

    fn native_hidden_by_layout(&self) -> bool {
        #[cfg(feature = "work-model")]
        let hidden = self.work_body.is_none() && self.work_model_live_active();
        #[cfg(not(feature = "work-model"))]
        let hidden = false;
        hidden
    }

    fn read_again(&mut self) {
        if matches!(self.tty.unread, None | Some(Unread::Ended(_))) {
            return;
        }
        self.tty.unread = None;
        self.tty.failed_at = None;
        self.tty.state_notice = None;
        self.keys_back();
        if self.native_frame.is_some() {
            self.transcript.show_status(NATIVE_OPEN);
        } else {
            self.tty.opened_at = Some(Instant::now());
            self.transcript.show_status(NATIVE_OPENING);
        }
    }

    fn keys_to_sidebar(&mut self) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_some() || self.work_model_live_active() { return; }
        if self.tty.state_notice.is_some() && self.sidebar.as_ref().is_none_or(|panel| panel.is_folded()) {
            self.open_sidebar_for_entry();
            return;
        }
        if self.sidebar_out_of_sight() { return; }
        if let Some(slice) = self
            .sidebar
            .as_ref()
            .map(crate::sidebar::panel::SidebarPanel::slice)
        {
            self.sides.focus(Some(slice));
        }
    }

    fn keys_back(&mut self) {
        if self.tty.keys_moved_at.take().is_some()
            && self.sidebar.as_ref().is_some_and(|panel| self.sides.focused() == Some(panel.slice()))
        {
            self.sides.focus(None);
        }
    }

    fn refuse_unreadable(&mut self) -> bool {
        let Some(words) = self.tty.unread.as_ref().map(Unread::refusal) else {
            return false;
        };
        self.transcript.show_status(&refused(&words));
        self.dirty = true;
        true
    }

    fn mark_unreadable(&mut self, reason: String) {
        if self.native_frame.is_some() || self.tty.unread.is_some() {
            return;
        }
        self.lose_read(Unread::Unreachable(reason));
    }
    pub(super) fn close_native(&mut self) {
        self.release_gesture();
        self.send_focus(false);
        if let Some(mut native) = self.native.take() {
            native.detach();
            while let Some(update) = native.poll() {
                if let Update::Notice(words) = update {
                    self.transcript.show_warning(&words);
                    self.closing_notice = Some(words);
                }
            }
        }
        self.native_frame = None;
        self.tty.close();
        self.select.clear();
        self.select_clear_at = None;
        self.prev_frame.clear();
        self.dirty = true;
    }
    pub(super) fn send_focus(&mut self, gained: bool) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() {
            if let Some(session) = self.work_model_design.as_ref().map(|m| &m.session) {
                if let Some(work) = session.input_work.as_ref().and_then(|id| session.works.get(id)) {
                    work.native.focus(gained);
                }
            }
            return;
        }
        let asked = self.native_frame.as_ref().is_some_and(|frame| frame.modes.focus_events());
        if !asked || self.tty.stalled.is_some() || self.tty.unread.is_some() {
            return;
        }
        if let Some(native) = &self.native {
            let _ = native.protocol_input(if gained { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
        }
    }
    pub(super) fn native_input(&mut self, bytes: Vec<u8>) -> bool {
        if self.refuse_unreadable() {
            return false;
        }
        if let Some(reason) = &self.tty.stalled {
            self.transcript.show_status(&refused(reason));
            self.dirty = true;
            return false;
        }
        let Some(native) = &self.native else { return false };
        if let Err(error) = native.input(bytes) {
            self.transcript.show_warning(&error);
            #[cfg(feature = "work-model")]
            if self.work_body.is_some() { self.transcript.show_status(&error); }
            self.dirty = true;
            return false;
        }
        #[cfg(feature = "work-model")]
        if self.work_body.is_some() { self.work_input_sent = true; }
        true
    }
    pub(super) fn native_typed(&mut self, bytes: Vec<u8>) -> bool {
        let typed = !bytes.is_empty();
        if !self.native_input(bytes) {
            return false;
        }
        if typed {
            if let Some(bound) = self.bound.as_ref().filter(|bound| !bound.confirming_selected_model()) {
                self.explicit_tty.insert(bound.session.selector());
            }
        }
        if let Some(native) = &self.native {
            native.scroll_to_live();
        }
        true
    }
    pub(super) fn native_paste(&mut self, text: String) {
        let Some(frame) = &self.native_frame else {
            if self.refuse_unreadable() {
                return;
            }
            self.hold_event(Event::Paste(text));
            return;
        };
        if let Some(copy) = self.tty.copy.as_mut() {
            copy.paste(&text);
            self.dirty = true;
            return;
        }
        let bytes = crate::native_surface::encode_paste(&text, frame.modes);
        self.native_typed(bytes);
    }
    fn scroll_native(&mut self, rows: i32) -> bool {
        let Some(native) = &self.native else {
            return false;
        };
        match native.scroll(rows) {
            Ok(()) => {}
            Err(error) if error == crate::terminal_source::NO_HISTORY => return false,
            Err(error) => self.transcript.show_status(&error),
        }
        self.dirty = true;
        true
    }
    pub(super) fn native_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent) -> bool {
        use lib_terminal_io::event::{KeyModifiers, MouseButton, MouseEventKind};
        let Some(frame) = &self.native_frame else {
            return false;
        };
        let modes = frame.modes;
        if mouse.row >= frame.height || mouse.column >= frame.cols {
            return false;
        }
        if self.select.is_dragging()
            && matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left))
        {
            return false;
        }
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && mouse.modifiers.contains(KeyModifiers::CONTROL)
        {
            let (rows, soft_wraps, row) = match &self.tty.uncut {
                Some(uncut) => (&uncut.rows, &uncut.soft_wraps, usize::from(mouse.row) + usize::from(self.tty.cut)),
                None => (&frame.rows, &frame.soft_wraps, usize::from(mouse.row)),
            };
            if let Some(url) = super::selection::tty_link_at(rows, soft_wraps, row, usize::from(mouse.column)) {
                open_url(&url);
                self.spent = Some(MouseButton::Left);
                self.select.clear();
                self.prev_frame.clear();
                self.dirty = true;
                return true;
            }
        }
        let mut stripped = KeyModifiers::NONE;
        if mouse.kind == MouseEventKind::Down(MouseButton::Right) {
            let configured = self.passthrough.filter(|modifiers| *modifiers == mouse.modifiers);
            let toggled = self.right_clicks_to_program() && mouse.modifiers.is_empty();
            if !(modes.wants_mouse() && (toggled || configured.is_some())) {
                return false;
            }
            stripped = configured.unwrap_or(KeyModifiers::NONE);
        }
        let up = match mouse.kind {
            MouseEventKind::ScrollUp => Some(true),
            MouseEventKind::ScrollDown => Some(false),
            _ => None,
        };
        if let Some(copy) = self.tty.copy.as_mut() {
            let Some(up) = up else {
                return false;
            };
            let outcome = copy.wheel(up);
            self.copy_outcome(outcome);
            return true;
        }
        let rows = |up: bool| if up { WHEEL_ROWS } else { -WHEEL_ROWS };
        if mouse.modifiers.contains(KeyModifiers::SHIFT) {
            return match up {
                Some(up) if !crate::native_surface::alternate_screen(modes) => self.scroll_native(rows(up)),
                _ => false,
            };
        }
        if modes.wants_mouse() {
            if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
                return true;
            }
            if let Some(bytes) =
                crate::native_surface::encode_mouse(mouse.kind, mouse.modifiers - stripped, mouse.column, mouse.row.saturating_add(self.tty.cut), modes)
            {
                if !matches!(mouse.kind, MouseEventKind::Moved) {
                    if let Some(native) = &self.native {
                        native.scroll_to_live();
                    }
                }
                let taken = self.native_input(bytes);
                if let (MouseEventKind::Down(button), true) = (mouse.kind, taken) {
                    let last = (mouse.column, mouse.row.saturating_add(self.tty.cut));
                    self.tty.gesture = Some(Forwarded { button, stripped, last, modifiers: mouse.modifiers });
                }
            }
            return true;
        }
        let Some(up) = up else {
            return false;
        };
        match crate::native_surface::wheel(modes) {
            Wheel::Arrows => {
                let arrow: &[u8] = match (modes.app_cursor(), up) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1bOB",
                    (false, true) => b"\x1b[A",
                    (false, false) => b"\x1b[B",
                };
                self.native_input(arrow.repeat(3));
                true
            }
            Wheel::History => self.scroll_native(rows(up)),
            Wheel::Report | Wheel::Nothing => false,
        }
    }

    pub(super) fn spend_release(&mut self, kind: lib_terminal_io::event::MouseEventKind) -> bool {
        use lib_terminal_io::event::MouseEventKind;
        let Some(button) = self.spent else {
            return false;
        };
        match kind {
            MouseEventKind::Down(_) => {
                self.spent = None;
                false
            }
            MouseEventKind::Drag(held) => held == button,
            MouseEventKind::Up(held) if held == button => {
                self.spent = None;
                true
            }
            _ => false,
        }
    }

    pub(super) fn gesture_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent, col: u16, row: u16) {
        use lib_terminal_io::event::MouseEventKind;
        let Some(held) = self.tty.gesture else {
            return;
        };
        let (MouseEventKind::Drag(button) | MouseEventKind::Up(button)) = mouse.kind else {
            return;
        };
        if button != held.button {
            return;
        }
        let Some(frame) = self.native_frame.as_ref() else {
            self.tty.gesture = None;
            return;
        };
        let at = (col.min(frame.cols.saturating_sub(1)), row.min(frame.height.saturating_sub(1)));
        let program_row = at.1.saturating_add(self.tty.cut);
        if let Some(bytes) = crate::native_surface::encode_mouse(mouse.kind, mouse.modifiers - held.stripped, at.0, program_row, frame.modes) {
            if let Some(native) = &self.native {
                native.scroll_to_live();
            }
            self.native_input(bytes);
        }
        self.tty.gesture =
            matches!(mouse.kind, MouseEventKind::Drag(_)).then_some(Forwarded { last: (at.0, program_row), modifiers: mouse.modifiers, ..held });
    }

    pub(super) fn gesture_held(&self) -> bool {
        self.tty.gesture.is_some()
    }

    pub(super) fn release_gesture(&mut self) {
        use lib_terminal_io::event::MouseEventKind;
        let Some(held) = self.tty.gesture.take() else {
            return;
        };
        let Some(modes) = self.native_frame.as_ref().map(|frame| frame.modes) else {
            return;
        };
        let (col, row) = held.last;
        if let Some(bytes) =
            crate::native_surface::encode_mouse(MouseEventKind::Up(held.button), held.modifiers - held.stripped, col, row, modes)
        {
            self.native_input(bytes);
        }
    }

    pub(super) fn tty_rail_mouse(&mut self, row: u16, kind: lib_terminal_io::event::MouseEventKind) -> bool {
        use lib_terminal_io::event::{MouseButton, MouseEventKind};
        let rows = |up: bool| if up { WHEEL_ROWS } else { -WHEEL_ROWS };
        match kind {
            MouseEventKind::Down(MouseButton::Right) => {
                self.open_terminal_menu(None);
                self.spend_the_release(MouseButton::Right);
                true
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.scroll_native(rows(matches!(kind, MouseEventKind::ScrollUp)))
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let Some((bar, scroll)) = self.tty_bar() else {
                    return false;
                };
                let row = usize::from(row);
                if row >= bar.body {
                    return false;
                }
                let thumb = row >= bar.top && row < bar.top + bar.len;
                let grab = if thumb { row - bar.top } else { bar.len / 2 };
                self.tty.rail = Some(RailDrag { grab, offset: scroll.offset });
                if !thumb {
                    self.rail_to(row);
                    self.tty.rail = None;
                }
                true
            }
            MouseEventKind::Drag(MouseButton::Left) if self.tty.rail.is_some() => {
                self.rail_to(usize::from(row));
                true
            }
            MouseEventKind::Up(MouseButton::Left) if self.tty.rail.is_some() => {
                self.tty.rail = None;
                true
            }
            _ => false,
        }
    }

    pub(super) fn rail_held(&self) -> bool {
        self.tty.rail.is_some()
    }

    fn rail_to(&mut self, row: usize) {
        let (Some((bar, scroll)), Some(drag)) = (self.tty_bar(), self.tty.rail) else {
            return;
        };
        let travel = bar.body - bar.len;
        let top = row.saturating_sub(drag.grab).min(travel);
        let history = scroll.history as usize;
        let start = if travel == 0 { history } else { top * history / travel };
        let offset = u32::try_from(history - start).unwrap_or(u32::MAX);
        let rows = i64::from(offset) - i64::from(drag.offset);
        if rows != 0 && self.scroll_native(i32::try_from(rows).unwrap_or(0)) {
            self.tty.rail = Some(RailDrag { offset, ..drag });
        }
    }

    fn tty_bar(&self) -> Option<(compose::Scrollbar, crate::native_surface::Scroll)> {
        let bar = self.prev_scrollbar?;
        let scroll = self.native_frame.as_ref()?.scroll;
        (scroll.history > 0).then_some((bar, scroll))
    }

    fn window_top(&self) -> Option<i64> {
        let scroll = self.native_frame.as_ref()?.scroll;
        Some(i64::from(scroll.history) - i64::from(scroll.offset) + i64::from(self.tty.cut))
    }

    pub(super) fn hold_rows(&mut self) {
        self.tty.autoscroll = None;
        self.tty.sections = None;
        self.tty.held = self.window_top().map(|top| HeldRows { top, ..HeldRows::default() });
        self.keep_rows();
    }

    fn keep_rows(&mut self) {
        let held_ends = self.tty.held.as_ref().is_some_and(|held| held.anchor.is_some() && held.focus.is_some());
        if self.select.ends().is_none() || (self.select.bounds().is_none() && !self.select.is_dragging() && !held_ends) {
            self.tty.held = None;
            return;
        }
        let (Some(top), Some(frame)) = (self.window_top(), self.native_frame.as_ref()) else {
            return;
        };
        let Some(held) = self.tty.held.as_mut() else {
            return;
        };
        let (drawn, first) = match &self.tty.uncut {
            Some(uncut) => (uncut, top - i64::from(self.tty.cut)),
            None => (frame, top),
        };
        for (index, row) in drawn.rows.iter().enumerate() {
            let soft = drawn.soft_wraps.get(index).copied().unwrap_or(false);
            held.rows.insert(first + i64::try_from(index).unwrap_or(0), (row.clone(), soft));
        }
        if top == held.top {
            return;
        }
        let Some((anchor, focus)) = self.select.ends() else {
            return;
        };
        let anchor = *held.anchor.get_or_insert((held.top + i64::from(anchor.row), anchor.col));
        let focus = (!self.select.is_dragging())
            .then(|| *held.focus.get_or_insert((held.top + i64::from(focus.row), focus.col)));
        held.top = top;
        let last = i64::from(frame.height.saturating_sub(1));
        let on_screen = |(row, col): (i64, u16)| {
            let at = row - top;
            if at < 0 {
                CellPos { row: 0, col: 0 }
            } else if at > last {
                CellPos { row: frame.height.saturating_sub(1), col: frame.cols.saturating_sub(1) }
            } else {
                CellPos { row: u16::try_from(at).unwrap_or(0), col }
            }
        };
        match focus {
            None => self.select.move_anchor(on_screen(anchor)),
            Some(focus) => {
                let (start, end) = if anchor <= focus { (anchor, focus) } else { (focus, anchor) };
                if end.0 < top || start.0 > top + last {
                    self.select.hide();
                } else {
                    self.select.move_anchor(on_screen(start));
                    self.select.move_focus(on_screen(end));
                    self.select.hold();
                }
                let soft = |row: i64| held.rows.get(&row).is_some_and(|(_, soft)| *soft);
                let (mut first, mut last_row) = (start.0, end.0);
                while soft(first - 1) {
                    first -= 1;
                }
                while soft(last_row) {
                    last_row += 1;
                }
                held.rows.retain(|row, _| (first - 1..=last_row + 1).contains(row));
            }
        }
        self.prev_frame.clear();
    }

    pub(super) fn held_copy_text(&self) -> Option<String> {
        let held = self.tty.held.as_ref()?;
        let anchor = held.anchor?;
        let (_, focus) = self.select.ends()?;
        let focus = match held.focus {
            Some(focus) => focus,
            None => (self.window_top()? + i64::from(focus.row), focus.col),
        };
        let (start, end) = if anchor <= focus { (anchor, focus) } else { (focus, anchor) };
        let span = u16::try_from(end.0 - start.0).ok()?;
        let mut rows = Vec::with_capacity(usize::from(span) + 1);
        let mut soft = Vec::with_capacity(usize::from(span) + 1);
        for row in start.0..=end.0 {
            let (text, wraps) = held.rows.get(&row).cloned().unwrap_or_default();
            rows.push(text);
            soft.push(wraps);
        }
        let sel = (CellPos { row: 0, col: start.1 }, CellPos { row: span, col: end.1 });
        super::super::selection::selection_text_mapped(&rows, &soft, &[], &[], &[], Some(sel))
    }

    pub(super) fn edge_scroll(&mut self, kind: lib_terminal_io::event::MouseEventKind, row: u16, col: u16) {
        use lib_terminal_io::event::{MouseButton, MouseEventKind};
        let Some(height) = self.native_frame.as_ref().map(|frame| frame.height) else {
            return;
        };
        if !matches!(kind, MouseEventKind::Drag(MouseButton::Left)) || height == 0 {
            self.tty.autoscroll = None;
            return;
        }
        let bottom = height - 1;
        let up = if row == 0 {
            true
        } else if row >= bottom {
            if row > bottom {
                let rows = (i32::from(row - bottom) * 3).clamp(3, 15);
                self.autoscroll_step(false, col, rows);
            }
            false
        } else {
            self.tty.autoscroll = None;
            return;
        };
        let next = Instant::now() + AUTOSCROLL_TICK;
        match self.tty.autoscroll.as_mut() {
            Some(held) if held.up == up => held.col = col,
            _ => self.tty.autoscroll = Some(Autoscroll { up, col, next }),
        }
    }

    fn autoscroll_step(&mut self, up: bool, col: u16, rows: i32) {
        let Some(frame) = self.native_frame.as_ref() else {
            return;
        };
        let scroll = frame.scroll;
        let (edge, room) = if up {
            (0, scroll.history.saturating_sub(scroll.offset))
        } else {
            (frame.height.saturating_sub(1), scroll.offset)
        };
        if room == 0 {
            self.tty.autoscroll = None;
            return;
        }
        let rows = rows.min(i32::try_from(room).unwrap_or(i32::MAX));
        if self.scroll_native(if up { rows } else { -rows }) {
            self.select.drag(edge, col);
        }
    }

    pub(super) fn autoscroll_tick(&mut self, now: Instant) -> Option<Instant> {
        let auto = self.tty.autoscroll?;
        if !self.select.is_dragging() {
            self.tty.autoscroll = None;
            return None;
        }
        if now >= auto.next {
            self.autoscroll_step(auto.up, auto.col, 1);
            if let Some(held) = self.tty.autoscroll.as_mut() {
                held.next = now + AUTOSCROLL_TICK;
            }
        }
        self.tty.autoscroll.map(|auto| auto.next)
    }

    pub(super) fn spend_the_release(&mut self, button: lib_terminal_io::event::MouseButton) {
        self.spent = Some(button);
    }

    pub(super) fn tty_key(&self) -> Option<crate::sidebar::SessionId> {
        self.bound.as_ref().map(|bound| bound.session.clone())
    }

    pub(super) fn split_terminal(&mut self, axis: SplitAxis) {
        self.dirty = true;
        if self.terminal_split.is_some() {
            self.transcript.show_status("A terminal split is already pending");
            return;
        }
        let Some(session) = self.tty_key().filter(|_| self.native.is_some())
            .or_else(|| self.active_session().filter(|_| !self.client.is_unattached())) else {
            self.transcript.show_status("Open a terminal before splitting it");
            return;
        };
        let (cols, rows) = self.native_size();
        match self.terminals.split_terminal(&session, axis, cols, rows) {
            Ok(reply) => {
                self.terminal_split = Some(TerminalSplit {
                    workspace: self.workspace_sources.current_key(),
                    #[cfg(feature = "work-model")]
                    work: self.work_body.is_some(),
                    reply,
                });
                self.transcript.show_status("Splitting terminal…");
            }
            Err(reason) => self.transcript.show_status(&bound_controller::reason_words(&reason)),
        }
    }

    pub(super) fn poll_terminal_split(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(split) = self.terminal_split.as_ref() else { return; };
        let result = match split.reply.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The source stopped before confirming the terminal split".into()),
        };
        let split = self.terminal_split.take().expect("pending terminal split");
        self.dirty = true;
        let same_workspace = split.workspace == self.workspace_sources.current_key();
        #[cfg(feature = "work-model")]
        if split.work && same_workspace && self.work_model_live_active() {
            match result {
                Ok(session) => self.work_model_choose_split(session),
                Err(reason) => self.work_model_notice(bound_controller::reason_words(&reason)),
            }
            return;
        }
        match result {
            Ok(session) if same_workspace && self.terminals.owns(&session) => self.bind(session),
            Ok(session) => self.transcript.show_status(&format!("Terminal split · {}", session.selector())),
            Err(reason) => self.transcript.show_status(&bound_controller::reason_words(&reason)),
        }
    }

    pub(super) fn right_clicks_to_program(&self) -> bool {
        self.host_right_clicks().unwrap_or_else(|| self.right_clicks.contains(&self.tty_key()))
    }

    fn host_right_clicks(&self) -> Option<bool> {
        if !self.source.sets_right_clicks() {
            return None;
        }
        let row = self.bound_row()?;
        self.sidebar.as_ref()?.tree().session(&row)?.right_clicks
    }

    fn host_keeps_right_clicks(&self, row: &crate::sidebar::SessionId) -> bool {
        self.source.sets_right_clicks() && self.sidebar.as_ref().is_some_and(|panel| panel.tree().session(row).is_some())
    }

    fn ask_host_right_clicks(&mut self, session: crate::sidebar::SessionId, to_program: bool) {
        if self.submit_sidebar_edit(&crate::sidebar::Edit::SetRightClicks { session, value: to_program }, false) {
            self.tty.right_clicks_asked = self.source_actions.back().map(|asked| (asked.token, to_program));
        }
    }

    pub(super) fn right_clicks_accepted(&mut self, token: crate::sidebar::PendingToken) {
        if let Some((asked, to_program)) = self.tty.right_clicks_asked {
            if asked == token {
                self.tty.right_clicks_asked = None;
                self.say_right_clicks(to_program);
            }
        }
    }

    fn say_right_clicks(&mut self, to_program: bool) {
        let words = if to_program {
            right_clicks_to_program_words(self.passthrough)
        } else {
            "Right-clicks open the menu".to_owned()
        };
        self.transcript.show_status(&words);
    }

    pub(super) fn open_terminal_menu(&mut self, at: Option<(u16, u16)>) {
        let mut items = Vec::new();
        let mut selected = None;
        let mut section = None;
        self.tty.menu_serial = self.tty.menu_serial.wrapping_add(1);
        self.tty.menu_path = None;
        self.tty.path_wait = None;
        let on_chat = at.filter(|_| self.native.is_none());
        let turn = self.hold_turn(on_chat);
        if self.native.is_some() {
            let held = self.held_sections();
            selected = match held {
                Some(held) => self.sections_text(held),
                None => self.selection_copy_text(),
            };
            if let Some(text) = &selected {
                items.push(menu_row("Send selection to prompt", "/sidebar tty-send-selection"));
                items.push(menu_row("Copy", "/sidebar tty-copy"));
                items.push(menu_row("Copy as one line", "/sidebar tty-copy-line"));
                items.push(menu_row("Copy as one line, no space", "/sidebar tty-copy-tight"));
                let path_at = items.len();
                if let Some(row) = self.menu_path_row(text, path_at) {
                    items.push(row);
                }
                if let Some(held) = held {
                    items.push(menu_row("Send sections to prompt", "/sidebar tty-sections-send"));
                    items.push(menu_row("Send sections with origin", "/sidebar tty-sections-origin"));
                    if held.start > 0 {
                        items.push(menu_row("Add the section above", "/sidebar tty-section-above"));
                    }
                    if self.native_frame.as_ref().is_some_and(|frame| held.end + 1 < frame.rows.len()) {
                        items.push(menu_row("Add the section below", "/sidebar tty-section-below"));
                    }
                }
            } else if let (Some((row, _)), Some(frame)) = (at, self.native_frame.as_ref()) {
                let row = usize::from(row);
                let rows = super::selection::section_rows(&frame.rows, &frame.soft_wraps, row);
                let text = super::selection::section_text(&frame.rows, &frame.soft_wraps, row);
                if let (Some((start, end)), Some(text)) = (rows, text) {
                    items.push(menu_row("Send section with origin", "/sidebar tty-send-origin"));
                    items.push(menu_row("Send section to prompt", "/sidebar tty-send-section"));
                    items.push(menu_row("Save section as MD", "/sidebar tty-save-section"));
                    items.push(menu_row("Save section as MD and open", "/sidebar tty-save-section-open"));
                    items.push(menu_row("Save section as MD to…", "/sidebar tty-save-section-to"));
                    items.push(menu_row("Select section", "/sidebar tty-select-section"));
                    section = Some(MenuSection { text, start, end });
                }
            }
            items.push(menu_row("Copy all output", "/sidebar tty-copy-all"));
            items.push(menu_row("Save all output as MD", "/sidebar tty-save-all"));
            items.push(menu_row("Recover display", "/sidebar tty-recover"));
            items.push(menu_row("Split right", "/sidebar tty-split-right"));
            items.push(menu_row("Split down", "/sidebar tty-split-down"));
            match self.native.as_ref().and_then(|native| native.control()) {
                Some(RemoteControl::Viewing) => items.push(menu_row(TAKE_CONTROL, "/sidebar tty-take-control")),
                Some(RemoteControl::HeldElsewhere) => items.push(menu_row(TAKE_OVER, "/sidebar tty-take-over")),
                Some(RemoteControl::Controlling) => items.push(menu_row(RELEASE_CONTROL, "/sidebar tty-release-control")),
                Some(RemoteControl::Pending | RemoteControl::Unavailable(_)) | None => {}
            }
            if self.view_button().is_some_and(|button| button.enabled && button.label == compose::BUTTON_CHAT) {
                items.push(menu_row(canonical_save::SAVE_CONVERSATION, "/sidebar save-conversation"));
                items.push(menu_row("Switch to Chat", "/sidebar tty-chat"));
            }
        } else {
            if self.view_button().is_some_and(|button| button.enabled && button.label == compose::BUTTON_TTY) {
                items.push(menu_row("Switch to TTY", "/sidebar tty-open"));
            }
            if self.bound_row().is_some_and(|row| !crate::sidebar::model::is_terminal(&row.provider)) {
                items.push(menu_row(canonical_save::SAVE_CONVERSATION, "/sidebar save-conversation"));
                if turn {
                    items.push(menu_row(canonical_save::SAVE_TURN, "/sidebar save-turn"));
                }
            }
        }
        let row = self.active_session();
        if let Some(session) = row.as_ref().filter(|session| self.terminals.supports_family(session)) {
            items.push(menu_row("Session family…", &format!("/sidebar session-family {}", session.selector())));
        }
        let managed = row.as_ref().is_some_and(|row| self.terminals.manages(row));
        let writes = managed && !self.source.read_only();
        if writes {
            items.push(menu_row("Rename", "/sidebar rename"));
            let named = row
                .as_ref()
                .and_then(|row| self.sidebar.as_ref()?.tree().session(row))
                .is_some_and(|session| session.named);
            if named {
                items.push(menu_row("Clear name", "/sidebar clear-name"));
            }
        }
        if row.as_ref().is_some_and(|row| self.link_to(row).is_some()) {
            items.push(menu_row("Copy link", "/sidebar copy-link"));
        }
        if self.native.is_some() {
            if self.tty.copy.is_none() {
                items.push(menu_row("Copy mode", "/sidebar tty-copy-mode"));
            }
            items.extend(self.terminal_window_rows(row.as_ref()));
            if self.terminals.lists_recent() {
                items.push(menu_row(recent_sessions::RESUME_AI_SESSION, "/sidebar resume-ai"));
            }
            items.push(if self.right_clicks_to_program() {
                menu_row("Right-clicks open this menu", "/sidebar tty-right-clicks")
            } else {
                menu_row("Send right-clicks to the program", "/sidebar tty-right-clicks")
            });
        }
        if self.native.is_none() && self.terminals.lists_recent() {
            items.push(menu_row(recent_sessions::RESUME_AI_SESSION, "/sidebar resume-ai"));
        }
        if managed {
            let effect = row.as_ref().map_or(CloseEffect::Terminate, |row| self.terminals.close_effect(row));
            items.push(menu_row(effect.label(), "/sidebar close"));
        }
        if items.is_empty() {
            return;
        }
        self.tty.menu_text = selected;
        self.tty.menu_section = section;
        self.tty.menu_of = Some(self.tty.observer);
        self.overlay = Some(Overlay::menu(TTY_MENU_TITLE, items));
        self.menu_object = Some(MenuObject::Terminal { key: self.tty_key(), row });
        self.sides.focus(None);
        self.dirty = true;
    }

    pub(super) fn terminal_name(&self, row: Option<&crate::sidebar::SessionId>) -> String {
        row.and_then(|row| self.sidebar.as_ref()?.session_title(row))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "Terminal".to_owned())
    }

    fn named_paths(&self, text: &str) -> Vec<String> {
        let rebuilt = self
            .selection_grid()
            .map(|(rows, selected)| lib_terminal_path::resolve_from_grid(&rows, selected))
            .filter(|path| !path.trim().is_empty());
        let own = text.trim();
        let mut named: Vec<String> = rebuilt.iter().cloned().collect();
        if !own.is_empty() && !own.contains('\n') && !rebuilt.as_deref().is_some_and(|path| own.contains(path)) {
            named.push(own.to_owned());
        }
        named
    }

    fn selection_grid(&self) -> Option<(Vec<lib_terminal_path::GridRow>, usize)> {
        self.select.ends()?;
        if let Some(held) = self.tty.held.as_ref().filter(|held| held.anchor.is_some()) {
            let (anchor, _) = held.anchor?;
            let (_, focus) = self.select.ends()?;
            let focus = match held.focus {
                Some((row, _)) => row,
                None => self.window_top()? + i64::from(focus.row),
            };
            return Some(path_grid(|row| held.rows.get(&row).cloned(), anchor.min(focus), anchor.max(focus)));
        }
        let (from, to) = self.select.bounds()?;
        let (frame, cut) = self.uncut_frame()?;
        let line = |row: i64| {
            let at = usize::try_from(row + cut).ok()?;
            Some((frame.rows.get(at)?.clone(), frame.soft_wraps.get(at).copied().unwrap_or(false)))
        };
        Some(path_grid(line, i64::from(from.row), i64::from(to.row)))
    }

    fn menu_path_row(&mut self, text: &str, at: usize) -> Option<Item> {
        if self.bound.is_some() && !self.terminals.local_files() { return None; }
        let named = self.named_paths(text);
        let settled = settle_path(&named, None);
        let relative = named.iter().any(|path| matches!(placed(path), Some(Placed::Relative(_))));
        if matches!(settled, Some(MenuPath::Open(_))) || !relative {
            self.tty.menu_path = settled;
            return self.tty.menu_path.as_ref().map(MenuPath::row);
        }
        let menu = self.tty.menu_serial;
        if self.tty.cwd_read.is_none() {
            if !self.native.as_ref().is_some_and(|native| native.begin_cwd().is_ok()) {
                self.tty.menu_path = settled;
                return self.tty.menu_path.as_ref().map(MenuPath::row);
            }
            self.tty.cwd_read = Some(menu);
        }
        self.tty.path_wait = Some(PathWait { menu, named, at });
        None
    }

    fn path_menu_open(&self, menu: u64) -> bool {
        self.tty.menu_serial == menu
            && self.overlay.as_ref().is_some_and(|overlay| overlay.kind == Kind::Menu && overlay.title == TTY_MENU_TITLE)
    }

    pub(super) fn poll_cwd(&mut self) {
        let Some(asked) = self.tty.cwd_read else {
            return;
        };
        let Some(answer) = self.native.as_ref().and_then(|native| native.poll_cwd()) else {
            return;
        };
        self.tty.cwd_read = None;
        self.dirty = true;
        let Some(wait) = self.tty.path_wait.take().filter(|wait| self.path_menu_open(wait.menu)) else {
            return;
        };
        if wait.menu != asked {
            if self.native.as_ref().is_some_and(|native| native.begin_cwd().is_ok()) {
                self.tty.cwd_read = Some(wait.menu);
                self.tty.path_wait = Some(wait);
            } else {
                self.put_path_row(wait.at, settle_path(&wait.named, None));
            }
            return;
        }
        let answer = answer.and_then(|dir| {
            if dir.is_absolute() {
                Ok(dir)
            } else {
                Err(format!("the host named a directory that is not absolute: {}", dir.display()))
            }
        });
        match answer {
            Ok(dir) => self.put_path_row(wait.at, settle_path(&wait.named, Some(dir.as_path()))),
            Err(reason) => {
                self.put_path_row(wait.at, settle_path(&wait.named, None));
                self.transcript.show_status(&no_directory_words(&bound_controller::reason_words(&reason)));
            }
        }
    }

    fn put_path_row(&mut self, at: usize, settled: Option<MenuPath>) {
        let Some(path) = settled else {
            return;
        };
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.insert_item(at, path.row());
        }
        self.tty.menu_path = Some(path);
    }

    pub(super) fn tty_owes_a_reply(&self) -> bool {
        self.tty.cwd_read.is_some()
    }

    fn held_sections(&self) -> Option<HeldSections> {
        let held = self.tty.sections?;
        let frame = self.native_frame.as_ref()?;
        let (from, to) = self.select.bounds()?;
        let exact = from.col == 0
            && to.col == u16::MAX - 1
            && usize::from(from.row) == held.start
            && usize::from(to.row) == held.end
            && held.end < frame.rows.len();
        (exact && self.window_top() == Some(held.top)).then_some(held)
    }

    fn sections_text(&self, held: HeldSections) -> Option<String> {
        let frame = self.native_frame.as_ref()?;
        super::selection::span_text(&frame.rows, &frame.soft_wraps, held.start, held.end)
    }

    fn select_sections(&mut self, start: usize, end: usize) {
        let row = |at: usize| u16::try_from(at).unwrap_or(u16::MAX);
        let from = super::selection::CellPos { row: row(start), col: 0 };
        let to = super::selection::CellPos { row: row(end), col: u16::MAX - 1 };
        self.select.select_span(from, to);
        self.hold_rows();
        self.tty.sections = self.window_top().map(|top| HeldSections { start, end, top });
        self.prev_frame.clear();
        self.open_terminal_menu(None);
    }

    fn send_to_prompt(&mut self, text: &str) -> bool {
        let Some(frame) = &self.native_frame else {
            self.transcript.show_warning(GONE_TERMINAL);
            return false;
        };
        if !frame.modes.bracketed_paste() && text.contains('\n') {
            self.transcript.show_warning(NO_PASTED_BLOCK);
            return false;
        }
        let bytes = crate::native_surface::encode_paste(text, frame.modes);
        if self.native.as_ref().and_then(|native| native.control()).is_some() {
            if self.native_input(bytes) {
                self.transcript.show_status("Queued for the remote prompt · Selection kept");
            }
            return false;
        }
        if !self.native_typed(bytes) {
            return false;
        }
        self.select.clear();
        self.tty.sections = None;
        self.prev_frame.clear();
        self.transcript.show_status("In the terminal's prompt · Enter sends it");
        true
    }

    fn save_section_to(&mut self, verb: &str, text: &str, row: Option<crate::sidebar::SessionId>) {
        if self.tty.menu_section.is_none() {
            self.transcript.show_status("No section here");
            return;
        }
        let name = self.terminal_name(row.as_ref());
        let object = MenuObject::Terminal { key: self.tty_key(), row };
        let folder = canonical_save::export_folder();
        if text.is_empty() {
            let Some(folder) = folder else {
                self.transcript.show_warning("Section not saved: no home to save it in");
                return;
            };
            let start = canonical_save::default_path(&folder, &canonical_save::stamp(&chrono::Local::now()), &name);
            let hint = canonical_save::TO_HINT;
            self.ask_name("Save section as MD to", "tty-save-section-to", &start.to_string_lossy(), hint, object);
            return;
        }
        let replace = verb == "tty-save-section-over";
        let Some(path) = self.save_path(text, folder.as_deref()) else {
            return;
        };
        if !replace && path.exists() {
            self.ask_to_replace(&path, "tty-save-section-over", object);
            return;
        }
        let Some(section) = self.tty.menu_section.take() else {
            return;
        };
        let now = chrono::Local::now();
        let content = canonical_save::text_document(&section.text, &name, Some(canonical_save::SECTION), &now);
        match canonical_save::write_at(&path, &content, replace) {
            Ok(()) => self.transcript.show_status(&format!("Saved to {}", path.display())),
            Err(error) => self.transcript.show_warning(&format!("Section not saved: {error}")),
        }
    }

    fn close_terminal_menu(&mut self) {
        let open = self
            .overlay
            .as_ref()
            .is_some_and(|overlay| overlay.kind == Kind::Menu && overlay.title == TTY_MENU_TITLE);
        if !open {
            return;
        }
        self.overlay = None;
        self.tty.menu_text = None;
        self.tty.menu_section = None;
        self.tty.path_wait = None;
        if let Err(error) = self.overlay_closed() {
            self.transcript.show_warning(&error);
        }
        self.dirty = true;
    }

    pub(super) fn tty_verb(&mut self, verb: &str, text: &str, object: Option<&MenuObject>) -> bool {
        if !verb.starts_with("tty-") {
            return false;
        }
        let needs_tty = matches!(
            verb,
            "tty-copy-mode"
                | "tty-copy-all"
                | "tty-save-all"
                | "tty-chat"
                | "tty-send-selection"
                | "tty-send-section"
                | "tty-send-origin"
                | "tty-select-section"
                | "tty-recover"
                | "tty-split-right"
                | "tty-split-down"
                | "tty-take-control"
                | "tty-take-over"
                | "tty-release-control"
                | "tty-sections-send"
                | "tty-sections-origin"
                | "tty-section-above"
                | "tty-section-below"
        );
        let gone = match object {
            Some(MenuObject::Terminal { key, .. }) => *key != self.tty_key()
                || (needs_tty && (self.native.is_none() || self.tty.menu_of != Some(self.tty.observer))),
            _ => false,
        };
        if gone {
            self.tty.menu_text = None;
            self.tty.menu_section = None;
            self.tty.menu_path = None;
            self.transcript.show_warning(GONE_TERMINAL);
            self.dirty = true;
            return true;
        }
        let row = match object {
            Some(MenuObject::Terminal { row, .. }) => row.clone(),
            _ => self.bound_row(),
        };
        match verb {
            "tty-send-selection" => {
                match self.tty.menu_text.take() {
                    Some(text) => {
                        if !self.send_to_prompt(&text) {
                            self.tty.menu_text = Some(text);
                        }
                    }
                    None => self.transcript.show_status("Nothing selected"),
                }
                self.dirty = true;
                true
            }
            "tty-send-section" | "tty-send-origin" => {
                match self.tty.menu_section.take() {
                    Some(section) => {
                        let text = if verb == "tty-send-section" {
                            format!("{}\n---\n", section.text)
                        } else {
                            let name = self.terminal_name(row.as_ref());
                            format!("{}\n\n---\nfrom {name}\n---\n", section.text)
                        };
                        if !self.send_to_prompt(&text) {
                            self.tty.menu_section = Some(section);
                        }
                    }
                    None => self.transcript.show_status("No section here"),
                }
                self.dirty = true;
                true
            }
            "tty-save-section" | "tty-save-section-open" => {
                match self.tty.menu_section.take() {
                    Some(section) => {
                        let name = self.terminal_name(row.as_ref());
                        let saved = self.save_text(&section.text, &name, None, "Section");
                        if let Some(path) = saved.filter(|_| verb == "tty-save-section-open") {
                            open_url(&path.to_string_lossy());
                        }
                    }
                    None => self.transcript.show_status("No section here"),
                }
                self.dirty = true;
                true
            }
            "tty-save-section-to" | "tty-save-section-over" => {
                self.save_section_to(verb, text, row);
                self.dirty = true;
                true
            }
            "tty-select-section" => {
                match self.tty.menu_section.take() {
                    Some(section) => self.select_sections(section.start, section.end),
                    None => self.transcript.show_status("No section here"),
                }
                self.dirty = true;
                true
            }
            "tty-sections-send" | "tty-sections-origin" => {
                match self.held_sections().and_then(|held| self.sections_text(held)) {
                    Some(text) if verb == "tty-sections-send" => {
                        self.send_to_prompt(&format!("{text}\n---\n"));
                    }
                    Some(text) => {
                        let name = self.terminal_name(row.as_ref());
                        self.send_to_prompt(&format!("{text}\n\n---\nfrom {name}\n---\n"));
                    }
                    None => self.transcript.show_status(NO_SECTIONS_HELD),
                }
                self.dirty = true;
                true
            }
            "tty-section-above" | "tty-section-below" => {
                let up = verb == "tty-section-above";
                let grown = self.held_sections().map(|held| {
                    let frame = self.native_frame.as_ref()?;
                    let next = if up { held.start.checked_sub(1)? } else { Some(held.end + 1).filter(|next| *next < frame.rows.len())? };
                    let (start, end) = super::selection::section_rows(&frame.rows, &frame.soft_wraps, next)?;
                    Some((start.min(held.start), end.max(held.end)))
                });
                match grown {
                    Some(Some((start, end))) => self.select_sections(start, end),
                    Some(None) => self.transcript.show_status(if up { "No section above" } else { "No section below" }),
                    None => self.transcript.show_status(NO_SECTIONS_HELD),
                }
                self.dirty = true;
                true
            }
            "tty-path" => {
                self.tty.menu_text = None;
                if self.bound.is_some() && !self.terminals.local_files() {
                    self.tty.menu_path = None;
                    self.transcript.show_status("File access is unavailable for this view");
                    self.dirty = true;
                    return true;
                }
                match self.tty.menu_path.take() {
                    Some(MenuPath::Open(path)) => {
                        open_url(&path.to_string_lossy());
                        self.transcript.show_status(&format!("Opened {}", path.display()));
                        self.select.clear();
                        self.prev_frame.clear();
                    }
                    Some(MenuPath::Folder(folder)) => {
                        open_url(&folder.to_string_lossy());
                        self.transcript.show_status(&format!("Opened folder {}", folder.display()));
                        self.select.clear();
                        self.prev_frame.clear();
                    }
                    None => self.transcript.show_status("No file or folder by that name"),
                }
                self.dirty = true;
                true
            }
            "tty-take-control" | "tty-take-over" | "tty-release-control" => {
                self.dirty = true;
                let Some(native) = &self.native else {
                    return true;
                };
                let asked = if verb == "tty-release-control" {
                    native.release_control()
                } else {
                    native.take_control(verb == "tty-take-over")
                };
                if let Err(error) = asked {
                    self.transcript.show_status(&bound_controller::reason_words(&error));
                }
                true
            }
            "tty-recover" => {
                self.dirty = true;
                let Some(native) = &self.native else {
                    return true;
                };
                match native.recover_display() {
                    Ok(()) => {
                        self.prev_frame.clear();
                        self.transcript.show_status("Display recovered");
                    }
                    Err(error) => self.transcript.show_status(&bound_controller::reason_words(&error)),
                }
                true
            }
            "tty-split-right" | "tty-split-down" => {
                self.split_terminal(if verb == "tty-split-right" { SplitAxis::Horizontal } else { SplitAxis::Vertical });
                true
            }
            "tty-open" => {
                if let Err(error) = self.press_view_button() {
                    self.transcript.show_error(&error);
                }
                true
            }
            "tty-copy" | "tty-copy-line" | "tty-copy-tight" => {
                let Some(text) = self.tty.menu_text.take() else {
                    self.transcript.show_status("Nothing selected");
                    self.dirty = true;
                    return true;
                };
                let text = match verb {
                    "tty-copy-line" => text.split_whitespace().collect::<Vec<_>>().join(" "),
                    "tty-copy-tight" => without_breaks(&text),
                    _ => text,
                };
                if let Err(error) = copy_selection_text(&mut self.transcript, &text) {
                    self.transcript.show_error(&error);
                }
                self.select.clear();
                self.prev_frame.clear();
                self.dirty = true;
                true
            }
            "tty-copy-mode" => {
                if self.native_frame.is_some() {
                    self.open_copy_mode();
                }
                true
            }
            "tty-copy-all" => {
                self.dirty = true;
                let Some(native) = &self.native else {
                    return true;
                };
                match native.read_history() {
                    Ok(()) => {
                        self.tty.copy_all = true;
                        self.transcript.show_status("Reading the terminal's history…");
                    }
                    Err(error) => self.transcript.show_status(&error),
                }
                true
            }
            "tty-save-all" => {
                self.dirty = true;
                let name = self.terminal_name(row.as_ref());
                let Some(native) = &self.native else {
                    return true;
                };
                match native.read_history() {
                    Ok(()) => {
                        self.tty.save_all = Some(name);
                        self.transcript.show_status("Reading the terminal's history…");
                    }
                    Err(error) => self.transcript.show_status(&error),
                }
                true
            }
            "tty-chat" => {
                if let Err(error) = self.press_view_button() {
                    self.transcript.show_error(&error);
                }
                true
            }
            "tty-right-clicks" => {
                let to_program = !self.right_clicks_to_program();
                match row.filter(|row| self.host_keeps_right_clicks(row)) {
                    Some(session) => self.ask_host_right_clicks(session, to_program),
                    None => {
                        let key = self.tty_key();
                        if to_program {
                            self.right_clicks.insert(key);
                        } else {
                            self.right_clicks.remove(&key);
                        }
                        self.say_right_clicks(to_program);
                    }
                }
                self.dirty = true;
                true
            }
            _ => false,
        }
    }
    pub(super) fn tty_copy_key(&mut self, key: KeyEvent) -> Result<bool, String> {
        let selected = self.select.bounds().is_some() || self.select.is_hidden();
        match tty_copy(key, crate::settings::copy_on_select(), selected) {
            TtyCopy::Copy => {
                if let Some(text) = self.selection_copy_text() {
                    copy_selection_text(&mut self.transcript, &text)?;
                }
                self.select.clear();
                self.dirty = true;
                Ok(true)
            }
            TtyCopy::Clear => {
                self.select.clear();
                self.dirty = true;
                Ok(false)
            }
            TtyCopy::Pass => Ok(false),
        }
    }
    pub(super) fn native_key(&mut self, key: KeyEvent) {
        let Some(frame) = &self.native_frame else {
            if self.refuse_unreadable() {
                return;
            }
            self.hold_event(Event::Key(key));
            return;
        };
        if self.tty.copy.is_some() {
            return self.copy_key(key);
        }
        let (modes, keyboard_flags, height) = (frame.modes, frame.keyboard_flags, frame.height);
        if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
            && key.modifiers.is_empty()
            && crate::native_surface::page_keys_scroll(modes)
        {
            let page = i32::from(height.max(1));
            if self.scroll_native(if key.code == KeyCode::PageUp { page } else { -page }) {
                return;
            }
        }
        match crate::native_surface::encode_key(key, modes, keyboard_flags) {
            Some(bytes) => { self.native_typed(bytes); }
            None => {
                self.transcript
                    .show_status("Native key encoding unsupported; no input sent");
                self.dirty = true;
            }
        }
    }
    pub(super) fn open_copy_mode(&mut self) {
        self.dirty = true;
        if self.tty.copy.is_some() {
            return;
        }
        let cut = self.tty.cut;
        let Some(copy) = self.native_frame.as_ref().and_then(|frame| CopyMode::open(frame, cut)) else {
            let label = self.leader.label();
            self.transcript
                .show_status(&format!("{label} [ opens copy mode over a TTY, and none is on screen"));
            return;
        };
        self.tty.copy = Some(copy);
        self.select.clear();
        self.read_for_copy();
        self.transcript.show_status(COPY_MODE_KEYS);
    }
    fn read_for_copy(&mut self) {
        if let Some(native) = &self.native {
            self.tty.reading = native.read_history().is_ok();
        }
    }
    fn copy_key(&mut self, key: KeyEvent) {
        if let Some(copy) = self.tty.copy.as_mut() {
            let outcome = copy.key(key);
            self.copy_outcome(outcome);
        }
    }
    fn copy_outcome(&mut self, outcome: Outcome) {
        if let (Some(step), Some(native)) = (outcome.scroll, &self.native) {
            let moved = match step {
                Move::Live => {
                    native.scroll_to_live();
                    Ok(())
                }
                Move::By(rows) => native.scroll(rows),
            };
            match moved {
                Err(error) if error != crate::terminal_source::NO_HISTORY => self.transcript.show_status(&error),
                _ => {}
            }
        }
        if let Some(text) = outcome.copy {
            let _ = copy_selection_text(&mut self.transcript, &text);
        }
        if outcome.exit {
            self.tty.copy = None;
        }
        self.dirty = true;
    }
    pub(super) fn edit_history(&mut self) {
        self.dirty = true;
        let Some(native) = &self.native else {
            let label = self.leader.label();
            self.transcript
                .show_status(&format!("{label} e opens a TTY's history in $EDITOR, and none is on screen"));
            return;
        };
        match native.read_history() {
            Ok(()) => {
                self.tty.editor = true;
                self.transcript.show_status("Reading the terminal's history…");
            }
            Err(error) => self.transcript.show_status(&error),
        }
    }
    fn history_read(&mut self, result: Result<crate::native_surface::HistoryText, String>) {
        let copy = std::mem::take(&mut self.tty.reading);
        let editor = std::mem::take(&mut self.tty.editor);
        let all = std::mem::take(&mut self.tty.copy_all);
        let save_all = self.tty.save_all.take();
        match result {
            Ok(text) => {
                if copy {
                    if let Some(mode) = self.tty.copy.as_mut() {
                        mode.read(text.rows.as_deref().unwrap_or(&text.lines));
                        self.dirty = true;
                    }
                }
                if all {
                    if let Err(error) = copy_selection_text(&mut self.transcript, &canonical_save::written_text(&text.lines)) {
                        self.transcript.show_error(&error);
                    }
                    self.dirty = true;
                }
                if let Some(name) = save_all {
                    let lines = canonical_save::written_text(&text.lines);
                    self.save_text(&lines, &name, Some(canonical_save::FULL_SESSION), "Output");
                    self.dirty = true;
                }
                if editor {
                    self.open_history(&text.lines);
                }
            }
            Err(error) if editor || all || save_all.is_some() => {
                self.transcript
                    .show_status(&format!("The terminal's history was not read: {error}"));
                self.dirty = true;
            }
            Err(_) => {}
        }
    }
    fn open_history(&mut self, text: &str) {
        self.tty.show_cursor_style(None);
        self.device.release();
        let _ = writeln!(
            io::stdout(),
            "Opening the terminal's history in {}\nox will resume when the editor exits.",
            external_editor_command()
        );
        let _ = io::stdout().flush();
        let opened = editor::edit_in_file(text, editor::run_editor);
        if let Err(error) = self.device.reacquire() {
            self.transcript.show_error(&error);
        }
        self.prev_frame.clear();
        self.dirty = true;
        if let Err(error) = opened {
            self.transcript.show_status(&format!("History in $EDITOR: {error}"));
        }
    }
    pub(super) fn sync_cursor_style(&mut self) {
        let wanted = self.tty_cursor_style();
        self.tty.show_cursor_style(wanted);
    }
    fn tty_cursor_style(&self) -> Option<u8> {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() {
            return self.work_model_design.as_ref().filter(|_| self.overlay.is_none() && self.sides.focused().is_none())
                .and_then(|m| m.session.input_work.as_ref().filter(|id| m.session.input_ready(id))
                    .and_then(|id| m.session.works.get(id)).and_then(|work| work.native.frame()).and_then(|frame| frame.cursor_style));
        }
        self.native_frame
            .as_ref()
            .filter(|_| self.overlay.is_none() && self.sides.focused().is_none() && self.tty.copy.is_none())
            .and_then(|frame| frame.cursor_style)
    }
}

