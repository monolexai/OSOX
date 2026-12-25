use serde_json::Value;

pub(crate) struct Rendered {
    pub(crate) lines: Vec<String>,
    pub(crate) language_path: String,
    pub(crate) source: String,
    pub(crate) file_change: Value,
}

pub(crate) fn render(result: &Value) -> Option<Rendered> {
    let change = result.pointer("/details/fileChange")?;
    let kind = change.get("kind")?.as_str()?;
    let path = change.get("path")?.as_str()?.to_string();
    let display_path = change
        .get("displayPath")
        .and_then(Value::as_str)
        .unwrap_or(&path);
    let move_path = change.get("movePath").and_then(Value::as_str);
    let added = change.get("addedLines").and_then(Value::as_u64);
    let removed = change.get("removedLines").and_then(Value::as_u64);
    let shown_path = move_path.map_or_else(
        || display_path.to_string(),
        |destination| format!("{display_path} → {destination}"),
    );
    let verb = match kind {
        "add" => "Added",
        "delete" => "Deleted",
        "update" | "move" => "Edited",
        _ => return None,
    };
    let counts = match (added, removed) {
        (Some(added), Some(removed)) => format!("(+{added} -{removed})"),
        _ => "(change preview truncated)".to_string(),
    };
    let mut lines = vec![format!("{verb} {shown_path} {counts}")];
    let source = match kind {
        "add" | "delete" => {
            let content = change.get("content").and_then(Value::as_str).unwrap_or("");
            let sign = if kind == "add" { '+' } else { '-' };
            for (index, row) in content.lines().enumerate() {
                lines.push(format!("{sign}{} {row}", index + 1));
            }
            let truncated = change.get("contentTruncated").and_then(Value::as_bool) == Some(true);
            if truncated {
                lines.push("[File preview truncated at 50 KiB]".into());
            }
            if truncated {
                format!("{content}\n[File preview truncated at 50 KiB]")
            } else {
                content.to_string()
            }
        }
        "update" | "move" => {
            let diff = change.get("diff").and_then(Value::as_str).unwrap_or("");
            lines.extend(diff.lines().map(str::to_string));
            if let Some(reason) = change.get("diffOmittedReason").and_then(Value::as_str) {
                lines.push(format!("[{reason}]"));
            }
            let source = change
                .get("patch")
                .and_then(Value::as_str)
                .filter(|patch| !patch.is_empty())
                .unwrap_or(diff)
                .to_string();
            if source.is_empty() {
                change
                    .get("diffOmittedReason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                source
            }
        }
        _ => unreachable!(),
    };
    Some(Rendered {
        lines,
        language_path: move_path.unwrap_or(&path).to_string(),
        source,
        file_change: change.clone(),
    })
}

pub(crate) fn to_diff_change(change: &Value) -> Option<(std::path::PathBuf, ox_output::DiffChange)> {
    let kind = change.get("kind")?.as_str()?;
    let path = std::path::PathBuf::from(change.get("path")?.as_str()?);
    let diff_change = match kind {
        "add" => {
            let content = change.get("content").and_then(Value::as_str).unwrap_or("").to_string();
            ox_output::DiffChange::Add { content }
        }
        "delete" => {
            let content = change.get("content").and_then(Value::as_str).unwrap_or("").to_string();
            ox_output::DiffChange::Delete { content }
        }
        "update" => {
            let unified_diff = change
                .get("patch")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .or_else(|| change.get("diff").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let unified_diff = if unnumbered(change) { with_hunk(unified_diff) } else { unified_diff };
            ox_output::DiffChange::Update { unified_diff }
        }
        "move" => {
            let unified_diff = change
                .get("patch")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .or_else(|| change.get("diff").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let dest_str = change.get("movePath").and_then(Value::as_str).unwrap_or_else(|| path.to_str().unwrap_or(""));
            let destination = std::path::PathBuf::from(dest_str);
            ox_output::DiffChange::Move { unified_diff, destination }
        }
        _ => return None,
    };
    Some((path, diff_change))
}

pub(crate) fn unnumbered(change: &Value) -> bool {
    change.get("kind").and_then(Value::as_str) == Some("update")
        && change.get("unnumbered").and_then(Value::as_bool) == Some(true)
        && update_text(change).is_some_and(header_needed)
}

fn update_text(change: &Value) -> Option<&str> {
    change.get("patch").and_then(Value::as_str).filter(|p| !p.is_empty())
        .or_else(|| change.get("diff").and_then(Value::as_str))
}

fn header_needed(text: &str) -> bool {
    !text.is_empty()
        && !text.lines().any(|line| line.starts_with("@@"))
        && text.lines().all(|line| line.starts_with('-') || line.starts_with('+') || line.starts_with(' '))
}

fn with_hunk(text: String) -> String {
    if !header_needed(&text) {
        return text;
    }
    let old = text.lines().filter(|line| !line.starts_with('+')).count();
    let new = text.lines().filter(|line| !line.starts_with('-')).count();
    let start = |count: usize| usize::from(count > 0);
    let tail = if text.ends_with('\n') { "" } else { "\n" };
    format!("@@ -{},{old} +{},{new} @@\n{text}{tail}", start(old), start(new))
}

