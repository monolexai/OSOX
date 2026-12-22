use super::{template_args, Config};
use std::path::Path;
#[path = "template_catalog.rs"]
mod catalog;
pub use catalog::{load, Catalog, Template};

pub fn body(raw: &str) -> Result<String, String> {
    normalized_body(
        raw.strip_prefix('\u{feff}')
            .unwrap_or(raw)
            .replace("\r\n", "\n")
            .replace('\r', "\n"),
    )
}

fn normalized_body(normalized: String) -> Result<String, String> {
    if !normalized.starts_with("---") {
        return Ok(normalized);
    }
    let Some(end) = normalized[3..].find("\n---").map(|index| index + 3) else {
        return Ok(normalized);
    };
    let yaml = normalized.get(4..end).unwrap_or("");
    for event in saphyr_parser::Parser::new_from_str(yaml) {
        event.map_err(|_| "invalid prompt template frontmatter")?;
    }
    Ok(normalized[end + 4..]
        .trim_matches(template_args::whitespace)
        .to_owned())
}

pub fn expand(text: &str, cwd: &Path, config: &Config) -> Result<String, String> {
    expand_with_paths(text, cwd, config, &[])
}

pub fn disabled() -> bool {
    matches!(
        std::env::var("MONOLEX_RUNTIME_NO_PROMPT_TEMPLATES")
            .ok()
            .as_deref(),
        Some("1") | Some("true")
    )
}

pub fn expand_for_host(
    text: &str,
    cwd: &Path,
    config: &Config,
) -> Result<String, String> {
    if disabled() {
        return Ok(text.into());
    }
    let Some(command) = text.strip_prefix('/') else {
        return Ok(text.into());
    };
    let split = command
        .find(template_args::whitespace)
        .unwrap_or(command.len());
    let name = &command[..split];
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', ':']) {
        return Ok(text.into());
    }
    let file = format!("{name}.md");
    let mut raw = super::read(&config.agent_dir.join("prompts").join(&file))?;
    if raw.is_none() && super::trust::decision(cwd, config)? {
        raw = super::read(&cwd.join(".ox/prompts").join(&file))?;
    }
    let Some(raw) = raw else {
        return Ok(text.into());
    };
    let body = body(&raw)?;
    Ok(template_args::substitute(&body, &template_args::parse(&command[split..])))
}

pub fn expand_with_paths(
    text: &str,
    cwd: &Path,
    config: &Config,
    paths: &[String],
) -> Result<String, String> {
    let Some(command) = text.strip_prefix('/') else {
        return Ok(text.into());
    };
    let split = command
        .find(template_args::whitespace)
        .unwrap_or(command.len());
    let name = &command[..split];
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\', ':']) {
        return Ok(text.into());
    }
    let file = format!("{name}.md");
    let mut raw = super::read_raw(&config.agent_dir.join("prompts").join(&file))?;
    if raw.is_none() && super::trust::decision(cwd, config)? {
        raw = super::read_raw(&cwd.join(".ox/prompts").join(&file))?;
    }
    if raw.is_none() {
        for path in paths {
            let path = path.trim_matches(template_args::whitespace);
            let resolved = if path == "~" || path.starts_with("~/") {
                ox_protocol::paths::home_directory()
                    .ok_or("HOME or USERPROFILE required for template path")?
                    .join(path.strip_prefix("~/").unwrap_or(""))
            } else {
                cwd.join(path)
            };
            if resolved.is_dir() {
                raw = super::read_raw(&resolved.join(&file))?;
            } else if resolved.extension().is_some_and(|ext| ext == "md")
                && resolved.file_stem().is_some_and(|stem| stem == name)
            {
                raw = super::read_raw(&resolved)?;
            }
            if raw.is_some() {
                break;
            }
        }
    }
    let Some(raw) = raw else {
        return Ok(text.into());
    };
    let body = body(&raw)?;
    Ok(template_args::substitute(&body, &template_args::parse(&command[split..])))
}
