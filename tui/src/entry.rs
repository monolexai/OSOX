use crate::live::LiveRoot;
use crate::selector::Item;
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RootState {
    Attached,
    Working,
    Waiting,
    Stale,
}

impl RootState {
    fn wide(self) -> &'static str {
        match self {
            Self::Attached => "attached",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Stale => "stale",
        }
    }

    pub(crate) fn narrow(self) -> &'static str {
        match self {
            Self::Attached => "●",
            Self::Working => "◐",
            Self::Waiting => "◑",
            Self::Stale => "!",
        }
    }
}

pub(crate) const FREE_NARROW: &str = "○";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RootRow {
    pub(crate) name: String,
    pub(crate) cwd: String,
    pub(crate) host: String,
    pub(crate) state: Option<RootState>,
    pub(crate) msgs: u32,
    pub(crate) socket: PathBuf,
}

const MARK_CELLS: usize = 2;
const NAME_MAX: usize = 16;
const NAME_MIN: usize = 6;
const HOST_WIDE: usize = 20;
const HOST_MEDIUM: usize = 11;
const HOST_NARROW: usize = 5;
const HOST_TIGHT: usize = 8;
const STATE_WIDE: usize = 10;
const STATE_NARROW: usize = 2;
const COUNT_WIDE: usize = 9;
const COUNT_NARROW: usize = 4;
const CWD_MIN: usize = 12;

const WIDE_AT: usize = 63;
const MEDIUM_AT: usize = 40;
const NARROW_AT: usize = 30;
const TIGHT_AT: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rung {
    host: usize,
    state: usize,
    count: usize,
    narrow: bool,
    cwd: bool,
}

impl Rung {
    fn for_width(width: usize) -> Self {
        if width >= WIDE_AT {
            Self { host: HOST_WIDE, state: STATE_WIDE, count: COUNT_WIDE, narrow: false, cwd: true }
        } else if width >= MEDIUM_AT {
            Self { host: HOST_MEDIUM, state: STATE_WIDE, count: COUNT_WIDE, narrow: false, cwd: false }
        } else if width >= NARROW_AT {
            Self { host: HOST_NARROW, state: STATE_NARROW, count: COUNT_NARROW, narrow: true, cwd: false }
        } else if width >= TIGHT_AT {
            Self { host: HOST_TIGHT, state: STATE_NARROW, count: 0, narrow: true, cwd: false }
        } else {
            Self { host: 0, state: 0, count: 0, narrow: true, cwd: false }
        }
    }

    fn fixed(self) -> usize {
        self.host + self.state + self.count
    }
}

fn field(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let text = crate::paint::truncate_cells(text, width.saturating_sub(1));
    let pad = width.saturating_sub(crate::paint::cells(&text));
    format!("{text}{}", " ".repeat(pad))
}

impl RootRow {
    pub(crate) fn of(root: &LiveRoot) -> Self {
        Self {
            name: crate::sidebar::panel::root_name(&root.cwd).to_owned(),
            cwd: root.cwd.clone(),
            host: crate::live::host_name(root),
            state: if root.legacy {
                Some(RootState::Stale)
            } else if root.attached {
                Some(RootState::Attached)
            } else {
                None
            },
            msgs: 0,
            socket: root.socket.clone(),
        }
    }

    pub(crate) fn with_preview(mut self, item: &Item) -> Self {
        self.msgs = item.messages;
        if self.state.is_none() {
            self.state = match item.status.as_str() {
                "attached" => Some(RootState::Attached),
                "working" => Some(RootState::Working),
                "waiting" => Some(RootState::Waiting),
                _ => None,
            };
        }
        self
    }

    pub(crate) fn cells(&self, mark: &str, width: usize) -> String {
        let rung = Rung::for_width(width);
        let avail = width.saturating_sub(MARK_CELLS);
        let name_room = avail.saturating_sub(rung.fixed());
        let name_width = if rung.cwd {
            NAME_MAX.min(name_room.saturating_sub(CWD_MIN))
        } else {
            NAME_MAX.min(name_room)
        }
        .max(NAME_MIN.min(name_room));
        let mut row = String::new();
        row.push_str(&field(mark, MARK_CELLS));
        row.push_str(&field(&self.name, name_width));
        row.push_str(&field(&self.host, rung.host));
        row.push_str(&field(self.state_text(rung.narrow), rung.state));
        row.push_str(&field(&self.count_text(rung.narrow), rung.count));
        if rung.cwd {
            let left = avail.saturating_sub(rung.fixed() + name_width);
            row.push_str(&crate::paint::truncate_cells(&self.cwd, left));
        }
        crate::paint::truncate_cells(row.trim_end(), width)
    }

    fn state_text(&self, narrow: bool) -> &'static str {
        match self.state {
            Some(state) if narrow => state.narrow(),
            Some(state) => state.wide(),
            None if narrow => FREE_NARROW,
            None => "",
        }
    }

    fn count_text(&self, narrow: bool) -> String {
        if self.msgs == 0 {
            return String::new();
        }
        if narrow {
            self.msgs.to_string()
        } else {
            format!("{} msgs", self.msgs)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RootKey {
    Up,
    Down,
    Take,
    Watch,
    Stop,
    New,
    Menu,
    Fold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SidebarKey {
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Outdent,
    Indent,
    MoveUp,
    MoveDown,
    Open,
    Select,
    Search,
    Type(char),
    Erase,
    Cancel,
    Watch,
    Stop,
    New,
    NewHere,
    Menu,
    Fold,
    Retry,
    Group,
    View,
}

pub(crate) fn sidebar_key(key: KeyEvent) -> Option<SidebarKey> {
    let key = crate::term::leader::chord_event(key);
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    match key.code {
        KeyCode::Left if shift => Some(SidebarKey::Outdent),
        KeyCode::Right if shift => Some(SidebarKey::Indent),
        KeyCode::Up if shift => Some(SidebarKey::MoveUp),
        KeyCode::Down if shift => Some(SidebarKey::MoveDown),
        KeyCode::Up => Some(SidebarKey::Up),
        KeyCode::Char('p') if ctrl => Some(SidebarKey::Up),
        KeyCode::Down => Some(SidebarKey::Down),
        KeyCode::Char('n') if ctrl => Some(SidebarKey::Down),
        KeyCode::Home => Some(SidebarKey::Home),
        KeyCode::End => Some(SidebarKey::End),
        KeyCode::PageUp => Some(SidebarKey::PageUp),
        KeyCode::PageDown => Some(SidebarKey::PageDown),
        KeyCode::Left => Some(SidebarKey::Left),
        KeyCode::Right => Some(SidebarKey::Right),
        KeyCode::Enter => Some(SidebarKey::Open),
        KeyCode::Char(' ') if !ctrl => Some(SidebarKey::Select),
        KeyCode::Char('/') if !ctrl => Some(SidebarKey::Search),
        KeyCode::Char('w') if !ctrl => Some(SidebarKey::Watch),
        KeyCode::Char('x') if !ctrl => Some(SidebarKey::Stop),
        KeyCode::Char('N') if !ctrl => Some(SidebarKey::NewHere),
        KeyCode::Char('n') if !ctrl && shift => Some(SidebarKey::NewHere),
        KeyCode::Char('n') if !ctrl => Some(SidebarKey::New),
        KeyCode::Char('m') if !ctrl => Some(SidebarKey::Menu),
        KeyCode::Char('r') if !ctrl => Some(SidebarKey::Retry),
        KeyCode::Char('g') if ctrl => Some(SidebarKey::Group),
        KeyCode::Char('v') if !ctrl => Some(SidebarKey::View),
        KeyCode::Char('b' | '«') if !ctrl => Some(SidebarKey::Fold),
        _ => None,
    }
}

pub(crate) fn sidebar_key_in_query(key: KeyEvent) -> Option<SidebarKey> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char(ch) if !ctrl => Some(SidebarKey::Type(ch)),
        KeyCode::Backspace if !ctrl => Some(SidebarKey::Erase),
        KeyCode::Esc => Some(SidebarKey::Cancel),
        _ => sidebar_key(key),
    }
}

pub(crate) fn panel_owns(key: KeyEvent) -> bool {
    sidebar_key(key).is_some()
}

pub(crate) fn panel_owns_with_query(key: KeyEvent, query: bool) -> bool {
    if query {
        return sidebar_key_in_query(key).is_some();
    }
    panel_owns(key)
}

pub(crate) fn root_key(key: KeyEvent) -> Option<RootKey> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Up => Some(RootKey::Up),
        KeyCode::Char('p') if ctrl => Some(RootKey::Up),
        KeyCode::Down => Some(RootKey::Down),
        KeyCode::Char('n') if ctrl => Some(RootKey::Down),
        KeyCode::Enter => Some(RootKey::Take),
        KeyCode::Char('w') if !ctrl => Some(RootKey::Watch),
        KeyCode::Char('x') if !ctrl => Some(RootKey::Stop),
        KeyCode::Char('n') if !ctrl => Some(RootKey::New),
        KeyCode::Char('m') if !ctrl => Some(RootKey::Menu),
        KeyCode::Char('b' | '«') if !ctrl => Some(RootKey::Fold),
        _ => None,
    }
}

