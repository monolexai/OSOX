use crate::theme::{Colour, TextOrigin};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level { Primary, Secondary, Tertiary }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Separation { Three, Two, One, UnknownSurface, HostOwned, Explicit }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub colors: [Colour; 3],
    pub origins: [TextOrigin; 3],
    pub background: Option<(u8, u8, u8)>,
    pub truecolor: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Ramp {
    pub colors: [Colour; 3],
    pub separation: Separation,
}

pub(crate) fn rgb(color: Colour) -> Option<(u8, u8, u8)> {
    match color {
        Colour::Rgb(r,g,b) => Some((r,g,b)),
        Colour::Index(i) if i >= 16 => Some(ox_output::ansi256_rgb(i)),
        _ => None,
    }
}

fn hex((r,g,b): (u8,u8,u8)) -> u32 { (u32::from(r)<<16) | (u32::from(g)<<8) | u32::from(b) }
fn lightness(rgb: (u8,u8,u8)) -> f64 { f64::from(lib_theme::hex_to_oklab(hex(rgb)).l) }

fn projected(color: Colour, truecolor: bool) -> Colour {
    match color {
        Colour::Rgb(r,g,b) if !truecolor => Colour::Index(ox_output::ansi256_index((r,g,b))),
        other => other,
    }
}

fn explicit(color: Colour, bg: Option<(u8,u8,u8)>, truecolor: bool) -> Colour {
    let output = projected(color, truecolor);
    let (Some(fg), Some(bg)) = (rgb(output), bg) else { return output };
    if ox_output::color_contrast(fg,bg) >= 4.5 { return output; }
    if truecolor { Colour::hex(lib_theme::surface::readable(hex(fg),hex(bg),4.5)) }
    else if let Colour::Index(i) = output { Colour::Index(ox_output::readable_ansi256(i,bg)) }
    else { output }
}

fn explicit_for(request: &Request, index: usize) -> Colour {
    if request.origins[index] == TextOrigin::Canonical { projected(request.colors[index], request.truecolor) }
    else { explicit(request.colors[index], request.background, request.truecolor) }
}

fn candidates(truecolor: bool) -> Vec<(Colour, f64)> {
    let mut seen = std::collections::BTreeSet::new();
    (0u16..=255).filter_map(|n| {
        let color = if truecolor { Colour::Rgb(n as u8,n as u8,n as u8) }
            else if n >= 16 { Colour::Index(n as u8) } else { return None };
        let value = rgb(color)?;
        (value.0==value.1 && value.1==value.2 && seen.insert(value))
            .then(|| (color,lightness(value)))
    }).collect()
}

pub(crate) fn resolve(request: &Request) -> Ramp {
    let mut targets = [0.0;3];
    let mut generated = [false;3];
    for i in 0..3 {
        if let Some(value) = rgb(request.colors[i]) {
            targets[i] = lightness(value);
            generated[i] = !request.origins[i].explicit();
        }
    }
    if !generated.iter().any(|v| *v) {
        return Ramp { colors: std::array::from_fn(|index| explicit_for(request,index)),
            separation: if request.origins.iter().any(|o| o.explicit()) { Separation::Explicit } else { Separation::HostOwned } };
    }
    let brighter = request.background.map_or(targets[0]>=targets[2],|bg|
        ox_output::color_contrast((255,255,255),bg) >= ox_output::color_contrast((0,0,0),bg));
    let mut values = candidates(request.truecolor).into_iter().filter(|(c,_)| request.background.is_none_or(|bg|
        ox_output::color_contrast(rgb(*c).unwrap(),bg)>=4.5
            && (lightness(rgb(*c).unwrap())>lightness(bg))==brighter)).collect::<Vec<_>>();
    values.sort_by(|a,b| if brighter { b.1.total_cmp(&a.1) } else { a.1.total_cmp(&b.1) });
    let count = values.len();
    let separation = match count { 0|1 => Separation::One, 2 => Separation::Two, _ => Separation::Three };
    let selected = if count < 3 {
        [0, count.saturating_sub(1), count.saturating_sub(1)]
    } else {
        let possible = (1..count-1).map(|j|
            (values[0].1-values[j].1).abs().min((values[j].1-values[count-1].1).abs()))
            .fold(0.0f64,f64::max);
        let gap = possible.min(0.06);
        let distance = |i: usize, role: usize| (values[i].1-targets[role]).powi(2);
        let mut best = (f64::INFINITY,[0,1,2]);
        for middle in 1..count-1 {
            let first = (0..middle).filter(|&i| (values[i].1-values[middle].1).abs()+1e-9>=gap)
                .min_by(|&a,&b| distance(a,0).total_cmp(&distance(b,0)));
            let last = (middle+1..count).filter(|&i| (values[i].1-values[middle].1).abs()+1e-9>=gap)
                .min_by(|&a,&b| distance(a,2).total_cmp(&distance(b,2)));
            if let (Some(first),Some(last)) = (first,last) {
                let score=distance(first,0)+distance(middle,1)+distance(last,2);
                if score<best.0 { best=(score,[first,middle,last]); }
            }
        }
        best.1
    };
    Ramp { colors: std::array::from_fn(|i| if generated[i] { values[selected[i]].0 }
        else { explicit_for(request,i) }),
        separation:if request.background.is_none() {Separation::UnknownSurface}
            else if request.origins.iter().any(|o| o.explicit()) {Separation::Explicit} else {separation} }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key { request: Request, generation: u64, foreground: Option<(u8,u8,u8)>, depth: u8 }
static CACHE: Mutex<Vec<(Key,Ramp)>> = Mutex::new(Vec::new());

pub(crate) fn ramp(background: Option<Colour>, selected: bool) -> Ramp {
    let (theme,origins,generation) = crate::theme::presentation();
    let truecolor=crate::color256::truecolor();
    let bg=match background {
        None|Some(Colour::Default) => crate::theme::terminal_background(),
        Some(color) => rgb(projected(color,truecolor)),
    };
    let key=Key { request: Request {
        colors: [if selected { theme.selected_text } else { theme.text },theme.muted,theme.dim],
        origins: [origins[if selected {3} else {0}],origins[1],origins[2]], background:bg,truecolor,
    },generation,foreground:crate::theme::terminal_foreground(),depth:crate::color256::depth_key() };
    if let Ok(cache)=CACHE.lock() { if let Some((_,ramp))=cache.iter().find(|(k,_)| *k==key) { return ramp.clone(); } }
    let mut ramp=resolve(&key.request);
    if crate::color256::ansi16() || crate::color256::plain() {
        ramp.colors = ramp.colors.map(crate::color256::project);
        ramp.separation = if ramp.colors[0] == ramp.colors[1] && ramp.colors[1] == ramp.colors[2] { Separation::One }
            else if ramp.colors[0] == ramp.colors[1] || ramp.colors[1] == ramp.colors[2] || ramp.colors[0] == ramp.colors[2] { Separation::Two }
            else { Separation::Three };
    }
    if let Ok(mut cache)=CACHE.lock() {
        if cache.len()>=16 { cache.remove(0); }
        cache.push((key,ramp.clone()));
    }
    ramp
}

pub(crate) fn prefix(level: Level, background: Option<Colour>, selected: bool) -> String {
    if !crate::palette::colour_allowed() { return String::new(); }
    crate::palette::foreground(ramp(background,selected).colors[level as usize])
}

pub(crate) fn paint(text: &str, level: Level, background: Option<Colour>, selected: bool, bold: bool) -> String {
    if !crate::palette::colour_allowed() { return text.to_owned(); }
    let weight=if bold { "\x1b[1m" } else { "" };
    let style=format!("{}{}{weight}",background.map(crate::palette::background).unwrap_or_default(),prefix(level,background,selected));
    if style.is_empty() { return text.to_owned(); }
    let restored=text.replace(crate::palette::RESET,&format!("{}{style}",crate::palette::RESET));
    format!("{style}{restored}{}",crate::palette::RESET)
}

pub(crate) fn rail(background: Option<Colour>) -> String {
    let (theme,_,_)=crate::theme::presentation();
    if crate::theme::role_exact("ui.border") { return crate::palette::foreground(theme.border_muted); }
    let Some(target)=rgb(theme.dim) else { return crate::palette::foreground(theme.border_muted) };
    let truecolor=crate::color256::truecolor();
    let background=background.and_then(|c| rgb(projected(c,truecolor))).or_else(crate::theme::terminal_background);
    crate::palette::foreground(rail_colour(RailKey { background, target, truecolor }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RailKey { background: Option<(u8,u8,u8)>, target: (u8,u8,u8), truecolor: bool }
static RAILS: Mutex<Vec<(RailKey,Colour)>> = Mutex::new(Vec::new());

fn rail_colour(key: RailKey) -> Colour {
    rail_colour_in(&RAILS, key)
}

fn rail_colour_in(rails: &Mutex<Vec<(RailKey,Colour)>>, key: RailKey) -> Colour {
    if let Ok(kept)=rails.lock() { if let Some((_,color))=kept.iter().find(|(k,_)| *k==key) { return *color; } }
    let target=lightness(key.target);
    let color=candidates(key.truecolor).into_iter().filter(|(c,_)| key.background.is_none_or(|b| ox_output::color_contrast(rgb(*c).unwrap(),b)>=1.8))
        .min_by(|a,b| (a.1-target).abs().total_cmp(&(b.1-target).abs())).unwrap().0;
    if let Ok(mut kept)=rails.lock() {
        if kept.len()>=16 { kept.remove(0); }
        kept.push((key,color));
    }
    color
}

