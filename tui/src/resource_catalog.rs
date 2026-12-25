use crate::{paint::Transcript, rpc::RuntimeClient};
use ox_protocol::ui::Intent;
use serde_json::Value;
use std::path::PathBuf;
#[path = "native_trust.rs"]
pub mod native_trust;

#[derive(Debug, Default)]
pub struct State {
    pub entries: Vec<(String, PathBuf)>,
    pub metadata: std::collections::HashMap<String, (String, String)>,
    pub stacks: Vec<(String, Vec<String>)>,
    pub generation: Option<u64>,
    pub pending: Option<(String, bool)>,
    pub dirty: bool,
    pub pending_session: Option<String>,
}

pub fn request(client: &mut RuntimeClient, transcript: &mut Transcript, announce: bool) -> Result<(), String> {
    for templates in [false, true] {
        let id = client.send(if templates { Intent::GetTemplates } else { Intent::GetSkills })?;
        let generation = transcript.session_generation;
        let session = transcript.session_id.clone();
        let state = state(transcript, templates);
        state.pending_session = Some(session);
        state.generation = Some(generation);
        state.entries.clear();
        state.metadata.clear();
        state.stacks.clear();
        state.dirty = true;
        state.pending = Some((id, announce));
    }
    Ok(())
}

fn state(transcript: &mut Transcript, templates: bool) -> &mut State {
    if templates { &mut transcript.template_catalog } else { &mut transcript.skill_catalog }
}

pub fn apply(transcript: &mut Transcript, event: &Value) {
    let templates = event["command"] == "get_templates";
    let kind = if templates {"templates"} else {"skills"};
    let Some((id, announce)) = state(transcript, templates).pending.as_ref() else { return; };
    if event["id"].as_str() != Some(id) { return; }
    let announce = *announce;
    let pending_session=state(transcript, templates).pending_session.clone();
    if pending_session.as_ref().is_some_and(|session| session != &transcript.session_id) { return; }
    state(transcript, templates).pending = None;
    if event["success"] != true {
        if announce { transcript.show_error(event["error"].as_str().unwrap_or("Resource catalog unavailable")); }
        return;
    }
    let data = &event["data"];
    let Some(skills) = data[kind].as_array() else {
        if announce { transcript.show_error("Invalid engine resource catalog"); }
        return;
    };
    let mut entries = Vec::new();
    let mut metadata = std::collections::HashMap::new();
    let mut stacks = Vec::new();
    for skill in skills {
        let (Some(name), Some(path)) = (skill["name"].as_str(), skill["filePath"].as_str()) else { continue; };
        entries.push((name.to_owned(), PathBuf::from(path)));
        metadata.insert(name.to_owned(), (skill["description"].as_str().unwrap_or("").to_owned(),
            skill["argumentHint"].as_str().unwrap_or("").to_owned()));
        if let Some(stack) = skill["stack"].as_array().filter(|stack| !stack.is_empty()) {
            stacks.push((name.to_owned(), stack.iter().filter_map(Value::as_str).map(str::to_owned).collect()));
        }
    }
    state(transcript, templates).entries = entries;
    state(transcript, templates).metadata = metadata;
    state(transcript, templates).stacks = stacks;
    state(transcript, templates).dirty = true;
    native_trust::observe_catalog(transcript, data);
    if announce {
        transcript.show_status(&format!("Reloaded {} {kind} from engine", skills.len()));
        transcript.record(skills.iter().filter_map(|skill| skill["name"].as_str()).map(|name| format!("{}{}", if templates {"/"} else {"skill:"}, name)));
        if let Some(diagnostics) = data["diagnostics"].as_array() {
            for diagnostic in diagnostics.iter().take(512) {
                if let Some(message) = diagnostic["message"].as_str() { transcript.show_warning(message); }
            }
        }
    }
}

pub fn command_items(
    catalog: &crate::plugins::Catalog,
    transcript: &Transcript,
    profile: &ox_protocol::ui::HostProfile,
) -> Vec<crate::slash::SlashItem> {
    let mut items = crate::slash::command_items(catalog, profile);
    for item in &mut items {
        let metadata = if item.description == "skill" {
            item.value.strip_prefix("skill:").and_then(|name| transcript.skill_catalog.metadata.get(name))
        } else if item.description == "prompt template" { transcript.template_catalog.metadata.get(&item.value) }
        else { None };
        if let Some((description, hint)) = metadata {
            item.description = if hint.is_empty() {description.clone()}
                else if description.is_empty() {hint.clone()}
                else {format!("{hint} — {description}")};
        }
    }
    items
}
