use super::{flatten_md, redact};
use serde_json::Value;

const BASH_PREVIEW_LINES: usize = 20;

pub(super) fn bash_card_lines(
    command: &str,
    excluded: bool,
    running: bool,
    output: &str,
    exit: Option<i64>,
    cancelled: bool,
    expanded: bool,
) -> Vec<String> {
    let mark = if excluded { "!! $" } else { "$" };
    let mut lines = vec![format!("{mark} {command}")];
    let body: Vec<&str> = if output.is_empty() {
        Vec::new()
    } else {
        output.lines().collect()
    };
    let hidden = body.len().saturating_sub(BASH_PREVIEW_LINES);
    let shown: Vec<&str> = if expanded || hidden == 0 {
        body
    } else {
        body[body.len() - BASH_PREVIEW_LINES..].to_vec()
    };
    for line in shown {
        lines.push(line.to_string());
    }
    if !expanded && hidden > 0 {
        lines.push(format!("... {hidden} more lines ({})", crate::composer_keys::expand_hint()));
    }
    if running {
        lines.push("Running... (escape to cancel)".into());
    } else if cancelled {
        lines.push("(cancelled)".into());
    } else if let Some(code) = exit {
        if code != 0 {
            lines.push(format!("(exit {code})"));
        }
    }
    lines
}

pub(super) fn content_text_value(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    content
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| {
                    part.get("text")
                        .and_then(Value::as_str)
                        .or_else(|| part.as_str())
                })
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

pub(super) fn fold_lines(full: &[String], row_limit: Option<usize>) -> Vec<String> {
    let Some((header, body)) = full.split_first() else {
        return Vec::new();
    };
    let Some(limit) = row_limit.filter(|limit| body.len() > *limit) else {
        return full.to_vec();
    };
    let (head, tail) = crate::ui::execution::head_tail(body.len(), limit);
    let mut out = vec![header.clone()];
    out.extend(body[..head].iter().cloned());
    out.push(format!("… +{} lines ({})", body.len() - head - tail, crate::composer_keys::expand_hint()));
    out.extend(body[body.len() - tail..].iter().cloned());
    out
}

pub(super) fn has_header_arm(name: &str) -> bool {
    matches!(
        name,
        "bash" | "powershell" | "ls" | "read" | "write" | "edit" | "grep" | "find" | "WebSearch" | "WebFetch"
    )
}

pub(super) fn tool_header(name: &str, args: &Value) -> String {
    match name {
        "bash" | "powershell" => {
            let cmd = args.get("command").and_then(Value::as_str).unwrap_or("...");
            format!("$ {cmd}")
        }
        "WebSearch" | "WebFetch" => crate::ui::web::words(name, args, false),
        "ls" => format!("ls {}", tool_path(args)),
        "read" => format!("read {}", tool_path(args)),
        "write" => format!("write {}", tool_path(args)),
        "edit" => format!("edit {}", tool_path(args)),
        "grep" => {
            let pattern = args.get("pattern").and_then(Value::as_str).unwrap_or("...");
            format!("grep {pattern}")
        }
        "find" => format!("find {}", tool_path(args)),
        other => match salient_argument(args) {
            Some(argument) => format!("{other} {argument}"),
            None => other.to_string(),
        },
    }
}

fn salient_argument(args: &Value) -> Option<String> {
    const KEYS: [&str; 17] = [
        "command", "file_path", "path", "pattern", "url", "query", "description", "title",
        "skill", "name", "prompt", "ids", "task_ids", "names", "duration", "calls", "update",
    ];
    const MAX_CELLS: usize = 80;
    fn words(value: &Value) -> Option<String> {
        match value {
            Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
            Value::Array(items) => {
                let joined = items
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                (!joined.is_empty()).then_some(joined)
            }
            _ => None,
        }
    }
    let args = args.as_object()?;
    let text = KEYS
        .iter()
        .find_map(|key| args.get(*key).and_then(words))
        .or_else(|| {
            args.iter()
                .filter(|(key, _)| !super::SECRET_KEYS.contains(&key.as_str()))
                .find_map(|(_, value)| words(value))
        })?;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(if super::cells(line) > MAX_CELLS {
        format!("{}…", super::truncate_cells(line, MAX_CELLS - 1))
    } else {
        line.to_string()
    })
}

fn tool_path(args: &Value) -> String {
    args.get("path")
        .or_else(|| args.get("file_path"))
        .and_then(Value::as_str)
        .unwrap_or("...")
        .to_string()
}

pub(super) fn tool_result_lines(name: &str, result: &Value, err: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let text = result_text(result);
    if err || result.get("isError").and_then(Value::as_bool) == Some(true) {
        if text.is_empty() {
            return vec!["Tool execution failed".into()];
        }
        return text.lines().map(str::to_owned).collect();
    }
    if name == "edit" {
        if let Some(diff) = result
            .pointer("/details/diff")
            .and_then(Value::as_str)
            .or_else(|| result.pointer("/details/tool/diff").and_then(Value::as_str))
            .or_else(|| result.get("diff").and_then(Value::as_str))
        {
            for line in diff.lines() {
                lines.push(line.to_string());
            }
        }
    }
    if !text.is_empty() && lines.is_empty() {
        for line in text.lines() {
            lines.push(line.to_string());
        }
    }
    lines
}

pub(super) fn result_text(result: &Value) -> String {
    let redacted = redact(result);
    if let Some(items) = redacted.get("content").and_then(Value::as_array) {
        let text: Vec<&str> = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !text.is_empty() {
            return text.join("\n");
        }
    }
    if let Some(output) = redacted.get("output").and_then(Value::as_str) {
        return output.to_string();
    }
    if let Some(text) = redacted.as_str() {
        return text.to_string();
    }
    String::new()
}

pub(super) fn skill_card_lines(name: &str, content: &str, expanded: bool) -> Vec<String> {
    if expanded {
        let mut lines = vec![
            String::from("[skill]"),
            String::new(),
            name.to_string(),
            String::new(),
        ];
        for line in flatten_md(content) {
            if line.is_empty() {
                lines.push(String::new());
            } else {
                lines.push(line);
            }
        }
        lines
    } else {
        vec![format!("[skill] {name} ({})", crate::composer_keys::expand_hint())]
    }
}
