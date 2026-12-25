pub mod admission;
pub mod roles;
pub mod default_prompt;
pub mod skills;
pub mod system;
pub mod template_args;
pub mod templates;
pub mod trust;
mod worktree;
use serde::Serialize;
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::Read,
    path::{Path, PathBuf},
};

const CANDIDATES: [&str; 5] = [
    "AGENTS.override.md",
    "AGENTS.md",
    "AGENTS.MD",
    "CLAUDE.md",
    "CLAUDE.MD",
];

#[derive(Clone, Debug, serde::Deserialize, Serialize)]
pub struct Config {
    pub agent_dir: PathBuf,
}

impl Config {
    pub fn display_settings_path(&self) -> PathBuf {
        self.agent_dir.join("settings.json")
    }

    pub fn default_agent_dir() -> Option<PathBuf> {
        ox_protocol::paths::home_directory().map(|home| ox_protocol::paths::ox_root(&home))
    }

    pub fn from_env(cwd: &Path) -> Result<Self, String> {
        let agent_dir = match std::env::var("OX_CODING_AGENT_DIR") {
            Ok(path) if !path.is_empty() => cwd.join(path),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("agent directory must be UTF-8".into())
            }
            _ => Self::default_agent_dir().ok_or("HOME or USERPROFILE required for project resources")?,
        };
        Ok(Self { agent_dir })
    }

    pub fn child_paths(cwd: &Path) -> Result<(Self, PathBuf), String> {
        let mut config = Self::from_env(cwd)?;
        if !config.agent_dir.is_absolute() {
            config.agent_dir = cwd.join(&config.agent_dir);
        }
        let display = config.display_settings_path();
        Ok((config, display))
    }
}

#[derive(Clone, Debug, serde::Deserialize, Serialize)]
pub struct ContextFile {
    pub path: PathBuf,
    pub content: String,
}

pub fn read(path: &Path) -> Result<Option<String>, String> {
    read_raw(path)
        .map(|text| text.map(|text| text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()))
}

pub fn context_files_disabled() -> bool {
    matches!(
        std::env::var("MONOLEX_RUNTIME_NO_CONTEXT_FILES")
            .ok()
            .as_deref(),
        Some("1") | Some("true")
    )
}

pub fn clean() -> bool {
    matches!(
        std::env::var("OX_CLEAN").ok().as_deref(),
        Some("1") | Some("true")
    )
}

fn read_raw(path: &Path) -> Result<Option<String>, String> {
    match std::fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot inspect project resource {}: {error}",
                path.display()
            ))
        }
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "cannot read project resource {}: {error}",
                path.display()
            ))
        }
    };
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes)
        .map_err(|_| format!("project resource is not UTF-8: {}", path.display()))?;
    Ok(Some(text))
}

fn first(dir: &Path) -> Result<Option<ContextFile>, String> {
    for name in CANDIDATES {
        let path = dir.join(name);
        if let Some(content) = read(&path)? {
            return Ok(Some(ContextFile { path, content }));
        }
    }
    Ok(None)
}

pub fn load(cwd: &Path, config: &Config) -> Result<Vec<ContextFile>, String> {
    if clean() {
        return Ok(Vec::new());
    }
    let ancestors: Vec<_> = cwd.ancestors().collect();
    let shadowed = worktree::shadowed(cwd)?;
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    if let Some(global) = first(&config.agent_dir)? {
        seen.insert(global.path.clone());
        files.push(global);
    }
    for dir in ancestors.into_iter().rev() {
        if let Some(file) = first(dir)? {
            let is_shadowed = shadowed.as_ref().is_some_and(|shadow| {
                std::fs::canonicalize(&file.path).ok().as_ref() == Some(shadow)
            });
            if !is_shadowed && seen.insert(file.path.clone()) {
                files.push(file);
            }
        }
    }
    Ok(files)
}

pub fn load_for_host(
    cwd: &Path,
    config: &Config,
) -> Result<Vec<ContextFile>, String> {
    if context_files_disabled() || clean() {
        return Ok(Vec::new());
    }
    let ancestors: Vec<_> = cwd.ancestors().collect();
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    let visit = |dir: &Path,
                 files: &mut Vec<ContextFile>,
                 seen: &mut HashSet<PathBuf>|
     -> Result<(), String> {
        for name in CANDIDATES {
            let path = dir.join(name);
            if let Some(content) = read(&path)? {
                if seen.insert(path.clone()) {
                    files.push(ContextFile { path, content });
                }
                break;
            }
        }
        Ok(())
    };
    visit(&config.agent_dir, &mut files, &mut seen)?;
    for dir in ancestors.into_iter().rev() {
        visit(dir, &mut files, &mut seen)?;
    }
    Ok(files)
}

pub fn prompt(files: &[ContextFile], cwd: &Path) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let mut text =
        "<project_context>\n\nProject-specific instructions and guidelines:\n\n".to_owned();
    for file in files {
        text.push_str(&format!(
            "<project_instructions path=\"{}\">\n{}\n</project_instructions>\n\n",
            file.path.display(),
            file.content
        ));
    }
    text.push_str(&format!(
        "</project_context>\n\nCurrent working directory: {}",
        cwd.display().to_string().replace('\\', "/")
    ));
    Some(text)
}
