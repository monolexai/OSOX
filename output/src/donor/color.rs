pub(crate) fn is_light(bg: (u8, u8, u8)) -> bool {
    let (r, g, b) = bg;
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 > 128.0
}

pub(crate) fn perceptual_distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    fn linear(c: u8) -> f32 {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    fn xyz(rgb: (u8, u8, u8)) -> (f32, f32, f32) {
        let (r, g, b) = (linear(rgb.0), linear(rgb.1), linear(rgb.2));
        (
            r * 0.4124 + g * 0.3576 + b * 0.1805,
            r * 0.2126 + g * 0.7152 + b * 0.0722,
            r * 0.0193 + g * 0.1192 + b * 0.9505,
        )
    }
    fn lab(v: (f32, f32, f32)) -> (f32, f32, f32) {
        fn f(t: f32) -> f32 {
            if t > 0.008856 {
                t.powf(1.0 / 3.0)
            } else {
                7.787 * t + 16.0 / 116.0
            }
        }
        let (x, y, z) = (f(v.0 / 0.95047), f(v.1), f(v.2 / 1.08883));
        (116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z))
    }
    let a = lab(xyz(a));
    let b = lab(xyz(b));
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}
