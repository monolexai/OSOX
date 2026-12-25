use super::{files, preferences::Inputs, Appearance, Colour, TextOrigin, Theme};
use lib_presentation::{resolve::{Base, Context as DeviceContext, Layer, LayerKind, Snapshot}, Color, ColorDepth, CompactPolicy, ThemeSelection};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Context {
    pub appearance: Option<Appearance>,
    pub foreground: Option<(u8,u8,u8)>,
    pub background: Option<(u8,u8,u8)>,
    pub rgb_supported: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Built {
    pub captured: Arc<Captured>,
    pub theme: Theme,
    pub origins: [TextOrigin;4],
    pub semantic: Arc<Snapshot>,
    pub inputs: Arc<Inputs>,
    pub context: Context,
    pub dependencies: BTreeMap<PathBuf,String>,
    pub depth: ColorDepth,
    pub code_theme: ox_output::CodeTheme,
    pub diagnostics: Vec<String>,
    pub status_appearance: Appearance,
    pub loaded: Arc<files::Loaded>,
    pub requested: String,
    pub preview: Option<ThemeSelection>,
}

#[derive(Clone, Debug)]
pub(super) struct Captured {
    pub base: Base,
    pub layers: Vec<Layer>,
    pub device: DeviceContext,
}

impl Context {
    pub fn capture() -> Self {
        Self {
            appearance: super::APPEARANCE.read().ok().and_then(|value| *value),
            foreground: super::TERMINAL_FOREGROUND.read().ok().and_then(|value| *value),
            background: super::TERMINAL_BACKGROUND.read().ok().and_then(|value| *value),
            rgb_supported: supports_color::on(supports_color::Stream::Stdout).is_some_and(|support| support.has_16m),
        }
    }
}

pub(super) fn build(inputs: Inputs, context: Context, preview: Option<&ThemeSelection>) -> Result<Built, String> {
    let layers = inputs.layers(preview)?;
    let factory = ThemeSelection::Named("builtin:terminal".into());
    let selection = lib_presentation::resolve::select_theme(&factory, &layers).map_err(|error| error.to_string())?;
    let wanted = selection.value.selected(context.appearance == Some(Appearance::Light));
    let loaded = files::load(wanted, &inputs.themes_dir, 0)?;
    resolve_captured(inputs, context, preview, loaded)
}

pub(super) fn reproject(previous: &Built, context: Context) -> Result<Option<Built>, String> {
    if previous.context == context { return Ok(None); }
    let wanted = previous.inputs.selection(previous.preview.as_ref(), context.appearance == Some(Appearance::Light))?;
    if wanted != previous.requested { return Ok(None); }
    resolve_captured((*previous.inputs).clone(), context, previous.preview.as_ref(), (*previous.loaded).clone()).map(Some)
}

fn resolve_captured(inputs: Inputs, context: Context, preview: Option<&ThemeSelection>, loaded: files::Loaded) -> Result<Built, String> {
    let mut layers = inputs.layers(preview)?;
    let factory = ThemeSelection::Named("builtin:terminal".into());
    let selection = lib_presentation::resolve::select_theme(&factory, &layers).map_err(|error| error.to_string())?;
    let requested = selection.value.selected(context.appearance == Some(Appearance::Light)).to_owned();
    let mut diagnostics = Vec::new();
    let mut legacy_theme = loaded.theme.clone();
    let mut valid = Map::new();
    if let Some(colors) = inputs.settings.get("themeColors").and_then(Value::as_object) {
        for (role, value) in colors {
            match (legacy_theme.role_mut(role), super::colour(value, None, &mut Vec::new())) {
                (Some(slot), Ok(value)) => { *slot = value; valid.insert(role.clone(), colors[role].clone()); }
                (Some(_), Err(error)) => diagnostics.push(format!("{}: themeColors.{role}: {error}", inputs.settings_path.display())),
                (None, _) => diagnostics.push(format!("{}: themeColors.{role}: unsupported legacy role", inputs.settings_path.display())),
            }
        }
    }
    legacy_theme.follow_selected_text(&valid);
    let appearance = appearance_of(&legacy_theme, context.appearance);
    let raw_code = legacy_code_theme(&loaded.theme, &inputs.settings, true, context.background, appearance);
    let mut base_roles = base_roles(&loaded, raw_code, context, appearance);
    if let Some(background) = context.background {
        base_roles.insert("message.user.background".into(), files::as_color(super::prompt_bg_over(background)));
    }
    let mut root_values = BTreeMap::new();
    for role in valid.keys() {
        if let Some(value) = legacy_theme.role_mut(role) { root_values.insert(role.clone(), *value); }
    }
    if !valid.contains_key("selectedText") && (valid.contains_key("text") || valid.contains_key("selectedBg")) {
        root_values.insert("selectedText".into(), legacy_theme.selected_text);
    }
    if context.background.is_some() { root_values.remove("userMessageBg"); }
    let mut root_roles = files::role_document(&root_values).appearance.roles;
    match inputs.settings.get("composerBackground").and_then(Value::as_str) {
        Some("none") => { root_roles.insert("composer.background".into(), Some(Color::Terminal)); }
        Some("subtle") => {
            root_roles.insert("composer.background".into(), Some(Color::Terminal));
        }
        _ => {}
    }
    let root_index = layers.iter().rposition(|layer| layer.kind == LayerKind::Legacy).expect("a captured legacy layer exists");
    layers[root_index].document.appearance.roles.extend(root_roles);
    let file_layers = loaded.files.iter().map(|source| {
        let mut values = source.values.clone();
        if context.background.is_some() { values.remove("userMessageBg"); }
        Layer { kind: LayerKind::Legacy, source: source.path.display().to_string(),
            revision: source.revision.clone(), document: files::role_document(&values) }
    });
    layers.splice(root_index..root_index, file_layers);
    let runtimes = Default::default();
    let dependencies = loaded.dependencies.clone();
    let dependency_key = format!("{}\n{:?}", inputs.revision, dependencies);
    let base = Base {
        theme_ref: loaded.canonical.clone(), source: loaded.canonical.clone(),
        revision: lib_presentation::revision(dependency_key.as_bytes()), color_depth: ColorDepth::Auto,
        roles: base_roles, runtimes,
        groups: vec![Some("shell".into()),Some("leashed".into()),Some("unleashed".into())],
        compact: CompactPolicy::Recent, offers: Vec::new(),
    };
    let device = DeviceContext {
        physical_palette: BTreeMap::new(), terminal_foreground: context.foreground.map(hex),
        terminal_background: context.background.map(hex), projection_key: format!("{context:?}"),
    };
    let mut semantic = lib_presentation::resolve(&base, &layers, &device).map_err(|error| error.to_string())?;
    let depth = match semantic.color_depth.value {
        ColorDepth::Auto => if context.rgb_supported { ColorDepth::Truecolor } else { ColorDepth::Ansi256 },
        value => value,
    };
    if inputs.settings.get("composerBackground").and_then(Value::as_str) == Some("subtle") {
        let source = inputs.settings_path.display().to_string();
        let root = layers.iter_mut().rev().find(|layer| layer.kind == LayerKind::Legacy && layer.source == source)
            .expect("captured root legacy layer exists");
        root.document.appearance.roles.insert("composer.background".into(),
            Some(files::as_color(super::composer::subtle(context.background, depth == ColorDepth::Truecolor))));
        semantic = lib_presentation::resolve(&base, &layers, &device).map_err(|error| error.to_string())?;
    }
    let code_theme = legacy_code_theme(&loaded.theme, &inputs.settings, depth == ColorDepth::Truecolor, context.background, appearance);
    let canonical = |id: &str| semantic.roles.get(id).filter(|role| role.origin.layer >= LayerKind::User && !role.origin.reset)
        .map(|role| files::from_color(&role.value).output().unwrap_or(ox_output::Color::Reset));
    let foregrounds = ["code.punctuation","code.comment","code.keyword","code.string","code.number","code.function","code.type","code.attribute"].map(canonical);
    let background = canonical("code.background");
    let diff_added = canonical("code.diff.add.background");
    let diff_removed = canonical("code.diff.remove.background");
    let diff_added_word = canonical("code.diff.add.word.background");
    let diff_removed_word = canonical("code.diff.remove.word.background");
    let diff_removed_text = canonical("code.diff.remove.text");
    let diff_overrides = [diff_added, diff_removed, diff_added_word, diff_removed_word, diff_removed_text];
    let code_theme = if foregrounds.iter().any(Option::is_some) || background.is_some() || diff_overrides.iter().any(Option::is_some) {
        ox_output::CodeTheme::Overlay(ox_output::SyntaxOverlay { base:code_theme.syntax_base(),foregrounds,background,diff_added,diff_removed,
            diff_added_word,diff_removed_word,diff_removed_text,
            revision:format!("{code_theme:?}:{foregrounds:?}:{background:?}:{diff_overrides:?}:{depth:?}").bytes()
                .fold(0xcbf29ce484222325,|hash,byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)) })
    } else { code_theme };
    let mut theme = loaded.theme.clone();
    for role in lib_presentation::roles::ROLES {
        if role.id.starts_with("state.") { continue; }
        if let Some(legacy) = role.legacy {
            if let Some(slot) = theme.role_mut(legacy) { *slot = files::from_color(&semantic.roles[role.id].value); }
        }
    }
    let mut origins = loaded.origins;
    super::update_origins(&mut origins, &valid, TextOrigin::Override);
    for (index, role) in ["ui.text.primary","ui.text.secondary","ui.text.tertiary","ui.selection.foreground"].iter().enumerate() {
        let origin = &semantic.roles[*role].origin;
        if origin.layer >= LayerKind::User {
            origins[index] = if origin.reset { loaded.origins[index] } else { TextOrigin::Canonical };
        }
    }
    let captured = Arc::new(Captured {base,layers,device});
    Ok(Built { captured, theme, origins, semantic: Arc::new(semantic), inputs: Arc::new(inputs), context, dependencies,
        depth, code_theme, diagnostics, status_appearance: appearance,
        loaded: Arc::new(loaded), requested, preview: preview.cloned() })
}

fn appearance_of(theme: &Theme, reported: Option<Appearance>) -> Appearance {
    reported.unwrap_or_else(|| match theme.text {
        Colour::Rgb(r,g,b) => match Appearance::of_background(r,g,b) { Appearance::Dark => Appearance::Light, Appearance::Light => Appearance::Dark },
        _ => Appearance::Dark,
    })
}

fn base_roles(loaded: &files::Loaded, code: ox_output::CodeTheme, context: Context, appearance: Appearance) -> BTreeMap<String, Color> {
    let mut values: BTreeMap<_,_> = lib_presentation::roles::ROLES.iter().map(|role| (role.id.into(), Color::Terminal)).collect();
    let mut theme = loaded.theme.clone();
    if loaded.canonical == "builtin:terminal" {
        let neutral = match appearance {
            Appearance::Dark => Colour::Index(8),
            Appearance::Light => Colour::Index(7),
        };
        theme.composer_bg = context.background.map_or(neutral, super::composer_bg_over);
        if let Some(light) = super::builtin("light").filter(|_| appearance == Appearance::Light) {
            theme = Theme { name: theme.name, surface: None, text: theme.text, success: theme.success, error: theme.error,
                composer_bg: theme.composer_bg, user_message_bg: theme.user_message_bg, ..light };
        }
    }
    for role in lib_presentation::roles::ROLES {
        if let Some(legacy) = role.legacy {
            if let Some(value) = theme.role_mut(legacy) { values.insert(role.id.into(), files::as_color(*value)); }
        }
    }
    if let Some(surface) = &theme.surface {
        values.insert("ui.background".into(), Color::Rgb(surface.background));
        values.insert("ui.cursor".into(), Color::Rgb(surface.cursor));
        for (id, rgb) in [("state.working",surface.roles.working),("state.current",surface.roles.current),("state.attention",surface.roles.warning)] {
            values.insert(id.into(), Color::Rgb(rgb));
        }
    } else {
        for (id, role) in [("state.working",crate::status_style::Role::Working),("state.current",crate::status_style::Role::Current),
            ("state.complete",crate::status_style::Role::Complete),("state.attention",crate::status_style::Role::Attention),
            ("state.interrupted",crate::status_style::Role::Interrupted)] {
            values.insert(id.into(), Color::Ansi(role.index(appearance)));
        }
        for (legacy, id, color) in [("success","state.complete",theme.success),("error","state.interrupted",theme.error)] {
            let named = loaded.files.iter().any(|source| source.values.contains_key(legacy));
            let changed = if legacy == "success" { color != Theme::terminal().success } else { color != Theme::terminal().error };
            if named || (loaded.host_defaults && changed) { values.insert(id.into(), files::as_color(color)); }
        }
    }
    values.insert("state.ready".into(), Color::Alias("ui.text.secondary".into()));
    values.insert("state.unavailable".into(), Color::Alias("ui.text.secondary".into()));
    let syntax = code.syntect_theme();
    let highlighter = syntect::highlighting::Highlighter::new(&syntax);
    for (id, scope) in [("code.punctuation",""),("code.comment","comment"),("code.keyword","keyword"),("code.string","string"),
        ("code.number","constant.numeric"),("code.function","entity.name.function"),("code.type","entity.name.type"),("code.attribute","entity.other.attribute-name")] {
        let style = if scope.is_empty() { highlighter.get_default() }
            else { highlighter.style_for_stack(&[syntect::parsing::Scope::new(scope).expect("static syntax scope")]) };
        values.insert(id.into(), Color::Rgb(hex((style.foreground.r,style.foreground.g,style.foreground.b))));
    }
    let (added,removed) = crate::ui::diff::backgrounds(code);
    values.insert("code.diff.add.background".into(), Color::Rgb(hex((added[0],added[1],added[2]))));
    values.insert("code.diff.remove.background".into(), Color::Rgb(hex((removed[0],removed[1],removed[2]))));
    if let Some(surface) = &theme.surface {
        for (id, rgb) in [("code.diff.add.word.background", surface.roles.diff_add_word_background),
            ("code.diff.remove.word.background", surface.roles.diff_remove_word_background),
            ("code.diff.remove.text", surface.roles.diff_remove_text)] {
            values.insert(id.into(), Color::Rgb(rgb));
        }
    }
    values.insert("code.background".into(), Color::Terminal);
    values.insert("message.user.background".into(), files::as_color(context.background.map_or(theme.user_message_bg, super::prompt_bg_over)));
    values
}

fn legacy_code_theme(theme: &Theme, settings: &Map<String,Value>, truecolor: bool, background: Option<(u8,u8,u8)>, appearance: Appearance) -> ox_output::CodeTheme {
    match settings.get("codeTheme").and_then(Value::as_str) {
        Some("mocha") => ox_output::CodeTheme::Mocha,
        Some("latte") => ox_output::CodeTheme::Latte,
        Some("zenburn") => ox_output::CodeTheme::Zenburn,
        _ => super::bundle::for_theme(theme, truecolor, background.unwrap_or(match appearance { Appearance::Dark => (40,44,52), Appearance::Light => (255,255,255) }))
            .map_or(ox_output::CodeTheme::Zenburn, ox_output::CodeTheme::Palette),
    }
}

fn hex((r,g,b): (u8,u8,u8)) -> u32 { (u32::from(r)<<16)|(u32::from(g)<<8)|u32::from(b) }
