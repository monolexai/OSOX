use super::{Colour, Theme};
use lib_theme::surface::{SurfaceRoles, SurfaceTheme};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};

pub(super) fn themes() -> &'static [SurfaceTheme] {
    static THEMES: OnceLock<Vec<SurfaceTheme>> = OnceLock::new();
    THEMES.get_or_init(lib_theme::surface::catalogue)
}

pub(super) fn find(name: &str) -> Option<Theme> {
    let source = themes().iter().find(|theme| theme.id == name)?;
    let mut theme = super::builtin(if source.mode == "light" {
        "light"
    } else {
        "dark"
    })?;
    let r = source.roles;
    theme.name = source.id.clone();
    theme.surface = Some(Arc::new(source.clone()));
    theme.text = Colour::hex(r.text);
    theme.muted = Colour::hex(r.muted);
    theme.dim = Colour::hex(r.dim);
    theme.accent = Colour::hex(r.accent);
    theme.border_muted = Colour::hex(r.border);
    theme.border_accent = Colour::hex(r.accent);
    theme.selected_text = Colour::hex(r.selected_text);
    theme.selected_bg = Colour::hex(r.selection);
    theme.success = Colour::hex(r.success);
    theme.error = Colour::hex(r.error);
    theme.scrollbar_track = Colour::hex(r.border);
    theme.scrollbar_thumb = Colour::hex(r.dim);
    theme.bash_mode = Colour::hex(r.success);
    let [_, red, green, blue] = source.background.to_be_bytes();
    theme.composer_bg = Colour::Default;
    theme.user_message_bg = super::prompt_bg_over((red, green, blue));
    theme.thinking_off = Colour::hex(r.border);
    theme.thinking_minimal = Colour::hex(r.muted);
    theme.thinking_low = Colour::hex(r.working);
    theme.thinking_medium = Colour::hex(r.current);
    theme.thinking_high = Colour::hex(r.keyword);
    theme.thinking_xhigh = Colour::hex(lib_theme::mix_in_oklab(r.keyword, r.text, 0.18));
    theme.thinking_max = Colour::hex(lib_theme::mix_in_oklab(r.keyword, r.text, 0.35));
    Some(theme)
}

pub(super) fn syntax() -> Option<ox_output::SyntaxPalette> {
    let current = super::current();
    for_theme(&current, crate::color256::truecolor(), crate::color256::surface())
}

pub(super) fn for_theme(current: &Theme, truecolor: bool, background: (u8,u8,u8)) -> Option<ox_output::SyntaxPalette> {
    let theme = current.surface.as_ref()?;
    let original = theme.roles;
    let rgb = |value| value;
    if truecolor {
        return Some(palette(original, theme.diff_remove_syntax, rgb));
    }
    type Entry = (SurfaceRoles, u32, SurfaceRoles);
    static PROJECTED: OnceLock<Mutex<VecDeque<Entry>>> = OnceLock::new();
    let (r, g, b) = background;
    let background = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
    let cache = PROJECTED.get_or_init(Mutex::default);
    let found = cache.lock().ok().and_then(|cache| {
        cache
            .iter()
            .find(|(source, bg, _)| *source == original && *bg == background)
            .map(|(_, _, roles)| *roles)
    });
    let roles = found.unwrap_or_else(|| {
        let roles = original.indexed(background);
        if let Ok(mut cache) = cache.lock() {
            if cache.len() >= 8 {
                cache.pop_front();
            }
            cache.push_back((original, background, roles));
        }
        roles
    });
    Some(palette(roles, theme.diff_remove_syntax, |index| {
        lib_theme::surface::xterm_rgb(index as u8)
    }))
}

fn palette(roles: SurfaceRoles, remove_syntax: bool, rgb: impl Fn(u32) -> u32) -> ox_output::SyntaxPalette {
    ox_output::SyntaxPalette {
        text: rgb(roles.punctuation),
        comment: rgb(roles.comment),
        keyword: rgb(roles.keyword),
        string: rgb(roles.string),
        number: rgb(roles.number),
        function: rgb(roles.function),
        type_name: rgb(roles.type_name),
        attribute: rgb(roles.attribute),
        diff_added: rgb(roles.diff_add_background),
        diff_removed: rgb(roles.diff_remove_background),
        diff_added_word: rgb(roles.diff_add_word_background),
        diff_removed_word: rgb(roles.diff_remove_word_background),
        diff_removed_text: rgb(roles.diff_remove_text),
        diff_removed_syntax: remove_syntax,
    }
}

