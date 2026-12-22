use super::Model;
use crate::api::anthropic_messages::DEFAULT_MAX_OUTPUT_TOKENS;
use crate::models::{ModelInfo, ThinkingLevel};
use crate::providers::catalog::catalog_models;
use crate::Api;
use serde_json::Value;
use std::cmp::Reverse;

const OTHER_JOBS: [&str; 20] = ["audio", "batch", "computer-use", "dall-e", "deep-research", "embed", "evaluation", "extraction",
    "guard", "image", "live", "moderation", "realtime", "rerank", "sora", "speech", "transcri", "tts", "video", "whisper"];

pub(super) const WINDOWS: &[&str] = &["/context_length", "/context_window", "/max_context_length", "/max_input_tokens", "/inputTokenLimit",
    "/limit/context", "/limits/max_context_length", "/max_model_len"];
pub(super) const ANSWERS: &[&str] = &["/max_tokens", "/max_completion_tokens", "/outputTokenLimit", "/limit/output",
    "/limits/max_completion_tokens"];

pub fn address(provider: &str) -> Option<String> {
    let first = catalog_models(provider).ok()?.first()?;
    if first.base_url.contains('{') { return None; }
    let path = match first.api {
        Api::AnthropicMessages if provider == "anthropic" => "/v1/models?limit=1000",
        Api::AnthropicMessages | Api::MistralConversations => "/v1/models",
        Api::GoogleGenerativeAi => "/models?pageSize=1000",
        Api::OpenaiCompletions | Api::OpenaiResponses => "/models",
        _ => return None,
    };
    Some(format!("{}{path}", first.base_url))
}

pub fn read(provider: &str, value: &Value) -> Result<(Vec<Model>, Vec<ModelInfo>), String> {
    let carried = catalog_models(provider).map_err(|error| error.to_string())?;
    let mut rows = rows(value).ok_or_else(|| format!("{provider} answered without a model list"))?;
    rows.sort_by_key(|row| Reverse(row["created"].as_u64().map(|second| second / 86_400)));
    let mut facts = Vec::new();
    let mut models = Vec::new();
    for row in rows {
        let Some(id) = row["id"].as_str().or_else(|| row["name"].as_str()) else { continue };
        let id = id.strip_prefix("models/").unwrap_or(id);
        if !converses(id) || !answers_chat(row) { continue; }
        if let Some(entry) = carried.iter().find(|entry| entry.id == id) {
            models.extend(super::described(entry));
            continue;
        }
        let Some(entry) = describe(carried, id, row) else { continue };
        let Some(model) = modelled(&entry, row) else { continue };
        models.push(model);
        facts.push(entry);
    }
    if models.is_empty() { return Err(format!("{provider} listed no models")); }
    Ok((models, facts))
}

pub(super) fn rows(value: &Value) -> Option<Vec<&Value>> {
    Some(value.as_array().or_else(|| value["data"].as_array()).or_else(|| value["models"].as_array())?.iter().collect())
}

pub(super) fn modelled(entry: &ModelInfo, row: &Value) -> Option<Model> {
    let mut model = super::described(entry)?;
    if entry.reasoning {
        let stated = text(row, &["/reasoning/default_effort"]).map(|level| if level == "none" { "off" } else { level });
        model.default_thinking = stated.filter(|level| model.thinking_levels.iter().any(|known| known == level))
            .unwrap_or("default").to_owned();
        model.thinking_levels.insert(0, "default".into());
    } else if efforts(row).is_none() && row["supportedGenerationMethods"].is_null() {
        model.thinking_levels = vec!["default".into()];
        model.default_thinking = "default".into();
    }
    Some(model)
}

fn describe(carried: &[ModelInfo], id: &str, row: &Value) -> Option<ModelInfo> {
    let route = match row["api"].as_object() {
        Some(stated) => Some(stated_route(row["recommended_api"].as_str(), stated)?),
        None => None,
    };
    let nearest = carried.iter()
        .max_by_key(|entry| (route.is_none_or(|(api, _)| api == entry.api), family(&entry.id) == family(id), closeness(&entry.id, id)))?;
    let related = family(&nearest.id) == family(id);
    let mut entry = nearest.clone();
    entry.id = id.into();
    entry.name = text(row, &["/display_name", "/displayName", "/name"]).filter(|name| !name.starts_with("models/")).unwrap_or(id).into();
    if let Some((api, base)) = route {
        entry.api = api;
        entry.base_url = base.into();
    }
    entry.context_window = number(row, WINDOWS).unwrap_or(if related { nearest.context_window } else { 0 });
    entry.max_tokens = number(row, ANSWERS)
        .unwrap_or_else(|| {
            let lent = if related { nearest.max_tokens } else { DEFAULT_MAX_OUTPUT_TOKENS };
            if entry.context_window > 0 { lent.min(entry.context_window / 4) } else { lent }
        });
    match efforts(row) {
        Some(stated) => {
            think(&mut entry, stated);
            if entry.reasoning && entry.api == Api::AnthropicMessages && family(id) == "claude" {
                entry.compat.get_or_insert_with(Default::default).force_adaptive_thinking = Some(true);
            }
        }
        None if related && entry.reasoning && (row["supportedGenerationMethods"].is_null() || row["thinking"] == true) => {
            let lent = entry.thinking_level_map.get_or_insert_with(Default::default);
            lent.insert(ThinkingLevel::Off, None);
            lent.insert(ThinkingLevel::Minimal, None);
        }
        None => {
            entry.reasoning = false;
            entry.thinking_level_map = None;
        }
    }
    Some(entry)
}

pub(super) fn think(entry: &mut ModelInfo, stated: Vec<&str>) {
    entry.reasoning = !stated.is_empty();
    entry.thinking_level_map = Some(ThinkingLevel::ALL.into_iter().map(|level| {
        let wire = if level == ThinkingLevel::Off { "none" } else { level.as_str() };
        (level, stated.contains(&wire).then(|| wire.to_owned()))
    }).collect());
}

pub fn converses(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !OTHER_JOBS.iter().any(|job| name.contains(job))
}

pub(super) fn answers_chat(row: &Value) -> bool {
    let output = ["/architecture/output_modalities", "/modalities/output"].iter().find_map(|at| row.pointer(at)?.as_array());
    let methods = row["supportedGenerationMethods"].as_array();
    row["type"].as_str().is_none_or(converses)
        && row["capabilities"]["completion_chat"] != false && row["supports_chat"] != false
        && output.is_none_or(|modes| modes.iter().any(|mode| mode == "text"))
        && methods.is_none_or(|methods| methods.iter().any(|method| method == "generateContent"))
}

fn stated_route<'a>(recommended: Option<&str>, stated: &'a serde_json::Map<String, Value>) -> Option<(Api, &'a str)> {
    let route = |name: &str| {
        let api = match name {
            "messages" => Api::AnthropicMessages,
            "responses" => Api::OpenaiResponses,
            "chat-completions" => Api::OpenaiCompletions,
            "generate-content" => Api::GoogleGenerativeAi,
            _ => return None,
        };
        let base = stated.get(name)?["base_url"].as_str()?;
        Some((api, if api == Api::AnthropicMessages { base.strip_suffix("/v1").unwrap_or(base) } else { base }))
    };
    recommended.and_then(route).or_else(|| stated.keys().find_map(|name| route(name)))
}

pub(super) fn efforts(row: &Value) -> Option<Vec<&str>> {
    let listed = ["/reasoning/supported_efforts", "/capabilities/reasoning/effort"].iter().find_map(|at| row.pointer(at)?.as_array())
        .or_else(|| row["reasoning_options"].as_array()?.iter().find_map(|option| option["values"].as_array()));
    if let Some(listed) = listed { return Some(listed.iter().filter_map(Value::as_str).collect()); }
    let stated = row.pointer("/capabilities/effort")?.as_object()?;
    Some(stated.iter().filter(|(_, level)| level["supported"] == true).map(|(name, _)| name.as_str()).collect())
}

fn family(id: &str) -> &str {
    let name = id.rsplit('/').next().unwrap_or(id);
    &name[..name.find(|letter: char| !letter.is_ascii_alphabetic()).unwrap_or(name.len())]
}

fn closeness(known: &str, id: &str) -> (usize, bool) {
    let shared = known.bytes().zip(id.bytes()).take_while(|(left, right)| left == right).count();
    (shared, [known, id].iter().all(|name| name.as_bytes().get(shared).is_some_and(u8::is_ascii_digit)))
}

pub(super) fn number(row: &Value, places: &[&str]) -> Option<u64> {
    places.iter().find_map(|at| row.pointer(at)?.as_u64()).filter(|value| *value > 0)
}

pub(super) fn text<'a>(row: &'a Value, places: &[&str]) -> Option<&'a str> {
    places.iter().find_map(|at| row.pointer(at)?.as_str()).filter(|value| !value.is_empty())
}
