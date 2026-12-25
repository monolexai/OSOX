use lib_atomic_renderer::{content, DiffHint, GridUpdate, XtermCell};
use lib_tui_render::ansi::{AnsiCell, AnsiCursorIntent, AnsiDesiredSurface, AnsiRow};
use lib_tui_render::{render_line_cells, RenderState, TerminalMode};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scroll {
    pub offset: u32,
    pub history: u32,
}

#[derive(Clone, Debug)]
pub struct SurfaceFrame {
    pub rows: Vec<String>,
    pub cursor: Option<(u16, u16)>,
    pub modes: TerminalMode,
    pub cols: u16,
    pub height: u16,
    pub generation: u64,
    pub resize_revision: u64,
    pub scroll: Scroll,
    pub cursor_style: Option<u8>,
    pub keyboard_flags: u8,
    pub bells: u16,
    pub soft_wraps: Vec<bool>,
}

pub(crate) fn write_bells<W: std::io::Write>(writer: &mut W, count: u16) -> std::io::Result<()> {
    const CHUNK: [u8; 64] = [0x07; 64];
    let mut left = usize::from(count);
    while left > 0 {
        let now = left.min(CHUNK.len());
        writer.write_all(&CHUNK[..now])?;
        left -= now;
    }
    writer.flush()
}

#[derive(Debug, Default)]
pub struct SurfaceRows {
    cols: u16,
    colors_off: bool,
    rows: Vec<(lib_tui_render::ansi::AnsiRow, String)>,
}

impl SurfaceFrame {
    #[must_use]
    pub fn from_render_state(
        rendered: &RenderState,
        cols: u16,
        rows: u16,
        generation: u64,
        resize_revision: u64,
    ) -> Self {
        Self::make(rendered, cols, rows, generation, resize_revision, None)
    }

    #[must_use]
    pub fn from_render_state_kept(
        rendered: &RenderState,
        cols: u16,
        rows: u16,
        generation: u64,
        resize_revision: u64,
        kept: &mut SurfaceRows,
    ) -> Self {
        Self::make(rendered, cols, rows, generation, resize_revision, Some(kept))
    }

    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn apply_update_kept(
        rendered: &mut RenderState,
        update: &GridUpdate,
        origin: u32,
        cols: u16,
        rows: u16,
        generation: u64,
        resize_revision: u64,
        kept: &mut SurfaceRows,
    ) -> Self {
        rendered.apply_update(update);
        rendered.ydisp = origin;
        if !matches!(&update.diff_hint, DiffHint::Full) {
            return Self::from_render_state_kept(rendered, cols, rows, generation, resize_revision, kept);
        }
        let colors_off = lib_terminal_io::style::Colored::ansi_color_disabled_memoized();
        if (kept.cols, kept.colors_off) != (cols, colors_off) {
            kept.rows.clear();
            kept.cols = cols;
            kept.colors_off = colors_off;
        }
        let mut by_index = std::collections::HashMap::with_capacity(update.lines.len().min(usize::from(rows)));
        if rows != 0 {
            for line in &update.lines {
                if line.index.wrapping_sub(origin) < u32::from(rows) {
                    by_index.insert(line.index, line.cells.as_slice());
                }
            }
        }
        let mut lines = Vec::with_capacity(usize::from(rows));
        let mut canonical_rows = Vec::new();
        for place in 0..rows {
            let raw = by_index.get(&(origin + u32::from(place))).copied().unwrap_or(&[]);
            if let Some((_, line)) = kept.rows.get(usize::from(place))
                .filter(|(row, _)| canonical_row_matches(raw, row, cols)) {
                lines.push(line.clone());
                continue;
            }
            canonical_rows.push(AnsiRow {
                cells: raw.iter().cloned().map(|cell| AnsiCell { cell, hyperlink: None }).collect(),
            });
            canonical_rows = AnsiDesiredSurface::new(cols, 1, canonical_rows, AnsiCursorIntent::default()).rows;
            let row = canonical_rows.pop().expect("one requested surface row");
            let cells: Vec<_> = row.cells.iter().map(|cell| cell.cell.clone()).collect();
            let mut bytes = Vec::new();
            render_line_cells(&mut bytes, &cells, cols);
            let line = sgr_only(&String::from_utf8_lossy(&bytes));
            match kept.rows.get_mut(usize::from(place)) {
                Some(slot) => *slot = (row, line.clone()),
                None => kept.rows.push((row, line.clone())),
            }
            lines.push(line);
        }
        kept.rows.truncate(usize::from(rows));
        let cursor = (rendered.cursor_visible && rendered.cursor_x < cols && rendered.cursor_y < rows)
            .then_some((rendered.cursor_x, rendered.cursor_y));
        Self {
            rows: lines, cursor, modes: rendered.terminal_mode(), cols, height: rows,
            generation, resize_revision, scroll: Scroll::default(), cursor_style: None,
            keyboard_flags: 0, bells: 0, soft_wraps: Vec::new(),
        }
    }

    fn make(
        rendered: &RenderState,
        cols: u16,
        rows: u16,
        generation: u64,
        resize_revision: u64,
        mut kept: Option<&mut SurfaceRows>,
    ) -> Self {
        let surface = AnsiDesiredSurface::from_render_state(rendered, cols, rows, AnsiCursorIntent::default());
        let height = surface.rows.len();
        let colors_off = lib_terminal_io::style::Colored::ansi_color_disabled_memoized();
        if let Some(kept) = kept.as_deref_mut().filter(|kept| (kept.cols, kept.colors_off) != (cols, colors_off)) {
            kept.rows.clear();
            kept.cols = cols;
            kept.colors_off = colors_off;
        }
        let mut lines = Vec::with_capacity(height);
        for (place, row) in surface.rows.into_iter().enumerate() {
            let held = kept.as_deref().and_then(|kept| kept.rows.get(place));
            if let Some((_, line)) = held.filter(|(cells, _)| *cells == row) {
                lines.push(line.clone());
                continue;
            }
            let cells: Vec<_> = row.cells.iter().map(|cell| cell.cell.clone()).collect();
            let mut bytes = Vec::new();
            render_line_cells(&mut bytes, &cells, cols);
            let line = sgr_only(&String::from_utf8_lossy(&bytes));
            if let Some(kept) = kept.as_deref_mut() {
                match kept.rows.get_mut(place) {
                    Some(slot) => *slot = (row, line.clone()),
                    None => kept.rows.push((row, line.clone())),
                }
            }
            lines.push(line);
        }
        if let Some(kept) = kept {
            kept.rows.truncate(height);
        }
        let cursor = (rendered.cursor_visible && rendered.cursor_x < cols && rendered.cursor_y < rows)
            .then_some((rendered.cursor_x, rendered.cursor_y));
        Self {
            rows: lines,
            cursor,
            modes: rendered.terminal_mode(),
            cols,
            height: rows,
            generation,
            resize_revision,
            scroll: Scroll::default(),
            cursor_style: None,
            keyboard_flags: 0,
            bells: 0,
            soft_wraps: Vec::new(),
        }
    }
}

fn canonical_row_matches(raw: &[XtermCell], kept: &AnsiRow, width: u16) -> bool {
    let mut held = kept.cells.iter();
    let mut columns = 0u16;
    for cell in raw {
        let cell_width = ((cell.content >> content::WIDTH_SHIFT) & 0x3) as u16;
        if cell_width == 0 { continue; }
        if columns + cell_width > width { break; }
        if !held.next().is_some_and(|previous| previous.hyperlink.is_none() && previous.cell == *cell) {
            return false;
        }
        columns += cell_width;
        if columns == width { break; }
    }
    let space = XtermCell { content: (' ' as u32) | (1 << content::WIDTH_SHIFT), ..XtermCell::default() };
    while columns < width {
        if !held.next().is_some_and(|previous| previous.hyperlink.is_none() && previous.cell == space) {
            return false;
        }
        columns += 1;
    }
    held.next().is_none()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryText {
    pub lines: String,
    pub rows: Option<String>,
}

impl HistoryText {
    #[must_use]
    pub fn lines(lines: impl Into<String>) -> Self {
        Self { lines: lines.into(), rows: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReadState {
    #[default]
    Opening,
    Empty(String),
    Closing(String),
    Ready,
    Stale(String),
    Partial(String),
    Unreachable(String),
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeOwnership {
    Checking,
    Viewing,
}

#[derive(Clone, Debug)]
pub enum Update {
    Frame(SurfaceFrame),
    Read { frame: Option<SurfaceFrame>, state: ReadState },
    Ended,
    Failed(String),
    Stalled(Option<String>),
    History(Result<HistoryText, String>),
    Notice(String),
    Presentation(Option<SizeOwnership>),
}

const KITTY_EVENT_TYPES: u8 = 0b0000_0010;
const KITTY_ALTERNATE_KEYS: u8 = 0b0000_0100;
const KITTY_ALL_KEYS: u8 = 0b0000_1000;
const KITTY_ASSOCIATED_TEXT: u8 = 0b0001_0000;

pub(crate) fn encode_key(key: lib_terminal_io::event::KeyEvent, modes: TerminalMode, keyboard_flags: u8) -> Option<Vec<u8>> {
    if keyboard_flags == 0 {
        legacy_key(key, modes)
    } else {
        kitty_key(key, modes, keyboard_flags)
    }
}

fn kitty_key(key: lib_terminal_io::event::KeyEvent, modes: TerminalMode, flags: u8) -> Option<Vec<u8>> {
    let release = key.kind == lib_terminal_io::event::KeyEventKind::Release;
    if release && flags & KITTY_EVENT_TYPES == 0 {
        return None;
    }
    let kitty_first = flags & KITTY_ALL_KEYS != 0 || release;
    if kitty_first {
        if let Some(bytes) = csi_u(key, flags) {
            return Some(bytes);
        }
    }
    if let Some(text) = key_text(key) {
        return Some(text.to_string().into_bytes());
    }
    if !kitty_first {
        if let Some(bytes) = csi_u(key, flags) {
            return Some(bytes);
        }
    }
    if release {
        return None;
    }
    legacy_key(key, modes)
}

fn csi_u(key: lib_terminal_io::event::KeyEvent, flags: u8) -> Option<Vec<u8>> {
    use lib_terminal_io::event::{KeyCode, KeyEventKind, KeyModifiers as M};
    use std::fmt::Write as _;
    let mods = if key.code == KeyCode::BackTab { key.modifiers | M::SHIFT } else { key.modifiers };
    let event = (flags & KITTY_EVENT_TYPES != 0).then_some(match key.kind {
        KeyEventKind::Press => 1,
        KeyEventKind::Repeat => 2,
        KeyEventKind::Release => 3,
    });
    let all_keys = flags & KITTY_ALL_KEYS != 0;
    if !all_keys && mods.is_empty() && matches!(key.code, KeyCode::Enter | KeyCode::Tab | KeyCode::Backspace) {
        return None;
    }
    if mods.is_empty() && event.is_none() && !all_keys {
        return None;
    }
    let special = matches!(
        key.code,
        KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End
            | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Insert | KeyCode::Delete | KeyCode::F(_)
    );
    if special && event.is_none() && !all_keys {
        return None;
    }
    let (codepoint, shifted) = match key.code {
        KeyCode::Char(ch) => {
            let capital = mods.contains(M::SHIFT) && ch.is_ascii_uppercase();
            let base = if capital { ch.to_ascii_lowercase() } else { ch };
            (u32::from(base), (capital && flags & KITTY_ALTERNATE_KEYS != 0).then_some(u32::from(ch)))
        }
        KeyCode::Enter => (13, None),
        KeyCode::Tab | KeyCode::BackTab => (9, None),
        KeyCode::Backspace => (127, None),
        KeyCode::Esc => (27, None),
        KeyCode::Left => (57417, None),
        KeyCode::Right => (57418, None),
        KeyCode::Up => (57419, None),
        KeyCode::Down => (57420, None),
        KeyCode::PageUp => (57421, None),
        KeyCode::PageDown => (57422, None),
        KeyCode::Home => (57423, None),
        KeyCode::End => (57424, None),
        KeyCode::Insert => (57425, None),
        KeyCode::Delete => (57426, None),
        _ => return None,
    };
    let modifier = [(M::SHIFT, 1), (M::ALT, 2), (M::CONTROL, 4), (M::SUPER, 8), (M::HYPER, 16), (M::META, 32)]
        .into_iter()
        .filter(|(bit, _)| mods.contains(*bit))
        .fold(1, |sum, (_, value)| sum + value);
    let mut sequence = format!("\x1b[{codepoint}");
    if let Some(shifted) = shifted {
        let _ = write!(sequence, ":{shifted}");
    }
    let _ = write!(sequence, ";{modifier}");
    if let Some(event) = event {
        let _ = write!(sequence, ":{event}");
    }
    if flags & KITTY_ASSOCIATED_TEXT != 0 {
        if let Some(text) = key_text(key).filter(|ch| !ch.is_control()) {
            let _ = write!(sequence, ";{}", u32::from(text));
        }
    }
    sequence.push('u');
    Some(sequence.into_bytes())
}

fn key_text(key: lib_terminal_io::event::KeyEvent) -> Option<char> {
    use lib_terminal_io::event::{KeyCode, KeyEventKind, KeyModifiers as M};
    let KeyCode::Char(ch) = key.code else {
        return None;
    };
    if key.kind == KeyEventKind::Release {
        return None;
    }
    if key.modifiers.is_empty() {
        return Some(ch);
    }
    if key.modifiers != M::SHIFT {
        return None;
    }
    if ch.is_ascii_lowercase() {
        return Some(ch.to_ascii_uppercase());
    }
    (ch.is_ascii_uppercase() || "!@#$%^&*()_+{}|:\"<>?~".contains(ch)).then_some(ch)
}

fn legacy_key(key: lib_terminal_io::event::KeyEvent, modes: TerminalMode) -> Option<Vec<u8>> {
    use lib_terminal_io::event::{KeyCode, KeyEventKind, KeyModifiers as M};
    let m = key.modifiers;
    if key.kind == KeyEventKind::Release || !m.difference(M::SHIFT | M::ALT | M::CONTROL).is_empty() {
        return None;
    }
    if m.contains(M::CONTROL) && !m.contains(M::ALT) {
        let control = match key.code {
            KeyCode::Char('4' | '\\') => Some(0x1c),
            KeyCode::Char('5' | ']') => Some(0x1d),
            KeyCode::Char('6' | '^') => Some(0x1e),
            KeyCode::Char('7' | '_') => Some(0x1f),
            _ => None,
        };
        if let Some(byte) = control { return Some(vec![byte]); }
    }
    if !m.is_empty() {
        if let Some(bytes) = modified_special(key.code, m) {
            return Some(bytes);
        }
    }
    if key.code == KeyCode::Enter && m == M::SHIFT {
        return Some(vec![0x1b, b'\r']);
    }
    if key.code == KeyCode::Enter && m.contains(M::CONTROL) && !m.contains(M::ALT) {
        return Some(vec![b'\r']);
    }
    if m.contains(M::ALT) && !matches!(key.code, KeyCode::Char(_)) || m.contains(M::ALT | M::CONTROL) {
        let inner = lib_terminal_io::event::KeyEvent { modifiers: m.difference(M::ALT), ..key };
        return legacy_key(inner, modes).map(|bytes| [vec![0x1b], bytes].concat());
    }
    let supported = match key.code {
        KeyCode::Char(ch) if m.contains(M::CONTROL) => !m.contains(M::ALT)
            && (ch.is_ascii_alphabetic() || matches!(ch, ' ' | '\\' | ']')),
        KeyCode::Char(_) | KeyCode::Up | KeyCode::Down | KeyCode::Right
        | KeyCode::Left | KeyCode::Home | KeyCode::End => true,
        KeyCode::Backspace | KeyCode::Delete => m.is_empty() || m == M::ALT || m == M::CONTROL,
        KeyCode::Tab | KeyCode::BackTab => m.is_empty() || m == M::SHIFT,
        KeyCode::Enter | KeyCode::Esc | KeyCode::PageUp | KeyCode::PageDown
        | KeyCode::Insert | KeyCode::F(_) => m.is_empty(),
        _ => false,
    };
    if !supported { return None; }
    if m.is_empty() && modes.app_cursor() {
        let cursor = match key.code {
            KeyCode::Up => Some(b'A'), KeyCode::Down => Some(b'B'),
            KeyCode::Right => Some(b'C'), KeyCode::Left => Some(b'D'),
            KeyCode::Home => Some(b'H'), KeyCode::End => Some(b'F'), _ => None,
        };
        if let Some(cursor) = cursor { return Some(vec![0x1b, b'O', cursor]); }
    }
    let bytes = lib_keybinding::KeybindingEngine::default_pty_encoding(key);
    (!bytes.is_empty()).then_some(bytes)
}

fn modified_special(code: lib_terminal_io::event::KeyCode, modifiers: lib_terminal_io::event::KeyModifiers) -> Option<Vec<u8>> {
    use lib_terminal_io::event::{KeyCode, KeyModifiers as M};
    let m = 1 + u8::from(modifiers.contains(M::SHIFT)) + 2 * u8::from(modifiers.contains(M::ALT))
        + 4 * u8::from(modifiers.contains(M::CONTROL));
    if m == 1 {
        return None;
    }
    let letter = |end: char| Some(format!("\x1b[1;{m}{end}").into_bytes());
    let tilde = |n: u8| Some(format!("\x1b[{n};{m}~").into_bytes());
    match code {
        KeyCode::Up => letter('A'),
        KeyCode::Down => letter('B'),
        KeyCode::Right => letter('C'),
        KeyCode::Left => letter('D'),
        KeyCode::Home => letter('H'),
        KeyCode::End => letter('F'),
        KeyCode::Insert => tilde(2),
        KeyCode::Delete => tilde(3),
        KeyCode::PageUp => tilde(5),
        KeyCode::PageDown => tilde(6),
        KeyCode::F(1) => letter('P'),
        KeyCode::F(2) => letter('Q'),
        KeyCode::F(3) => letter('R'),
        KeyCode::F(4) => letter('S'),
        KeyCode::F(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)]),
        _ => None,
    }
}

const ALT_SCREEN: u16 = 1 << 12;

pub(crate) fn alternate_screen(modes: TerminalMode) -> bool {
    modes.0 & ALT_SCREEN != 0
}

pub(crate) fn page_keys_scroll(modes: TerminalMode) -> bool {
    !alternate_screen(modes) && !modes.wants_mouse() && (!modes.app_cursor() || modes.bracketed_paste())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wheel {
    Report,
    Arrows,
    Nothing,
    History,
}

pub(crate) fn wheel(modes: TerminalMode) -> Wheel {
    if modes.wants_mouse() {
        Wheel::Report
    } else if !alternate_screen(modes) {
        Wheel::History
    } else if modes.alternate_scroll() {
        Wheel::Arrows
    } else {
        Wheel::Nothing
    }
}

pub(crate) fn scroll_label(scroll: Scroll) -> Option<String> {
    (scroll.offset > 0).then(|| format!("↑ {}/{}", scroll.offset, scroll.history))
}

pub(crate) fn fit_rows(frame: &SurfaceFrame, rows: u16) -> Option<(SurfaceFrame, u16)> {
    let keep = usize::from(rows);
    let cut = frame.rows.len().checked_sub(keep).filter(|cut| *cut > 0 && keep > 0)?;
    let by = u16::try_from(cut).ok()?;
    let shown = SurfaceFrame {
        rows: frame.rows[cut..].to_vec(),
        cursor: frame.cursor.and_then(|(col, row)| row.checked_sub(by).map(|row| (col, row))),
        modes: frame.modes,
        cols: frame.cols,
        height: frame.height.saturating_sub(by),
        generation: frame.generation,
        resize_revision: frame.resize_revision,
        scroll: frame.scroll,
        cursor_style: frame.cursor_style,
        keyboard_flags: frame.keyboard_flags,
        bells: frame.bells,
        soft_wraps: frame.soft_wraps.get(cut..).map(<[bool]>::to_vec).unwrap_or_default(),
    };
    Some((shown, by))
}

pub(crate) fn stamp_right(row: &str, cols: u16, label: &str) -> String {
    let label = format!(" {label} ");
    let (cols, width) = (usize::from(cols), crate::paint::cells(&label));
    if width >= cols {
        return row.to_owned();
    }
    let keep = cols - width;
    let mut out = crate::paint::truncate_cells(row, keep);
    let used = crate::paint::cells(&out);
    out.push_str("\x1b[0m");
    out.push_str(&" ".repeat(keep.saturating_sub(used)));
    out.push_str("\x1b[7m");
    out.push_str(&label);
    out.push_str("\x1b[27m");
    out
}

pub(crate) fn cursor_style_sequence(style: u8) -> Option<String> {
    (style <= 6).then(|| format!("\x1b[{style} q"))
}

pub(crate) fn encode_mouse(
    kind: lib_terminal_io::event::MouseEventKind,
    modifiers: lib_terminal_io::event::KeyModifiers,
    col: u16,
    row: u16,
    modes: TerminalMode,
) -> Option<Vec<u8>> {
    use lib_terminal_io::event::{KeyModifiers as M, MouseButton, MouseEventKind as K};
    const RELEASE_X10: u8 = 3;
    const MOTION: u8 = 32;
    const WHEEL: u8 = 64;
    if !modes.wants_mouse() {
        return None;
    }
    let button = |button: MouseButton| match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    let mut flags = 0;
    if modifiers.contains(M::SHIFT) {
        flags |= 4;
    }
    if modifiers.contains(M::ALT) {
        flags |= 8;
    }
    if modifiers.contains(M::CONTROL) {
        flags |= 16;
    }
    let (code, released) = match kind {
        K::Down(pressed) => (button(pressed), false),
        K::Up(pressed) => (button(pressed), true),
        K::Drag(pressed) if modes.wants_drag() => (button(pressed) | MOTION, false),
        K::Moved if modes.wants_motion() => (RELEASE_X10 | MOTION, false),
        K::Drag(_) | K::Moved => return None,
        K::ScrollUp => (WHEEL, false),
        K::ScrollDown => (WHEEL | 1, false),
        K::ScrollLeft => (WHEEL | 2, false),
        K::ScrollRight => (WHEEL | 3, false),
    };
    let (col, row) = (u32::from(col) + 1, u32::from(row) + 1);
    if modes.sgr_mouse() {
        let last = if released { 'm' } else { 'M' };
        return Some(format!("\x1b[<{};{col};{row}{last}", code | flags).into_bytes());
    }
    let (Ok(col), Ok(row)) = (u8::try_from(col), u8::try_from(row)) else {
        return None;
    };
    if col > 95 || row > 95 {
        return None;
    }
    let code = if released { RELEASE_X10 } else { code } | flags;
    Some(vec![0x1b, b'[', b'M', 32 + code, 32 + col, 32 + row])
}

pub(crate) fn encode_paste(text: &str, modes: TerminalMode) -> Vec<u8> {
    if modes.bracketed_paste() {
        [b"\x1b[200~".as_slice(), text.as_bytes(), b"\x1b[201~"].concat()
    } else { text.as_bytes().to_vec() }
}

fn sgr_only(text: &str) -> String {
    crate::paint::safe_row(text)
}

