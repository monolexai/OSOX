use serde_json::{json,Value};

pub const BASE_TOOL_NAMES:[&str;7]=["bash","ls","find","grep","read","write","edit"];

pub fn known(name:&str)->bool { BASE_TOOL_NAMES.contains(&name) }

pub fn definitions()->Vec<Value> {
    let mut tools=vec![json!({"type":"function","function":{"name":"bash",
        "description":"Run a command with Bash from the current session directory.",
        "parameters":{"type":"object","properties":{"command":{"type":"string"},
        "timeout":{"type":"number","description":"Timeout in seconds, up to 86400"}},
        "required":["command"],"additionalProperties":false}}})];
    for (name,description,properties,required) in [
        ("ls","Inspect names in a directory, including hidden entries. A trailing / marks a directory. The default page ends at 500 entries or 50 KiB.",json!({"path":{"type":"string"},"limit":{"type":"integer","minimum":1}}),json!([])),
        ("find","Select paths with a glob. OX honors .gitignore, .ignore and .fdignore. The default response holds up to 1,000 paths within 50 KiB.",json!({"pattern":{"type":"string"},"path":{"type":"string"},"limit":{"type":"integer","minimum":1}}),json!(["pattern"])),
        ("grep","Locate a regex or literal string in files. Use glob to narrow the paths and context to include nearby lines. Defaults allow 100 matches, 500 characters per line and 50 KiB overall.",json!({"pattern":{"type":"string"},"path":{"type":"string"},"glob":{"type":"string"},"ignoreCase":{"type":"boolean"},"literal":{"type":"boolean"},"context":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1}}),json!(["pattern"])),
        ("read","Open UTF-8 text in pages of up to 2,000 lines or 50 KiB. Select lines with offset and limit. For PNG, JPEG, GIF and WebP, supply just the path to the image.",json!({"path":{"type":"string"},"offset":{"type":"integer","minimum":1},"limit":{"type":"integer","minimum":1}}),json!(["path"])),
        ("write","Save content as the entire UTF-8 file at path. OX creates missing directories along the way.",json!({"path":{"type":"string"},"content":{"type":"string"}}),json!(["path","content"])),
        ("edit","Supply disjoint replacements against one snapshot. Each oldText must identify a single passage. OX tries literal text first, then normalizes Unicode and whitespace for matching. Unedited lines keep their spelling and spacing.",json!({"path":{"type":"string"},"edits":{"type":"array","minItems":1,"items":{"type":"object","properties":{"oldText":{"type":"string"},"newText":{"type":"string"}},"required":["oldText","newText"]}}}),json!(["path","edits"])),
    ] { tools.push(json!({"type":"function","function":{"name":name,"description":description,
        "parameters":{"type":"object","properties":properties,"required":required}}})); }
    tools
}

pub fn normalize_arguments(name: &str, arguments: &Value) -> Value {
    let mut effective = arguments.clone();
    if let Some(schema) = definitions().into_iter().find_map(|tool| {
        (tool["function"]["name"] == name)
            .then(|| tool["function"]["parameters"].clone())
    }) {
        omit_optional_nulls(&schema, &mut effective, 0);
    }
    effective
}

fn excludes_null(schema: &Value) -> bool {
    match schema.get("type") {
        Some(Value::String(kind)) => matches!(kind.as_str(),
            "object" | "array" | "string" | "number" | "integer" | "boolean"),
        Some(Value::Array(kinds)) => !kinds.is_empty() && kinds.iter().all(|kind| {
            kind.as_str().is_some_and(|kind| matches!(kind,
                "object" | "array" | "string" | "number" | "integer" | "boolean"))
        }),
        _ => false,
    }
}

fn omit_optional_nulls(schema: &Value, arguments: &mut Value, depth: usize) {
    if depth > 8 { return; }
    match arguments {
        Value::Object(object) => {
            let Some(properties) = schema.get("properties").and_then(Value::as_object) else { return; };
            let required = schema.get("required").and_then(Value::as_array);
            for (name, rule) in properties {
                let is_required = required.is_some_and(|names| names.iter().any(|key| key.as_str() == Some(name)));
                if !is_required && object.get(name).is_some_and(Value::is_null) && excludes_null(rule) {
                    object.remove(name);
                } else if let Some(value) = object.get_mut(name) {
                    omit_optional_nulls(rule, value, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            if let Some(rule) = schema.get("items").filter(|rule| rule.is_object()) {
                for item in items { omit_optional_nulls(rule, item, depth + 1); }
            }
        }
        _ => {}
    }
}

