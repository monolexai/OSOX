use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Boundary {
    pub line: usize,
    pub content_cells: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    History { line: usize, from_cell: usize, to_cell: usize, prefix_cells: usize, settled: bool },
    Notice { index: usize },
    Band { index: usize },
    Blank,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OwnedRow {
    pub text: String,
    pub plain: String,
    pub owner: Owner,
}

impl OwnedRow {
    pub(super) fn blank() -> Self {
        OwnedRow { text: String::new(), plain: String::new(), owner: Owner::Blank }
    }

    pub(super) fn is_settled(&self) -> bool {
        matches!(self.owner, Owner::History { settled: true, .. } | Owner::Notice { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PushSource {
    ScrollThrough,
    Overflow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pushed {
    pub line: Option<usize>,
    pub from_cell: usize,
    pub to_cell: usize,
    pub width: usize,
    pub source: PushSource,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ScreenModel {
    pub width: usize,
    pub height: usize,
    pub rows: Vec<OwnedRow>,
    pub boundary: Boundary,
    pub push_log: Vec<Pushed>,
    pub caret: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Fit {
    pub scroll_through: usize,
}

pub(super) fn rewrap_count(text: &str, gutter: usize, width: usize) -> usize {
    if width == 0 {
        return 1;
    }
    if gutter + crate::paint::cells(text) == 0 {
        return 1;
    }
    crate::paint::wrap_rows(&format!("{}{text}", " ".repeat(gutter)), width).len().max(1)
}

pub(super) fn rewrapped_total(rows: &[String], gutter: usize, width: usize) -> usize {
    rows.iter().map(|row| rewrap_count(row, gutter, width)).sum()
}

pub(super) fn rows_above_caret(rows: &[String], caret_row: usize, caret_col: usize, gutter: usize, width: usize) -> usize {
    if rows.is_empty() {
        return 0;
    }
    let caret_row = caret_row.min(rows.len() - 1);
    let above: usize = rows[..caret_row].iter().map(|row| rewrap_count(row, gutter, width)).sum();
    let clean = crate::paint::ansi_strip(&rows[caret_row]);
    let before = crate::paint::truncate_cells(&clean, caret_col);
    let cell = clean.get(before.len()..).and_then(|rest| rest.graphemes(true).next()).unwrap_or("X");
    let segments = if width == 0 { 1 } else { crate::paint::wrap_rows(&format!("{}{before}{cell}", " ".repeat(gutter)), width).len() };
    above + segments.saturating_sub(1)
}

pub(super) fn resolve_witness(net: i64, growth: usize, total: usize) -> Option<(usize, usize)> {
    match net.signum() {
        0 => Some((0, 0)),
        1 => {
            let pulled = usize::try_from(net).ok()?;
            (pulled <= growth).then_some((pulled, 0))
        }
        _ => {
            let overflowed = usize::try_from(net.checked_neg()?).ok()?;
            (overflowed <= total).then_some((0, overflowed))
        }
    }
}

pub(super) fn overflow_without_witness(total: usize, height: usize) -> usize {
    total.saturating_sub(height)
}

pub(super) fn pushed_pieces(rows: &[OwnedRow], count: usize, gutter: usize, width: usize, source: PushSource) -> Vec<Pushed> {
    let mut pieces = Vec::new();
    let mut left = count;
    for row in rows {
        if left == 0 {
            break;
        }
        let segments = crate::paint::wrap_rows(&format!("{}{}", " ".repeat(gutter), row.text), width);
        let held = segments.len().max(1);
        let taken = left.min(held);
        left -= taken;
        match row.owner {
            Owner::History { line, from_cell, to_cell, prefix_cells, .. } => {
                let range = to_cell.saturating_sub(from_cell);
                let consumed = if taken == held {
                    range
                } else {
                    let carried: usize = segments.iter().take(taken).map(|(text, _)| crate::paint::cells(text)).sum();
                    carried.saturating_sub(prefix_cells).min(range)
                };
                pieces.push(Pushed { line: Some(line), from_cell, to_cell: from_cell + consumed, width, source });
            }
            Owner::Notice { .. } => pieces.push(Pushed { line: None, from_cell: 0, to_cell: 0, width, source }),
            Owner::Band { .. } | Owner::Blank => {}
        }
    }
    pieces
}

pub(super) fn advance_boundary(boundary: &mut Boundary, pieces: &[Pushed]) {
    for piece in pieces {
        let Some(line) = piece.line else { continue };
        if line > boundary.line {
            *boundary = Boundary { line, content_cells: piece.to_cell };
        } else if line == boundary.line {
            boundary.content_cells = boundary.content_cells.max(piece.to_cell);
        }
    }
}

pub(super) fn fit(rows: &[OwnedRow], band_rows: usize, height: usize) -> Fit {
    let excess = (rows.len() + band_rows).saturating_sub(height);
    Fit { scroll_through: excess.min(rows.len()) }
}

