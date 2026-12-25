use lib_presentation::{document::{AppearanceMode, AppearanceSelector}, resolve::{Layer, LayerKind}, ColorDepth, Document, Field, ThemeSelection};
use lib_presentation_store::{JsonStore, Observation};
use serde_json::{Map, Value};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub(super) struct Inputs {
    pub logical: PathBuf,
    pub settings: Map<String, Value>,
    pub settings_path: PathBuf,
    pub settings_observation: Observation,
    pub user_path: PathBuf,
    pub user_observation: Observation,
    pub user: Document,
    pub revision: String,
    pub themes_dir: PathBuf,
    pub legacy_defaults: bool,
    pub default_theme_file: bool,
}

impl Inputs {
    pub fn capture() -> Result<Self, String> {
        Self::capture_at(crate::settings::settings_path())
    }

    pub fn capture_at(logical: PathBuf) -> Result<Self, String> {
        let files = crate::settings::appearance_files_at(logical)?;
        Self::capture_from(&files.settings, &files.presentation, files.themes, files.logical)
    }

    pub fn capture_from(settings: &JsonStore, user: &JsonStore, themes_dir: PathBuf, logical: PathBuf) -> Result<Self, String> {
        let settings_observation = settings.read().map_err(|error| error.to_string())?;
        let user_observation = user.read().map_err(|error| error.to_string())?;
        let default_theme_file = themes_dir.join("terminal.json").is_file();
        let values = settings_observation.document.as_ref().and_then(Value::as_object)
            .cloned().unwrap_or_default();
        let document = match user_observation.document.as_ref() {
            None => Document::default(),
            Some(value) => Document::decode(&serde_json::to_vec(value).map_err(|error| error.to_string())?)
                .map_err(|mut error| {
                    error.line = None;
                    error.column = None;
                    format!("{}: {error}", user.path().display())
                })?,
        };
        let revision = lib_presentation::revision(format!("{:?}\n{}\n{:?}\n{}\n{themes_dir:?}\n{default_theme_file}", settings.path(), settings_observation.revision, user.path(), user_observation.revision).as_bytes());
        Ok(Self {
            settings: values, settings_path: settings.path().into(), settings_observation, logical,
            user_path: user.path().into(), user_observation, user: document, revision, themes_dir, legacy_defaults: true, default_theme_file,
        })
    }

    pub fn fallback(legacy: bool) -> Self {
        let logical = crate::settings::settings_path();
        let store = crate::settings::settings_store().ok();
        let observed = if legacy { store.as_ref().and_then(|store| store.read().ok()) } else { None };
        let settings = observed.as_ref().and_then(|value| value.document.as_ref()).and_then(Value::as_object).cloned().unwrap_or_default();
        let absent = Observation { revision: lib_presentation::revision(&[0]), document: None };
        let default_theme_file = legacy && logical.with_file_name("themes").join("terminal.json").is_file();
        Self {
            logical: logical.clone(),
            settings, settings_path: store.as_ref().map_or_else(|| logical.clone(), |store| store.path().into()),
            settings_observation: observed.unwrap_or_else(|| absent.clone()),
            user_path: logical.with_file_name("presentation.json"), user_observation: absent,
            user: Document::default(), revision: "reported cold-start fallback".into(),
            themes_dir: logical.with_file_name("themes"), legacy_defaults: legacy, default_theme_file,
        }
    }

    pub fn legacy_selection(&self) -> Result<ThemeSelection, String> {
        let name = self.settings.get("theme").and_then(Value::as_str).map(str::trim)
            .filter(|name| !name.is_empty()).unwrap_or("terminal");
        ThemeSelection::legacy(name).map_err(|error| format!("{}: {error}", self.settings_path.display()))
    }

    pub fn layers(&self, preview: Option<&ThemeSelection>) -> Result<Vec<Layer>, String> {
        let mut legacy = Document::default();
        let explicit_theme = self.settings.get("theme").and_then(Value::as_str)
            .is_some_and(|name| !name.trim().is_empty());
        if explicit_theme { legacy.appearance.theme = Field::Value(self.legacy_selection()?); }
        let legacy_depth = match self.settings.get("colorDepth").and_then(Value::as_str) {
            Some("truecolor") => ColorDepth::Truecolor,
            Some("256") => ColorDepth::Ansi256,
            Some("16") => ColorDepth::Ansi16,
            Some("plain") => ColorDepth::Plain,
            _ => ColorDepth::Auto,
        };
        if self.settings.contains_key("colorDepth") { legacy.appearance.color_depth = Field::Value(legacy_depth); }
        let mut layers = Vec::new();
        let default_file = self.themes_dir.join("terminal.json");
        if self.legacy_defaults && !explicit_theme && self.default_theme_file {
            let mut document = Document::default();
            document.appearance.theme = Field::Value(ThemeSelection::Named("terminal".into()));
            layers.push(Layer { kind: LayerKind::Legacy, source: default_file.display().to_string(),
                revision: self.revision.clone(), document });
        }
        layers.push(Layer { kind: LayerKind::Legacy, source: self.settings_path.display().to_string(),
            revision: self.settings_observation.revision.clone(), document: legacy });
        layers.push(Layer { kind: LayerKind::User, source: self.user_path.display().to_string(),
            revision: self.user_observation.revision.clone(), document: self.user.clone() });
        if let Some(selection) = preview {
            let mut document = Document::default();
            document.appearance.theme = Field::Value(selection.clone());
            layers.push(Layer { kind: LayerKind::Preview, source: "Window preview".into(),
                revision: lib_presentation::revision(&serde_json::to_vec(selection).map_err(|error| error.to_string())?), document });
        }
        Ok(layers)
    }

    pub fn selection(&self, preview: Option<&ThemeSelection>, light: bool) -> Result<String, String> {
        let factory = ThemeSelection::Named("builtin:terminal".into());
        let selected = lib_presentation::resolve::select_theme(&factory, &self.layers(preview)?)
            .map_err(|error| error.to_string())?;
        Ok(selected.value.selected(light).into())
    }

    pub fn save_selection(&self, selection: &ThemeSelection) -> Result<Observation, String> {
        selection.validate("/appearance/theme").map_err(|error| error.to_string())?;
        self.save_field("theme", serde_json::to_value(selection).map_err(|error| error.to_string())?)
    }

    pub fn save_depth(&self, depth: ColorDepth) -> Result<Observation, String> {
        self.save_field("colorDepth", serde_json::to_value(depth).map_err(|error| error.to_string())?)
    }

    fn save_field(&self, field: &str, value: Value) -> Result<Observation, String> {
        let mut document = self.user_observation.document.clone()
            .unwrap_or_else(|| serde_json::json!({"schema": lib_presentation::SCHEMA}));
        let root = document.as_object_mut().ok_or("presentation root must be an object")?;
        let appearance = root.entry("appearance").or_insert_with(|| Value::Object(Map::new()));
        appearance.as_object_mut().ok_or("presentation appearance must be an object")?.insert(field.into(), value);
        self.commit_document(&document)
    }

    pub fn save_rank(&self,key:&str,rank:Option<u16>) -> Result<Observation,String> {
        let mut document=self.user_observation.document.clone().unwrap_or_else(||serde_json::json!({"schema":lib_presentation::SCHEMA}));
        let new=navigation(&mut document)?;
        let ranks=new.entry("ranks").or_insert_with(||Value::Object(Map::new())).as_object_mut().ok_or("navigation.new.ranks must be an object")?;
        if let Some(rank)=rank {ranks.insert(key.into(),Value::from(rank));} else {ranks.remove(key);}
        self.commit_document(&document)
    }

    pub fn save_compact(&self,policy:lib_presentation::CompactPolicy) -> Result<Observation,String> {
        let mut document=self.user_observation.document.clone().unwrap_or_else(||serde_json::json!({"schema":lib_presentation::SCHEMA}));
        navigation(&mut document)?.insert("compact".into(),serde_json::to_value(policy).map_err(|error|error.to_string())?);
        self.commit_document(&document)
    }

    fn commit_document(&self,document:&Value) -> Result<Observation,String> {
        let store = crate::settings::presentation_store()?;
        store.commit(&self.user_observation, document)
            .map_err(|error| error.to_string())
    }
}

fn navigation(document:&mut Value) -> Result<&mut Map<String,Value>,String> {
    document.as_object_mut().ok_or("presentation must be an object")?
        .entry("navigation").or_insert_with(||Value::Object(Map::new())).as_object_mut().ok_or("navigation must be an object")?
        .entry("new").or_insert_with(||Value::Object(Map::new())).as_object_mut().ok_or_else(||"navigation.new must be an object".into())
}

pub(super) fn selection_display(selection: &ThemeSelection) -> String {
    match selection {
        ThemeSelection::Named(name) => name.clone(),
        ThemeSelection::Appearance(AppearanceSelector { mode: AppearanceMode::System, light, dark, .. }) => format!("{light}/{dark}"),
        ThemeSelection::Appearance(selector) => {
            if selector.mode == AppearanceMode::Light { selector.light.clone() } else { selector.dark.clone() }
        }
    }
}

