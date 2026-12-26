use crate::utils::json_parse::parse_json_with_repair;
use serde_json::{json, Value};

const UNREADABLE: &str = "unreadable_arguments";

pub fn object(raw: &str) -> String {
    let text = raw.trim();
    if matches!(text, "" | "null") { return "{}".into(); }
    if serde_json::from_str::<Value>(text).is_ok_and(|value| value.is_object()) { return raw.to_owned(); }
    let block = first_object(text);
    parsed(text).or_else(|| parsed(block)).or_else(|| parsed(&tidy(block)))
        .unwrap_or_else(|| json!({UNREADABLE: text.chars().take(300).collect::<String>()})).to_string()
}

pub fn unreadable(arguments: &Value) -> Option<String> {
    let said = arguments.get(UNREADABLE)?.as_str()?;
    Some(format!("Not executed: these arguments are not a JSON object: {said}\nCall the tool again with one JSON object and nothing around it."))
}

fn parsed(text: &str) -> Option<Value> {
    match parse_json_with_repair(text).ok()? {
        Value::String(inner) => parse_json_with_repair(inner.trim()).ok(),
        value => Some(value),
    }.filter(Value::is_object)
}

fn first_object(text: &str) -> &str {
    let Some(start) = text.find('{') else { return text };
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for (at, letter) in text[start..].char_indices() {
        match letter {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '{' if !quoted => depth += 1,
            '}' if !quoted => {
                depth -= 1;
                if depth == 0 { return &text[start..=start + at]; }
            }
            _ => {}
        }
    }
    &text[start..]
}

fn tidy(text: &str) -> String {
    let mut tidied = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        let taken = match letter {
            '"' | '\'' => {
                let end = string_end(rest, letter);
                let inner = &rest[1..end];
                if letter == '"' { tidied.push_str(&rest[..end]); } else {
                    tidied.push('"');
                    tidied.push_str(&inner.replace("\\'", "'").replace('"', "\\\""));
                }
                tidied.push('"');
                (end + 1).min(rest.len())
            }
            ',' if rest[1..].trim_start().starts_with(['}', ']']) => 1,
            _ if letter.is_ascii_alphabetic() => {
                let word = &rest[..rest.find(|letter: char| !letter.is_ascii_alphanumeric()).unwrap_or(rest.len())];
                tidied.push_str(match word { "True" => "true", "False" => "false", "None" => "null", word => word });
                word.len()
            }
            _ => {
                tidied.push(letter);
                letter.len_utf8()
            }
        };
        rest = &rest[taken..];
    }
    tidied
}

fn string_end(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (at, letter) in text.char_indices().skip(1) {
        match letter {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if letter == quote => return at,
            _ => {}
        }
    }
    text.len()
}
