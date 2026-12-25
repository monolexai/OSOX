use super::{Appearance, Colour};

pub(super) fn subtle(background: Option<(u8, u8, u8)>, truecolor: bool) -> Colour {
    let Some(background) = background else {
        return Colour::Default;
    };
    let target = super::composer_bg_over(background);
    if truecolor {
        return target;
    }
    let Colour::Rgb(r, g, b) = target else {
        return Colour::Default;
    };
    let index = ox_output::ansi256_index((r, g, b));
    let emitted = ox_output::ansi256_rgb(index);
    if suitable_indexed_fill(background, emitted) {
        Colour::Index(index)
    } else {
        Colour::Default
    }
}

fn lab((r, g, b): (u8, u8, u8)) -> lib_theme::OklabColor {
    lib_theme::hex_to_oklab((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
}

fn suitable_indexed_fill(background: (u8, u8, u8), emitted: (u8, u8, u8)) -> bool {
    if emitted == background || ox_output::color_contrast(background, emitted) > 1.35 {
        return false;
    }
    let base = lab(background);
    let candidate = lab(emitted);
    let correct_direction =
        match Appearance::of_background(background.0, background.1, background.2) {
            Appearance::Dark => candidate.l > base.l,
            Appearance::Light => candidate.l < base.l,
        };
    if !correct_direction {
        return false;
    }
    let base_chroma = base.a.hypot(base.b);
    let candidate_chroma = candidate.a.hypot(candidate.b);
    if base_chroma < 0.01 {
        return candidate_chroma < 0.01;
    }
    if !(0.65..=1.5).contains(&(candidate_chroma / base_chroma)) {
        return false;
    }
    let hue = (base.b.atan2(base.a) - candidate.b.atan2(candidate.a)).abs();
    hue.min(std::f32::consts::TAU - hue) <= 15.0_f32.to_radians()
}

