use serde_json::Value;
const MAX_BYTES: usize = 65_536;
fn bounded(text: &str) -> bool {
    if text.len() > MAX_BYTES {
        return false;
    }
    let (mut depth, mut quoted, mut escaped) = (0_i32, false, false);
    for ch in text.chars() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
        } else if ch == '"' {
            quoted = true;
        } else if matches!(ch, '{' | '[') {
            depth += 1;
            if depth > 24 {
                return false;
            }
        } else if matches!(ch, '}' | ']') {
            depth -= 1;
        }
    }
    true
}
fn scalar(value: &Value) -> String {
    if let Some(number) = value.as_f64().filter(|_| value.is_number()) {
        if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
            return format!("{number:.0}");
        }
    }
    value.to_string()
}
fn execution(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    let output = object.get("output")?.as_str()?;
    let exit = object.get("exit_code")?;
    if !exit.is_null()
        && !exit
            .as_i64()
            .is_some_and(|n| n.unsigned_abs() <= 9_007_199_254_740_991)
    {
        return None;
    }
    if !object.get("chunk_id").is_some_and(Value::is_string)
        && !object
            .get("wall_time_seconds")
            .is_some_and(Value::is_number)
    {
        return None;
    }
    let mut facts = Vec::new();
    if !exit.is_null() {
        facts.push(format!("exit {}", scalar(exit)));
    }
    if let Some(time) = object.get("wall_time_seconds").filter(|v| v.is_number()) {
        facts.push(format!("{} s", scalar(time)));
    }
    if let Some(id) = object.get("session_id").filter(|v| v.is_number()) {
        facts.push(format!("session {}", scalar(id)));
    }
    let mut parts = vec![facts.join(" · "), output.into()];
    for (key, value) in object {
        if ![
            "output",
            "exit_code",
            "wall_time_seconds",
            "chunk_id",
            "original_token_count",
            "session_id",
        ]
        .contains(&key.as_str())
        {
            parts.push(format!("{key}: {value}"));
        }
    }
    Some(
        parts
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}
fn entry(value: &Value) -> Option<String> {
    if let Some(text) = execution(value) {
        return Some(text);
    }
    let object = value.as_object()?;
    let index = object
        .get("i")?
        .as_u64()
        .filter(|n| *n <= 9_007_199_254_740_991)?;
    let status = object.get("status")?.as_str()?;
    let body = match status {
        "fulfilled" => execution(object.get("value")?)?,
        "rejected" => {
            let reason = object.get("reason")?;
            reason
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| reason.to_string())
        }
        _ => return None,
    };
    let mut parts = vec![format!("Result {index} · {status}"), body];
    for (key, value) in object {
        if !["i", "status", "value", "reason"].contains(&key.as_str()) {
            parts.push(format!("{key}: {value}"));
        }
    }
    Some(parts.join("\n"))
}
pub(crate) fn read(text: &str) -> Option<String> {
    if !bounded(text) {
        return None;
    }
    let (prefix, source) =
        if text.starts_with("Script completed\n") || text.starts_with("Script running") {
            let boundary = text.find("\nOutput:\n")?;
            (&text[..boundary + 1], &text[boundary + 9..])
        } else {
            ("", text)
        };
    if let Ok(value) = serde_json::from_str::<Value>(source) {
        if let Some(decoded) = entry(&value) {
            return Some(format!("{prefix}{decoded}"));
        }
    }
    let lines = source.split('\n').collect::<Vec<_>>();
    if lines.len() > 128 {
        return None;
    }
    let mut changed = false;
    let lines = lines
        .into_iter()
        .map(|line| {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                if let Some(decoded) = entry(&value) {
                    changed = true;
                    return decoded;
                }
            }
            line.into()
        })
        .collect::<Vec<String>>();
    changed.then(|| format!("{prefix}{}", lines.join("\n")))
}
pub(crate) fn original(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_control() && !matches!(ch, '\n' | '\t') {
                format!("\\u{:04x}", ch as u32)
            } else {
                ch.to_string()
            }
        })
        .collect()
}

