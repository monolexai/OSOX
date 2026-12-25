//! Extracted from Codex 0.154.0 tui/src/markdown_render.rs:1248-1453.
//! Apache-2.0; see ../LICENSE (at vendor/codex/LICENSE).
//! Adaptation: free functions and public(crate) metric fields; no terminal types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableColumnKind { Narrative, TokenHeavy, Compact }
#[derive(Clone, Debug)]
pub(crate) struct TableColumnMetrics {
    pub max_width: usize,
    pub header_token_width: usize,
    pub body_token_width: usize,
    pub kind: TableColumnKind,
}

pub(crate) fn compute_column_widths(metrics: &[TableColumnMetrics], available_width: Option<usize>) -> Option<Vec<usize>> {
    let min_column_width = 3usize;
    let mut widths: Vec<usize> = metrics.iter().map(|col| col.max_width.max(min_column_width)).collect();
    let Some(max_width) = available_width else { return Some(widths); };
    let minimum_total = metrics.len() * min_column_width;
    if max_width < minimum_total { return None; }
    let mut floors: Vec<usize> = metrics.iter().map(|col| preferred_column_floor(col, min_column_width)).collect();
    let floor_total: usize = floors.iter().sum();
    if floor_total > max_width {
        let minimums = vec![min_column_width; floors.len()];
        shrink_columns(&mut floors, &minimums, metrics, floor_total - max_width);
    }
    let total_width: usize = widths.iter().sum();
    if total_width > max_width {
        let remaining = shrink_columns(&mut widths, &floors, metrics, total_width - max_width);
        if remaining > 0 { return None; }
    }
    Some(widths)
}

fn preferred_column_floor(metrics: &TableColumnMetrics, min_column_width: usize) -> usize {
    let token_target = match metrics.kind {
        TableColumnKind::Narrative | TableColumnKind::TokenHeavy => 16,
        TableColumnKind::Compact => metrics.header_token_width.max(metrics.body_token_width.min(16)),
    };
    token_target.max(min_column_width).min(metrics.max_width)
}

fn shrink_columns(widths: &mut [usize], floors: &[usize], metrics: &[TableColumnMetrics], mut amount: usize) -> usize {
    for kind in [TableColumnKind::TokenHeavy, TableColumnKind::Narrative, TableColumnKind::Compact] {
        let slack_total = widths.iter().enumerate().filter(|(idx, _)| metrics[*idx].kind == kind)
            .map(|(idx, width)| width.saturating_sub(floors[idx])).sum::<usize>();
        let to_remove = amount.min(slack_total);
        if to_remove == 0 { continue; }
        let mut low = 0usize;
        let mut high = widths.iter().enumerate().filter(|(idx, _)| metrics[*idx].kind == kind)
            .map(|(idx, width)| width.saturating_sub(floors[idx])).max().unwrap_or(0);
        while low < high {
            let cap = low + (high - low) / 2;
            let removed = widths.iter().enumerate().filter(|(idx, _)| metrics[*idx].kind == kind)
                .map(|(idx, width)| width.saturating_sub(floors[idx]).saturating_sub(cap)).sum::<usize>();
            if removed > to_remove { low = cap + 1; } else { high = cap; }
        }
        let cap = low;
        let mut removed = 0usize;
        for (idx, width) in widths.iter_mut().enumerate() {
            if metrics[idx].kind != kind { continue; }
            let reduction = width.saturating_sub(floors[idx]).saturating_sub(cap);
            *width -= reduction;
            removed += reduction;
        }
        let mut remainder = to_remove - removed;
        for (idx, width) in widths.iter_mut().enumerate() {
            if remainder == 0 { break; }
            if metrics[idx].kind == kind && width.saturating_sub(floors[idx]) == cap { *width -= 1; remainder -= 1; }
        }
        amount -= to_remove;
        if amount == 0 { break; }
    }
    amount
}
