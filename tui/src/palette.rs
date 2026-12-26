use crate::theme::Colour;
use lib_terminal_io::style::{Attribute, SetAttribute, SetBackgroundColor, SetForegroundColor};

pub(crate) const DIVIDER: &str = "│";

pub(crate) const RESET: &str = "\x1b[0m";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    Status(crate::status_style::Role),
    WorkingPulse(u8),
    Normal,
    Key,
    Dim,
    Metadata,
    Accent,
    Selected,
    Done,
    Stopped,
    Error,
    Border,
    BorderAccent,
    OverlayBorder,
    Tone(Colour, bool),
}

impl Style {
    fn open(self) -> String {
        self.open_on(None)
    }

    pub(crate) fn beside(self) -> Self {
        match self {
            Self::Tone(colour, _) => Self::Tone(colour, false),
            _ => Self::Dim,
        }
    }

    fn open_on(self, surface: Option<Colour>) -> String {
        if !colour_allowed() { return String::new(); }
        use crate::ui::text_style::{self,Level};
        if let Self::Status(role) = self {
            return crate::color256::role_over(role,surface);
        }
        if let Self::WorkingPulse(step) = self {
            return crate::color256::working_breath_over(step, surface);
        }
        let theme = crate::theme::current();
        match self {
            Self::Status(_) | Self::WorkingPulse(_) => unreachable!("status palette handled above"),
            Self::Normal => text_style::prefix(Level::Primary,surface,surface.is_some()),
            Self::Key => format!("{}{}", text_style::prefix(Level::Primary,surface,surface.is_some()), SetAttribute(Attribute::Bold)),
            Self::Dim => text_style::prefix(Level::Secondary,surface,surface.is_some()),
            Self::Metadata => text_style::prefix(Level::Tertiary,surface,surface.is_some()),
            Self::Accent => if crate::theme::role_exact("ui.accent") { foreground(theme.accent) }
                else { crate::color256::theme_text(theme.accent,surface) },
            Self::Selected => format!("{}{}", text_style::prefix(Level::Primary,Some(theme.selected_bg),true), background(theme.selected_bg)),
            Self::Done => crate::color256::role(crate::status_style::Role::Complete),
            Self::Stopped => crate::color256::role(crate::status_style::Role::Interrupted),
            Self::Error => if crate::theme::role_exact("ui.error") { foreground(theme.error) }
                else { crate::color256::theme_text(theme.error, surface) },
            Self::Border => foreground(quiet_border_colour()),
            Self::BorderAccent => foreground(theme.border_accent),
            Self::OverlayBorder => text_style::prefix(Level::Tertiary,surface,surface.is_some()),
            Self::Tone(colour, false) => crate::color256::theme_text(colour, surface),
            Self::Tone(colour, true) => format!("{}{}", crate::color256::theme_text(colour, surface), SetAttribute(Attribute::Bold)),
        }
    }
}

fn hex_of((r, g, b): (u8, u8, u8)) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

fn quiet_border_colour() -> Colour {
    let theme = crate::theme::current();
    if crate::theme::role_exact("ui.border") {
        return theme.border_muted;
    }
    if let Some(border) = crate::ui::text_style::rgb(theme.border_muted) {
        let bg = crate::color256::surface();
        return Colour::hex(lib_theme::mix_in_oklab(hex_of(border), hex_of(bg), 0.38));
    }
    match crate::theme::status_appearance() {
        crate::theme::Appearance::Dark => Colour::Index(237),
        crate::theme::Appearance::Light => Colour::Index(252),
    }
}

pub(crate) fn context_fill(text: &str) -> String {
    let accent = crate::theme::current().accent;
    let rgb = crate::ui::text_style::rgb;
    let colour = match (rgb(quiet_border_colour()), rgb(accent)) {
        (Some(border), Some(accent)) => Colour::hex(lib_theme::mix_in_oklab(
            hex_of(border), hex_of(accent), 0.62,
        )),
        _ => accent,
    };
    colour_text(text, colour)
}

pub(crate) fn foreground(colour: Colour) -> String {
    if !colour_allowed() { return String::new(); }
    if let Colour::Rgb(r,g,b) = colour { return crate::color256::foreground((r,g,b)); }
    crate::color256::project(colour).terminal_color().map_or_else(String::new, |color| SetForegroundColor(color).to_string())
}

pub(crate) fn background(colour: Colour) -> String {
    if !colour_allowed() { return String::new(); }
    if let Colour::Rgb(r,g,b) = colour { return crate::color256::background((r,g,b)); }
    crate::color256::project(colour).terminal_color().map_or_else(String::new, |color| SetBackgroundColor(color).to_string())
}

pub(crate) fn tinted(text: &str, colour: Colour) -> String {
    if !colour_allowed() {
        return text.to_owned();
    }
    let fill = background(colour);
    if fill.is_empty() {
        return text.to_owned();
    }
    let reopened = text.replace(RESET, &format!("{RESET}{fill}"));
    format!("{fill}{reopened}{RESET}")
}

pub(crate) fn styled(text: &str, style: Style) -> String {
    let open = style.open();
    if open.is_empty() {
        return text.to_owned();
    }
    format!("{open}{text}{RESET}")
}

pub(crate) fn styled_on(text: &str, style: Style, bg: Option<Colour>, bold: bool) -> String {
    if !colour_allowed() {
        return text.to_owned();
    }
    let fill = if style == Style::Selected { String::new() } else { bg.map_or_else(String::new, background) };
    let open = style.open_on(bg);
    let weight = if bold && style != Style::Key { "\x1b[1m" } else { "" };
    if open.is_empty() && fill.is_empty() && weight.is_empty() {
        return text.to_owned();
    }
    let reopened = text.replace(RESET, &format!("{RESET}{fill}{open}{weight}"));
    format!("{fill}{open}{weight}{reopened}{RESET}")
}

pub(crate) fn colour_on(text: &str, colour: Colour, bg: Option<Colour>, bold: bool) -> String {
    if !colour_allowed() {
        return text.to_owned();
    }
    let fill = bg.map_or_else(String::new, background);
    let fg = crate::color256::theme_text(colour, bg);
    let weight = if bold { "\x1b[1m" } else { "" };
    if fg.is_empty() && fill.is_empty() && weight.is_empty() {
        return text.to_owned();
    }
    let reopened = text.replace(RESET, &format!("{RESET}{fill}{fg}{weight}"));
    format!("{fill}{fg}{weight}{reopened}{RESET}")
}

pub(crate) fn thread_colour(id: &str) -> Colour {
    crate::color256::thread_colour(id)
}

pub(crate) fn colour_text(text: &str, colour: Colour) -> String {
    let open = foreground(colour);
    if open.is_empty() {
        return text.to_owned();
    }
    format!("{open}{text}{RESET}")
}

pub(crate) fn active_tab(text: &str) -> String {
    if !colour_allowed() {
        return format!("[{text}]");
    }
    let theme = crate::theme::current();
    let fill = background(theme.selected_bg);
    if fill.is_empty() {
        return format!("{}{text}{RESET}", SetAttribute(Attribute::Bold));
    }
    let ink = crate::ui::text_style::prefix(crate::ui::text_style::Level::Primary, Some(theme.selected_bg), true);
    format!("{fill}{ink}{} {text} {RESET}", SetAttribute(Attribute::Bold))
}

pub(crate) fn on_selection(text: &str, style: Style) -> String {
    if !colour_allowed() { return text.to_owned(); }
    let surface = crate::theme::current().selected_bg;
    let selected = if style==Style::Selected {String::new()} else {background(surface)};
    format!("{}{selected}{text}{RESET}", style.open_on(Some(surface)))
}

pub(crate) fn divider(style: Style) -> String {
    if style == Style::BorderAccent {
        let theme = crate::theme::current();
        let base = quiet_border_colour();
        let colour = match (
            crate::ui::text_style::rgb(base),
            crate::ui::text_style::rgb(theme.border_accent),
        ) {
            (Some(base), Some(accent)) => {
                Colour::hex(lib_theme::mix_in_oklab(hex_of(base), hex_of(accent), 0.22))
            }
            _ => match crate::theme::status_appearance() {
                crate::theme::Appearance::Dark => Colour::Index(242),
                crate::theme::Appearance::Light => Colour::Index(245),
            },
        };
        return colour_text(DIVIDER, colour);
    }
    styled(DIVIDER, style)
}

pub(crate) fn scrollbar_glyph(thumb: bool) -> &'static str {
    if thumb {
        crate::glyphs::pick("▕", "▕", "|")
    } else {
        crate::glyphs::pick("▕", "▕", ":")
    }
}

pub(crate) fn scrollbar_cell(thumb: bool) -> String {
    let theme = crate::theme::current();
    let border = quiet_border_colour();
    let colour = if thumb {
        match (crate::ui::text_style::rgb(theme.scrollbar_thumb), crate::ui::text_style::rgb(border)) {
            (Some(thumb_rgb), Some(border_rgb)) => {
                Colour::hex(lib_theme::mix_in_oklab(hex_of(thumb_rgb), hex_of(border_rgb), 0.45))
            }
            _ => match crate::theme::status_appearance() {
                crate::theme::Appearance::Dark => Colour::Index(241),
                crate::theme::Appearance::Light => Colour::Index(247),
            },
        }
    } else {
        match crate::ui::text_style::rgb(theme.scrollbar_track) {
            Some(track_rgb) => {
                Colour::hex(lib_theme::mix_in_oklab(hex_of(track_rgb), hex_of(crate::color256::surface()), 0.82))
            }
            None => match crate::theme::status_appearance() {
                crate::theme::Appearance::Dark => Colour::Index(234),
                crate::theme::Appearance::Light => Colour::Index(254),
            },
        }
    };
    colour_text(scrollbar_glyph(thumb), colour)
}

pub(crate) fn provider_badge_text(provider: &str, flavor: &str, text: &str, brand: Colour, selected: bool) -> String {
    if !colour_allowed() { return text.to_owned(); }
    let surface = selected.then(|| crate::theme::current().selected_bg);
    let bg = surface.map_or_else(String::new, background);
    let fg = crate::color256::badge_foreground(provider, flavor, brand, surface);
    format!("{fg}{bg}{text}{RESET}")
}

pub(crate) fn chip_pair(text: &str, brand: Colour, ink: Colour) -> String {
    if !colour_allowed() {return text.to_owned();}
    let fill=if brand==Colour::Default {"\x1b[49m".into()} else {background(brand)};
    let ink=if ink==Colour::Default {"\x1b[39m".into()} else {foreground(ink)};
    format!("{fill}{ink}{text}{RESET}")
}

pub(crate) fn padded_chip_pair(text: &str, brand: Colour, ink: Colour, selected: bool) -> String {
    if !colour_allowed() {return format!("▐{text}▌");}
    let surround=if selected {background(crate::theme::current().selected_bg)} else {String::new()};
    let cap=if brand==Colour::Default {"\x1b[39m".into()} else {foreground(brand)};
    format!("{RESET}{surround}{cap}▐{}{RESET}{surround}{cap}▌{RESET}",chip_pair(text,brand,ink))
}

pub(crate) fn colour_allowed() -> bool {
    !crate::color256::plain() && environment_allows_colour()
}

fn environment_allows_colour() -> bool {
    static ALLOWS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWS.get_or_init(read_environment)
}

fn read_environment() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::env::var("TERM").as_deref() != Ok("dumb")
}

