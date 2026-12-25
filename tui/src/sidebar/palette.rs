pub(super) use crate::palette::{colour_allowed, padded_chip_pair, provider_badge_text, scrollbar_cell, Style};
use crate::palette;

fn paint(text: &str, style: Style, selected: bool) -> String {
    if !colour_allowed() { return text.to_owned(); }
    let theme = crate::theme::current();
    if style == Style::Border && selected {
        let ink = crate::ui::text_style::rail(Some(theme.selected_bg));
        return format!("{ink}{}{text}{}", palette::background(theme.selected_bg), palette::RESET);
    }
    if selected { palette::on_selection(text, style) } else { palette::styled(text, style) }
}

pub(super) fn styled(text: &str, style: Style) -> String {
    paint(text, style, style == Style::Selected)
}

pub(super) fn on_selection(text: &str, style: Style) -> String {
    paint(text, style, true)
}

pub(super) fn current(text: &str) -> String {
    if !colour_allowed() { return text.to_owned(); }
    let fill = palette::background(crate::theme::current_row_bg());
    if fill.is_empty() { return text.to_owned(); }
    let reopened = text.replace(palette::RESET, &format!("{}{fill}", palette::RESET)).replace("\x1b[49m", &fill);
    format!("{fill}{reopened}{}", palette::RESET)
}

