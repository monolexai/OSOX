use serde_json::Value;

const VALID_JSON_ESCAPES: &[char] = &['"', '\\', '/', 'b', 'f', 'n', 'r', 't', 'u'];

fn is_control_character(c: char) -> bool {
    (c as u32) <= 0x1f
}

fn escape_control_character(c: char) -> String {
    match c {
        '\u{0008}' => "\\b".into(),
        '\u{000c}' => "\\f".into(),
        '\n' => "\\n".into(),
        '\r' => "\\r".into(),
        '\t' => "\\t".into(),
        _ => format!("\\u{:04x}", c as u32),
    }
}

pub fn repair_json(json: &str) -> String {
    let chars: Vec<char> = json.chars().collect();
    let mut repaired = String::new();
    let mut in_string = false;
    let mut i = 0;
    while i < chars.len() {
        let char = chars[i];
        if !in_string {
            repaired.push(char);
            if char == '"' {
                in_string = true;
            }
            i += 1;
            continue;
        }
        if char == '"' {
            repaired.push(char);
            in_string = false;
            i += 1;
            continue;
        }
        if char == '\\' {
            let next = chars.get(i + 1).copied();
            let Some(next_char) = next else {
                repaired.push_str("\\\\");
                i += 1;
                continue;
            };
            if next_char == 'u' {
                let digits: String = chars.iter().skip(i + 2).take(4).collect();
                if digits.len() == 4 && digits.chars().all(|c| c.is_ascii_hexdigit()) {
                    repaired.push_str("\\u");
                    repaired.push_str(&digits);
                    i += 6;
                    continue;
                }
            }
            if VALID_JSON_ESCAPES.contains(&next_char) {
                repaired.push('\\');
                repaired.push(next_char);
                i += 2;
                continue;
            }
            repaired.push_str("\\\\");
            i += 1;
            continue;
        }
        if is_control_character(char) {
            repaired.push_str(&escape_control_character(char));
        } else {
            repaired.push(char);
        }
        i += 1;
    }
    repaired
}

pub fn parse_json_with_repair(json: &str) -> Result<Value, serde_json::Error> {
    match serde_json::from_str(json) {
        Ok(v) => Ok(v),
        Err(e) => {
            let repaired = repair_json(json);
            if repaired != json {
                serde_json::from_str(&repaired)
            } else {
                Err(e)
            }
        }
    }
}

fn close_partial_json(s: &str) -> String {
    let mut stack: Vec<char> = Vec::new();
    let mut in_string = false;
    let mut escape = false;
    for c in s.chars() {
        if in_string {
            if escape {
                escape = false;
                continue;
            }
            if c == '\\' {
                escape = true;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                let _ = stack.pop();
            }
            _ => {}
        }
    }
    let mut out = s.to_string();
    if escape {
        out.push('\\');
    }
    if in_string {
        out.push('"');
    }
    while out.trim_end().ends_with(',') {
        let trimmed = out.trim_end();
        let cut = trimmed.len() - 1;
        out = trimmed[..cut].to_string();
    }
    while let Some(c) = stack.pop() {
        out.push(c);
    }
    out
}

pub fn parse_streaming_json(partial_json: &str) -> Value {
    let trimmed = partial_json.trim();
    if trimmed.is_empty() {
        return json_object();
    }
    if let Ok(v) = parse_json_with_repair(trimmed) {
        return as_object(v);
    }
    let closed = close_partial_json(&repair_json(trimmed));
    if let Ok(v) = serde_json::from_str::<Value>(&closed) {
        return as_object(v);
    }
    json_object()
}

fn json_object() -> Value {
    Value::Object(serde_json::Map::new())
}

fn as_object(v: Value) -> Value {
    if v.is_object() {
        v
    } else {
        json_object()
    }
}

