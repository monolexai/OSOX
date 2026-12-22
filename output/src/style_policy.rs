use crate::{Color, Modifier, Style};

const EXACT_FOREGROUND: u16 = 1 << 15;
const _: () = assert!(Modifier::all().bits() & EXACT_FOREGROUND == 0);

fn annotation() -> Modifier { Modifier::from_bits_retain(EXACT_FOREGROUND) }

pub fn exact_foreground(mut style: Style, color: Color) -> Style {
    style.fg = Some(color);
    style.add_modifier.insert(annotation());
    style.sub_modifier.remove(annotation());
    style
}

pub fn foreground_is_exact(style: Style) -> bool {
    style.fg.is_some() && style.add_modifier.contains(annotation())
}

pub fn patch_style(base: Style, overlay: Style) -> Style {
    let exact = if overlay.fg.is_some() { foreground_is_exact(overlay) }
        else { foreground_is_exact(base) && !overlay.sub_modifier.contains(annotation()) };
    let mut result = base.patch(overlay);
    result.add_modifier.set(annotation(), exact);
    result.sub_modifier.remove(annotation());
    result
}

pub fn visual_style(mut style: Style) -> Style {
    style.add_modifier.remove(annotation());
    style.sub_modifier.remove(annotation());
    style
}

