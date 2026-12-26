use lib_terminal_io::style::Color;
use serde_json::{Map, Value};
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};
mod bundle;
mod composer;
mod preferences;
mod files;
mod resolved;
mod watch;
mod catalog;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    Default,
    Index(u8),
    Rgb(u8, u8, u8),
}

impl Colour {
    #[must_use]
    pub const fn hex(value: u32) -> Self {
        let [_, r, g, b] = value.to_be_bytes();
        Self::Rgb(r, g, b)
    }

    #[must_use]
    pub fn terminal_color(self) -> Option<Color> {
        match self {
            Self::Default => None,
            Self::Index(index) => Some(Color::AnsiValue(index)),
            Self::Rgb(r, g, b) => Some(Color::Rgb { r, g, b }),
        }
    }

    #[must_use]
    pub fn output(self) -> Option<ox_output::Color> {
        match self {
            Self::Default => None,
            Self::Index(index) => Some(ox_output::Color::Indexed(index)),
            Self::Rgb(r, g, b) => Some(ox_output::Color::Rgb(r, g, b)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    #[must_use]
    pub fn of_background(r: u8, g: u8, b: u8) -> Self {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        let luminance = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
        if (luminance + 0.05) * (luminance + 0.05) < 0.0525 { Self::Dark } else { Self::Light }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub surface: Option<Arc<lib_theme::surface::SurfaceTheme>>,
    pub text: Colour,
    pub muted: Colour,
    pub dim: Colour,
    pub accent: Colour,
    pub border_muted: Colour,
    pub border_accent: Colour,
    pub selected_text: Colour,
    pub selected_bg: Colour,
    pub success: Colour,
    pub error: Colour,
    pub scrollbar_track: Colour,
    pub scrollbar_thumb: Colour,
    pub thinking_off: Colour,
    pub thinking_minimal: Colour,
    pub thinking_low: Colour,
    pub thinking_medium: Colour,
    pub thinking_high: Colour,
    pub thinking_xhigh: Colour,
    pub thinking_max: Colour,
    pub bash_mode: Colour,
    pub composer_bg: Colour,
    pub user_message_bg: Colour,
}

pub const ROLES: &[&str] = &[
    "text", "muted", "dim", "accent", "borderMuted", "borderAccent", "selectedText", "selectedBg",
    "success", "error", "scrollbarTrack", "scrollbarThumb", "thinkingOff", "thinkingMinimal",
    "thinkingLow", "thinkingMedium", "thinkingHigh", "thinkingXhigh", "thinkingMax", "bashMode",
    "composerBg", "userMessageBg",
];

pub const BUILTIN: &[&str] = &["terminal", "dark", "light"];

const DARK: &str = include_str!("theme/dark.json");
const LIGHT: &str = include_str!("theme/light.json");

impl Theme {
    #[must_use]
    pub fn terminal() -> Self {
        Self {
            name: "terminal".into(),
            surface: None,
            text: Colour::Default,
            muted: Colour::Index(7),
            dim: Colour::Index(8),
            accent: Colour::Index(14),
            border_muted: Colour::Index(238),
            border_accent: Colour::Index(14),
            selected_text: Colour::Index(15),
            selected_bg: Colour::Index(4),
            success: Colour::Index(10),
            error: Colour::Index(9),
            scrollbar_track: Colour::Index(235),
            scrollbar_thumb: Colour::Index(242),
            thinking_off: Colour::hex(0x50_50_50),
            thinking_minimal: Colour::hex(0x6e_6e_6e),
            thinking_low: Colour::hex(0x5f_87_af),
            thinking_medium: Colour::hex(0x81_a2_be),
            thinking_high: Colour::hex(0xb2_94_bb),
            thinking_xhigh: Colour::hex(0xd1_83_e8),
            thinking_max: Colour::hex(0xff_5f_ff),
            bash_mode: Colour::hex(0xb5_bd_68),
            composer_bg: Colour::Default,
            user_message_bg: Colour::Default,
        }
    }

    #[must_use]
    pub fn thinking(&self, level: &str) -> Colour {
        match level {
            "minimal" => self.thinking_minimal,
            "low" => self.thinking_low,
            "medium" => self.thinking_medium,
            "high" => self.thinking_high,
            "xhigh" => self.thinking_xhigh,
            "max" => self.thinking_max,
            _ => self.thinking_off,
        }
    }

    pub fn role_mut(&mut self, role: &str) -> Option<&mut Colour> {
        Some(match role {
            "text" => &mut self.text,
            "muted" => &mut self.muted,
            "dim" => &mut self.dim,
            "accent" => &mut self.accent,
            "borderMuted" => &mut self.border_muted,
            "borderAccent" => &mut self.border_accent,
            "selectedText" => &mut self.selected_text,
            "selectedBg" => &mut self.selected_bg,
            "success" => &mut self.success,
            "error" => &mut self.error,
            "scrollbarTrack" => &mut self.scrollbar_track,
            "scrollbarThumb" => &mut self.scrollbar_thumb,
            "thinkingOff" => &mut self.thinking_off,
            "thinkingMinimal" => &mut self.thinking_minimal,
            "thinkingLow" => &mut self.thinking_low,
            "thinkingMedium" => &mut self.thinking_medium,
            "thinkingHigh" => &mut self.thinking_high,
            "thinkingXhigh" => &mut self.thinking_xhigh,
            "thinkingMax" => &mut self.thinking_max,
            "bashMode" => &mut self.bash_mode,
            "composerBg" => &mut self.composer_bg,
            "userMessageBg" => &mut self.user_message_bg,
            _ => return None,
        })
    }

    pub fn parse(body: &str, base: &Self) -> Result<Self, String> {
        let value = lib_presentation::strict_json::decode(body.as_bytes(), lib_presentation::MAX_THEME_BYTES)
            .map_err(|error| format!("not JSON: {error}"))?;
        let object = value.as_object().ok_or("a theme is a JSON object")?;
        let vars = match object.get("vars") {
            None => None,
            Some(Value::Object(vars)) => Some(vars),
            Some(_) => return Err("\"vars\" is not an object".into()),
        };
        let colors = object.get("colors").and_then(Value::as_object).ok_or("a theme names its colours under \"colors\"")?;
        let mut theme = base.clone();
        if let Some(name) = object.get("name").and_then(Value::as_str) {
            name.clone_into(&mut theme.name);
        }
        for (role, value) in colors {
            if let Some(slot) = theme.role_mut(role) {
                *slot = colour(value, vars, &mut Vec::new()).map_err(|error| format!("{role}: {error}"))?;
            }
        }
        theme.follow_selected_text(colors);
        Ok(theme)
    }

    fn follow_selected_text(&mut self, colors: &Map<String, Value>) {
        let named = |role: &str| colors.contains_key(role);
        if !named("selectedText") && (named("text") || named("selectedBg")) {
            self.selected_text = self.text;
        }
    }
}

fn colour(value: &Value, vars: Option<&Map<String, Value>>, seen: &mut Vec<String>) -> Result<Colour, String> {
    match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|index| u8::try_from(index).ok())
            .map(Colour::Index)
            .ok_or_else(|| format!("{number} is no palette index (0-255)")),
        Value::String(text) if text.is_empty() => Ok(Colour::Default),
        Value::String(text) if text.starts_with('#') => {
            let digits = &text[1..];
            if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(format!("\"{text}\" is not \"#rrggbb\""));
            }
            u32::from_str_radix(digits, 16).map(Colour::hex).map_err(|error| error.to_string())
        }
        Value::String(name) => {
            if seen.contains(name) {
                return Err(format!("the variable \"{name}\" refers to itself"));
            }
            if seen.len() >= lib_presentation::MAX_ALIAS_LEVELS {
                return Err("the variable alias chain exceeds 64 levels".into());
            }
            let next = vars.and_then(|vars| vars.get(name)).ok_or_else(|| format!("no variable \"{name}\""))?;
            seen.push(name.clone());
            colour(next, vars, seen)
        }
        _ => Err("a colour is \"#rrggbb\", 0-255, a variable or \"\"".into()),
    }
}

static OFFERED: RwLock<Vec<Theme>> = RwLock::new(Vec::new());
static APPEARANCE: RwLock<Option<Appearance>> = RwLock::new(None);
static TERMINAL_BACKGROUND: RwLock<Option<(u8, u8, u8)>> = RwLock::new(None);
static CURRENT: RwLock<Option<Presentation>> = RwLock::new(None);
static TERMINAL_FOREGROUND: RwLock<Option<(u8,u8,u8)>> = RwLock::new(None);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextOrigin { Generated, Host, File, Override, Canonical }
impl TextOrigin {
    pub(crate) fn explicit(self) -> bool { self != Self::Generated }
}
#[derive(Clone)]
struct Presentation {
    theme: Arc<Theme>, origins: [TextOrigin;4], generation: u64,
    built: Option<Arc<resolved::Built>>, problem: Option<String>,
}
const TEXT_ROLES: [&str;4] = ["text","muted","dim","selectedText"];

fn update_origins(origins: &mut [TextOrigin;4], colors: &Map<String,Value>, origin: TextOrigin) {
    for (i,role) in TEXT_ROLES.iter().enumerate() {
        if colors.contains_key(*role) { origins[i]=origin; }
    }
    if !colors.contains_key("selectedText") && (colors.contains_key("text") || colors.contains_key("selectedBg")) {
        origins[3]=origins[0];
    }
}

pub(crate) fn presentation() -> (Arc<Theme>,[TextOrigin;4],u64) {
    CURRENT.read().ok().and_then(|p| p.as_ref().map(|p| (p.theme.clone(),p.origins,p.generation)))
        .unwrap_or_else(|| (terminal_theme(),[TextOrigin::Generated;4],0))
}
static COMPOSER_BACKGROUND: RwLock<crate::settings::ComposerBackground> =
    RwLock::new(crate::settings::ComposerBackground::Theme);

fn terminal_theme() -> Arc<Theme> {
    static TERMINAL: OnceLock<Arc<Theme>> = OnceLock::new();
    TERMINAL.get_or_init(|| Arc::new(Theme::terminal())).clone()
}

#[must_use]
pub(crate) fn current() -> Arc<Theme> {
    presentation().0
}

pub(crate) fn status_appearance() -> Appearance {
    if let Some(built) = built() { return built.status_appearance; }
    if let Some(appearance) = APPEARANCE.read().ok().and_then(|value| *value) { return appearance; }
    match current().text {
        Colour::Rgb(r, g, b) => match Appearance::of_background(r, g, b) {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        },
        _ => Appearance::Dark,
    }
}

pub fn offer(themes: impl IntoIterator<Item = Theme>) {
    let Ok(mut offered) = OFFERED.write() else { return };
    for theme in themes {
        match offered.iter_mut().find(|kept| kept.name == theme.name) {
            Some(kept) => *kept = theme,
            None => offered.push(theme),
        }
    }
}

#[must_use]
pub fn shared_themes() -> Vec<Theme> {
    bundle::themes().iter().filter_map(|theme| bundle::find(&theme.id)).collect()
}

pub fn set_appearance(appearance: Appearance) {
    if let Ok(mut kept) = APPEARANCE.write() {
        *kept = Some(appearance);
    }
    reproject_context();
}

pub fn set_terminal_background(background: Option<(u8, u8, u8)>) {
    if let Ok(mut kept) = TERMINAL_BACKGROUND.write() {
        *kept = background;
    }
    reproject_context();
}

pub fn set_terminal_foreground(foreground: Option<(u8,u8,u8)>) {
    if let Ok(mut kept)=TERMINAL_FOREGROUND.write() { *kept=foreground; }
    reproject_context();
}

pub(crate) fn probe_terminal_defaults() {
    if OFFERED.read().is_ok_and(|offered| offered.is_empty()) {
        offer(shared_themes());
    }
    if terminal_background().is_some() {
        return;
    }
    for said in probe_colors().unwrap_or_default().split("\x1b]").skip(1) {
        if let Some(end) = said.find(['\x07', '\x1b']) {
            answered(&said[..end]);
        }
    }
}

pub(crate) fn answered(said: &str) {
    let Some((which, spec)) = said.split_once(';') else { return };
    let Some((r, g, b)) = parse_osc_rgb(spec) else { return };
    match which {
        "10" => set_terminal_foreground(Some((r, g, b))),
        "11" => {
            set_appearance(Appearance::of_background(r, g, b));
            set_terminal_background(Some((r, g, b)));
        }
        _ => {}
    }
}

const COLOUR_QUESTION: &[u8] = b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c";
const COLOUR_PATIENCE: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(windows)]
fn probe_colors() -> Option<String> {
    use lib_terminal_io::event::{poll, read, Event, KeyCode, KeyEventKind};
    use lib_terminal_io::terminal::{disable_raw_mode, enable_raw_mode};
    use std::io::{IsTerminal, Write};
    let (input, mut output) = (std::io::stdin(), std::io::stdout());
    if !input.is_terminal() || !output.is_terminal() || !lib_terminal_io::windows::ansi() {
        return None;
    }
    enable_raw_mode().ok()?;
    let asked = output.write_all(COLOUR_QUESTION).and_then(|()| output.flush());
    let mut answer = String::new();
    let deadline = std::time::Instant::now() + COLOUR_PATIENCE;
    while asked.is_ok() && !osc_probe_done(answer.as_bytes()) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || !matches!(poll(left), Ok(true)) {
            break;
        }
        match read() {
            Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => {
                if let KeyCode::Char(ch) = key.code { answer.push(ch); }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = disable_raw_mode();
    Some(answer)
}

#[cfg(unix)]
fn probe_colors() -> Option<String> {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    use rustix::termios::{tcgetattr, tcsetattr, OptionalActions};
    use std::io::{IsTerminal, Write};
    let (input, mut output) = (std::io::stdin(), std::io::stdout());
    if !input.is_terminal() || !output.is_terminal() {
        return None;
    }
    let cooked = tcgetattr(&input).ok()?;
    let mut raw = cooked.clone();
    raw.make_raw();
    if tcsetattr(&input, OptionalActions::Now, &raw).is_err() {
        return None;
    }
    let asked = output.write_all(COLOUR_QUESTION).and_then(|()| output.flush());
    let mut answer = Vec::new();
    if asked.is_ok() {
        let deadline = std::time::Instant::now() + COLOUR_PATIENCE;
        let mut chunk = [0_u8; 512];
        while !osc_probe_done(&answer) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let Some(timeout) = Some(left).filter(|d| !d.is_zero()).and_then(|d| Timespec::try_from(d).ok()) else { break };
            let mut ready = [PollFd::new(&input, PollFlags::IN)];
            if !matches!(poll(&mut ready, Some(&timeout)), Ok(1..)) {
                break;
            }
            match rustix::io::read(&input, &mut chunk[..]) {
                Ok(0) | Err(_) => break,
                Ok(read) => answer.extend_from_slice(&chunk[..read]),
            }
        }
    }
    let _ = tcsetattr(&input, OptionalActions::Now, &cooked);
    Some(String::from_utf8_lossy(&answer).into_owned())
}

fn osc_probe_done(answer: &[u8]) -> bool {
    (0..answer.len()).any(|at| {
        answer[at..].starts_with(b"\x1b[?")
            && answer[at + 3..].iter().find(|b| !(b.is_ascii_digit() || **b == b';')) == Some(&b'c')
    })
}

fn parse_osc_rgb(spec: &str) -> Option<(u8, u8, u8)> {
    let channels: Vec<&str> = if let Some(rgb) = spec.strip_prefix("rgb:") {
        rgb.split('/').collect()
    } else {
        let hex = spec.strip_prefix('#').filter(|hex| hex.is_ascii())?;
        let digits = hex.len() / 3;
        if !(1..=4).contains(&digits) || hex.len() != digits * 3 {
            return None;
        }
        vec![&hex[..digits], &hex[digits..2 * digits], &hex[2 * digits..]]
    };
    let [r, g, b] = channels.as_slice() else { return None };
    Some((channel_byte(r)?, channel_byte(g)?, channel_byte(b)?))
}

fn channel_byte(hex: &str) -> Option<u8> {
    if !(1..=4).contains(&hex.len()) { return None; }
    let value = u16::from_str_radix(hex, 16).ok()?;
    let scaled = match hex.len() {
        1 => value * 0x11,
        2 => value,
        3 => value >> 4,
        _ => value >> 8,
    };
    u8::try_from(scaled).ok()
}
pub(crate) fn terminal_foreground() -> Option<(u8,u8,u8)> {
    if let Some(built) = built() { return built.context.foreground; }
    TERMINAL_FOREGROUND.read().ok().and_then(|value| *value)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn over(background: (u8, u8, u8), light: f64, dark: f64) -> Colour {
    let (r, g, b) = background;
    let (top, alpha) = match Appearance::of_background(r, g, b) {
        Appearance::Light => (0.0, light),
        Appearance::Dark => (255.0, dark),
    };
    let blend = |channel: u8| (f64::from(channel).mul_add(1.0 - alpha, top * alpha)).round().clamp(0.0, 255.0) as u8;
    Colour::Rgb(blend(r), blend(g), blend(b))
}

fn composer_bg_over(background: (u8, u8, u8)) -> Colour {
    over(background, 0.05, 0.08)
}

#[must_use]
pub fn prompt_bg_over(background: (u8, u8, u8)) -> Colour {
    over(background, 0.02, 0.16)
}

#[must_use]
pub fn current_row_bg() -> Colour {
    over(crate::color256::surface(), 0.06, 0.10)
}

fn surface(own: Colour, terminal: Option<(u8, u8, u8)>, derive: fn((u8, u8, u8)) -> Colour) -> Colour {
    terminal.map_or(own, derive)
}

pub(crate) fn terminal_background() -> Option<(u8, u8, u8)> {
    if let Some(built) = built() { return built.context.background; }
    TERMINAL_BACKGROUND.read().ok().and_then(|kept| *kept)
}

#[must_use]
pub fn composer_background() -> Colour {
    let pack_mode=crate::composer_style::background_mode();
    if let Some(current) = CURRENT.read().ok().and_then(|value| value.clone()).filter(|_|pack_mode.is_none()) {
        if current.built.is_some() { return current.theme.composer_bg; }
    }
    let mode = pack_mode.unwrap_or_else(||COMPOSER_BACKGROUND.read().map(|mode| *mode)
        .unwrap_or(crate::settings::ComposerBackground::Theme));
    match mode {
        crate::settings::ComposerBackground::Theme => current().composer_bg,
        crate::settings::ComposerBackground::None => Colour::Default,
        crate::settings::ComposerBackground::Subtle =>
            composer::subtle(terminal_background(), crate::color256::truecolor()),
    }
}

#[must_use]
pub fn prompt_background() -> Colour {
    if let Some(current) = CURRENT.read().ok().and_then(|value| value.clone()) {
        if current.built.is_some() { return current.theme.user_message_bg; }
    }
    surface(current().user_message_bg, terminal_background(), prompt_bg_over)
}

#[must_use]
pub fn names() -> Vec<String> {
    let mut names: Vec<String> = BUILTIN.iter().map(|name| (*name).to_owned()).collect();
    if let Ok(offered) = OFFERED.read() {
        names.extend(offered.iter().map(|theme| theme.name.clone()));
    }
    names.extend(bundle::themes().iter().map(|theme| theme.id.clone()));
    names.extend(files(&crate::settings::themes_dir()));
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|name| seen.insert(name.clone()));
    names
}

fn files(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_owned))
        .filter(|name| !name.contains('/'))
        .collect();
    names.sort();
    names
}

#[must_use]
pub fn builtin(name: &str) -> Option<Theme> {
    match name {
        "terminal" => Some(Theme::terminal()),
        "dark" => Theme::parse(DARK, &Theme::terminal()).ok(),
        "light" => Theme::parse(LIGHT, &Theme::terminal()).ok(),
        _ => bundle::find(name),
    }
}

#[must_use]
pub(crate) fn load() -> Option<String> {
    let context = resolved::Context::capture();
    match preferences::Inputs::capture().and_then(|inputs| resolved::build(inputs, context, None)) {
        Ok(built) => {
            let problem = (!built.diagnostics.is_empty()).then(|| format!("Theme: {}", built.diagnostics.join("; ")));
            publish(built, problem.clone());
            problem
        }
        Err(error) => {
            let problem = format!("Theme: {error}");
            let logical = crate::settings::settings_path();
            let cold = CURRENT.read().ok().is_none_or(|value| value.as_ref().is_none_or(|value|
                value.built.as_ref().is_none_or(|built| built.inputs.logical != logical)));
            if cold {
                let fallback = resolved::build(preferences::Inputs::fallback(true), context, None)
                    .or_else(|_| resolved::build(preferences::Inputs::fallback(false), context, None));
                if let Ok(fallback) = fallback { publish(fallback, Some(problem.clone())); }
            } else if let Ok(mut current) = CURRENT.write() {
                if let Some(current) = current.as_mut() { current.problem = Some(problem.clone()); }
            }
            Some(problem)
        }
    }
}

fn publish(built: resolved::Built, problem: Option<String>) {
    let built=match catalog::rejoin(built) {
        Ok(built)=>built,
        Err(error)=>{ self::problem(Some(format!("Runtime presentation: {error}"))); return; }
    };
    crate::color256::configure_depth(built.depth);
    if let Ok(mut current) = CURRENT.write() {
        let generation = current.as_ref().map_or(1, |value| value.generation.wrapping_add(1));
        *current = Some(Presentation { theme: Arc::new(built.theme.clone()), origins: built.origins,
            generation, built: Some(Arc::new(built)), problem });
    }
}

fn problem(problem: Option<String>) {
    if let Ok(mut current) = CURRENT.write() {
        if let Some(current) = current.as_mut() { current.problem = problem; }
    }
}

pub(crate) fn start_watcher(wake: Option<Arc<dyn Fn() + Send + Sync>>) { watch::start(wake); }
pub(crate) fn poll_watcher() -> Option<watch::Update> { watch::poll() }
pub(crate) fn reload() { watch::reload(); }
pub(crate) fn preview(selection: lib_presentation::ThemeSelection) -> Result<(),String> { watch::preview(selection) }
pub(crate) fn preview_name(name: &str) -> Result<(),String> {
    preview(lib_presentation::ThemeSelection::legacy(name).map_err(|error|error.to_string())?)
}
pub(crate) fn save_preview() -> Result<(),String> { watch::save() }
pub(crate) fn cancel_preview() { watch::cancel(); }
pub(crate) fn previewing() -> bool { watch::previewing() }
pub(crate) fn preview_status() -> &'static str { watch::preview_status() }
pub(crate) fn set_runtime_facts(runtimes: Vec<crate::terminal_source::RuntimeDisplay>) -> bool { catalog::set(runtimes) }
pub(crate) fn runtime_pair(id: &str, background: u8) -> (Colour,Colour) { catalog::pair(id,background) }
pub(crate) fn placement_projection(placements: &[crate::terminal_source::OfferPresentation]) -> Result<Arc<lib_presentation::resolve::Snapshot>,String> {catalog::placements(placements)}
pub(crate) fn compact_policy() -> lib_presentation::CompactPolicy {built().map_or(lib_presentation::CompactPolicy::Recent,|built|built.semantic.compact.value)}

#[derive(Debug)]
pub(crate) struct RankEdit {captured:preferences::Inputs,key:String}
impl RankEdit {
    pub fn new(key:&str)->Result<Self,String> {Ok(Self {captured:preferences::Inputs::capture()?,key:key.into()})}
    pub fn save(&self,value:&str)->Result<(),String> {
        let value=value.trim();
        let rank=if value.is_empty() {None} else {Some(value.parse::<u16>().map_err(|_|"Rank must be 0–65535, or blank to restore the source default")?)};
        self.captured.save_rank(&self.key,rank)?;Ok(())
    }
}

pub(crate) fn save_compact(value:&str)->Result<(),String> {
    let policy=match value {"recent"=>lib_presentation::CompactPolicy::Recent,"configured"=>lib_presentation::CompactPolicy::Configured,_=>return Err("invalid compact New policy".into())};
    preferences::Inputs::capture()?.save_compact(policy)?;Ok(())
}
pub(crate) fn composer_managed() -> bool {
    built().is_some_and(|built| built.inputs.logical==crate::settings::settings_path()
        && built.semantic.roles["composer.background"].origin.layer >= lib_presentation::resolve::LayerKind::User)
}

pub(crate) fn save_selection(name: &str) -> Result<(),String> {
    let choice = lib_presentation::ThemeSelection::legacy(name).map_err(|error|error.to_string())?;
    let inputs = preferences::Inputs::capture()?;
    resolved::build(inputs.clone(),resolved::Context::capture(),Some(&choice))?;
    inputs.save_selection(&choice)?;
    Ok(())
}

pub(crate) fn save_depth(name: &str) -> Result<(),String> {
    use lib_presentation::ColorDepth;
    let depth = match name { "auto"=>ColorDepth::Auto,"truecolor"=>ColorDepth::Truecolor,"256"=>ColorDepth::Ansi256,
        "16"=>ColorDepth::Ansi16,"plain"=>ColorDepth::Plain,_=>return Err("invalid output depth".into()) };
    preferences::Inputs::capture()?.save_depth(depth)?;
    Ok(())
}

pub(crate) fn selection_setting(id: &str) -> Option<String> {
    use lib_presentation::{Field,ColorDepth};
    let inputs = preferences::Inputs::capture().ok()?;
    if id=="new-compact" {
        return match inputs.user.navigation.new.compact {
            Field::Inherit=>None,Field::Reset=>Some("recent".into()),Field::Value(value)=>Some(match value {
                lib_presentation::CompactPolicy::Recent=>"recent",lib_presentation::CompactPolicy::Configured=>"configured",
            }.into()),
        };
    }
    if id == "theme" {
        if matches!(inputs.user.appearance.theme,Field::Inherit) { return None; }
        let layers = inputs.layers(None).ok()?;
        return lib_presentation::resolve::select_theme(&lib_presentation::ThemeSelection::Named("builtin:terminal".into()),&layers).ok()
            .map(|value| preferences::selection_display(&value.value));
    }
    let depth = match inputs.user.appearance.color_depth { Field::Value(value)=>value,Field::Reset=>ColorDepth::Auto,Field::Inherit=>return None };
    Some(match depth {ColorDepth::Auto=>"auto",ColorDepth::Truecolor=>"truecolor",ColorDepth::Ansi256=>"256",ColorDepth::Ansi16=>"16",ColorDepth::Plain=>"plain"}.into())
}

pub(crate) fn picker_items() -> Vec<crate::selector::Item> {
    let mut names: Vec<_> = BUILTIN.iter().map(|name|format!("builtin:{name}")).collect();
    if let Ok(offered) = OFFERED.read() { names.extend(offered.iter().map(|theme|format!("preset:{}",theme.name))); }
    names.extend(bundle::themes().iter().map(|theme|format!("preset:{}",theme.id)));
    names.extend(files(&crate::settings::themes_dir()).into_iter().map(|name|format!("user:{name}")));
    if let Some(current) = selection_setting("theme") { if !names.contains(&current) { names.insert(0,current); } }
    let mut seen = std::collections::BTreeSet::new();
    names.into_iter().filter(|name|seen.insert(name.clone())).map(|name| crate::selector::Item {
        value:name.clone(),label:name,help:"Preview locally · Enter saves · Esc cancels".into(),..Default::default()
    }).collect()
}

pub(crate) fn inspect() -> String {
    let Some(built) = built() else { return "No complete native appearance has loaded".into(); };
    let mut lines = vec![format!("Native appearance\nTheme: {}\nRevision: {}\nOutput: {:?}\nPreview: {}\nSettings: {}\nPresentation: {}",
        built.semantic.theme_ref,built.semantic.revision,built.depth,built.preview.is_some(),built.inputs.settings_path.display(),built.inputs.user_path.display())];
    for (id,role) in &built.semantic.roles {
        lines.push(format!("{id}\n  base: {:?}\n  requested: {:?}\n  resolved: {:?}\n  depth projection: {:?}\n  source: {} {} ({:?}, reset={})",
            role.base,role.requested,role.value,crate::color256::project(files::from_color(&role.value)),role.origin.source,role.origin.path,role.origin.layer,role.origin.reset));
    }
    for diagnostic in &built.semantic.diagnostics { lines.push(format!("{diagnostic:?}")); }
    lines.extend(built.diagnostics.clone());
    if let Some(problem) = CURRENT.read().ok().and_then(|value|value.as_ref().and_then(|value|value.problem.clone())) { lines.push(problem); }
    lines.join("\n\n")
}

pub(crate) fn runtime_inspect()->String {
    let Some(built)=built() else {return "No complete native appearance has loaded".into();};
    let mut lines=vec![format!("Runtime colors · {:?}\nPresentation: {}\nPhysical terminal palette entries are unmeasured; RGB requests retain their values until output-depth projection.",built.depth,built.inputs.user_path.display())];
    for (id,badge) in &built.semantic.runtimes {
        lines.push(format!("{id}\n  base: foreground {:?}, background {:?}\n  requested: foreground {:?}, background {:?}\n  effective: foreground {:?}, background {:?}\n  depth projection: foreground {:?}, background {:?}\n  foreground source: {} {} (reset={})\n  background source: {} {} (reset={})\n  requested contrast: {:?}",
            badge.foreground.base,badge.background.base,badge.foreground.requested,badge.background.requested,badge.foreground.value,badge.background.value,
            crate::color256::project(files::from_color(&badge.foreground.value)),crate::color256::project(files::from_color(&badge.background.value)),
            badge.foreground.origin.source,badge.foreground.origin.path,badge.foreground.origin.reset,badge.background.origin.source,badge.background.origin.path,badge.background.origin.reset,badge.contrast));
    }
    lines.extend(built.semantic.diagnostics.iter().filter(|diagnostic|diagnostic.path.contains("runtimeColors")).map(ToString::to_string));
    lines.join("\n\n")
}

pub(crate) fn code_theme() -> Option<ox_output::CodeTheme> {
    let built = built()?;
    (built.inputs.logical == crate::settings::settings_path()).then_some(built.code_theme)
}

pub(crate) fn syntax_palette() -> Option<ox_output::SyntaxPalette> {
    match code_theme() { Some(ox_output::CodeTheme::Palette(palette)) => Some(palette), Some(_) => None, None => bundle::syntax() }
}

pub(crate) fn status_color(role: crate::status_style::Role) -> Option<Colour> {
    use crate::status_style::Role;
    if let Some(built) = built() {
        let resolved = &built.semantic.roles[status_id(role)];
        if matches!(role, Role::Ready | Role::Unavailable) && !role_exact(status_id(role)) { return None; }
        if built.theme.surface.is_none() && resolved.origin.layer == lib_presentation::resolve::LayerKind::Base
            && resolved.value == lib_presentation::Color::Ansi(role.index(built.status_appearance)) { return None; }
        return Some(files::from_color(&resolved.value));
    }
    let theme = current();
    let colors = &theme.surface.as_ref()?.roles;
    Some(match role {
        Role::Working => Colour::hex(colors.working),
        Role::Current => Colour::hex(colors.current),
        Role::Complete => theme.success,
        Role::Attention => Colour::hex(colors.warning),
        Role::Interrupted => theme.error,
        Role::Ready | Role::Unavailable => theme.muted,
    })
}

fn built() -> Option<Arc<resolved::Built>> {
    CURRENT.read().ok().and_then(|value| value.as_ref().and_then(|value| value.built.clone()))
}

fn reproject_context() {
    let current = CURRENT.read().ok().and_then(|value| value.clone());
    let Some(current) = current else { return };
    let Some(source) = current.built else { return };
    if let Ok(Some(projected)) = resolved::reproject(&source, resolved::Context::capture()) {
        publish(projected, current.problem);
    }
}

pub(crate) fn role_exact(role: &str) -> bool {
    built().and_then(|built| built.semantic.roles.get(role).map(|value|
        value.origin.layer >= lib_presentation::resolve::LayerKind::User && !value.origin.reset)).unwrap_or(false)
}

pub(crate) fn status_id(role: crate::status_style::Role) -> &'static str {
    use crate::status_style::Role;
    match role { Role::Working => "state.working", Role::Current => "state.current", Role::Complete => "state.complete",
        Role::Attention => "state.attention", Role::Interrupted => "state.interrupted", Role::Ready => "state.ready", Role::Unavailable => "state.unavailable" }
}

