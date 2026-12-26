use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
pub(crate) mod paste_paths;

pub fn prepare(args: &[String]) -> Result<(String, Vec<Value>), String> {
    let args: Vec<String> = args.iter().map(|arg| arg.strip_prefix("@!")
        .map_or_else(|| arg.clone(), |path| format!("@{path}"))).collect();
    prepare_in(&args, &std::env::current_dir().map_err(|error| error.to_string())?)
}

pub fn prepare_interactive(text: &str, cwd: &Path) -> Result<(String, Vec<Value>), String> {
    let mut args = Vec::new();
    let mut prose = String::new();
    let mut end = 0;
    for reference in crate::attachment_token::references(text)? {
        prose.push_str(&text[end..reference.start]);
        end = reference.end;
        args.push(format!("@{}", reference.path));
    }
    if args.is_empty() { return Ok((text.into(), Vec::new())); }
    prose.push_str(&text[end..]);
    let (mut content, images) = prepare_in(&args, cwd)?;
    if prose.starts_with("/skill:")||prose.split_whitespace().next().is_some_and(|token|token.starts_with('^')&&token.contains('/')) {
        return Ok((format!("{}\n\n{content}",prose.trim_end()),images));
    }
    content.push_str(&prose);
    Ok((content, images))
}

fn prepare_in(args: &[String], cwd: &Path) -> Result<(String, Vec<Value>), String> {
    let mut files = String::new();
    let mut words = Vec::new();
    let mut images = Vec::new();
    for arg in args {
        let Some(path) = arg.strip_prefix('@') else {
            words.push(arg.as_str());
            continue;
        };
        if path.is_empty() {
            return Err("@file needs a path".into());
        }
        let path = if let Some(relative) = path.strip_prefix("~/") {
            crate::home::directory()
                .ok_or("HOME or USERPROFILE is not configured")?
                .join(relative)
        } else {
            cwd.join(PathBuf::from(path))
        };
        let path = path
            .canonicalize()
            .map_err(|error| format!("attachment {}: {error}", path.display()))?;
        if !path.is_file() {
            return Err("attachment must be a regular file".into());
        }
        let mut file = std::fs::File::open(&path).map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.is_empty() {
            continue;
        }
        let whole = path.display().to_string();
        let name = whole.strip_prefix(r"\\?\").filter(|plain| !plain.starts_with("UNC")).unwrap_or(&whole);
        if let Some(mime) = mime(&bytes) {
            images.push(json!({"type":"image","mimeType":mime,"data":STANDARD.encode(&bytes)}));
            files.push_str(&format!("<file name=\"{name}\"></file>\n"));
        } else {
            let text = std::str::from_utf8(&bytes)
                .map_err(|_| "attachment is neither a supported image nor UTF-8 text")?;
            files.push_str(&format!(
                "<file name=\"{name}\">\n{}\n</file>\n",
                text.strip_prefix('\u{feff}').unwrap_or(text)
            ));
        }
    }
    files.push_str(&words.join(" "));
    Ok((files, images))
}

fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

