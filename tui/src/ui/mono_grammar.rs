use std::collections::HashSet;
use std::sync::OnceLock;

pub(crate) fn writes_grammar(command: &str) -> bool {
    let catalogue = catalogue();
    !catalogue.is_empty() && programs(command).any(|program| catalogue.contains(program))
}

fn programs(command: &str) -> impl Iterator<Item = &str> {
    command
        .split(['\n', ';', '|', '&', '(', ')'])
        .filter_map(|part| part.split_whitespace().find(|word| !assignment(word)))
        .map(|word| word.trim_matches(['\'', '"']).rsplit('/').next().unwrap_or(""))
}

fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn catalogue() -> &'static HashSet<String> {
    static CATALOGUE: OnceLock<HashSet<String>> = OnceLock::new();
    CATALOGUE.get_or_init(read_catalogue)
}

fn read_catalogue() -> HashSet<String> {
    let root = std::env::var_os("OPENCLIS_HOME").map(std::path::PathBuf::from).or_else(|| {
        std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
            .map(|home| std::path::PathBuf::from(home).join(".openclis"))
    });
    root.and_then(|root| std::fs::read(root.join("state.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .map(|state| catalogue_from(&state))
        .unwrap_or_default()
}

fn catalogue_from(state: &serde_json::Value) -> HashSet<String> {
    use serde_json::Value;
    let mut programs = HashSet::new();
    let Some(installed) = state.get("installed").and_then(Value::as_object) else { return programs };
    for (name, entry) in installed {
        if name.starts_with('@') || entry.get("kind").and_then(Value::as_str) != Some("tool") {
            continue;
        }
        programs.insert(name.clone());
        if let Some(file) = entry.get("path").and_then(Value::as_str)
            .and_then(|path| std::path::Path::new(path).file_stem()).and_then(|stem| stem.to_str()) {
            programs.insert(file.to_owned());
        }
        for binary in entry.get("secondary_binaries").and_then(Value::as_array).into_iter().flatten() {
            if let Some(binary) = binary.as_str() {
                programs.insert(binary.to_owned());
            }
        }
    }
    programs
}

pub(crate) fn style(line: &str) -> String {
    if line.contains('\x1b') || line.trim().is_empty() {
        return line.to_string();
    }
    if let Some(styled) = marker(line) {
        return styled;
    }
    if let Some(styled) = heading(line) {
        return styled;
    }
    if let Some(styled) = title(line) {
        return styled;
    }
    if let Some(styled) = section(line) {
        return styled;
    }
    if let Some(styled) = command_row(line) {
        return styled;
    }
    line.to_string()
}

fn bold(text: &str) -> String {
    format!("\x1b[1m{text}\x1b[22m{}", crate::color256::muted_prefix())
}

fn bright(text: &str) -> String {
    format!("\x1b[39;22m{text}{}", crate::color256::muted_prefix())
}

fn colored(code: &str, text: &str) -> String {
    let role = match code {
        "31" => crate::status_style::Role::Interrupted,
        "32" => crate::status_style::Role::Complete,
        "33" => crate::status_style::Role::Attention,
        _ => crate::status_style::Role::Working,
    };
    format!("{}{text}{}", crate::color256::role(role), crate::color256::muted_prefix())
}

fn marker(line: &str) -> Option<String> {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let inner = rest.strip_prefix('[')?;
    let close = inner.find(']')?;
    let word = &inner[..close];
    if word.is_empty()
        || word.len() > 12
        || !word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        || !word.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return None;
    }
    let after = &inner[close + 1..];
    if !(after.is_empty() || after.starts_with(' ')) {
        return None;
    }
    let token = &rest[..close + 2];
    let painted = match word {
        "NEXT" => bold(&colored("36", token)),
        "OK" | "DONE" | "PASS" => colored("32", token),
        "WARN" | "WARNING" => colored("33", token),
        "ERROR" | "ERR" | "FAIL" | "FAILED" => colored("31", token),
        "INFO" | "NOTE" => token.to_string(),
        _ => colored("36", token),
    };
    Some(format!("{}{painted}{after}", &line[..indent]))
}

fn heading(line: &str) -> Option<String> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if hashes == 0 || hashes > 3 || !line[hashes..].starts_with(' ') || line[hashes..].trim().is_empty() {
        return None;
    }
    Some(bold(line))
}

fn title(line: &str) -> Option<String> {
    let (name, rest) = line.split_once(' ')?;
    if name.is_empty() || !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let (version, tagline) = rest.split_once(' ').map_or((rest, ""), |(version, tagline)| (version, tagline));
    let parts = version.split('.').collect::<Vec<_>>();
    if parts.len() < 2 || parts.len() > 4 || !parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    if !(tagline.is_empty() || tagline.starts_with("— ") || tagline.starts_with("- ") || tagline.starts_with('(')) {
        return None;
    }
    let mut styled = format!("{} {version}", bold(name));
    if !tagline.is_empty() {
        styled.push(' ');
        styled.push_str(tagline);
    }
    Some(styled)
}

fn section(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let border = |c: char| "╔╚═╗╝║┌└├┐┘─│┬┴┼".contains(c);
    let inner = trimmed.trim_matches(|c: char| border(c) || c == ' ');
    if inner.len() < 2 || inner.starts_with('[') {
        return None;
    }
    let head = inner
        .split(|c: char| c == '—' || c == '–' || c == ':')
        .next()
        .unwrap_or(inner)
        .trim();
    if head.len() < 4
        || !head.chars().any(|c| c.is_ascii_uppercase())
        || !head.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || " _-/&()+,.".contains(c))
    {
        return None;
    }
    let start = line.find(head)?;
    let end = start + head.len();
    Some(format!("{}{}{}", &line[..start], bold(head), &line[end..]))
}

fn command_row(line: &str) -> Option<String> {
    let indent = line.len() - line.trim_start().len();
    if indent == 0 || indent > 8 {
        return None;
    }
    let at = line.find("  # ")?;
    if at <= indent {
        return None;
    }
    let command = line[indent..at].trim_end();
    if command.is_empty() {
        return None;
    }
    Some(format!("{}{}{}", &line[..indent], bright(command), &line[indent + command.len()..]))
}

