use crate::paint::Transcript;
use crate::selector::Item;
use serde_json::{Map, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const TRUST_REQUIRING_PROJECT_CONFIG_RESOURCES: [&str; 7] = [
    "settings.json",
    "extensions",
    "skills",
    "prompts",
    "themes",
    "SYSTEM.md",
    "APPEND_SYSTEM.md",
];

pub fn trust_options(cwd: &Path) -> Vec<Item> {
    let cwd = normalize(cwd);
    let mut items = vec![Item {
        value: "trust".into(),
        label: "Trust".into(),
        description: cwd.display().to_string(),
        ..Default::default()
    }];
    if let Some(parent) = cwd.parent() {
        if parent != cwd {
            items.push(Item {
                value: "trust-parent".into(),
                label: format!("Trust parent folder ({})", parent.display()),
                description: parent.display().to_string(),
                ..Default::default()
            });
        }
    }
    items.push(Item {
        value: "untrust".into(),
        label: "Do not trust".into(),
        description: cwd.display().to_string(),
        ..Default::default()
    });
    items
}

pub fn is_project_trusted(cwd: &Path) -> bool {
    match read_trust(&trust_path()) {
        Ok(data) => {
            saved_decision_in(cwd, &data).map_or_else(default_project_trust, |(_, trusted)| trusted)
        }
        Err(_) => false,
    }
}

pub fn saved_decision(cwd: &Path) -> Option<(PathBuf, bool)> {
    let Ok(data) = read_trust(&trust_path()) else {
        return None;
    };
    saved_decision_in(cwd, &data)
}

fn saved_decision_in(cwd: &Path, data: &Map<String, Value>) -> Option<(PathBuf, bool)> {
    let mut current = normalize(cwd);
    loop {
        match data.get(&current.display().to_string()) {
            Some(Value::Bool(trusted)) => return Some((current, *trusted)),
            _ => {}
        }
        match current.parent() {
            Some(parent) if parent != current.as_path() => current = parent.to_path_buf(),
            _ => return None,
        }
    }
}

fn default_project_trust() -> bool {
    let Ok(body) = fs::read_to_string(settings_path()) else {
        return false;
    };
    serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .as_object()
                .and_then(|settings| settings.get("defaultProjectTrust"))
                .and_then(Value::as_str)
                .map(|decision| decision == "always")
        })
        .unwrap_or(false)
}

pub fn format_saved_decision(cwd: &Path) -> String {
    let cwd = normalize(cwd);
    match saved_decision(&cwd) {
        None => "none".into(),
        Some((path, trusted)) => {
            let label = if trusted { "trusted" } else { "untrusted" };
            if path == cwd {
                format!("{label} ({})", path.display())
            } else {
                format!("{label} (inherited from {})", path.display())
            }
        }
    }
}

pub fn has_trust_requiring_project_resources(cwd: &Path) -> bool {
    let cwd = normalize(cwd);
    let root = cwd.join(".ox");
    if TRUST_REQUIRING_PROJECT_CONFIG_RESOURCES.iter().any(|entry| root.join(entry).exists())
    {
        return true;
    }
    let home = crate::home::directory().unwrap_or_else(|| ".".into());
    let user_agents = home.join(".agents").join("skills");
    let mut current = cwd;
    loop {
        let agents = current.join(".agents").join("skills");
        if agents != user_agents && agents.exists() {
            return true;
        }
        match current.parent() {
            Some(parent) if parent != current.as_path() => current = parent.to_path_buf(),
            _ => return false,
        }
    }
}

pub(crate) fn untrusted_warning_needed(cwd: &Path) -> bool {
    !is_project_trusted(cwd) && has_trust_requiring_project_resources(cwd)
}

pub(crate) fn paint_untrusted_observation(transcript: &mut Transcript, needed: bool) {
    if !needed {
        return;
    }
    let mut rows = Vec::new();
    if transcript.lines().last().is_none_or(|line| !line.is_empty()) {
        rows.push(String::new());
    }
    rows.push(
        " This project is not trusted. Resources requiring trust are ignored. Use /trust to save a decision; system prompts update on the next request.".into(),
    );
    transcript.record(rows);
}

fn trust_path() -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("trust.json");
        }
    }
    let home = crate::home::directory().unwrap_or_else(|| ".".into());
    ox_protocol::paths::ox_root(&home).join("trust.json")
}

fn settings_path() -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("settings.json");
        }
    }
    let home = crate::home::directory().unwrap_or_else(|| ".".into());
    ox_protocol::paths::ox_root(&home).join("settings.json")
}

fn normalize(cwd: &Path) -> PathBuf {
    cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf())
}

fn read_trust(path: &Path) -> Result<Map<String, Value>, String> {
    if !path.is_file() {
        return Ok(Map::new());
    }
    let body = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&body).map_err(|error| error.to_string())?;
    Ok(value.as_object().cloned().unwrap_or_default())
}

