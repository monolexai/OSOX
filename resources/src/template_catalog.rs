use crate::{
    skills::{metadata_fields, Diagnostic},
    Config,
};
use serde::Serialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub name: String,
    pub description: String,
    pub file_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
}

#[derive(Default, Debug, Serialize)]
pub struct Catalog {
    pub templates: Vec<Template>,
    pub diagnostics: Vec<Diagnostic>,
}

fn metadata(path: &Path, raw: &str) -> Result<Template, String> {
    let name = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or("template name must be UTF-8")?;
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(crate::template_args::whitespace)
    {
        return Err("template name is not invocable".into());
    }
    let fields = metadata_fields(raw)?;
    let body = super::body(raw)?;
    let description = fields
        .get("description")
        .and_then(serde_json::Value::as_str)
        .filter(|description| !description.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let line = body
                .lines()
                .find(|line| {
                    !line
                        .trim_matches(crate::template_args::whitespace)
                        .is_empty()
                })
                .unwrap_or("");
            let units: Vec<_> = line.encode_utf16().take(61).collect();
            let mut description = String::from_utf16_lossy(&units[..units.len().min(60)]);
            if units.len() > 60 {
                description.push_str("...");
            }
            description
        });
    let argument_hint = fields
        .get("argument-hint")
        .and_then(serde_json::Value::as_str)
        .filter(|hint| !hint.is_empty())
        .map(str::to_owned);
    Ok(Template {
        name: name.into(),
        description,
        file_path: path.into(),
        argument_hint,
    })
}

pub fn load(cwd: &Path, config: &Config, paths: &[String]) -> Result<Catalog, String> {
    let mut roots = vec![config.agent_dir.join("prompts")];
    if crate::trust::decision(cwd, config)? {
        roots.push(cwd.join(".ox/prompts"));
    }
    roots.extend(crate::skills::resolve_paths(cwd, paths)?);
    let mut catalog = Catalog::default();
    let mut names = HashSet::new();
    for root in roots {
        let mut files = Vec::new();
        if root.is_dir() {
            for entry in std::fs::read_dir(&root).map_err(|e| e.to_string())? {
                let path = entry.map_err(|e| e.to_string())?.path();
                if path.is_file() && path.extension().is_some_and(|extension| extension == "md") {
                    files.push(path);
                }
            }
            files.sort();
        } else if root.is_file() && root.extension().is_some_and(|extension| extension == "md") {
            files.push(root);
        }
        for path in files {
            let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            if !names.insert(name.to_owned()) {
                continue;
            }
            let result = crate::read_raw(&path).and_then(|raw| {
                let raw = raw.ok_or("template disappeared during discovery")?;
                metadata(&path, &raw)
            });
            match result {
                Ok(template) => {
                    catalog.templates.push(template);
                }
                Err(message) => catalog.diagnostics.push(Diagnostic { path, message }),
            }
        }
    }
    Ok(catalog)
}

