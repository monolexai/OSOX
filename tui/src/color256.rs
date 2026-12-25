use std::sync::atomic::{AtomicU8, Ordering};

static DEPTH: AtomicU8 = AtomicU8::new(1);

pub(crate) fn configure_depth(depth: lib_presentation::ColorDepth) {
    use lib_presentation::ColorDepth;
    DEPTH.store(match depth { ColorDepth::Truecolor => 2, ColorDepth::Ansi16 => 0, ColorDepth::Plain => 3, _ => 1 }, Ordering::Relaxed);
}
pub(crate) fn truecolor() -> bool { DEPTH.load(Ordering::Relaxed) == 2 }
pub(crate) fn plain() -> bool { DEPTH.load(Ordering::Relaxed) == 3 }
pub(crate) fn ansi16() -> bool { DEPTH.load(Ordering::Relaxed) == 0 }
pub(crate) fn depth_key() -> u8 { DEPTH.load(Ordering::Relaxed) }

pub(crate) fn project(colour: crate::theme::Colour) -> crate::theme::Colour {
    use crate::theme::Colour;
    match colour {
        _ if plain() => Colour::Default,
        Colour::Rgb(r,g,b) if ansi16() => Colour::Index(ox_output::ansi16_index((r,g,b))),
        Colour::Rgb(r,g,b) if !truecolor() => Colour::Index(ox_output::ansi256_index((r,g,b))),
        Colour::Index(index) if ansi16() && index >= 16 => Colour::Index(ox_output::ansi16_index(ox_output::ansi256_rgb(index))),
        other => other,
    }
}

pub(crate) fn code(rgb: (u8, u8, u8), background: bool) -> String {
    let plane = if background { 48 } else { 38 };
    if truecolor() { format!("{plane};2;{};{};{}", rgb.0, rgb.1, rgb.2) }
    else { format!("{plane};5;{}", if ansi16() { ox_output::ansi16_index(rgb) } else { ox_output::ansi256_index(rgb) }) }
}

pub(crate) fn foreground(rgb: (u8, u8, u8)) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    format!("\x1b[{}m", code(rgb, false))
}

pub(crate) fn native_foreground(color: lib_terminal_io::style::Color) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    match color {
        lib_terminal_io::style::Color::Rgb { r, g, b } => foreground((r,g,b)),
        lib_terminal_io::style::Color::AnsiValue(index) if ansi16() && index >= 16 =>
            foreground(ox_output::ansi256_rgb(index)),
        color => lib_terminal_io::style::SetForegroundColor(color).to_string(),
    }
}

pub(crate) fn syntax_color(color: ox_output::Color, exact: bool, background: Option<ox_output::Color>) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    if !exact {
        if let ox_output::Color::Rgb(r,g,b) = color {
            let background = background.and_then(|color| match color {
                ox_output::Color::Rgb(r,g,b) => Some((r,g,b)),
                ox_output::Color::Indexed(index) if index >= 16 => Some(ox_output::ansi256_rgb(index)),
                _ => None,
            });
            return syntax_foreground_over((r,g,b),background);
        }
    }
    format!("\x1b[{}m",crate::ui::markdown_output::color_code(color,false))
}

pub(crate) fn syntax_foreground_over(rgb: (u8, u8, u8), background: Option<(u8,u8,u8)>) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    if truecolor() {
        let Some(bg) = background else { return foreground(rgb) };
        let hex = |(r,g,b): (u8,u8,u8)| (u32::from(r)<<16) | (u32::from(g)<<8) | u32::from(b);
        let [_,r,g,b] = lib_theme::surface::readable(hex(rgb), hex(bg), 4.5).to_be_bytes();
        return foreground((r,g,b));
    }
    let bg = background.map(|bg| ox_output::ansi256_rgb(ox_output::ansi256_index(bg))).unwrap_or_else(surface);
    let index = if ansi16() { ox_output::ansi16_index(rgb) }
        else { ox_output::readable_ansi256(ox_output::ansi256_index(rgb), bg) };
    format!("\x1b[38;5;{index}m")
}

pub(crate) fn theme_text(colour: crate::theme::Colour, background: Option<crate::theme::Colour>) -> String {
    use crate::theme::Colour;
    if !crate::palette::colour_allowed() { return String::new(); }
    if matches!(colour,Colour::Default|Colour::Index(0..=15)) { return crate::palette::foreground(colour); }
    let bg=match background {
        None|Some(Colour::Default)=>crate::theme::terminal_background(),
        Some(Colour::Rgb(r,g,b))=>Some(if truecolor() {(r,g,b)} else {ox_output::ansi256_rgb(ox_output::ansi256_index((r,g,b)))}),
        Some(Colour::Index(i)) if i>=16=>Some(ox_output::ansi256_rgb(i)),
        _=>None,
    };
    if truecolor() {
        let value=if let (Colour::Rgb(r,g,b),Some(bg))=(colour,bg) {
            let hex=|(r,g,b):(u8,u8,u8)| (u32::from(r)<<16)|(u32::from(g)<<8)|u32::from(b);
            Colour::hex(lib_theme::surface::readable(hex((r,g,b)),hex(bg),4.5))
        } else {colour};
        return crate::palette::foreground(value);
    }
    let index=match colour {
        Colour::Rgb(r,g,b)=>ox_output::ansi256_index((r,g,b)),
        Colour::Index(index)=>index,
        Colour::Default=>return String::new(),
    };
    let index=if ansi16() { ox_output::ansi16_index(ox_output::ansi256_rgb(index)) }
        else { bg.map_or(index,|bg| ox_output::readable_ansi256(index,bg)) };
    format!("\x1b[38;5;{index}m")
}
pub(crate) fn background(rgb: (u8, u8, u8)) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    format!("\x1b[{}m", code(rgb, true))
}

pub(crate) fn surface() -> (u8, u8, u8) {
    crate::theme::terminal_background().unwrap_or_else(|| match crate::theme::status_appearance() {
        crate::theme::Appearance::Dark => (40, 44, 52),
        crate::theme::Appearance::Light => (255, 255, 255),
    })
}

pub(crate) fn blend(from: (u8, u8, u8), to: (u8, u8, u8), weight: f64) -> (u8, u8, u8) {
    let mix = |from: u8, to: u8| (f64::from(from) + (f64::from(to) - f64::from(from)) * weight).round() as u8;
    (mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
}

pub(crate) fn text() -> (u8, u8, u8) {
    let own = crate::ui::text_style::rgb(crate::ui::text_style::ramp(None, false).colors[0]);
    own.or_else(crate::theme::terminal_foreground).unwrap_or_else(|| match crate::theme::status_appearance() {
        crate::theme::Appearance::Dark => (229, 229, 229),
        crate::theme::Appearance::Light => (38, 38, 38),
    })
}

const NEAR: (u8, u8, u8) = (255, 122, 77);
const MIDWAY: (u8, u8, u8) = (160, 90, 224);
const FAR: (u8, u8, u8) = (63, 124, 255);

fn hue(distance: f64) -> (u8, u8, u8) {
    if distance < 0.5 { blend(NEAR, MIDWAY, distance * 2.0) } else { blend(MIDWAY, FAR, distance * 2.0 - 1.0) }
}

pub(crate) fn folder_name(distance: f64) -> (u8, u8, u8) {
    blend(text(), hue(distance), 0.62)
}

pub(crate) fn folder_title(distance: f64) -> (u8, u8, u8) {
    blend(blend(text(), hue(distance), 0.3), surface(), 0.15)
}

const BADGE_DARK: [u8; 16] = [173, 174, 175, 181, 180, 179, 144, 108, 151, 115, 109, 73, 152, 110, 146, 140];
const BADGE_LIGHT: [u8; 16] = [131, 132, 133, 95, 130, 94, 101, 65, 29, 66, 30, 24, 67, 61, 60, 97];

fn surface_rgb(background: Option<crate::theme::Colour>) -> (u8, u8, u8) {
    use crate::theme::Colour;
    match background {
        Some(Colour::Rgb(r, g, b)) => (r, g, b),
        Some(Colour::Index(index)) if index >= 16 => ox_output::ansi256_rgb(index),
        _ => surface(),
    }
}

fn nearest_in(rgb: (u8, u8, u8), table: &[u8]) -> u8 {
    table.iter().copied().min_by_key(|index| {
        let (cr, cg, cb) = ox_output::ansi256_rgb(*index);
        let sq = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        sq(rgb.0, cr) + sq(rgb.1, cg) + sq(rgb.2, cb)
    }).unwrap_or(table[0])
}

pub(crate) fn badge_index(provider: &str, flavor: &str, brand: crate::theme::Colour, appearance: crate::theme::Appearance) -> u8 {
    use crate::theme::{Appearance, Colour};
    if provider == "oxv1" && (flavor.is_empty() || crate::live::is_oxv1_flavor(flavor)) {
        return match appearance { Appearance::Dark => 109, Appearance::Light => 30 };
    }
    let named = match (provider, appearance) {
        ("claude", Appearance::Dark) => Some(173),
        ("claude", Appearance::Light) => Some(131),
        ("mcode", Appearance::Dark) => Some(174),
        ("mcode", Appearance::Light) => Some(132),
        ("copilot", Appearance::Dark) => Some(175),
        ("copilot", Appearance::Light) => Some(133),
        ("opencode", Appearance::Dark) => Some(181),
        ("opencode", Appearance::Light) => Some(95),
        ("ox", Appearance::Dark) => Some(180),
        ("ox", Appearance::Light) => Some(130),
        ("kilo", Appearance::Dark) => Some(179),
        ("kilo", Appearance::Light) => Some(94),
        ("cursor", Appearance::Dark) => Some(144),
        ("cursor", Appearance::Light) => Some(101),
        ("aider", Appearance::Dark) => Some(108),
        ("aider", Appearance::Light) => Some(65),
        ("grok", Appearance::Dark) => Some(151),
        ("grok", Appearance::Light) => Some(29),
        ("antigravity", Appearance::Dark) => Some(115),
        ("antigravity", Appearance::Light) => Some(66),
        ("warp", Appearance::Dark) => Some(73),
        ("warp", Appearance::Light) => Some(24),
        ("cline", Appearance::Dark) => Some(152),
        ("cline", Appearance::Light) => Some(66),
        ("pi", Appearance::Dark) => Some(110),
        ("pi", Appearance::Light) => Some(67),
        ("muse", Appearance::Dark) => Some(146),
        ("muse", Appearance::Light) => Some(60),
        ("dsh", Appearance::Dark) => Some(104),
        ("dsh", Appearance::Light) => Some(61),
        ("omp", Appearance::Dark) => Some(140),
        ("omp", Appearance::Light) => Some(97),
        ("hermes", Appearance::Dark) => Some(139),
        ("hermes", Appearance::Light) => Some(96),
        ("codex", Appearance::Dark) => Some(145),
        ("codex", Appearance::Light) => Some(242),
        ("terminal" | "shell", Appearance::Dark) => Some(245),
        ("terminal" | "shell", Appearance::Light) => Some(243),
        _ => None,
    };
    if let Some(index) = named {
        return index;
    }
    let table = match appearance {
        Appearance::Dark => &BADGE_DARK,
        Appearance::Light => &BADGE_LIGHT,
    };
    match brand {
        Colour::Rgb(r, g, b) => nearest_in((r, g, b), table),
        Colour::Index(index) if index >= 16 => nearest_in(ox_output::ansi256_rgb(index), table),
        _ if !provider.is_empty() => {
            let hash = provider.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |acc, byte| {
                (acc ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
            table[(hash % table.len() as u64) as usize]
        }
        _ => match appearance { Appearance::Dark => 145, Appearance::Light => 242 },
    }
}

pub(crate) fn badge_foreground(provider: &str, flavor: &str, brand: crate::theme::Colour, background: Option<crate::theme::Colour>) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    let index = badge_index(provider, flavor, brand, crate::theme::status_appearance());
    let index = readable_over(index, background);
    format!("\x1b[38;5;{index}m")
}

pub(crate) fn badge_rgb(provider: &str, flavor: &str, brand: crate::theme::Colour) -> (u8, u8, u8) {
    ox_output::ansi256_rgb(badge_index(provider, flavor, brand, crate::theme::status_appearance()))
}

pub(crate) fn thread_colour(id: &str) -> crate::theme::Colour {
    let table = match crate::theme::status_appearance() {
        crate::theme::Appearance::Dark => &BADGE_DARK,
        crate::theme::Appearance::Light => &BADGE_LIGHT,
    };
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |acc, byte| {
        (acc ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    crate::theme::Colour::Index(table[(hash % table.len() as u64) as usize])
}

pub(crate) fn readable_over(index: u8, background: Option<crate::theme::Colour>) -> u8 {
    if ansi16() { ox_output::ansi16_index(ox_output::ansi256_rgb(index)) }
    else { ox_output::readable_ansi256(index, surface_rgb(background)) }
}

pub(crate) fn role(role: crate::status_style::Role) -> String {
    role_over(role,None)
}

pub(crate) fn role_over(role: crate::status_style::Role, background: Option<crate::theme::Colour>) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    if crate::theme::role_exact(crate::theme::status_id(role)) {
        if let Some(color) = crate::theme::status_color(role) {
            return crate::palette::foreground(color);
        }
    }
    let raw = role.index(crate::theme::status_appearance());
    let index = if matches!(role, crate::status_style::Role::Ready | crate::status_style::Role::Unavailable) && background.is_none() {
        if ansi16() { ox_output::ansi16_index(ox_output::ansi256_rgb(raw)) } else { raw }
    } else {
        readable_over(raw, background)
    };
    format!("\x1b[38;5;{index}m")
}

pub(crate) fn working_breath_over(step: u8, background: Option<crate::theme::Colour>) -> String {
    use crate::{status_style::Role, theme::Colour};
    if step == crate::status_style::BREATH_PEAK || !crate::palette::colour_allowed() {
        return role_over(Role::Working, background);
    }
    let exact = crate::theme::role_exact(crate::theme::status_id(Role::Working));
    let color = if exact {
        crate::theme::status_color(Role::Working)
    } else {
        None
    }.unwrap_or(Colour::Index(Role::Working.index(crate::theme::status_appearance())));
    let rgb = match color {
        Colour::Rgb(r, g, b) => (r, g, b),
        Colour::Index(index) if index >= 16 => ox_output::ansi256_rgb(index),
        _ => return role_over(Role::Working, background),
    };
    let bg = surface_rgb(background);
    let weight = crate::status_style::breath_weight(step);
    let blend = |fg: u8, bg: u8| (f64::from(bg) + (f64::from(fg) - f64::from(bg)) * weight).round() as u8;
    let blended = (blend(rgb.0, bg.0), blend(rgb.1, bg.1), blend(rgb.2, bg.2));
    if exact {
        return syntax_foreground_over(blended, Some(bg));
    }
    let index = if ansi16() { ox_output::ansi16_index(blended) }
        else { ox_output::readable_ansi256(ox_output::ansi256_index(blended), bg) };
    format!("\x1b[38;5;{index}m")
}

pub(crate) fn muted(text: &str) -> String {
    if text.is_empty() || !crate::palette::colour_allowed() { return text.to_owned(); }
    format!("{}{text}\x1b[39m", muted_prefix())
}

pub(crate) fn muted_prefix() -> String {
    crate::ui::text_style::prefix(crate::ui::text_style::Level::Secondary,None,false)
}

