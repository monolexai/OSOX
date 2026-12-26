use crate::native_surface::SurfaceFrame;
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::BTreeMap;
use unicode_segmentation::UnicodeSegmentation;

const SEPARATORS: &str = "!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~";

const SETTLE_FRAMES: u8 = 8;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) scroll: Option<Move>,
    pub(crate) copy: Option<String>,
    pub(crate) exit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    By(i32),
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Point {
    row: u32,
    col: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Character { anchor: Point },
    Linewise { anchor_row: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Forward,
    Backward,
}

impl Direction {
    fn reversed(self) -> Self {
        match self {
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Match {
    start: Point,
    end: Point,
}

#[derive(Clone, Debug, Default)]
struct Search {
    prompt: Option<(Direction, String)>,
    query: String,
    direction: Option<Direction>,
    matches: Vec<Match>,
    current: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordMotion {
    NextStart,
    PreviousStart,
    NextEnd,
    NextBigStart,
    PreviousBigStart,
    NextBigEnd,
}

impl WordMotion {
    fn backward(self) -> bool {
        matches!(self, Self::PreviousStart | Self::PreviousBigStart)
    }
}

pub(crate) struct CopyMode {
    cursor_row: u16,
    cursor_col: u16,
    entry_offset: u32,
    offset: u32,
    history: u32,
    asked: Option<(u32, u8)>,
    width: u16,
    height: u16,
    cut: u32,
    shown: (u32, u16),
    rows: BTreeMap<u32, String>,
    selection: Option<Selection>,
    search: Search,
}

impl CopyMode {
    pub(crate) fn open(frame: &SurfaceFrame, cut: u16) -> Option<Self> {
        if frame.cols == 0 || frame.height == 0 {
            return None;
        }
        let (col, row) = frame.cursor.unwrap_or((0, frame.height - 1));
        let mut copy = Self {
            cursor_row: row.min(frame.height - 1),
            cursor_col: col.min(frame.cols - 1),
            entry_offset: frame.scroll.offset,
            offset: frame.scroll.offset,
            history: frame.scroll.history,
            asked: None,
            width: frame.cols,
            height: frame.height,
            cut: u32::from(cut),
            shown: (0, 0),
            rows: BTreeMap::new(),
            selection: None,
            search: Search::default(),
        };
        copy.observe(frame, cut);
        Some(copy)
    }

    pub(crate) fn observe(&mut self, frame: &SurfaceFrame, cut: u16) -> bool {
        self.take(frame, cut, true)
    }

    pub(crate) fn refit(&mut self, frame: &SurfaceFrame, cut: u16) -> bool {
        self.take(frame, cut, false)
    }

    fn take(&mut self, frame: &SurfaceFrame, cut: u16, arrived: bool) -> bool {
        let cut = u32::from(cut);
        let screen = u32::from(frame.height) + cut;
        let reflowed = (frame.cols, screen) != (self.width, u32::from(self.height) + self.cut)
            || frame.scroll.history < self.history;
        if !reflowed && (frame.height, cut) != (self.height, self.cut) {
            let height = frame.height.max(1);
            let row = i64::from(self.cursor_row) + i64::from(self.cut) - i64::from(cut);
            self.cursor_row = u16::try_from(row.clamp(0, i64::from(height) - 1)).unwrap_or(0);
            self.height = height;
        }
        if reflowed {
            self.rows.clear();
            self.search.matches.clear();
            self.search.current = None;
            self.width = frame.cols.max(1);
            self.height = frame.height.max(1);
            self.cursor_row = self.cursor_row.min(self.height - 1);
            self.cursor_col = self.cursor_col.min(self.width - 1);
        }
        if arrived {
            let grown = frame.scroll.history.saturating_sub(self.history);
            if self.offset > 0 {
                self.offset += grown;
            }
            if let Some((target, _)) = self.asked.as_mut() {
                if *target > 0 {
                    *target += grown;
                }
            }
            self.history = frame.scroll.history;
            match self.asked.as_mut() {
                Some((target, seen)) if *target != frame.scroll.offset && *seen < SETTLE_FRAMES => *seen += 1,
                _ => {
                    self.asked = None;
                    self.offset = frame.scroll.offset;
                }
            }
            self.offset = self.offset.min(self.history);
        }
        self.cut = cut;
        let top = frame.scroll.history.saturating_sub(frame.scroll.offset) + self.cut;
        self.shown = (top, u16::try_from(frame.rows.len()).unwrap_or(u16::MAX));
        for (index, row) in frame.rows.iter().enumerate() {
            let text = crate::paint::strip_ansi(row);
            self.rows.insert(top + u32::try_from(index).unwrap_or(u32::MAX), text.trim_end().to_owned());
        }
        reflowed
    }

    pub(crate) fn read(&mut self, text: &str) {
        let lines: Vec<&str> = text.split('\n').map(|line| line.trim_end_matches('\r')).collect();
        let (top, count) = self.shown;
        let window: Vec<(u32, &str)> = (top..top + u32::from(count))
            .filter_map(|row| self.rows.get(&row).map(|text| (row, text.as_str())))
            .filter(|(_, text)| !text.is_empty())
            .collect();
        let fits = |shift: i64| {
            window.iter().all(|&(row, text)| {
                usize::try_from(i64::from(row) - shift)
                    .ok()
                    .and_then(|index| lines.get(index))
                    .is_some_and(|line| line.trim_end() == text)
            })
        };
        let shift = match window.first() {
            None => Some(0),
            Some(_) if fits(0) => Some(0),
            Some(&(first, first_text)) => lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.trim_end() == first_text)
                .map(|(index, _)| i64::from(first) - i64::try_from(index).unwrap_or(i64::MAX))
                .filter(|shift| fits(*shift))
                .min_by_key(|shift| shift.abs()),
        };
        let Some(shift) = shift else {
            return;
        };
        let rows = i64::from(self.history) + i64::from(self.cut) + i64::from(self.height);
        for (index, line) in lines.iter().enumerate() {
            let row = i64::try_from(index).unwrap_or(i64::MAX) + shift;
            if row < 0 {
                continue;
            }
            if row >= rows {
                break;
            }
            self.rows.entry(u32::try_from(row).unwrap_or(u32::MAX)).or_insert_with(|| line.trim_end().to_owned());
        }
    }

    pub(crate) fn key(&mut self, key: KeyEvent) -> Outcome {
        let mut outcome = Outcome::default();
        if key.kind == KeyEventKind::Release {
            return outcome;
        }
        let before = self.offset;
        self.dispatch(key, &mut outcome);
        self.moved(before, &mut outcome);
        outcome
    }

    pub(crate) fn wheel(&mut self, up: bool) -> Outcome {
        let mut outcome = Outcome::default();
        let before = self.offset;
        if up {
            self.scroll_up(3);
        } else {
            self.scroll_down(3);
        }
        self.moved(before, &mut outcome);
        outcome
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if let Some((_, query)) = self.search.prompt.as_mut() {
            query.extend(text.chars().filter(|ch| !ch.is_control()));
        }
    }

    fn moved(&self, before: u32, outcome: &mut Outcome) {
        if outcome.scroll.is_none() && self.offset != before {
            outcome.scroll = Some(if self.offset == 0 {
                Move::Live
            } else {
                Move::By(delta(before, self.offset))
            });
        }
    }

    fn dispatch(&mut self, key: KeyEvent, outcome: &mut Outcome) {
        if self.prompt_key(key) {
            return;
        }
        match key.code {
            KeyCode::Esc => {
                let clear = self.selection.is_some()
                    || !self.search.query.is_empty()
                    || !self.search.matches.is_empty()
                    || self.search.direction.is_some();
                if clear {
                    self.selection = None;
                    self.search = Search::default();
                } else {
                    self.exit(false, outcome);
                }
                return;
            }
            KeyCode::Enter => return self.exit(true, outcome),
            KeyCode::Left => return self.move_cursor(0, -1),
            KeyCode::Down => return self.move_cursor(1, 0),
            KeyCode::Up => return self.move_cursor(-1, 0),
            KeyCode::Right => return self.move_cursor(0, 1),
            KeyCode::PageUp => return self.page(-1, false),
            KeyCode::PageDown => return self.page(1, false),
            KeyCode::Home => return self.line_edge(false),
            KeyCode::End => return self.line_edge(true),
            _ => {}
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('b') => self.page(-1, false),
                KeyCode::Char('f') => self.page(1, false),
                KeyCode::Char('u') => self.page(-1, true),
                KeyCode::Char('d') => self.page(1, true),
                _ => {}
            }
        }
        let Some(ch) = command_char(key).map(crate::term::leader::chord_key) else {
            return;
        };
        match ch {
            'q' => self.exit(false, outcome),
            'y' => self.exit(true, outcome),
            'v' | ' ' => self.begin_selection(),
            'V' => self.select_line(),
            'h' => self.move_cursor(0, -1),
            'j' => self.move_cursor(1, 0),
            'k' => self.move_cursor(-1, 0),
            'l' => self.move_cursor(0, 1),
            'g' => self.history_top(),
            'G' => self.history_bottom(),
            '0' => self.line_edge(false),
            '$' => self.line_edge(true),
            '^' => self.first_non_blank(),
            '/' => self.search.prompt = Some((Direction::Forward, String::new())),
            '?' => self.search.prompt = Some((Direction::Backward, String::new())),
            'n' => self.repeat_search(false),
            'N' => self.repeat_search(true),
            'w' => self.word_motion(WordMotion::NextStart),
            'b' => self.word_motion(WordMotion::PreviousStart),
            'e' => self.word_motion(WordMotion::NextEnd),
            'W' => self.word_motion(WordMotion::NextBigStart),
            'B' => self.word_motion(WordMotion::PreviousBigStart),
            'E' => self.word_motion(WordMotion::NextBigEnd),
            '{' => self.paragraph(-1),
            '}' => self.paragraph(1),
            _ => {}
        }
    }

    fn prompt_key(&mut self, key: KeyEvent) -> bool {
        let Some((direction, query)) = self.search.prompt.as_mut() else {
            return false;
        };
        match key.code {
            KeyCode::Esc => self.search.prompt = None,
            KeyCode::Enter => {
                let direction = *direction;
                let query = std::mem::take(query);
                self.search.prompt = None;
                self.submit(query, direction, false);
            }
            KeyCode::Backspace => {
                query.pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => query.clear(),
            _ => {
                if let Some(ch) = command_char(key) {
                    query.push(ch);
                }
            }
        }
        true
    }

    fn repeat_search(&mut self, reverse: bool) {
        if self.search.query.is_empty() {
            return;
        }
        let Some(mut direction) = self.search.direction else {
            return;
        };
        if reverse {
            direction = direction.reversed();
        }
        self.submit(self.search.query.clone(), direction, true);
    }

    fn submit(&mut self, query: String, direction: Direction, repeat: bool) {
        if query.is_empty() {
            return;
        }
        let cursor = self.cursor_point();
        let previous = repeat
            .then(|| self.search.current.and_then(|index| self.search.matches.get(index).copied()))
            .flatten()
            .filter(|found| found.start == cursor);
        let matches = self.find(&query);
        let current = match_index(&matches, direction, cursor, previous);
        self.search.query = query;
        if !repeat {
            self.search.direction = Some(direction);
        }
        self.search.matches = matches;
        self.search.current = current;
        if let Some(target) = current.and_then(|index| self.search.matches.get(index).map(|found| found.start)) {
            self.move_to(target, true);
        }
    }

    fn find(&self, query: &str) -> Vec<Match> {
        let Ok(regex) = regex::RegexBuilder::new(&regex::escape(query))
            .case_insensitive(!query.chars().any(char::is_uppercase))
            .build()
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (&row, text) in self.rows.range(self.cut..) {
            let cells = row_cells(text);
            for hit in regex.find_iter(text) {
                let (Ok(first), Ok(last)) = (
                    cells.binary_search_by_key(&hit.start(), |cell| cell.start),
                    cells.binary_search_by_key(&hit.end(), |cell| cell.end),
                ) else {
                    continue;
                };
                found.push(Match {
                    start: Point { row, col: cells[first].col },
                    end: Point { row, col: cells[last].last() },
                });
            }
        }
        found
    }

    fn move_to(&mut self, target: Point, reserve_prompt_row: bool) {
        let top = self.top();
        let max_row = u32::from(self.height.saturating_sub(if reserve_prompt_row { 2 } else { 1 }));
        let desired_top = if target.row < top {
            target.row
        } else if target.row > top + max_row {
            target.row - max_row
        } else {
            top
        };
        self.set_offset((self.history + self.cut).saturating_sub(desired_top));
        let top = self.top();
        self.cursor_row = u16::try_from(target.row.saturating_sub(top).min(u32::from(self.height - 1))).unwrap_or(0);
        self.cursor_col = target.col.min(self.width - 1);
    }

    fn exit(&mut self, copy: bool, outcome: &mut Outcome) {
        if copy {
            outcome.copy = self.selected_text();
        }
        self.selection = None;
        outcome.exit = true;
        outcome.scroll = if self.entry_offset == 0 {
            Some(Move::Live)
        } else {
            (self.entry_offset != self.offset).then(|| Move::By(delta(self.offset, self.entry_offset)))
        };
        self.offset = self.entry_offset.min(self.history);
    }

    fn begin_selection(&mut self) {
        if self.cursor_row >= self.height || self.cursor_col >= self.width {
            return;
        }
        self.selection = Some(Selection::Character { anchor: self.cursor_point() });
    }

    fn select_line(&mut self) {
        self.selection = Some(Selection::Linewise { anchor_row: self.cursor_point().row });
    }

    fn move_cursor(&mut self, row_delta: i16, col_delta: i16) {
        if col_delta < 0 {
            self.cursor_col = self.cursor_col.saturating_sub(col_delta.unsigned_abs());
        } else if col_delta > 0 {
            self.cursor_col = self.cursor_col.saturating_add(col_delta.unsigned_abs()).min(self.width - 1);
        }
        if row_delta < 0 {
            let delta = row_delta.unsigned_abs();
            if self.cursor_row >= delta {
                self.cursor_row -= delta;
            } else {
                self.scroll_up(u32::from(delta));
                self.cursor_row = 0;
            }
        } else if row_delta > 0 {
            let delta = row_delta.unsigned_abs();
            let bottom = self.height - 1;
            if self.cursor_row.saturating_add(delta) <= bottom {
                self.cursor_row += delta;
            } else {
                self.scroll_down(u32::from(delta));
                self.cursor_row = bottom;
            }
        }
    }

    fn page(&mut self, direction: i16, half: bool) {
        let lines = page_lines(self.height, half);
        let mut cursor_row = self.cursor_row;
        if direction < 0 {
            let next = self.offset.saturating_add(lines);
            if next > self.history {
                let cursor_lines = lines - (self.history - self.offset);
                self.set_offset(self.history);
                cursor_row = cursor_row.saturating_sub(u16::try_from(cursor_lines).unwrap_or(u16::MAX));
            } else {
                self.set_offset(next);
            }
        } else if self.offset < lines {
            let cursor_lines = lines - self.offset;
            self.set_offset(0);
            cursor_row = cursor_row
                .saturating_add(u16::try_from(cursor_lines).unwrap_or(u16::MAX))
                .min(self.height - 1);
        } else {
            self.set_offset(self.offset - lines);
        }
        self.cursor_row = cursor_row;
    }

    fn history_top(&mut self) {
        self.set_offset(self.history);
        self.cursor_row = 0;
    }

    fn history_bottom(&mut self) {
        self.set_offset(0);
        self.cursor_row = self.height - 1;
    }

    fn line_edge(&mut self, end: bool) {
        self.cursor_col = if end {
            last_character_col(self.row_text(self.cursor_row)).unwrap_or(0).min(self.width - 1)
        } else {
            0
        };
    }

    fn first_non_blank(&mut self) {
        self.cursor_col = first_non_blank_col(self.row_text(self.cursor_row)).unwrap_or(0);
    }

    fn word_motion(&mut self, motion: WordMotion) {
        let cursor = self.cursor_point();
        if let Some(target) = self.word_target(cursor, motion) {
            self.move_to(target, false);
        }
    }

    fn word_target(&self, cursor: Point, motion: WordMotion) -> Option<Point> {
        let total = self.history + self.cut + u32::from(self.height);
        if cursor.row >= total {
            return None;
        }
        let first = self.rows.range(self.cut..).next().map_or(cursor.row, |(row, _)| *row).min(cursor.row);
        let last = self.rows.keys().next_back().map_or(cursor.row, |row| (*row).max(cursor.row)).min(total - 1);
        let mut window = 64u32;
        loop {
            let (start, end) = if motion.backward() {
                (cursor.row.saturating_sub(window - 1).max(first), cursor.row + 1)
            } else {
                (cursor.row, cursor.row.saturating_add(window).min(last + 1))
            };
            let atoms = self.atoms(start, end);
            let target = word_motion(&atoms, cursor, motion);
            let edge = if motion.backward() { start == first } else { end == last + 1 };
            if target.is_some() || edge {
                return target;
            }
            window = window.saturating_mul(2);
        }
    }

    fn atoms(&self, start: u32, end: u32) -> Vec<Atom> {
        let mut atoms = Vec::new();
        for row in start..end {
            let text = self.rows.get(&row).map_or("", String::as_str);
            let mut col = 0u16;
            for cell in row_cells(text) {
                if cell.col >= self.width {
                    break;
                }
                atoms.push(Atom { point: Some(Point { row, col: cell.col }), end_col: cell.last(), class: class(&text[cell.start..cell.end]) });
                col = cell.col.saturating_add(cell.width);
            }
            for col in col..self.width {
                atoms.push(Atom { point: Some(Point { row, col }), end_col: col, class: Class::Whitespace });
            }
            atoms.push(Atom { point: None, end_col: 0, class: Class::Whitespace });
        }
        atoms
    }

    fn paragraph(&mut self, direction: i16) {
        loop {
            let before = (self.cursor_row, self.cursor_col, self.offset);
            self.move_cursor(direction, 0);
            if self.row_text(self.cursor_row).trim().is_empty() {
                return;
            }
            let still = before == (self.cursor_row, self.cursor_col, self.offset);
            let at_top = direction < 0 && self.cursor_row == 0 && self.offset == self.history;
            let at_bottom = direction > 0 && self.cursor_row + 1 >= self.height && self.offset == 0;
            if still || at_top || at_bottom {
                return;
            }
        }
    }

    fn scroll_up(&mut self, lines: u32) {
        self.set_offset(self.offset.saturating_add(lines));
    }

    fn scroll_down(&mut self, lines: u32) {
        self.set_offset(self.offset.saturating_sub(lines));
    }

    fn set_offset(&mut self, offset: u32) {
        let offset = offset.min(self.history);
        if offset != self.offset {
            self.offset = offset;
            self.asked = Some((offset, 0));
        }
    }

    fn top(&self) -> u32 {
        self.history.saturating_sub(self.offset) + self.cut
    }

    fn cursor_point(&self) -> Point {
        Point { row: self.top() + u32::from(self.cursor_row), col: self.cursor_col }
    }

    fn row_text(&self, row: u16) -> &str {
        self.rows.get(&(self.top() + u32::from(row))).map_or("", String::as_str)
    }

    fn selected(&self) -> Option<(Point, Point)> {
        let cursor = self.cursor_point();
        match self.selection? {
            Selection::Character { anchor } => Some(if anchor <= cursor { (anchor, cursor) } else { (cursor, anchor) }),
            Selection::Linewise { anchor_row } => {
                let (first, last) = if anchor_row <= cursor.row { (anchor_row, cursor.row) } else { (cursor.row, anchor_row) };
                Some((Point { row: first, col: 0 }, Point { row: last, col: u16::MAX }))
            }
        }
    }

    fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selected()?;
        let lines: Vec<String> = (start.row..=end.row)
            .map(|row| {
                let text = self.rows.get(&row).map_or("", String::as_str);
                let from = if row == start.row { start.col } else { 0 };
                let to = if row == end.row { end.col } else { u16::MAX };
                let piece: String = row_cells(text)
                    .iter()
                    .filter(|cell| cell.last() >= from && cell.col <= to)
                    .map(|cell| &text[cell.start..cell.end])
                    .collect();
                piece.trim_end().to_owned()
            })
            .collect();
        Some(lines.join("\n"))
    }

    pub(crate) fn paint(&self, frame: &SurfaceFrame) -> SurfaceFrame {
        let mut shown = frame.clone();
        let top = frame.scroll.history.saturating_sub(frame.scroll.offset) + self.cut;
        let selected = self.selected();
        for (index, row) in shown.rows.iter_mut().enumerate() {
            let Ok(view_row) = u16::try_from(index) else {
                break;
            };
            let abs = top + u32::from(view_row);
            let matches: Vec<(Match, bool)> = self
                .search
                .matches
                .iter()
                .enumerate()
                .filter(|(_, found)| found.start.row == abs)
                .map(|(index, found)| (*found, self.search.current == Some(index)))
                .collect();
            let cursor = (view_row == self.cursor_row).then_some(self.cursor_col);
            if matches.is_empty() && cursor.is_none() && !selected.is_some_and(|(start, end)| (start.row..=end.row).contains(&abs)) {
                continue;
            }
            *row = restyle(row, |col, width| {
                let last = col.saturating_add(width.max(1) - 1);
                let covers = |from: u16, to: u16| last >= from && col <= to;
                let in_selection = selected.is_some_and(|(start, end)| {
                    (start.row..=end.row).contains(&abs)
                        && covers(if abs == start.row { start.col } else { 0 }, if abs == end.row { end.col } else { u16::MAX })
                });
                let hit = matches.iter().find(|(found, _)| covers(found.start.col, found.end.col));
                let reverse = in_selection || hit.is_some_and(|(_, current)| *current);
                let on_cursor = cursor.is_some_and(|cursor| covers(cursor, cursor));
                Mark { reverse: reverse != on_cursor, underline: hit.is_some() }
            });
        }
        let (mut col, mut row) = (self.cursor_col, self.cursor_row);
        if let Some((direction, query)) = &self.search.prompt {
            let mark = if *direction == Direction::Forward { '/' } else { '?' };
            let line = crate::paint::truncate_cells(&format!("{mark}{query}"), usize::from(frame.cols));
            let bottom = usize::from(frame.height.saturating_sub(1));
            if let Some(last) = shown.rows.get_mut(bottom) {
                col = u16::try_from(crate::paint::cells(&line)).unwrap_or(0).min(frame.cols.saturating_sub(1));
                row = frame.height.saturating_sub(1);
                *last = line;
                shown.soft_wraps.truncate(bottom.saturating_sub(1));
            }
        }
        let label = match crate::native_surface::scroll_label(frame.scroll) {
            Some(place) => format!("copy {place}"),
            None => "copy".to_owned(),
        };
        if let Some(first) = shown.rows.first_mut() {
            *first = crate::native_surface::stamp_right(first, frame.cols, &label);
        }
        shown.cursor = Some((col, row));
        shown
    }
}

fn delta(from: u32, to: u32) -> i32 {
    i32::try_from(i64::from(to) - i64::from(from)).unwrap_or(if to > from { i32::MAX } else { i32::MIN })
}

fn match_index(matches: &[Match], direction: Direction, cursor: Point, previous: Option<Match>) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    match direction {
        Direction::Forward => {
            let origin = previous.map_or(cursor, |found| found.end);
            matches.iter().position(|found| found.start > origin).or(Some(0))
        }
        Direction::Backward => {
            let origin = previous.map_or(cursor, |found| found.start);
            matches.iter().rposition(|found| found.end < origin).or_else(|| matches.len().checked_sub(1))
        }
    }
}

fn page_lines(height: u16, half: bool) -> u32 {
    if height <= 2 {
        1
    } else if half {
        u32::from(height / 2)
    } else {
        u32::from(height - 2)
    }
}

fn command_char(key: KeyEvent) -> Option<char> {
    if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
        return None;
    }
    let KeyCode::Char(ch) = key.code else {
        return None;
    };
    Some(if key.modifiers.contains(KeyModifiers::SHIFT) { shifted_ascii_char(ch).unwrap_or(ch) } else { ch })
}

fn shifted_ascii_char(ch: char) -> Option<char> {
    const PAIRS: [(char, char); 21] = [
        ('1', '!'), ('2', '@'), ('3', '#'), ('4', '$'), ('5', '%'), ('6', '^'), ('7', '&'),
        ('8', '*'), ('9', '('), ('0', ')'), ('-', '_'), ('=', '+'), ('[', '{'), (']', '}'),
        ('\\', '|'), (';', ':'), ('\'', '"'), (',', '<'), ('.', '>'), ('/', '?'), ('`', '~'),
    ];
    if ch.is_ascii_lowercase() {
        return Some(ch.to_ascii_uppercase());
    }
    PAIRS.iter().find(|(base, _)| *base == ch).map(|(_, shifted)| *shifted)
}

struct Cell {
    start: usize,
    end: usize,
    col: u16,
    width: u16,
}

impl Cell {
    fn last(&self) -> u16 {
        self.col.saturating_add(self.width - 1)
    }
}

fn row_cells(text: &str) -> Vec<Cell> {
    let mut col = 0u16;
    text.grapheme_indices(true)
        .map(|(start, grapheme)| {
            let width = u16::try_from(crate::paint::cells(grapheme)).unwrap_or(1).max(1);
            let cell = Cell { start, end: start + grapheme.len(), col, width };
            col = col.saturating_add(width);
            cell
        })
        .collect()
}

fn last_character_col(text: &str) -> Option<u16> {
    row_cells(text).last().map(|cell| cell.col)
}

fn first_non_blank_col(text: &str) -> Option<u16> {
    row_cells(text).iter().find(|cell| !text[cell.start..cell.end].chars().all(char::is_whitespace)).map(|cell| cell.col)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Whitespace,
    Separator,
    Word,
}

fn class(grapheme: &str) -> Class {
    match grapheme.chars().next() {
        None => Class::Whitespace,
        Some(ch) if ch.is_whitespace() => Class::Whitespace,
        Some(ch) if ch.is_ascii() && SEPARATORS.contains(ch) => Class::Separator,
        Some(_) => Class::Word,
    }
}

struct Atom {
    point: Option<Point>,
    end_col: u16,
    class: Class,
}

fn word_motion(atoms: &[Atom], cursor: Point, motion: WordMotion) -> Option<Point> {
    let current = atoms.iter().position(|atom| {
        atom.point.is_some_and(|point| point.row == cursor.row && cursor.col >= point.col && cursor.col <= atom.end_col)
    })?;
    let class_at = |index: usize| atoms.get(index).map(|atom| atom.class);
    let next_point = |mut index: usize| {
        while let Some(atom) = atoms.get(index) {
            if atom.point.is_some() {
                return atom.point;
            }
            index += 1;
        }
        None
    };
    let previous_point = |mut index: usize| loop {
        if let Some(point) = atoms.get(index)?.point {
            return Some(point);
        }
        index = index.checked_sub(1)?;
    };
    let blank = |index: usize| class_at(index) == Some(Class::Whitespace);
    match motion {
        WordMotion::NextStart => {
            let class = class_at(current)?;
            let mut next = current + 1;
            if class != Class::Whitespace {
                while class_at(next) == Some(class) {
                    next += 1;
                }
            }
            while blank(next) {
                next += 1;
            }
            next_point(next)
        }
        WordMotion::PreviousStart => {
            let mut previous = current.checked_sub(1)?;
            while blank(previous) {
                previous = previous.checked_sub(1)?;
            }
            let class = class_at(previous)?;
            while previous > 0 && class_at(previous - 1) == Some(class) {
                previous -= 1;
            }
            previous_point(previous)
        }
        WordMotion::NextEnd => {
            let mut next = current + 1;
            while blank(next) {
                next += 1;
            }
            let class = class_at(next)?;
            while class_at(next + 1) == Some(class) {
                next += 1;
            }
            previous_point(next)
        }
        WordMotion::NextBigStart => {
            let mut next = current + 1;
            if !blank(current) {
                while class_at(next).is_some_and(|class| class != Class::Whitespace) {
                    next += 1;
                }
            }
            while blank(next) {
                next += 1;
            }
            next_point(next)
        }
        WordMotion::PreviousBigStart => {
            let mut previous = current.checked_sub(1)?;
            while blank(previous) {
                previous = previous.checked_sub(1)?;
            }
            while previous > 0 && class_at(previous - 1).is_some_and(|class| class != Class::Whitespace) {
                previous -= 1;
            }
            previous_point(previous)
        }
        WordMotion::NextBigEnd => {
            let mut next = current + 1;
            while blank(next) {
                next += 1;
            }
            atoms.get(next)?;
            while class_at(next + 1).is_some_and(|class| class != Class::Whitespace) {
                next += 1;
            }
            previous_point(next)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mark {
    reverse: bool,
    underline: bool,
}

fn switch_marks(out: &mut String, from: Mark, to: Mark) {
    if from.reverse != to.reverse {
        out.push_str(if to.reverse { "\x1b[7m" } else { "\x1b[27m" });
    }
    if from.underline != to.underline {
        out.push_str(if to.underline { "\x1b[4m" } else { "\x1b[24m" });
    }
}

fn restyle(line: &str, mark_at: impl Fn(u16, u16) -> Mark) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut applied = Mark::default();
    let mut col = 0u16;
    crate::paint::visit_cells(line, |prefix, body, _, width| {
        if !prefix.is_empty() {
            switch_marks(&mut out, applied, Mark::default());
            applied = Mark::default();
            out.push_str(prefix);
        }
        let width = u16::try_from(width).unwrap_or(u16::MAX);
        if width > 0 {
            let wanted = mark_at(col, width);
            switch_marks(&mut out, applied, wanted);
            applied = wanted;
        }
        out.push_str(body);
        if body.contains('\x1b') {
            switch_marks(&mut out, Mark::default(), applied);
        }
        col = col.saturating_add(width);
        true
    });
    switch_marks(&mut out, applied, Mark::default());
    out
}

