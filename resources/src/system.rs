use super::{Config, ContextFile};
use std::path::Path;

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CapturedSkill {
    pub name: String,
    pub description: String,
    pub file_path: String,
    pub disable_model_invocation: bool,
}

fn trusted(cwd: &Path, config: &Config) -> Result<bool, String> {
    super::trust::decision(cwd, config)
}

fn discover(
    cwd: &Path,
    config: &Config,
    name: &str,
    trusted: bool,
) -> Result<Option<String>, String> {
    if trusted {
        if let Some(text) = super::read(&cwd.join(".ox").join(name))? {
            return Ok(Some(text));
        }
    }
    super::read(&config.agent_dir.join(name))
}

pub fn compose_for_host(
    custom: Option<&str>,
    tool_names: &[&str],
    cwd: &Path,
    config: &Config,
    files: &[ContextFile],
    runtime: &str,
) -> Result<String, String> {
    let mut prompt = custom
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| super::default_prompt::build_for_runtime(tool_names, runtime));
    let clean = super::clean();
    if !clean {
        if let Some(append) = discover(cwd, config, "APPEND_SYSTEM.md", trusted(cwd, config)?)?
            .filter(|text| !text.is_empty())
        {
            if !prompt.is_empty() {
                prompt.push_str("\n\n");
            }
            prompt.push_str(&append);
        }
    }
    if let Some(context) = super::prompt(files, cwd) {
        prompt.push_str("\n\n");
        prompt.push_str(&context);
    } else {
        prompt.push_str(&format!(
            "\nCurrent working directory: {}",
            cwd.display().to_string().replace('\\', "/")
        ));
    }
    if !clean {
        let catalog = super::skills::load(cwd, config, &[])?;
        let skills = super::skills::format_for_prompt(
            &super::skills::listed(config, catalog.skills),
            tool_names.contains(&"read"),
        )?;
        if !skills.is_empty() {
            prompt.push_str(&skills);
        }
    }
    Ok(prompt)
}

pub fn compose_captured(
    custom: Option<&str>,
    append: Option<&str>,
    tool_names: &[&str],
    cwd: &Path,
    files: &[ContextFile],
    skills: &[CapturedSkill],
    runtime: &str,
) -> Result<String, String> {
    let mut prompt = custom
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| super::default_prompt::build_for_runtime(tool_names, runtime));
    if let Some(append) = append.filter(|text| !text.trim().is_empty()) {
        prompt.push_str("\n\n");
        prompt.push_str(append.trim_end());
    }
    if !files.is_empty() {
        prompt
            .push_str("\n\n<project_context>\n\nProject-specific instructions and guidelines:\n\n");
        for file in files {
            prompt.push_str(&format!(
                "<project_instructions path=\"{}\">\n{}\n</project_instructions>\n\n",
                file.path.display().to_string().replace('\\', "/"),
                file.content
            ));
        }
        prompt.push_str("</project_context>\n");
    }
    let converted: Vec<_> = skills
        .iter()
        .map(|skill| {
            let file_path = std::path::PathBuf::from(&skill.file_path);
            super::skills::Skill {
                name: skill.name.clone(),
                description: skill.description.clone(),
                base_dir: file_path.parent().unwrap_or(&file_path).to_path_buf(),
                file_path,
                disable_model_invocation: skill.disable_model_invocation,
                stack: Vec::new(),
            }
        })
        .collect();
    prompt.push_str(&super::skills::format_for_prompt(
        &converted,
        tool_names.contains(&"read"),
    )?);
    prompt.push_str(&format!(
        "\nCurrent working directory: {}",
        cwd.display().to_string().replace('\\', "/")
    ));
    Ok(prompt)
}
