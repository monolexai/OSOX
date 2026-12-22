use super::{Catalog, Diagnostic};
use crate::Config;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum DiscoveryMode {
    Native,
    Portable,
}

struct DiscoveryRoot<'a> {
    path: &'a Path,
    canonical: PathBuf,
    mode: DiscoveryMode,
}

#[derive(Default)]
struct Scan {
    catalog: Catalog,
    directories: HashSet<(PathBuf, PathBuf, DiscoveryMode)>,
    files: HashSet<PathBuf>,
    names: HashSet<String>,
    sources: HashMap<PathBuf, String>,
}

impl Scan {
    fn warning(&mut self, path: &Path, message: impl Into<String>) {
        self.catalog.diagnostics.push(Diagnostic {
            path: path.into(),
            message: message.into(),
        });
    }

    fn read(&mut self, path: &Path) -> Option<String> {
        match crate::read_raw(path) {
            Ok(text) => text,
            Err(error) => {
                self.warning(path, error);
                None
            }
        }
    }

    fn file(&mut self, path: &Path) -> Result<(), String> {
        let canonical = match path.canonicalize() {
            Ok(path) => path,
            Err(_) => return Ok(()),
        };
        if self.files.contains(&canonical) {
            return Ok(());
        }
        let Some(raw) = self.read(path) else {
            return Ok(());
        };
        let parsed = super::parse(path, &raw);
        self.sources.insert(path.to_path_buf(), raw);
        if path.file_name().is_some_and(|name| name == "SKILL.md") || parsed.skill.is_some() {
            for warning in parsed.warnings {
                self.warning(path, warning);
            }
        }
        if let Some(skill) = parsed.skill {
            if self.names.contains(&skill.name) {
                self.warning(path, format!("skill name collision: {}", skill.name));
            } else {
                self.names.insert(skill.name.clone());
                self.files.insert(canonical);
                self.catalog.skills.push(skill);
            }
        }
        Ok(())
    }

    fn rules(
        &mut self,
        dir: &Path,
        root: &Path,
        builder: &mut GitignoreBuilder,
    ) -> Result<Gitignore, String> {
        let relative = dir
            .strip_prefix(root)
            .map_err(|_| "skill directory escaped root")?;
        let prefix = if relative.as_os_str().is_empty() {
            String::new()
        } else {
            format!("{}/", relative.to_string_lossy().replace('\\', "/"))
        };
        for name in [".gitignore", ".ignore", ".fdignore"] {
            let path = dir.join(name);
            if let Some(text) = self.read(&path) {
                for line in text.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    let (negated, pattern) = if let Some(pattern) = line.strip_prefix('!') {
                        ("!", pattern)
                    } else {
                        ("", line)
                    };
                    let pattern = format!(
                        "{negated}{prefix}{}",
                        pattern.strip_prefix('/').unwrap_or(pattern)
                    );
                    if let Err(error) = builder.add_line(Some(path.clone()), &pattern) {
                        self.warning(&path, error.to_string());
                    }
                }
            }
        }
        builder.build().map_err(|e| e.to_string())
    }

    fn directory(
        &mut self,
        dir: &Path,
        root: &DiscoveryRoot<'_>,
        initial: bool,
        builder: &mut GitignoreBuilder,
    ) -> Result<(), String> {
        let canonical = match dir.canonicalize() {
            Ok(path) => path,
            Err(_) => return Ok(()),
        };
        if !self
            .directories
            .insert((canonical, root.canonical.clone(), root.mode))
        {
            return Ok(());
        }
        let mut entries = Vec::new();
        match std::fs::read_dir(dir) {
            Ok(reader) => {
                for entry in reader {
                    match entry {
                        Ok(entry) => entries.push(entry),
                        Err(error) => self.warning(dir, error.to_string()),
                    }
                }
            }
            Err(error) => {
                self.warning(dir, error.to_string());
                return Ok(());
            }
        }
        entries.sort_by_key(|entry| entry.file_name());
        let rules = self.rules(dir, root.path, builder)?;
        let declared = dir.join("SKILL.md");
        let declared_name_matches = matches!(root.mode, DiscoveryMode::Native)
            || entries.iter().any(|entry| entry.file_name() == "SKILL.md");
        if declared_name_matches
            && declared.is_file()
            && !rules
                .matched_path_or_any_parents(&declared, false)
                .is_ignore()
        {
            self.file(&declared)?;
            return Ok(());
        }
        for entry in entries {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                self.warning(&entry.path(), "skill filename must be UTF-8");
                continue;
            };
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let path = entry.path();
            let directory = path.is_dir();
            if rules
                .matched_path_or_any_parents(&path, directory)
                .is_ignore()
            {
                continue;
            }
            if directory {
                self.directory(&path, root, false, builder)?;
            } else if name.ends_with(".md")
                && path.is_file()
                && match root.mode {
                    DiscoveryMode::Native => initial,
                    DiscoveryMode::Portable => !initial,
                }
            {
                self.file(&path)?;
            }
        }
        Ok(())
    }

    fn path(&mut self, path: &Path) -> Result<(), String> {
        self.path_with_mode(path, DiscoveryMode::Native)
    }

    fn path_with_mode(&mut self, path: &Path, mode: DiscoveryMode) -> Result<(), String> {
        if path.is_dir() {
            let Ok(canonical) = path.canonicalize() else {
                return Ok(());
            };
            let root = DiscoveryRoot {
                path,
                canonical,
                mode,
            };
            self.directory(path, &root, true, &mut GitignoreBuilder::new(path))
        } else if path.is_file() && path.extension().is_some_and(|extension| extension == "md") {
            self.file(path)
        } else {
            Ok(())
        }
    }
}

fn project_roots(cwd: &Path) -> Result<Vec<PathBuf>, String> {
    let cwd = cwd.canonicalize().map_err(|error| error.to_string())?;
    let mut roots = Vec::new();
    for ancestor in cwd.ancestors() {
        roots.push(ancestor.to_path_buf());
        let git = ancestor.join(".git");
        if git.is_dir() || git.is_file() {
            return Ok(roots);
        }
    }
    Ok(vec![cwd])
}

impl Scan {
    fn discover(
        &mut self,
        cwd: &Path,
        config: &Config,
        paths: &[PathBuf],
        trusted: bool,
        home: Option<&Path>,
    ) -> Result<(), String> {
        self.path(&config.agent_dir.join("skills"))?;
        if trusted {
            self.path(&cwd.join(".ox/skills"))?;
        }
        for path in paths {
            self.path(&cwd.join(path))?;
        }
        let user_skills = home.map(|home| home.join(".agents/skills"));
        let user_canonical = user_skills
            .as_ref()
            .and_then(|path| path.canonicalize().ok());
        if trusted {
            for root in project_roots(cwd)? {
                let skills = root.join(".agents/skills");
                if user_skills.as_ref() == Some(&skills)
                    || user_canonical
                        .as_ref()
                        .is_some_and(|user| skills.canonicalize().ok().as_ref() == Some(user))
                {
                    continue;
                }
                if crate::trust::decision(&root, config)? {
                    self.path_with_mode(&skills, DiscoveryMode::Portable)?;
                }
            }
        }
        if let Some(skills) = user_skills {
            self.path_with_mode(&skills, DiscoveryMode::Portable)?;
        }
        Ok(())
    }
}

pub fn load(cwd: &Path, config: &Config, paths: &[PathBuf]) -> Result<Catalog, String> {
    load_with_trust(cwd, config, paths, crate::trust::decision(cwd, config)?)
}

pub(crate) fn load_with_trust(
    cwd: &Path,
    config: &Config,
    paths: &[PathBuf],
    trusted: bool,
) -> Result<Catalog, String> {
    let mut scan = Scan::default();
    scan.discover(
        cwd,
        config,
        paths,
        trusted,
        ox_protocol::paths::home_directory().as_deref(),
    )?;
    Ok(scan.catalog)
}

pub fn find(
    cwd: &Path,
    config: &Config,
    name: &str,
) -> Result<Option<(super::Skill, String)>, String> {
    let mut scan = Scan::default();
    scan.discover(
        cwd,
        config,
        &[],
        crate::trust::decision(cwd, config)?,
        ox_protocol::paths::home_directory().as_deref(),
    )?;
    let Some(skill) = scan
        .catalog
        .skills
        .into_iter()
        .find(|skill| skill.name == name)
    else {
        return Ok(None);
    };
    let raw = scan
        .sources
        .remove(&skill.file_path)
        .ok_or("selected skill source disappeared during discovery")?;
    Ok(Some((skill, raw)))
}

