use super::{Colour, TextOrigin, Theme};
use lib_presentation::{Document, ThemeSelection, MAX_BASE_HOPS, MAX_THEME_BYTES};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, io::Read, path::{Path, PathBuf}};

#[derive(Clone, Debug)]
pub(super) struct FileRoles {
    pub path: PathBuf,
    pub revision: String,
    pub values: BTreeMap<String, Colour>,
}

#[derive(Clone, Debug)]
pub(super) struct Loaded {
    pub theme: Theme,
    pub canonical: String,
    pub origins: [TextOrigin; 4],
    pub files: Vec<FileRoles>,
    pub dependencies: BTreeMap<PathBuf, String>,
    pub host_defaults: bool,
}

pub(super) fn load(name: &str, directory: &Path, depth: usize) -> Result<Loaded, String> {
    let offered = super::OFFERED.read().map_err(|_| "theme catalogue is unavailable")?.clone();
    let mut dependencies = BTreeMap::new();
    let mut result = lookup(name, directory, depth, &offered, &mut BTreeSet::new(), &mut dependencies)?;
    result.dependencies = dependencies;
    Ok(result)
}

fn lookup(name: &str, directory: &Path, depth: usize, offered: &[Theme], active: &mut BTreeSet<PathBuf>,
    dependencies: &mut BTreeMap<PathBuf, String>) -> Result<Loaded, String> {
    ThemeSelection::Named(name.into()).validate("theme").map_err(|error| error.to_string())?;
    if depth > MAX_BASE_HOPS {
        return Err(format!("theme {name}: base chain exceeds {MAX_BASE_HOPS} hops"));
    }
    let (namespace, id) = name.split_once(':').map_or((None, name), |(namespace, id)| (Some(namespace), id));
    if namespace == Some("builtin") {
        if !super::BUILTIN.contains(&id) { return Err(format!("no built-in theme \"{id}\"")); }
        return compiled(super::builtin(id), format!("builtin:{id}"), false);
    }
    if namespace == Some("preset") {
        return compiled(offered.iter().find(|theme| theme.name == id).cloned().or_else(|| super::bundle::find(id)),
            format!("preset:{id}"), true);
    }
    let path = directory.join(format!("{id}.json"));
    let bytes = read_optional(&path)?;
    dependencies.insert(path.clone(), content_revision(bytes.as_deref()));
    if let Some(bytes) = bytes {
        if !active.insert(path.clone()) {
            return Err(format!("{}: theme base cycle (based on itself)", path.display()));
        }
        let value = lib_presentation::strict_json::decode(&bytes, MAX_THEME_BYTES)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let object = value.as_object().ok_or_else(|| format!("{}: a theme is a JSON object", path.display()))?;
        let base_name = match object.get("base") {
            None => "builtin:terminal",
            Some(Value::String(base)) => base,
            Some(_) => return Err(format!("{}: base must name one theme", path.display())),
        };
        let mut base = lookup(base_name, directory, depth + usize::from(object.contains_key("base")), offered, active, dependencies)?;
        let body = std::str::from_utf8(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
        let mut theme = Theme::parse(body, &base.theme).map_err(|error| format!("{}: {error}", path.display()))?;
        id.clone_into(&mut theme.name);
        let colors = object.get("colors").and_then(Value::as_object).ok_or_else(|| format!("{}: a theme names colors", path.display()))?;
        let mut values = BTreeMap::new();
        for role in colors.keys() {
            if let Some(value) = theme.role_mut(role) { values.insert(role.clone(), *value); }
        }
        if !colors.contains_key("selectedText") && (colors.contains_key("text") || colors.contains_key("selectedBg")) {
            values.insert("selectedText".into(), theme.selected_text);
        }
        super::update_origins(&mut base.origins, colors, TextOrigin::File);
        base.files.push(FileRoles { path: path.clone(), revision: content_revision(Some(&bytes)), values });
        active.remove(&path);
        Ok(Loaded { theme, canonical: format!("user:{id}"), origins: base.origins, files: base.files, dependencies: BTreeMap::new(), host_defaults: base.host_defaults })
    } else if namespace == Some("user") {
        Err(format!("{}: user theme not found", path.display()))
    } else if let Some(theme) = offered.iter().find(|theme| theme.name == id).cloned() {
        compiled(Some(theme), format!("preset:{id}"), true)
    } else {
        let canonical = if super::BUILTIN.contains(&id) { format!("builtin:{id}") } else { format!("preset:{id}") };
        let theme = super::builtin(id).ok_or_else(|| format!("no theme \"{id}\""))?;
        compiled(Some(theme), canonical, false)
    }
}

fn compiled(theme: Option<Theme>, canonical: String, offered: bool) -> Result<Loaded, String> {
    let theme = theme.ok_or_else(|| format!("no theme \"{canonical}\""))?;
    let origins = if offered {
        theme.surface.as_ref().map_or([TextOrigin::Host;4], |surface| {
            let roles = surface.roles;
            let generated = [roles.text, roles.muted, roles.dim, roles.selected_text].map(Colour::hex);
            let current = [theme.text, theme.muted, theme.dim, theme.selected_text];
            std::array::from_fn(|index| if current[index] == generated[index] { TextOrigin::Generated } else { TextOrigin::Host })
        })
    } else { [TextOrigin::Generated;4] };
    Ok(Loaded { theme, canonical, origins, files: Vec::new(), dependencies: BTreeMap::new(), host_defaults: offered })
}

pub(super) fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_THEME_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() > MAX_THEME_BYTES { return Err(format!("{}: theme exceeds {MAX_THEME_BYTES} bytes", path.display())); }
    Ok(Some(bytes))
}

pub(super) fn content_revision(bytes: Option<&[u8]>) -> String {
    let mut identity = vec![u8::from(bytes.is_some())];
    if let Some(bytes) = bytes { identity.extend_from_slice(bytes); }
    lib_presentation::revision(&identity)
}

pub(super) fn as_color(color: Colour) -> lib_presentation::Color {
    match color {
        Colour::Default => lib_presentation::Color::Terminal,
        Colour::Index(index) => lib_presentation::Color::Ansi(index),
        Colour::Rgb(r,g,b) => lib_presentation::Color::Rgb((u32::from(r)<<16)|(u32::from(g)<<8)|u32::from(b)),
    }
}

pub(super) fn from_color(color: &lib_presentation::Color) -> Colour {
    match color {
        lib_presentation::Color::Rgb(value) => Colour::hex(*value),
        lib_presentation::Color::Ansi(index) => Colour::Index(*index),
        _ => Colour::Default,
    }
}

pub(super) fn role_document(values: &BTreeMap<String, Colour>) -> Document {
    let mut document = Document::default();
    for (legacy, value) in values {
        for role in lib_presentation::roles::legacy(legacy) {
            document.appearance.roles.insert(role.into(), Some(as_color(*value)));
        }
    }
    document
}

