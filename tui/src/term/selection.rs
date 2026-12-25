use crate::paint::cells;
use std::time::{Duration, Instant};

pub(super) const REVERSE: &str = "\x1b[7m";
const NO_REVERSE: &str = "\x1b[27m";

pub(super) const MULTI_CLICK: Duration = Duration::from_millis(350);

pub(super) const COPY_HIGHLIGHT: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CellPos {
    pub(super) row: u16,
    pub(super) col: u16,
}

#[derive(Clone, Debug, Default)]
pub(super) struct MouseSelect {
    anchor: Option<CellPos>,
    focus: Option<CellPos>,
    dragging: bool,
    moved: bool,
    pressed_url: Option<String>,
    span: bool,
    hidden: bool,
    held: bool,
    last_press: Option<(Instant, CellPos, u8)>,
}

impl MouseSelect {
    pub(super) fn down(&mut self, row: u16, col: u16, url: Option<String>) {
        let point = CellPos { row, col };
        self.anchor = Some(point);
        self.focus = Some(point);
        self.dragging = true;
        self.moved = false;
        self.pressed_url = url;
        self.span = false;
        self.hidden = false;
        self.held = false;
    }

    pub(super) fn press_count(&mut self, row: u16, col: u16, now: Instant, plain: bool) -> u8 {
        let point = CellPos { row, col };
        let count = match self.last_press {
            Some((at, last, count))
                if plain
                    && now.saturating_duration_since(at) <= MULTI_CLICK
                    && last.row.abs_diff(row) <= 1
                    && last.col.abs_diff(col) <= 1 =>
            {
                count % 3 + 1
            }
            _ => 1,
        };
        self.last_press = plain.then_some((now, point, count));
        count
    }

    pub(super) fn select_span(&mut self, from: CellPos, to: CellPos) {
        self.anchor = Some(from);
        self.focus = Some(to);
        self.dragging = false;
        self.moved = true;
        self.pressed_url = None;
        self.span = true;
        self.hidden = false;
        self.held = false;
    }

    pub(super) fn ends(&self) -> Option<(CellPos, CellPos)> {
        Some((self.anchor?, self.focus?))
    }

    pub(super) fn move_anchor(&mut self, to: CellPos) {
        if self.anchor.is_some() {
            self.anchor = Some(to);
            self.hidden = false;
        }
    }

    pub(super) fn move_focus(&mut self, to: CellPos) {
        if self.focus.is_some() {
            self.focus = Some(to);
            self.hidden = false;
        }
    }

    pub(super) fn hold(&mut self) {
        if self.anchor.is_some() {
            self.held = true;
        }
    }

    pub(super) fn hide(&mut self) {
        if self.anchor.is_some() {
            self.hidden = true;
        }
    }

    pub(super) fn is_hidden(&self) -> bool {
        self.hidden && self.anchor.is_some()
    }

    pub(super) fn is_span(&self) -> bool {
        self.span && self.anchor.is_some()
    }

    pub(super) fn drag(&mut self, row: u16, col: u16) {
        if self.dragging {
            let point = CellPos { row, col };
            self.focus = Some(point);
            if self.anchor != Some(point) {
                self.moved = true;
                self.pressed_url = None;
            }
        }
    }

    pub(super) fn up(&mut self, row: u16, col: u16) {
        if self.dragging {
            self.focus = Some(CellPos { row, col });
        }
        self.dragging = false;
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub(super) fn click_url(&self, row: u16, col: u16) -> Option<&str> {
        if self.moved || self.anchor != Some(CellPos { row, col }) {
            return None;
        }
        self.pressed_url.as_deref()
    }

    pub(super) fn clear(&mut self) {
        let last_press = self.last_press;
        *self = Self::default();
        self.last_press = last_press;
    }

    pub(super) fn bounds(&self) -> Option<(CellPos, CellPos)> {
        let anchor = self.anchor?;
        let focus = self.focus?;
        if self.hidden || anchor == focus && !self.span && !self.held {
            return None;
        }
        if (anchor.row, anchor.col) <= (focus.row, focus.col) {
            Some((anchor, focus))
        } else {
            Some((focus, anchor))
        }
    }
}

pub(super) fn osc8_href_at_column(line: &str, column: usize) -> Option<String> {
    let mut used = 0_usize;
    let mut active: Option<String> = None;
    let mut found = None;
    crate::paint::visit_cells(line, |prefix, body, _, width| {
        update_hyperlink(prefix, &mut active);
        if width > 0 && column >= used && column < used.saturating_add(width) {
            found = active.clone();
            return false;
        }
        update_hyperlink(body, &mut active);
        used = used.saturating_add(width);
        true
    });
    found.filter(|uri| !uri.starts_with(crate::paint::HEADING_MARK))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextCell {
    ch: char,
    row: usize,
    start: usize,
    end: usize,
}

fn text_cells(line: &str, row: usize) -> Vec<TextCell> {
    let mut out = Vec::new();
    let mut used = 0_usize;
    crate::paint::visit_cells(line, |_, _, segment, width| {
        if let Some(ch) = segment.chars().next().filter(|_| width > 0) {
            out.push(TextCell { ch, row, start: used, end: used + width - 1 });
        }
        used = used.saturating_add(width);
        true
    });
    out
}

fn cell_at(cells: &[TextCell], row: usize, column: usize) -> Option<usize> {
    cells.iter().position(|cell| cell.row == row && cell.start <= column && column <= cell.end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    start: usize,
    end: usize,
}

impl Span {
    fn contains(self, index: usize) -> bool {
        index >= self.start && index <= self.end
    }
}

fn url_spans(cells: &[TextCell]) -> Vec<Span> {
    let chars: Vec<char> = cells.iter().map(|cell| cell.ch).collect();
    crate::ui::links::url_ranges(&chars).into_iter().map(|range| Span { start: range.start, end: range.end - 1 }).collect()
}

fn quoted_path_span(cells: &[TextCell], clicked: usize) -> Option<Span> {
    if matches!(cells.get(clicked)?.ch, '"' | '\'' | '`') {
        return None;
    }
    let escaped = |index: usize| {
        let mut slashes = 0;
        let mut at = index;
        while at > 0 && cells[at - 1].ch == '\\' {
            slashes += 1;
            at -= 1;
        }
        slashes % 2 == 1
    };
    for quote in ['"', '\'', '`'] {
        let mut open = None;
        for (index, cell) in cells.iter().enumerate() {
            if cell.ch != quote || escaped(index) {
                continue;
            }
            match open {
                Some(first) => {
                    if clicked > first && clicked < index && cells[first + 1..index].iter().any(|cell| cell.ch == '/') {
                        return Some(Span { start: first + 1, end: index - 1 });
                    }
                    open = None;
                }
                None => open = Some(index),
            }
        }
    }
    None
}

fn is_word_separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '|' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '!')
}

fn token_span(cells: &[TextCell], clicked: usize) -> Option<Span> {
    if is_word_separator(cells[clicked].ch) {
        return None;
    }
    let mut start = clicked;
    while start > 0 && !is_word_separator(cells[start - 1].ch) {
        start -= 1;
    }
    let mut end = clicked;
    while end + 1 < cells.len() && !is_word_separator(cells[end + 1].ch) {
        end += 1;
    }
    let leading = |ch: char| matches!(ch, '(' | '[' | '{' | '<' | '"' | '\'' | '`');
    let trailing = |ch: char| matches!(ch, ')' | ']' | '}' | '>' | '"' | '\'' | '`' | '.' | ',' | ';' | ':' | '!' | '?');
    while start <= end && leading(cells[start].ch) {
        start += 1;
    }
    if start < end && cells[end].ch == '$' && trailing(cells[end - 1].ch) {
        end -= 1;
    }
    while start <= end && trailing(cells[end].ch) {
        end = end.checked_sub(1)?;
    }
    Some(Span { start, end }).filter(|span| span.start <= span.end && span.contains(clicked))
}

pub(super) fn word_bounds(line: &str, column: usize) -> Option<(usize, usize)> {
    let cells = text_cells(line, 0);
    let clicked = cell_at(&cells, 0, column)?;
    let span = url_spans(&cells)
        .into_iter()
        .find(|span| span.contains(clicked))
        .or_else(|| quoted_path_span(&cells, clicked))
        .or_else(|| token_span(&cells, clicked))?;
    Some((cells[span.start].start, cells[span.end].end))
}

pub(super) fn line_rows(soft_wraps: &[bool], row: usize, rows: usize) -> (usize, usize) {
    let mut first = row;
    while first > 0 && soft_wraps.get(first - 1).copied().unwrap_or(false) {
        first -= 1;
    }
    let mut last = row;
    while last + 1 < rows && soft_wraps.get(last).copied().unwrap_or(false) {
        last += 1;
    }
    (first, last)
}

pub(super) fn plain_row(line: &str) -> String {
    let mut out = String::new();
    crate::paint::visit_cells(line, |_, _, segment, width| {
        if segment == "\t" {
            out.extend(std::iter::repeat_n(' ', width));
        } else if width > 0 {
            out.push_str(segment);
        }
        true
    });
    out
}

pub(super) fn section_rows(rows: &[String], soft_wraps: &[bool], at: usize) -> Option<(usize, usize)> {
    if at >= rows.len() {
        return None;
    }
    let loose = |row: usize| {
        if row > 0 && soft_wraps.get(row - 1).copied().unwrap_or(false) {
            return true;
        }
        let text = plain_row(&rows[row]);
        let text = text.trim_end();
        text.is_empty() || text.starts_with(' ')
    };
    let mut start = at;
    if loose(at) {
        while start > 0 {
            start -= 1;
            if !loose(start) {
                break;
            }
        }
    }
    let mut end = at;
    while end + 1 < rows.len() && loose(end + 1) {
        end += 1;
    }
    Some((start, end))
}

pub(super) fn section_text(rows: &[String], soft_wraps: &[bool], at: usize) -> Option<String> {
    let (start, end) = section_rows(rows, soft_wraps, at)?;
    span_text(rows, soft_wraps, start, end)
}

pub(super) fn span_text(rows: &[String], soft_wraps: &[bool], start: usize, end: usize) -> Option<String> {
    if start > end || end >= rows.len() {
        return None;
    }
    let from = CellPos { row: u16::try_from(start).ok()?, col: 0 };
    let to = CellPos { row: u16::try_from(end).ok()?, col: u16::MAX - 1 };
    let text = selection_text_mapped(rows, soft_wraps, &[], &[], &[], Some((from, to)))?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(super) fn tty_link_at(rows: &[String], soft_wraps: &[bool], row: usize, column: usize) -> Option<String> {
    let line = rows.get(row)?;
    if let Some(href) = osc8_href_at_column(line, column) {
        return (href.starts_with("http://") || href.starts_with("https://")).then_some(href);
    }
    let (first, last) = line_rows(soft_wraps, row, rows.len());
    let cells: Vec<TextCell> = (first..=last).flat_map(|at| text_cells(&rows[at], at)).collect();
    let clicked = cell_at(&cells, row, column)?;
    let span = url_spans(&cells).into_iter().find(|span| span.contains(clicked))?;
    Some(cells[span.start..=span.end].iter().map(|cell| cell.ch).collect())
}

fn update_hyperlink(text: &str, active: &mut Option<String>) {
    if !text.contains("\x1b]8;") {
        return;
    }
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some(end) = crate::paint::sequence_end(text, cursor) {
            if let Some(uri) = crate::paint::osc8_uri(&text[cursor..end]) {
                *active = (!uri.is_empty()).then(|| uri.to_owned());
            }
            cursor = end;
        } else {
            cursor += text[cursor..].chars().next().map_or(1, char::len_utf8);
        }
    }
}

pub(super) fn prefer_selection_copy<'a>(
    copy_on_select: bool,
    selected: Option<&'a str>,
) -> Option<&'a str> {
    if copy_on_select {
        None
    } else {
        selected.filter(|text| !text.is_empty())
    }
}

fn selection_columns(
    row: usize,
    start: CellPos,
    end: CellPos,
    line_width: usize,
) -> Option<(usize, usize)> {
    let start_row = usize::from(start.row);
    let end_row = usize::from(end.row);
    if row < start_row || row > end_row {
        return None;
    }
    let from = if row == start_row {
        usize::from(start.col)
    } else {
        0
    };
    let to = if row == end_row {
        usize::from(end.col).saturating_add(1)
    } else {
        line_width
    };
    let to = to.min(line_width.max(from));
    if to <= from {
        None
    } else {
        Some((from, to))
    }
}


pub(super) fn invert_cells(line: &str, start: usize, end: usize) -> String {
    let mut out = String::new();
    let mut used = 0_usize;
    let mut reversing = false;
    crate::paint::visit_cells(line, |prefix, body, segment, width| {
        if !prefix.is_empty() {
            if reversing {
                out.push_str(NO_REVERSE);
                reversing = false;
            }
            out.push_str(prefix);
        }
        let selected = width > 0 && used < end && used.saturating_add(width) > start;
        if selected != reversing {
            out.push_str(if selected { REVERSE } else { NO_REVERSE });
            reversing = selected;
        }
        if segment == "\t" {
            out.push_str("   ");
        } else if selected {
            crate::paint::append_selected(&mut out, body);
        } else {
            out.push_str(body);
        }
        used = used.saturating_add(width);
        true
    });
    if reversing {
        out.push_str(NO_REVERSE);
    }
    out
}

pub(super) fn clip_to_body(
    sel: Option<(CellPos, CellPos)>,
    body: usize,
) -> Option<(CellPos, CellPos)> {
    let (start, end) = sel?;
    if body == 0 || usize::from(start.row) >= body {
        return None;
    }
    let last = u16::try_from(body - 1).unwrap_or(u16::MAX);
    if end.row <= last {
        return Some((start, end));
    }
    Some((
        start,
        CellPos {
            row: last,
            col: u16::MAX,
        },
    ))
}

pub(super) fn restore_source(
    text: &str,
    sources: &[Option<std::sync::Arc<str>>],
    sel: Option<(CellPos, CellPos)>,
) -> String {
    let Some((start, end)) = sel else {
        return text.to_string();
    };
    let rows = usize::from(start.row)..=usize::from(end.row);
    let mut block: Option<&std::sync::Arc<str>> = None;
    for row in rows {
        match sources.get(row) {
            Some(Some(source)) => match block {
                None => block = Some(source),
                Some(current) if std::sync::Arc::ptr_eq(current, source) => {}
                Some(_) => return text.to_string(),
            },
            _ => return text.to_string(),
        }
    }
    let Some(source) = block else {
        return text.to_string();
    };
    let source_lines: Vec<&str> = source.lines().collect();
    let mut cursor = 0;
    let mut out = Vec::new();
    for line in text.split('\n') {
        let wanted = line.trim();
        let found = source_lines[cursor..]
            .iter()
            .position(|candidate| !wanted.is_empty() && same_source_line(candidate.trim(), wanted))
            .map(|offset| cursor + offset);
        match found {
            Some(index) => {
                out.push(source_lines[index].trim_end().to_string());
                cursor = index + 1;
            }
            None => out.push(line.to_string()),
        }
    }
    out.join("\n")
}

fn same_source_line(source: &str, painted: &str) -> bool {
    source == painted || list_line(source).is_some_and(|line| Some(line) == list_line(painted))
}

fn list_line(line: &str) -> Option<String> {
    let (marker, rest) = if line.starts_with(['☐', '☑']) {
        return list_line(&format!("• {line}"));
    } else if let Some(rest) = line.strip_prefix('•') {
        ("•".to_owned(), rest)
    } else if let Some(rest) = line.strip_prefix(['-', '*', '+']) {
        ("•".to_owned(), rest)
    } else {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        let delimiter = line.as_bytes().get(digits).copied();
        if digits == 0 || digits > 9 || !matches!(delimiter, Some(b'.' | b')')) {
            return None;
        }
        (line[..=digits].to_owned(), &line[digits + 1..])
    };
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = if let Some(task) = rest.strip_prefix("☐ ").or_else(|| rest.strip_prefix("[ ] ")) {
        format!("[ ] {}", task.trim_start())
    } else if let Some(task) = ["☑ ", "[x] ", "[X] "].iter().find_map(|box_| rest.strip_prefix(box_)) {
        format!("[x] {}", task.trim_start())
    } else {
        rest.to_owned()
    };
    Some(format!("{marker} {rest}"))
}

pub(super) fn invert_selection_line(
    line: &str,
    row: usize,
    sel: Option<(CellPos, CellPos)>,
) -> String {
    let Some((start, end)) = sel else {
        return line.to_string();
    };
    let width = cells(line);
    let Some((from, to)) = selection_columns(row, start, end, width) else {
        return line.to_string();
    };
    invert_cells(line, from, to)
}



pub(super) fn selection_text_mapped(frame: &[String], soft_wraps: &[bool], prefixes: &[usize], suffixes: &[String], tabs: &[Vec<crate::ui::layout::TabCell>], sel: Option<(CellPos, CellPos)>) -> Option<String> {
    let (start, end) = sel?;
    let mut text = String::new();
    let mut last_tab = None;
    for row in usize::from(start.row)..=usize::from(end.row) {
        if row > usize::from(start.row) && !soft_wraps.get(row - 1).copied().unwrap_or(false) {
            text.push('\n');
            last_tab = None;
        }
        let line = frame.get(row).map_or("", String::as_str);
        let width = cells(line);
        let Some((from, to)) = selection_columns(row, start, end, width) else {
            continue;
        };
        let from = from.max(prefixes.get(row).copied().unwrap_or(0));
        let mut part = String::new();
        let mut column = 0;
        let mut mapped_tabs = tabs.get(row).map(Vec::as_slice).unwrap_or(&[]).iter().peekable();
        crate::paint::visit_cells(line, |_, _, segment, width| {
            while mapped_tabs.peek().is_some_and(|tab| tab.column < column) { mapped_tabs.next(); }
            if width > 0 && column < to && column + width > from {
                if let Some(tab) = mapped_tabs.peek().filter(|tab| tab.column == column) {
                    if last_tab != Some(tab.source_offset) { part.push('\t'); }
                    last_tab = Some(tab.source_offset);
                } else {
                    part.push_str(segment);
                    last_tab = None;
                }
            }
            column += width;
            column < to
        });
        if soft_wraps.get(row).copied().unwrap_or(false) && row < usize::from(end.row) {
            text.push_str(&part);
        } else {
            text.push_str(part.trim_end_matches(' '));
        }
        if to >= width && from < to {
            if let Some(suffix) = suffixes.get(row) { text.push_str(suffix); }
        }
    }
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn selection_text_sources(
    frame: &[String], soft_wraps: &[bool], prefixes: &[usize], suffixes: &[String],
    tabs: &[Vec<crate::ui::layout::TabCell>],
    maps: &[Option<crate::ui::mapped_text::RowMap>],
    sources: &[Option<std::sync::Arc<str>>], sel: Option<(CellPos, CellPos)>,
) -> Option<String> {
    let (start, end) = sel?;
    let first = usize::from(start.row);
    let past = usize::from(end.row).saturating_add(1);
    if !(first..past).any(|row| maps.get(row).is_some_and(Option::is_some)) {
        let text = selection_text_mapped(frame, soft_wraps, prefixes, suffixes, tabs, sel)?;
        return Some(restore_source(&text, sources, sel));
    }
    let mut out = String::new();
    let mut previous: Option<(crate::ui::mapped_text::Source, std::ops::Range<usize>, usize, std::ops::Range<usize>)> = None;
    let mut row = first;
    while row < past {
        let Some(map) = maps.get(row).and_then(Option::as_ref) else {
            let legacy_start = row;
            while row < past && !maps.get(row).is_some_and(Option::is_some) { row += 1; }
            let legacy_end = row - 1;
            let from = if legacy_start == first { start } else { CellPos { row: legacy_start as u16, col: 0 } };
            let to = if legacy_end == usize::from(end.row) { end } else { CellPos { row: legacy_end as u16, col: u16::MAX } };
            if let Some(text) = selection_text_mapped(frame, soft_wraps, prefixes, suffixes, tabs, Some((from, to))) {
                let text = restore_source(&text, sources, Some((from, to)));
                append_field(&mut out, &text);
                previous = None;
            }
            continue;
        };
        let width = cells(frame.get(row).map_or("", String::as_str));
        let bounds = selection_columns(row, start, end, width).or_else(|| {
            let from = if row == first { usize::from(start.col) } else { 0 };
            (row < usize::from(end.row) && from <= width).then_some((from, width))
        });
        if let Some((from, to)) = bounds {
            for run in &map.runs {
                let selected = if run.cells.is_empty() {
                    let line_break = matches!(&run.source.text()[run.bytes.clone()], "\n" | "\r" | "\r\n");
                    (!line_break || row < usize::from(end.row)) && from <= run.cells.start && to >= run.cells.start
                } else {
                    run.cells.start < to && run.cells.end > from
                };
                if !selected { continue; }
                let text = &run.source.text()[run.bytes.clone()];
                let prior = previous.as_ref().filter(|(field, _, _, _)| field.same_field(&run.source));
                let repeated_tab = text == "\t" && prior.is_some_and(|(_, bytes, prior_row, prior_cells)|
                    *bytes == run.bytes && ((row == *prior_row && run.cells.start == prior_cells.end)
                        || (row == *prior_row + 1 && soft_wraps.get(*prior_row).copied().unwrap_or(false)
                            && run.cells.start == prefixes.get(row).copied().unwrap_or(0))));
                let same = prior.is_some_and(|(_, bytes, _, _)| run.bytes.start >= bytes.end);
                if repeated_tab {
                    previous = Some((run.source.clone(), run.bytes.clone(), row, run.cells.clone()));
                    continue;
                }
                if same { out.push_str(text); } else { append_field(&mut out, text); }
                previous = Some((run.source.clone(), run.bytes.clone(), row, run.cells.clone()));
            }
        }
        row += 1;
    }
    (!out.is_empty()).then_some(out)
}

fn append_field(out: &mut String, text: &str) {
    if text.is_empty() { return; }
    if !out.is_empty() && !out.ends_with(['\n', '\r']) && !text.starts_with(['\n', '\r']) {
        out.push('\n');
    }
    out.push_str(text);
}

