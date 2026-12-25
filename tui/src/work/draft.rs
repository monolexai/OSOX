use crate::paint::cells;
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const MARK: &str = "❯ ";

const TAB: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) row: usize,
    pub(crate) col: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Layout {
    rows: Vec<String>,
    stops: Vec<(usize, Cell)>,
    origin: usize,
}

pub(crate) fn prefix() -> String {
    let pad=crate::settings::editor_pad();
    crate::composer_style::prefix(pad).unwrap_or_else(||format!("{}{MARK}"," ".repeat(pad)))
}

pub(crate) fn max_rows(height: usize) -> usize {
    let native=(height * 3 / 10).clamp(1, 12);
    crate::composer_style::chrome().map_or(native,|chrome|native.clamp(usize::from(chrome.min_rows),usize::from(chrome.max_rows)))
}

pub(crate) fn normalize(text: &str) -> Cow<'_, str> {
    let clean = |value: &str| {
        value
            .replace("\r\n", "\n")
            .chars()
            .map(|ch| if ch == '\r' { '\n' } else { ch })
            .filter(|ch| *ch == '\n' || *ch == '\t' || !ch.is_control())
            .collect::<String>()
    };
    if text
        .chars()
        .any(|ch| ch == '\r' || (ch.is_control() && ch != '\n' && ch != '\t'))
    {
        Cow::Owned(clean(text))
    } else {
        Cow::Borrowed(text)
    }
}

pub(crate) fn layout(text: &str, width: usize) -> Layout {
    layout_with(text, width, None)
}

pub(crate) fn layout_marked(text: &str, width: usize, marks: &[crate::composer_notes::Mark]) -> Layout {
    layout_styled(text, width, None, marks)
}

fn mark_code(from: u8, to: u8) -> &'static str {
    match (from, to) {
        (_, 0) => "\x1b[22;24m",
        (2, 1) => "\x1b[22m",
        (_, 1) => "\x1b[4m",
        _ => "\x1b[1;4m",
    }
}

fn close_mark(row: &mut String, style: &mut u8) {
    if *style != 0 {
        row.push_str(mark_code(*style, 0));
        *style = 0;
    }
}

pub(crate) fn layout_with(text: &str, width: usize, placeholder: Option<&str>) -> Layout {
    layout_styled(text, width, placeholder, &[])
}

fn layout_styled(text: &str, width: usize, placeholder: Option<&str>, marks: &[crate::composer_notes::Mark]) -> Layout {
    let marks = if crate::palette::colour_allowed() { marks } else { &[] };
    let mut style = 0u8;
    let prefix = prefix();
    let origin = cells(&prefix);
    let indent = crate::composer_style::continuation(origin);
    let inner = width.saturating_sub(origin+crate::composer_style::right_cells()).max(1);
    let mut rows = Vec::new();
    let mut row = prefix;
    let mut col = origin;
    let mut index = 0;
    let mut stops = vec![(0, Cell { row: 0, col: origin })];
    for segment in text.graphemes(true) {
        let at = index;
        index += segment.chars().count();
        if segment == "\n" {
            close_mark(&mut row, &mut style);
            rows.push(std::mem::replace(&mut row, indent.clone()));
            col = origin;
        } else {
            let mut advance = if segment == "\t" {
                TAB - (col - origin) % TAB
            } else {
                cells(segment)
            };
            if col + advance > origin + inner && col > origin {
                close_mark(&mut row, &mut style);
                rows.push(std::mem::replace(&mut row, indent.clone()));
                col = origin;
                if segment == "\t" {
                    advance = TAB;
                }
            }
            let wanted = marks.iter().filter(|mark| mark.start <= at && at < mark.end)
                .map(|mark| if mark.on { 2 } else { 1 }).max().unwrap_or(0);
            if wanted != style {
                row.push_str(mark_code(style, wanted));
                style = wanted;
            }
            if segment == "\t" {
                row.push_str(&" ".repeat(advance));
            } else {
                row.push_str(segment);
            }
            col += advance;
        }
        stops.push((
            index,
            Cell {
                row: rows.len(),
                col,
            },
        ));
    }
    close_mark(&mut row, &mut style);
    if text.is_empty() {
        if let Some(hint) = placeholder.filter(|hint| !hint.is_empty()) {
            row.push_str(&crate::ui::text_style::paint(&crate::paint::truncate_cells(hint, inner),
                crate::ui::text_style::Level::Tertiary,Some(crate::theme::composer_background()),false,false));
        }
    }
    rows.push(row);
    let rows=rows.into_iter().map(|row|crate::composer_style::finish_row(row,width)).collect();
    Layout {
        rows,
        stops,
        origin,
    }
}

impl Layout {
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn origin(&self) -> usize {
        self.origin
    }

    pub(crate) fn caret(&self, cursor: usize) -> Cell {
        let at = match self.stops.binary_search_by_key(&cursor, |(index, _)| *index) {
            Ok(at) => at,
            Err(0) => 0,
            Err(at) => at - 1,
        };
        let cell = self.stops[at].1;
        debug_assert!(cell.row < self.rows.len(), "caret row outside the draft");
        debug_assert!(
            cell.col <= cells(&self.rows[cell.row]),
            "caret column past the painted row"
        );
        cell
    }

    pub(crate) fn index_at(&self, row: usize, col: usize) -> usize {
        let mut best = None;
        let mut first = None;
        for (index, cell) in &self.stops {
            if cell.row > row {
                break;
            }
            if cell.row < row {
                continue;
            }
            if first.is_none() {
                first = Some(*index);
            }
            if cell.col <= col {
                best = Some(*index);
            }
        }
        best.or(first).unwrap_or(0)
    }

    pub(crate) fn window(&self, cap: usize, caret: Cell) -> usize {
        let cap = cap.max(1);
        let last_start = self.rows.len().saturating_sub(cap);
        let from_caret = (caret.row + 1).saturating_sub(cap);
        let start = if from_caret > last_start {
            last_start
        } else {
            from_caret
        };
        debug_assert!(
            caret.row >= start && caret.row < start + cap,
            "window must contain the caret row"
        );
        start
    }

    pub(crate) fn visible(&self, cap: usize, caret: Cell) -> (usize, Vec<String>) {
        let start = self.window(cap, caret);
        let end = (start + cap.max(1)).min(self.rows.len());
        let mut rows: Vec<String> = self.rows[start..end].to_vec();
        if let Some(first) = rows.first_mut() {
            *first = self.marked(first);
        }
        (start, rows)
    }

    fn marked(&self, row: &str) -> String {
        let prefix = prefix();
        if row.starts_with(&prefix) {
            return row.to_string();
        }
        let indent = crate::composer_style::continuation(self.origin);
        match row.strip_prefix(&indent) {
            Some(rest) => format!("{prefix}{rest}"),
            None => row.to_string(),
        }
    }
}

