use ratatui::style::{Modifier, Style};

pub(crate) fn table_separator_style() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}
