#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    pub start: usize,
    pub end: usize,
    pub path: String,
}

fn opening(ch: char) -> bool {
    matches!(ch, '(' | '[' | '{' | '<' | '（' | '［' | '｛' | '「' | '『' | '【' | '〈' | '《' | '〔')
}

fn closing(ch: char) -> bool {
    matches!(ch, ')' | ']' | '}' | '>' | '）' | '］' | '｝' | '」' | '』' | '】' | '〉' | '》' | '〕')
}

fn punctuation(ch: char) -> bool {
    matches!(ch, ',' | ';' | '、' | '，' | '。' | '；' | '：' | '！' | '？')
}

fn starts_after(ch: char) -> bool {
    ch.is_whitespace() || opening(ch) || punctuation(ch) || matches!(ch, '=' | '"' | '\'' | '`')
}

fn ends_before(ch: char) -> bool {
    starts_after(ch) || closing(ch)
}

fn token_end(text: &str, start: usize) -> usize {
    let body_start = start + 1 + usize::from(text[start + 1..].starts_with('!'));
    let body = &text[body_start..];
    if let Some(quoted) = body.strip_prefix('"') {
        let mut escaped = false;
        for (offset, ch) in quoted.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return body_start + 1 + offset + ch.len_utf8();
            }
        }
        text.len()
    } else {
        body.char_indices().find(|(_, ch)| ends_before(*ch))
            .map_or(text.len(), |(offset, _)| body_start + offset)
    }
}

fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    let mut through = 0;
    let mut previous = None;
    let mut word_start = 0;
    let mut word_has_url = false;
    for (start, ch) in text.char_indices() {
        if ch.is_whitespace() {
            word_start = start + ch.len_utf8();
            word_has_url = false;
        } else if ch == ':' && text[start..].starts_with("://") {
            word_has_url = true;
        }
        let candidate = start >= through && ch == '@' && previous.is_none_or(starts_after);
        let in_url = candidate && (word_has_url || text[word_start..start].get(..7)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:")));
        if candidate && !in_url {
            let end = token_end(text, start);
            result.push((start, end));
            through = end;
        }
        previous = Some(ch);
    }
    result
}

pub(crate) fn prefix(text: &str) -> Option<&str> {
    let (start, end) = spans(text).last().copied()?;
    (end == text.len()).then(|| &text[start..end])
}

pub(crate) fn query(token: &str) -> Option<(String, bool)> {
    let raw = token.strip_prefix('@')?;
    let (raw, no_ignore) = raw.strip_prefix('!').map_or((raw, false), |raw| (raw, true));
    if raw.starts_with('"') {
        let path = serde_json::from_str(raw).or_else(|_| serde_json::from_str(&format!("{raw}\""))).ok()?;
        Some((path, no_ignore))
    } else {
        Some((raw.to_owned(), no_ignore))
    }
}

pub(crate) fn references(text: &str) -> Result<Vec<Reference>, String> {
    spans(text).into_iter().filter_map(|(start, end)| {
        let raw = &text[start + 1..end];
        let raw = raw.strip_prefix('!').unwrap_or(raw);
        if raw.is_empty() { return None; }
        let path = if raw.starts_with('"') {
            serde_json::from_str::<String>(raw).map_err(|error| format!("attachment path: {error}"))
        } else {
            Ok(raw.to_owned())
        };
        Some(path.and_then(|path| {
            if path.is_empty() { return Err("@file needs a path".into()); }
            Ok(Reference { start, end, path })
        }))
    }).collect()
}

pub(crate) fn encode(path: &str, no_ignore: bool) -> String {
    let marker = if no_ignore { "@!" } else { "@" };
    let quoted = path.starts_with('!') || path.chars().any(|ch| ends_before(ch) || ch == '\\' || ch.is_control());
    if quoted {
        format!("{marker}{}", serde_json::to_string(path).expect("strings serialize as JSON"))
    } else {
        format!("{marker}{path}")
    }
}

