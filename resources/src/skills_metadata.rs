use super::{Parsed, Skill};
use saphyr_parser::{Event, ScalarStyle, Tag};
use serde_json::Value;
use std::{collections::HashMap, path::Path, sync::LazyLock};

static NUMBER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
    r"^(?:[-+]?(?:[0-9]+|0o[0-7]+|0x[0-9a-fA-F]+|(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][-+]?[0-9]+)?|\.inf|\.Inf|\.INF)|\.nan|\.NaN|\.NAN)$"
).unwrap()
});

fn scalar(value: &str, style: ScalarStyle, tag: Option<&Tag>) -> Result<Value, String> {
    if let Some(tag) = tag {
        if tag.is_yaml_core_schema() {
            return match tag.suffix.as_str() {
                "str" => Ok(Value::String(value.into())),
                "bool" => match value {
                    "true" | "True" | "TRUE" => Ok(Value::Bool(true)),
                    "false" | "False" | "FALSE" => Ok(Value::Bool(false)),
                    _ => Err("invalid boolean tag value".into()),
                },
                "int" | "float" | "null" => Ok(Value::Null),
                _ => Err("unsupported skill metadata tag".into()),
            };
        }
    }
    if style != ScalarStyle::Plain {
        return Ok(Value::String(value.into()));
    }
    Ok(match value {
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        value if NUMBER.is_match(value) => Value::Null,
        value => Value::String(value.into()),
    })
}

pub(crate) fn fields(raw: &str) -> Result<HashMap<String, Value>, String> {
    let raw = raw
        .strip_prefix('\u{feff}')
        .unwrap_or(raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut fields = HashMap::new();
    if !raw.starts_with("---") {
        return Ok(fields);
    }
    let Some(end) = raw[3..].find("\n---").map(|index| index + 3) else {
        return Ok(fields);
    };
    let yaml = raw.get(4..end).unwrap_or("");
    let mut depth = 0usize;
    let mut key = None;
    let mut anchors = HashMap::new();
    for event in saphyr_parser::Parser::new_from_str(yaml) {
        let (event, _) = event.map_err(|_| "invalid skill frontmatter")?;
        let value = match event {
            Event::MappingStart(anchor, _) | Event::SequenceStart(anchor, _) => {
                if depth == 0 && matches!(event, Event::SequenceStart(..)) {
                    return Err("skill frontmatter must be a mapping".into());
                }
                if anchor != 0 {
                    anchors.insert(anchor, Value::Null);
                }
                if depth == 1 {
                    if let Some(key) = key.take() {
                        fields.insert(key, Value::Null);
                    }
                }
                depth += 1;
                continue;
            }
            Event::MappingEnd | Event::SequenceEnd => {
                depth = depth.saturating_sub(1);
                continue;
            }
            Event::Scalar(value, style, anchor, tag) => {
                let value = scalar(&value, style, tag.as_deref())?;
                if anchor != 0 {
                    anchors.insert(anchor, value.clone());
                }
                value
            }
            Event::Alias(anchor) => anchors
                .get(&anchor)
                .cloned()
                .ok_or("unknown skill metadata alias")?,
            _ => continue,
        };
        if depth == 1 {
            if let Some(key) = key.take() {
                fields.insert(key, value);
            } else {
                key = Some(
                    value
                        .as_str()
                        .ok_or("skill metadata keys must be strings")?
                        .to_owned(),
                );
            }
        }
    }
    Ok(fields)
}

pub fn parse(path: &Path, raw: &str) -> Parsed {
    let mut result = Parsed::default();
    let fields = match fields(raw) {
        Ok(fields) => fields,
        Err(error) => {
            result.warnings.push(error);
            return result;
        }
    };
    let description = fields
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    if description
        .trim_matches(super::super::template_args::whitespace)
        .is_empty()
    {
        result.warnings.push("description is required".into());
        return result;
    }
    let base_dir = path.parent().unwrap_or(Path::new(""));
    let fallback = base_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let name = fields
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback);
    if name.len() > 64
        || name.is_empty()
        || name.starts_with('-')
        || name.ends_with('-')
        || name.contains("--")
        || !name
            .bytes()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == b'-')
    {
        result.warnings.push("invalid skill name".into());
    }
    if description.encode_utf16().count() > 1024 {
        result
            .warnings
            .push("description exceeds 1024 characters".into());
    }
    result.skill = Some(Skill {
        name: name.into(),
        description: description.into(),
        file_path: path.into(),
        base_dir: base_dir.into(),
        disable_model_invocation: fields.get("disable-model-invocation")
            == Some(&Value::Bool(true)),
        stack: fields
            .get("stack")
            .and_then(Value::as_str)
            .map(|names| names.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    });
    result
}

