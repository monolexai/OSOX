use serde_json::{json, Value};

pub(crate) fn inline_effort(model: &str) -> bool {
    if model.contains(':') { return false; }
    if let Some((version, variant)) = model.strip_prefix("openai/gpt-").and_then(|id| id.split_once('-')) {
        return version.split('.').next().and_then(|s| s.parse::<u32>().ok()).is_some_and(|major| major >= 6)
            && matches!(variant, "astra" | "sol" | "terra" | "luna");
    }
    let Some((family, version)) = model.strip_prefix("anthropic/claude-").and_then(|id| id.split_once('-')) else { return false };
    let mut parts = version.split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else { return false };
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 5 || major == 5 && (minor >= 5 || family == "opus" || (family == "fable" && minor >= 1))
}

pub(crate) fn request_effort(body: &mut Value, model: &str, effort: Option<&str>, inline: bool) {
    let Some(level) = effort else { return };
    if level == "none" && !model.starts_with("openai/") {
        body["reasoning"] = json!({"enabled":false});
    } else if !inline && adaptive_claude(model) {
        body["verbosity"] = json!(level);
    } else {
        body["reasoning"] = json!({"effort":level});
    }
}

fn adaptive_claude(model: &str) -> bool {
    let Some(name) = model.strip_prefix("anthropic/claude-") else { return false };
    let Some((_, version)) = name.split_once('-') else { return false };
    let mut parts = version.split(['.', '-', ':']);
    let major = parts.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    major >= 5 || (major == 4 && (6..100).contains(&minor))
}

pub(crate) fn cache_markers(body: &mut Value, model: &str) {
    if model.starts_with("anthropic/claude-") {
        body["cache_control"] = json!({"type":"ephemeral"});
    } else if matches!(model, "deepseek/deepseek-v3.2" | "qwen/qwen3-max" | "qwen/qwen-plus"
        | "qwen/qwen3.6-plus" | "qwen/qwen3-coder-plus" | "qwen/qwen3-coder-flash") {
        if let Some(messages) = body["messages"].as_array_mut() {
            for role in ["system", "user"] {
                let Some(message) = messages.iter_mut().rev().find(|m| m["role"] == role
                    && m.get("configuration_update").is_none()) else { continue };
                let content = &mut message["content"];
                if let Some(text) = content.as_str().filter(|s| !s.is_empty()) {
                    *content = json!([{"type":"text","text":text}]);
                }
                if let Some(block) = content.as_array_mut().and_then(|blocks| blocks.iter_mut().rev()
                    .find(|block| block["type"] == "text")) {
                    block["cache_control"] = json!({"type":"ephemeral"});
                }
            }
        }
    }
}

pub(crate) fn detail_text(detail: &Value) -> Option<&str> {
    match detail["type"].as_str()? {
        "reasoning.text" => detail["text"].as_str(),
        "reasoning.summary" => detail["summary"].as_str(),
        _ => None,
    }
}

pub(crate) fn push_detail(blocks: &mut Vec<Value>, delta: &Value) {
    let Some(fields) = delta.as_object() else { return };
    let kind = delta["type"].as_str();
    let explicit_index = delta["index"].as_u64();
    let same = |prior: &&mut Value| {
        let kind_matches = kind.is_none() || prior["type"] == delta["type"];
        let id_matches = prior["id"].is_null() || delta["id"].is_null() || prior["id"] == delta["id"];
        kind_matches && id_matches && if let Some(index) = explicit_index {
            prior["index"].as_u64() == Some(index)
        } else {
            prior["index"].is_null() && matches!(kind, Some("reasoning.text" | "reasoning.summary"))
        }
    };
    let prior = if explicit_index.is_some() { blocks.iter_mut().rev().find(same) }
        else { blocks.last_mut().filter(same) };
    let Some(prior) = prior.and_then(Value::as_object_mut) else {
        blocks.push(delta.clone());
        return;
    };
    for (key, value) in fields {
        if value.is_null() { continue; }
        if matches!(key.as_str(), "text" | "summary" | "data" | "signature") {
            if let (Some(Value::String(stored)), Some(fragment)) = (prior.get_mut(key), value.as_str()) {
                stored.push_str(fragment);
                continue;
            }
        }
        prior.insert(key.clone(), value.clone());
    }
}
