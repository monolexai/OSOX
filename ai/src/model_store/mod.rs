use serde::{Deserialize, Serialize};
use std::path::Path;

pub mod applied;
pub mod available;
pub mod cache;
pub mod companies;
mod listing;
pub mod preferences;
pub mod recent;
pub mod refresh;
pub mod server;
#[cfg(feature = "async-transport")]
pub mod trial;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub name: String,
    pub thinking_levels: Vec<String>,
    pub default_thinking: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub supports_reasoning_effort_updates: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi_agent_reasoning_effort: Option<String>,
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_source: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub public_catalog: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_limits: Option<crate::models::ModelInputLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_scope: Option<cache::Scope>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub catalog_unverified: bool,
    #[serde(default, rename = "default", skip_serializing_if = "Option::is_none")]
    pub default_model: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promotes_to: Option<String>,
}

fn is_false(value: &bool) -> bool { !*value }

impl Model {
    pub fn openrouter_effort(&self, selected: Option<&str>) -> Option<String> {
        let level = selected.filter(|v| !v.is_empty() && *v != "default")?;
        if self.thinking_levels.iter().any(|l| l == level) { return Some(level.into()); }
        let levels = crate::models::ThinkingLevel::ALL;
        let requested = if level == "ultra" { levels.len() - 1 }
            else { levels.iter().position(|v| v.as_str() == level)? };
        if requested == 0 { return None; }
        levels[1..=requested].iter().rev().chain(levels[requested + 1..].iter())
            .find(|effort| self.thinking_levels.iter().any(|v| v == effort.as_str()))
            .map(|effort| effort.as_str().to_owned())
    }

    pub fn codex_effort(&self, selected: Option<&str>) -> Option<String> {
        if self.provider != "openai-codex" || self.catalog_scope.is_none() || self.catalog_unverified
            || !self.supports_reasoning_effort_updates {
            return None;
        }
        let selected = selected.filter(|level| !level.is_empty()).unwrap_or(&self.default_thinking);
        let level = match selected {
            "ultra" => self.multi_agent_reasoning_effort.as_deref()
                .filter(|level| *level != "ultra" && self.thinking_levels.iter().any(|value| value.as_str() == *level))
                .or_else(|| self.thinking_levels.iter().find(|level| level.as_str() == "max").map(String::as_str))
                .or_else(|| self.thinking_levels.iter().rev().find(|level| level.as_str() != "ultra").map(String::as_str))
                .unwrap_or("medium"),
            other => other,
        };
        match level {
            "off" => Some("none".into()),
            "persistent" => Some("disabled".into()),
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "disabled" => Some(level.into()),
            _ => None,
        }
    }
}

pub const CURATED_JSON: &str = include_str!("curated.json");

pub fn curated() -> Vec<Model> {
    let mut models = serde_json::from_str(CURATED_JSON).expect("validated bundled model catalog");
    append_azure(&mut models);
    models
}

fn append_azure(models: &mut Vec<Model>) {
    models.retain(|model| model.provider != "azure-openai-responses");
    models.extend(bundled("azure-openai-responses"));
}

fn bundled(provider: &str) -> Vec<Model> {
    crate::providers::catalog::catalog_models(provider).unwrap_or(&[]).iter()
        .filter(|entry| !entry.base_url.contains("{CLOUDFLARE_") && listing::converses(&entry.id)).filter_map(described).collect()
}

pub fn described(entry: &crate::models::ModelInfo) -> Option<Model> {
    let catalog = crate::model_catalog::CatalogModel::from_embedded(entry.clone()).ok()?;
    let (thinking_levels, default_thinking) = if entry.api == crate::Api::BedrockConverseStream { (vec!["off".into()], "off".into()) }
        else { (catalog.supported_thinking_levels, catalog.default_thinking) };
    Some(Model { provider:entry.provider.clone(), id:entry.id.clone(), name:entry.name.clone(), thinking_levels, default_thinking,
        context_window:u32::try_from(entry.context_window).ok().filter(|window| *window > 0), input_limits:entry.input_limits.clone(),
        catalog_scope:None, catalog_unverified:false, window_source:None, public_catalog:false, default_model:None, promotes_to:None,
        supports_reasoning_effort_updates:false, multi_agent_reasoning_effort:None })
}

pub fn curated_in(agent_dir: &Path) -> Vec<Model> {
    applied::applied_models(agent_dir).ok().flatten().unwrap_or_else(curated)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MetadataOverride {
    context_window: Option<u32>,
    name: Option<String>,
    input_limits: Option<InputLimitsOverride>,
}

#[derive(Deserialize)]
struct InputLimitsOverride {
    images: Option<ImageLimitsOverride>,
}

impl InputLimitsOverride {
    fn apply(self, limits: &mut crate::models::ModelInputLimits) {
        if let Some(images) = self.images {
            images.apply(limits.images.get_or_insert_with(Default::default));
        }
    }
}

#[derive(Deserialize)]
struct ImageLimitsOverride {
    resize: Option<ImageResizeOverride>,
}

impl ImageLimitsOverride {
    fn apply(self, limits: &mut crate::models::ModelImageInputLimits) {
        if let Some(resize) = self.resize {
            resize.apply(limits.resize.get_or_insert_with(Default::default));
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageResizeOverride {
    max_width: Option<u32>,
    max_height: Option<u32>,
    max_bytes: Option<usize>,
    jpeg_quality: Option<u8>,
}

impl ImageResizeOverride {
    fn apply(self, resize: &mut crate::models::ModelImageResizeOptions) {
        if let Some(width) = self.max_width { resize.max_width = Some(width); }
        if let Some(height) = self.max_height { resize.max_height = Some(height); }
        if let Some(bytes) = self.max_bytes { resize.max_bytes = Some(bytes); }
        if let Some(quality) = self.jpeg_quality { resize.jpeg_quality = Some(quality); }
    }
}

pub fn apply_custom(models: &mut Vec<Model>, ahead: &[String], bytes: &[u8]) -> Vec<String> {
    let value: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(error) => return vec![format!("was not read: {error}")],
    };
    let mut problems = Vec::new();
    if let Some(entries) = value.as_array() {
        for (index, entry) in entries.iter().enumerate() {
            let mut model = match serde_json::from_value::<Model>(entry.clone()) {
                Ok(model) => model,
                Err(error) => {
                    problems.push(format!("entry {} ({}) was skipped: {error}", index + 1, entry["id"].as_str().unwrap_or("no id")));
                    continue;
                }
            };
            if let Some(existing) = models.iter_mut().find(|entry| entry.provider == model.provider && entry.id == model.id) {
                model.catalog_scope = existing.catalog_scope.clone();
                model.catalog_unverified = existing.catalog_unverified;
                model.public_catalog = existing.public_catalog;
                if model.context_window.is_some() { model.window_source=Some("Configured limit".into()); }
                model.supports_reasoning_effort_updates = existing.supports_reasoning_effort_updates;
                model.multi_agent_reasoning_effort = existing.multi_agent_reasoning_effort.clone();
                *existing = model;
            } else { models.push(model); }
        }
        let company = |model: &Model| ahead.iter().position(|provider| *provider == model.provider)
            .or_else(|| entries.iter().position(|entry| entry["provider"] == model.provider).map(|at| ahead.len() + at))
            .unwrap_or(ahead.len() + entries.len());
        let written = |model: &Model| entries.iter().position(|entry| entry["provider"] == model.provider && entry["id"] == model.id)
            .unwrap_or(entries.len());
        models.sort_by_key(|model| (company(model), written(model)));
        return problems;
    }
    let Some(providers) = value["providers"].as_object() else {
        return vec!["was not read: expected a list of models or a \"providers\" object".into()];
    };
    for (provider, settings) in providers {
        let Some(overrides) = settings["modelOverrides"].as_object() else {
            problems.push(format!("provider {provider} was skipped: no \"modelOverrides\" object"));
            continue;
        };
        for (id, change) in overrides {
            let change = match serde_json::from_value::<MetadataOverride>(change.clone()) {
                Ok(change) => change,
                Err(error) => {
                    problems.push(format!("override {provider}/{id} was skipped: {error}"));
                    continue;
                }
            };
            let Some(model) = models.iter_mut().find(|entry| entry.provider == *provider && entry.id == *id) else {
                continue;
            };
            if let Some(context) = change.context_window {
                model.context_window = Some(context);
                model.window_source = Some("Configured limit".into());
            }
            if let Some(name) = change.name { model.name = name; }
            if let Some(limits) = change.input_limits {
                limits.apply(model.input_limits.get_or_insert_with(Default::default));
            }
        }
    }
    problems
}

pub struct Registry {
    pub models: Vec<Model>,
    pub unread: Vec<String>,
    pub diagnostics: Vec<String>,
}

pub fn compose(agent_dir: &Path) -> Registry {
    let mut unread = Vec::new();
    let mut diagnostics = Vec::new();
    let mut models = match applied::applied_models(agent_dir) {
        Ok(models) => models.unwrap_or_else(curated),
        Err(error) => {
            unread.push(format!("Downloaded model list was not used: {error}"));
            curated()
        }
    };
    let ahead: Vec<String> = models.iter().map(|model| model.provider.clone()).collect();
    if let Some(auto) = models.iter_mut().find(|m| m.provider == "openrouter" && m.id == "openrouter/auto"
        && m.thinking_levels.as_slice() == ["off"]) {
        auto.thinking_levels = std::iter::once("default").chain(crate::models::ThinkingLevel::ALL.iter().map(|l| l.as_str()))
            .map(str::to_owned).collect();
        auto.default_thinking = "default".into();
    }
    for entry in crate::providers::catalog::catalog_models("openrouter").unwrap_or(&[]) {
        if entry.api != crate::Api::OpenaiCompletions || models.iter().any(|m| m.provider == "openrouter" && m.id == entry.id) { continue; }
        let Ok(catalog) = crate::model_catalog::CatalogModel::from_embedded(entry.clone()) else { continue };
        let mut levels = vec!["default".into()];
        if entry.reasoning { levels.extend(catalog.supported_thinking_levels); }
        models.push(Model { provider:entry.provider.clone(), id:entry.id.clone(), name:entry.name.clone(), thinking_levels:levels,
            default_thinking:"default".into(), context_window:u32::try_from(entry.context_window).ok(), input_limits:entry.input_limits.clone(),
            supports_reasoning_effort_updates:crate::api::openrouter::inline_effort(&entry.id), multi_agent_reasoning_effort:None,
            catalog_scope:None, catalog_unverified:false, window_source:None, public_catalog:false, default_model:None, promotes_to:None });
    }
    let servers = ox_auth::servers();
    for provider in crate::providers::catalog::catalog_providers().into_iter().chain(servers.iter().map(|server| server.id.as_str())) {
        let loaded = (|| -> Result<Option<cache::Loaded>, String> {
            let bytes = match read_catalog(&agent_dir.join(cache::filename(provider))) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.to_string()),
            };
            let expected = ox_auth::probe_auth_observation(provider).map_err(|error| error.to_string())?
                .map(|observation| cache::Scope::capture(&observation,
                    cache::client_version(provider, agent_dir)?)).transpose()?;
            let mut loaded = cache::load(&bytes, provider, expected.as_ref())?;
            if expected.is_none() { loaded.diagnostic = None; }
            Ok(Some(loaded))
        })();
        let loaded = match loaded {
            Ok(Some(loaded)) => loaded,
            Ok(None) => continue,
            Err(error) => {
                diagnostics.push(format!("{provider} model cache unavailable: {error}"));
                continue;
            }
        };
        if let Some(diagnostic) = loaded.diagnostic { diagnostics.push(diagnostic); }
        for description in loaded.descriptions {
            if !models.iter().any(|model| model.provider == description.provider && model.id == description.id) {
                models.push(description);
            }
        }
        let Some(mut cached) = loaded.models else { continue };
        for model in &mut cached {
            let Some(known) = models.iter().find(|known| known.provider == provider && known.id == model.id) else { continue };
            match provider {
                "openai-codex" | "openrouter" => {}
                "xai" => {
                    let scope = model.catalog_scope.take();
                    *model = known.clone();
                    model.catalog_scope = scope;
                }
                _ => {
                    model.default_model = known.default_model;
                    model.promotes_to = known.promotes_to.clone();
                }
            }
        }
        let position = models.iter().position(|model| model.provider == provider).unwrap_or(models.len());
        models.retain(|model| model.provider != provider);
        models.splice(position..position, cached);
    }
    for model in &mut models {
        if model.provider == "xai" && matches!(model.id.as_str(), "grok-4.3" | "grok-4.3-latest")
            && model.thinking_levels.as_slice() == ["off"] {
            if let Some(bundled) = curated().into_iter().find(|entry| entry.provider == "xai" && entry.id == "grok-4.3") {
                model.thinking_levels = bundled.thinking_levels;
                model.default_thinking = bundled.default_thinking;
            }
        }
    }
    for provider in crate::providers::catalog::catalog_providers() {
        if !models.iter().any(|model| model.provider == provider) && !matches!(ox_auth::probe_for_request(provider), Ok(None)) {
            models.extend(bundled(provider));
        }
    }
    let path = agent_dir.join("models.json");
    let problems = match read_catalog(&path) {
        Ok(bytes) if bytes.len() > 1024 * 1024 => vec!["was not read: larger than 1 MiB".into()],
        Ok(bytes) => apply_custom(&mut models, &ahead, &bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => vec![format!("was not read: {error}")],
    };
    unread.extend(problems.into_iter().map(|problem| format!("{} {problem}", path.display())));
    unread.extend(preferences::problem(agent_dir));
    Registry { models, unread, diagnostics }
}

pub fn read_catalog(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let mut bytes = Vec::new();
    file.take(16 * 1024 * 1024).read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn written_windows(agent_dir: &Path, provider: &str) -> std::collections::BTreeMap<String, u32> {
    let written = read_catalog(&agent_dir.join("models.json")).ok().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    written.as_ref().and_then(|written| written["providers"][provider]["modelOverrides"].as_object()).into_iter().flatten()
        .filter_map(|(id, change)| Some((id.clone(), u32::try_from(change["contextWindow"].as_u64()?).ok()?))).collect()
}

