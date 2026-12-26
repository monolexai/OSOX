use super::{skills, templates, Config};
use std::path::Path;

pub fn expand(
    text: &str,
    cwd: &Path,
    config: &Config,
    template_paths: &[String],
) -> Result<String, String> {
    expand_with_skill_paths(text, cwd, config, template_paths, &[])
}

pub fn expand_with_skill_paths(
    text: &str,
    cwd: &Path,
    config: &Config,
    template_paths: &[String],
    skill_paths: &[String],
) -> Result<String, String> {
    let expanded = skill(text, cwd, config, skill_paths)?;
    templates::expand_with_paths(&expanded, cwd, config, template_paths)
}

fn skill(text: &str, cwd: &Path, config: &Config, paths: &[String]) -> Result<String, String> {
    let Some(command) = text.strip_prefix("/skill:") else {
        return Ok(text.into());
    };
    let (name, args) = command.split_once(' ').unwrap_or((command, ""));
    let paths = skills::resolve_paths(cwd, paths)?;
    let catalog = skills::load(cwd, config, &paths)?;
    let Some(skill) = catalog.skills.iter().find(|skill| skill.name == name) else {
        return Err(format!(
            "Skill not found: {name}. Use /reload to refresh available skills."
        ));
    };
    let raw =
        super::read_raw(&skill.file_path)?.ok_or("skill file disappeared before admission")?;
    let body = templates::body(&raw)?;
    let body = body.trim_matches(super::template_args::whitespace);
    let args = args.trim_matches(super::template_args::whitespace);
    let mut expanded = format!(
        "<skill name=\"{}\" location=\"{}\">\nReferences are relative to {}.\n\n{body}\n</skill>",
        skill.name,
        skill.file_path.display(),
        skill.base_dir.display()
    );
    if !args.is_empty() {
        expanded.push_str("\n\n");
        expanded.push_str(args);
    }
    Ok(expanded)
}
