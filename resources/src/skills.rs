use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[path = "skills_metadata.rs"]
mod metadata;
pub(crate) use metadata::fields as metadata_fields;
pub use metadata::parse;
#[path = "skills_loader.rs"]
mod loader;
pub(crate) use loader::load_with_trust;
pub use loader::load;
#[path = "skills_selection.rs"]
mod selection;
pub use selection::Selection;

pub fn listed(config: &super::Config, skills: Vec<Skill>) -> Vec<Skill> {
    let selection = Selection::load(config);
    let stacked: Vec<String> = skills
        .iter()
        .filter(|skill| selection.stacks.contains(&skill.name))
        .flat_map(|skill| std::iter::once(&skill.name).chain(&skill.stack).cloned())
        .collect();
    skills
        .into_iter()
        .filter(|skill| selection.lists(&skill.name, stacked.contains(&skill.name)))
        .collect()
}

pub fn resolve_paths(cwd: &std::path::Path, paths: &[String]) -> Result<Vec<PathBuf>, String> {
    paths
        .iter()
        .map(|path| {
            let path = path.trim_matches(super::template_args::whitespace);
            if path.is_empty() {
                return Err("skill paths must not be empty".into());
            }
            if path == "~" || path.starts_with("~/") {
                Ok(ox_protocol::paths::home_directory()
                    .ok_or("HOME or USERPROFILE required for skill path")?
                    .join(path.strip_prefix("~/").unwrap_or("")))
            } else {
                Ok(cwd.join(path))
            }
        })
        .collect()
}

#[derive(Debug, Default, Serialize)]
pub struct Catalog {
    pub skills: Vec<Skill>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub skill: Option<Skill>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub file_path: PathBuf,
    pub base_dir: PathBuf,
    pub disable_model_invocation: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stack: Vec<String>,
}

fn xml(output: &mut String, text: &str) {
    for ch in text.chars() {
        let mut encoded = [0; 4];
        output.push_str(match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&apos;",
            _ => ch.encode_utf8(&mut encoded),
        });
    }
}

pub fn format_for_prompt(skills: &[Skill], has_read: bool) -> Result<String, String> {
    let mut output = String::new();
    if !has_read {
        return Ok(output);
    }
    for skill in skills
        .iter()
        .filter(|skill| !skill.disable_model_invocation)
    {
        if output.is_empty() {
            output.push_str("\n\nChoose skills by matching their descriptions to the work at hand. Open each applicable SKILL.md with read. Its directory is the base for relative references. Give tools the resulting absolute paths.\n\n<available_skills>");
        }
        output.push_str("\n  <skill>\n    <name>");
        xml(&mut output, &skill.name);
        output.push_str("</name>\n    <description>");
        xml(&mut output, &skill.description);
        output.push_str("</description>\n    <location>");
        xml(
            &mut output,
            skill.file_path.to_str().ok_or("skill path must be UTF-8")?,
        );
        output.push_str("</location>\n  </skill>");
    }
    if !output.is_empty() {
        output.push_str("\n</available_skills>");
    }
    Ok(output)
}

pub fn expand_command(
    text: &str,
    cwd: &std::path::Path,
    config: &super::Config,
) -> Result<String, String> {
    let Some(command) = text.strip_prefix("/skill:") else {
        return Ok(text.into());
    };
    let split = command
        .find(super::template_args::whitespace)
        .unwrap_or(command.len());
    let name = &command[..split];
    if name.is_empty() {
        return Ok(text.into());
    }
    let Some((skill, raw)) = loader::find(cwd, config, name)? else {
        return Ok(text.into());
    };
    let body = super::templates::body(&raw)?;
    if body.trim().is_empty() {
        return Ok(text.into());
    }
    let location = skill.file_path.display().to_string().replace('\\', "/");
    let base = skill.base_dir.display().to_string().replace('\\', "/");
    let mut expanded=format!("<skill name=\"{name}\" location=\"{location}\">\nReferences are relative to {base}.\n\n{}\n</skill>",body.trim());
    let args = command[split..].trim();
    if !args.is_empty() {
        expanded.push_str("\n\n");
        expanded.push_str(args);
    }
    Ok(expanded)
}

