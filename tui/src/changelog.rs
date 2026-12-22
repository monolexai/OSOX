use crate::paint::Transcript;
use crate::settings;
use std::env;
use std::fs;
use std::iter::Peekable;
use std::path::PathBuf;
use std::str::Chars;

#[derive(Clone)]
struct Entry {
    major: u32,
    minor: u32,
    patch: u32,
    content: String,
}

pub fn dump(transcript: &mut Transcript) {
    transcript.record(["What's New".to_string()]);
    let entries = changelog_path().map(|path| parse(&path)).unwrap_or_default();
    if entries.is_empty() {
        transcript.record(["No changelog entries found.".to_string()]);
        return;
    }
    let markdown = entries
        .into_iter()
        .rev()
        .map(|entry| entry.content)
        .collect::<Vec<_>>()
        .join("\n\n");
    transcript.record(markdown.lines().map(str::to_string));
}

pub fn maybe_startup(transcript: &mut Transcript) {
    if session_is_resumed() {
        return;
    }
    let Some((latest, markdown)) = changelog_for_display() else {
        return;
    };
    if settings::quiet_startup() {
        return;
    }
    if settings::collapse_changelog() {
        transcript.record([format!(
            "Updated to v{latest}. Use /changelog to view full changelog."
        )]);
        return;
    }
    transcript.record(["What's New".to_string()]);
    transcript.record(markdown.lines().map(str::to_string));
}

fn session_is_resumed() -> bool {
    env::var("MONOLEX_RUNTIME_SESSION")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn changelog_for_display() -> Option<(String, String)> {
    let entries = changelog_path().map(|path| parse(&path)).unwrap_or_default();
    let (major, minor, patch) = entries.iter().map(|entry| (entry.major, entry.minor, entry.patch)).max()?;
    let newest = format!("{major}.{minor}.{patch}");
    let Some(last) = settings::last_changelog_version() else {
        let _ = settings::set_last_changelog_version(&newest);
        return None;
    };
    let new_entries = get_new_entries(&entries, &last);
    if new_entries.is_empty() {
        return None;
    }
    let _ = settings::set_last_changelog_version(&newest);
    Some((
        newest,
        new_entries
            .into_iter()
            .map(|entry| entry.content)
            .collect::<Vec<_>>()
            .join("\n\n"),
    ))
}

fn get_new_entries(entries: &[Entry], last_version: &str) -> Vec<Entry> {
    let last = parse_last_version(last_version);
    entries
        .iter()
        .filter(|entry| (entry.major, entry.minor, entry.patch) > last)
        .cloned()
        .collect()
}

fn parse_last_version(last: &str) -> (u32, u32, u32) {
    let core = last.split(['+', '-']).next().unwrap_or(last);
    let mut nums = core.split('.').map(|part| part.parse::<u32>().unwrap_or(0));
    (
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
    )
}

fn changelog_path() -> Option<PathBuf> {
    if let Ok(path) = env::var("OX_CHANGELOG_PATH") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    crate::product_exe().ok().and_then(|exe| find_from(&exe))
}

fn find_from(start: &std::path::Path) -> Option<PathBuf> {
    let mut dir = start.parent();
    while let Some(parent) = dir {
        let sibling = parent.join("CHANGELOG.md");
        if sibling.is_file() && parent.join(format!("ox{}", std::env::consts::EXE_SUFFIX)).exists() {
            return Some(sibling);
        }
        let packaged = parent.join("packages/coding-agent/CHANGELOG.md");
        if packaged.is_file() {
            return Some(packaged);
        }
        dir = parent.parent();
    }
    None
}

fn parse(path: &std::path::Path) -> Vec<Entry> {
    let Ok(body) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let mut current_version: Option<(u32, u32, u32)> = None;
    let mut current_lines: Vec<String> = Vec::new();
    for line in body.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if let Some((major, minor, patch)) = current_version.take() {
                let content = current_lines.join("\n").trim().to_string();
                if !content.is_empty() {
                    entries.push(Entry {
                        major,
                        minor,
                        patch,
                        content,
                    });
                }
            }
            current_lines.clear();
            if let Some(ver) = parse_semver_prefix(rest) {
                current_version = Some(ver);
                current_lines.push(line.to_string());
            }
        } else if current_version.is_some() {
            current_lines.push(line.to_string());
        }
    }
    if let Some((major, minor, patch)) = current_version {
        let content = current_lines.join("\n").trim().to_string();
        if !content.is_empty() {
            entries.push(Entry {
                major,
                minor,
                patch,
                content,
            });
        }
    }
    entries
}

fn parse_semver_prefix(rest: &str) -> Option<(u32, u32, u32)> {
    let mut chars = rest.chars().peekable();
    if chars.peek() == Some(&'[') {
        chars.next();
    }
    let major = parse_u32(&mut chars)?;
    if chars.next() != Some('.') {
        return None;
    }
    let minor = parse_u32(&mut chars)?;
    if chars.next() != Some('.') {
        return None;
    }
    let patch = parse_u32(&mut chars)?;
    Some((major, minor, patch))
}

fn parse_u32(chars: &mut Peekable<Chars<'_>>) -> Option<u32> {
    let mut n = 0u32;
    let mut seen = false;
    while matches!(chars.peek(), Some(c) if c.is_ascii_digit()) {
        let d = chars.next()?.to_digit(10)?;
        n = n.saturating_mul(10).saturating_add(d);
        seen = true;
    }
    seen.then_some(n)
}

