use crate::paint::Transcript;
use crate::settings;
use ox_protocol::ui::HostProfile;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const CONTEXT_CANDIDATES: [&str; 5] = [
    "AGENTS.override.md",
    "AGENTS.md",
    "AGENTS.MD",
    "CLAUDE.md",
    "CLAUDE.MD",
];

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub skills: Vec<Resource>,
    pub prompts: Vec<Resource>,
    pub extensions: Vec<Resource>,
    pub themes: Vec<Resource>,
    pub context: Vec<Resource>,
}

#[derive(Debug, Clone)]
pub struct Resource {
    pub name: String,
    pub path: PathBuf,
}

pub fn agent_dir() -> PathBuf {
    if let Ok(dir) = env::var("OX_CODING_AGENT_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    ox_protocol::paths::ox_root(&crate::home::directory().unwrap_or_else(|| ".".into()))
}

pub fn scan_painter() -> Catalog {
    let root = agent_dir();
    Catalog {
        skills: Vec::new(),
        prompts: Vec::new(),
        extensions: scan_named(&root.join("extensions")),
        themes: scan_named(&root.join("themes")),
        context: scan_context_files(),
    }
}

pub fn paint_startup(transcript: &mut Transcript, catalog: &Catalog, profile: &HostProfile) {
    if settings::quiet_startup() {
        return;
    }
    transcript.editorial_resources = crate::editorial::is_ox(profile);
    transcript.replace_resources(startup_resource_lines(catalog, transcript.tools_expanded, transcript.editorial_resources));
}

pub fn refresh_startup(transcript: &mut Transcript, catalog: &Catalog) {
    if !transcript.has_resources() {
        return;
    }
    transcript.replace_resources(startup_resource_lines(catalog, transcript.tools_expanded, transcript.editorial_resources));
}

pub(crate) fn startup_resource_lines(catalog: &Catalog, expanded: bool, compact_ox: bool) -> Vec<String> {
    if ox_resources::clean() {
        return vec![crate::palette::styled("Clean session: no skills, context files, SYSTEM.md, APPEND_SYSTEM.md or MCP and process tools are sent",crate::palette::Style::Dim)];
    }
    if expanded || !compact_ox { return resource_lines(catalog, expanded); }
    let groups=[("context",catalog.context.len()),("skills",catalog.skills.len()),("prompts",catalog.prompts.len()),("extensions",catalog.extensions.len()),("themes",catalog.themes.len())];
    let counts=groups.into_iter().filter(|(_,n)|*n>0).map(|(name,n)|format!("{n} {name}")).collect::<Vec<_>>();
    if counts.is_empty(){return Vec::new();}
    let hint=crate::composer_keys::display_action(crate::composer_keys::Action::ExpandTools);
    vec![crate::palette::styled(&format!("Loaded: {}",counts.join(" · ")),crate::palette::Style::Dim),
        crate::palette::styled(&if hint=="Unbound" {"Use /hotkeys for resource controls".into()} else {format!("{hint} resource details")},crate::palette::Style::Metadata)]
}

#[derive(Clone, Copy)]
enum LabelKind {
    Name,
    Slash,
    FileName,
}

pub(crate) fn resource_lines(catalog: &Catalog, expanded: bool) -> Vec<String> {
    let mut out = Vec::new();
    append_section(
        &mut out,
        "Context",
        compact_context_labels(&catalog.context),
        expanded_context_lines(&catalog.context),
        expanded,
    );
    append_section(
        &mut out,
        "Skills",
        compact_labels(&catalog.skills, LabelKind::Name),
        expanded_scope_lines(&catalog.skills, |item| display_home_path(&item.path)),
        expanded,
    );
    append_section(
        &mut out,
        "Prompts",
        compact_labels(&catalog.prompts, LabelKind::Slash),
        expanded_scope_lines(&catalog.prompts, |item| format!("/{}", item.name)),
        expanded,
    );
    append_section(
        &mut out,
        "Extensions",
        compact_labels(&catalog.extensions, LabelKind::FileName),
        expanded_scope_lines(&catalog.extensions, |item| extension_display_path(&item.path)),
        expanded,
    );
    append_section(
        &mut out,
        "Themes",
        compact_labels(&catalog.themes, LabelKind::Name),
        expanded_scope_lines(&catalog.themes, |item| display_home_path(&item.path)),
        expanded,
    );
    out
}

fn append_section(
    out: &mut Vec<String>,
    title: &str,
    compact: Vec<String>,
    expanded_body: Vec<String>,
    expanded: bool,
) {
    if compact.is_empty() {
        return;
    }
    out.push(format!("[{title}]"));
    if expanded {
        out.extend(expanded_body);
    } else {
        out.push(format!("  {}", compact.join(", ")));
    }
}

fn expanded_context_lines(items: &[Resource]) -> Vec<String> {
    items
        .iter()
        .map(|item| format!("  {}", display_home_path(&item.path)))
        .filter(|line| line.trim() != "")
        .collect()
}

fn expanded_scope_lines(items: &[Resource], format: impl Fn(&Resource) -> String) -> Vec<String> {
    let mut project = Vec::new();
    let mut user = Vec::new();
    let mut path = Vec::new();
    for item in items {
        match scope_of(&item.path) {
            "project" => project.push(item),
            "user" => user.push(item),
            _ => path.push(item),
        }
    }
    let mut out = Vec::new();
    for (name, group) in [("project", project), ("user", user), ("path", path)] {
        if group.is_empty() {
            continue;
        }
        out.push(format!("  {name}"));
        let mut rows: Vec<String> = group
            .iter()
            .map(|item| format!("    {}", format(item)))
            .collect();
        rows.sort();
        out.extend(rows);
    }
    out
}

fn scope_of(path: &Path) -> &'static str {
    let agent = agent_dir();
    if path.starts_with(&agent) {
        return "user";
    }
    if let Ok(cwd) = env::current_dir() {
        if path.starts_with(cwd.join(".ox")) {
            return "project";
        }
    }
    "path"
}

fn display_home_path(path: &Path) -> String {
    if let Some(home) = crate::home::directory() {
        if !home.as_os_str().is_empty() {
            if let Ok(rest) = path.strip_prefix(&home) {
                let text = rest.to_string_lossy().replace('\\', "/");
                if text.is_empty() {
                    return "~".into();
                }
                return format!("~/{text}");
            }
        }
    }
    path.to_string_lossy().replace('\\', "/")
}

fn extension_display_path(path: &Path) -> String {
    let mut text = display_home_path(path);
    for suffix in ["/index.ts", "/index.js"] {
        if let Some(stripped) = text.strip_suffix(suffix) {
            text = stripped.to_string();
            break;
        }
    }
    text
}

fn compact_labels(items: &[Resource], kind: LabelKind) -> Vec<String> {
    let mut names: Vec<String> = items
        .iter()
        .map(|item| match kind {
            LabelKind::Name => item.name.clone(),
            LabelKind::Slash => format!("/{}", item.name),
            LabelKind::FileName => item
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| item.name.clone()),
        })
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn scan_context_files() -> Vec<Resource> {
    if context_files_disabled() || ox_resources::clean() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    if let Some(path) = load_context_file_from_dir(&agent_dir()) {
        seen.insert(path.clone());
        out.push(context_resource(path));
    }
    let Ok(cwd) = env::current_dir() else {
        return out;
    };
    let mut ancestors = Vec::new();
    let mut dir = cwd;
    loop {
        if let Some(path) = load_context_file_from_dir(&dir) {
            if seen.insert(path.clone()) {
                ancestors.push(path);
            }
        }
        match dir.parent() {
            Some(parent) if parent != dir.as_path() => dir = parent.to_path_buf(),
            _ => break,
        }
    }
    ancestors.reverse();
    out.extend(ancestors.into_iter().map(context_resource));
    out
}

fn context_files_disabled() -> bool {
    env::var("MONOLEX_RUNTIME_NO_CONTEXT_FILES")
        .map(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

fn load_context_file_from_dir(dir: &Path) -> Option<PathBuf> {
    for name in CONTEXT_CANDIDATES {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn context_resource(path: PathBuf) -> Resource {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Resource { name, path }
}

fn compact_context_labels(items: &[Resource]) -> Vec<String> {
    items
        .iter()
        .map(|item| compact_context_label(&item.path))
        .filter(|name| !name.is_empty())
        .collect()
}

fn compact_context_label(path: &Path) -> String {
    if let Ok(cwd) = env::current_dir() {
        if let Ok(rel) = path.strip_prefix(&cwd) {
            let text = rel.to_string_lossy().replace('\\', "/");
            if !text.is_empty() {
                return text;
            }
        }
    }
    if let Some(home) = crate::home::directory() {
        if !home.as_os_str().is_empty() {
            if let Ok(rel) = path.strip_prefix(&home) {
                let text = rel.to_string_lossy().replace('\\', "/");
                if text.is_empty() {
                    return "~".into();
                }
                return format!("~/{text}");
            }
        }
    }
    path.to_string_lossy().replace('\\', "/")
}

fn scan_named(dir: &Path) -> Vec<Resource> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        out.push(Resource { name, path });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

