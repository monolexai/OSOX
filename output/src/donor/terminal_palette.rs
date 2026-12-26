use ratatui::style::Color;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StdoutColorLevel {
    TrueColor,
    Ansi256,
    Ansi16,
    Unknown,
}

pub fn stdout_color_level() -> StdoutColorLevel {
    super::diff_context::current().color_level
}
pub fn default_bg() -> Option<(u8, u8, u8)> {
    super::diff_context::current().background
}
pub fn rgb_color((r, g, b): (u8, u8, u8)) -> Color {
    Color::Rgb(r, g, b)
}
pub fn indexed_color(index: u8) -> Color {
    Color::Indexed(index)
}

pub static XTERM_COLORS: LazyLock<Vec<(u8, u8, u8)>> = LazyLock::new(|| {
    let mut colors = vec![
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let levels = [0, 95, 135, 175, 215, 255];
    for r in levels {
        for g in levels {
            for b in levels {
                colors.push((r, g, b));
            }
        }
    }
    for i in 0..24 {
        let v = 8 + i * 10;
        colors.push((v, v, v));
    }
    colors
});
