use crate::paint::{cells, format_tokens};
use crate::palette::{context_fill, styled, Style, RESET};
use crate::settings::WorkzoneSeparator;
use crate::status_style::Role;

#[derive(Clone, Copy)]
pub(crate) struct ContextUsage {
    pub(crate) used: u64,
    pub(crate) window: u64,
    pub(crate) threshold: Option<u64>,
}

pub(crate) fn separator_glyph(width: usize) -> Option<&'static str> {
    if width == 0 { return None; }
    crate::composer_style::workzone_separator().unwrap_or_else(|| {
        (crate::settings::workzone_separator() != WorkzoneSeparator::Off)
            .then(|| crate::glyphs::pick("─", "─", "-"))
    })
}

impl ContextUsage {
    pub(super) fn render(self, width: usize) -> Option<String> {
        if crate::settings::workzone_separator() != WorkzoneSeparator::Context {
            return None;
        }
        let glyph = separator_glyph(width)?;
        let Self { used, window, threshold } = self;
        if window == 0 {
            return None;
        }
        let percent = format!("ctx {}%", (u128::from(used) * 100 + u128::from(window) / 2) / u128::from(window));
        let full = format!("{percent}{}{}/{}", crate::glyphs::separator(), format_tokens(used), format_tokens(window));
        let (label, label_width) = if width >= 96 && cells(&full) < 22 {
            (full, 22)
        } else {
            (percent, 10)
        };
        let label_cells = cells(&label);
        let rail = width.checked_sub(label_width).filter(|&rail| rail >= 8 && label_cells < label_width)?;
        let position = |tokens: u64| {
            ((u128::from(tokens.min(window)) * rail as u128 + u128::from(window) / 2) / u128::from(window)) as usize
        };
        let filled = position(used);
        let segment = |start: usize, end: usize| {
            let filled = filled.saturating_sub(start).min(end - start);
            format!("{}{}", context_fill(&glyph.repeat(filled)), styled(&glyph.repeat(end - start - filled), Style::Border))
        };
        let rule = if let Some(at) = threshold.filter(|&tokens| tokens > 0 && tokens < window).map(position) {
            let at = at.min(rail - 1);
            let tick = styled(crate::glyphs::pick("┃", "┃", "|"), Style::Metadata);
            format!("{}{tick}{}", segment(0, at), segment(at + 1, rail))
        } else {
            segment(0, rail)
        };
        let style = if used > window { Style::Status(Role::Attention) } else { Style::Dim };
        let gap = " ".repeat(label_width - label_cells);
        Some(format!("{RESET}{rule}{gap}{}{RESET}", styled(&label, style)))
    }
}
