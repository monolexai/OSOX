use crate::models::{ModelInfo, ThinkingLevel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingMapping<'a> {
    Missing,
    Unsupported,
    Mapped(&'a str),
}

pub fn thinking_mapping(model: &ModelInfo, level: ThinkingLevel) -> ThinkingMapping<'_> {
    match model
        .thinking_level_map
        .as_ref()
        .and_then(|levels| levels.get(&level))
    {
        None => ThinkingMapping::Missing,
        Some(None) => ThinkingMapping::Unsupported,
        Some(Some(value)) => ThinkingMapping::Mapped(value),
    }
}

pub fn supported_thinking_levels(model: &ModelInfo) -> Vec<ThinkingLevel> {
    if !model.reasoning {
        return vec![ThinkingLevel::Off];
    }
    ThinkingLevel::ALL
        .into_iter()
        .filter(|level| match thinking_mapping(model, *level) {
            ThinkingMapping::Unsupported => false,
            ThinkingMapping::Mapped(_) => true,
            ThinkingMapping::Missing => {
                !matches!(*level, ThinkingLevel::Xhigh | ThinkingLevel::Max)
            }
        })
        .collect()
}

pub fn clamp_model_thinking(
    model: &ModelInfo,
    requested: ThinkingLevel,
) -> ThinkingLevel {
    nearest_level(&supported_thinking_levels(model), requested)
}

pub(crate) fn nearest_level(available: &[ThinkingLevel], requested: ThinkingLevel) -> ThinkingLevel {
    if available.contains(&requested) {
        return requested;
    }
    let index = ThinkingLevel::ALL
        .iter()
        .position(|level| *level == requested)
        .expect("ThinkingLevel::ALL is exhaustive");
    ThinkingLevel::ALL[index..]
        .iter()
        .chain(ThinkingLevel::ALL[..index].iter().rev())
        .copied()
        .find(|level| available.contains(level))
        .unwrap_or(ThinkingLevel::Off)
}

pub fn default_thinking_level(model: &ModelInfo) -> ThinkingLevel {
    let supported = supported_thinking_levels(model);
    let preferred = if model.provider == "xai" {
        if model.id == "grok-4.3" {
            ThinkingLevel::Off
        } else {
            ThinkingLevel::High
        }
    } else if model.provider == "openai-codex" {
        if model.id.ends_with("-sol") {
            ThinkingLevel::Low
        } else if model.id.contains("codex-spark") {
            ThinkingLevel::High
        } else {
            ThinkingLevel::Medium
        }
    } else if supported.contains(&ThinkingLevel::Off) {
        ThinkingLevel::Off
    } else {
        ThinkingLevel::High
    };
    clamp_model_thinking(model, preferred)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedThinking {
    Disabled,
    Effort(String),
}

pub fn resolve_model_thinking(
    model: &ModelInfo,
    level: ThinkingLevel,
) -> ResolvedThinking {
    if !model.reasoning {
        return ResolvedThinking::Disabled;
    }
    match thinking_mapping(model, level) {
        ThinkingMapping::Mapped(value) => ResolvedThinking::Effort(value.into()),
        ThinkingMapping::Missing | ThinkingMapping::Unsupported => ResolvedThinking::Effort(match level {
            ThinkingLevel::Off => "none".into(),
            other => other.as_str().into(),
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningSummary {
    Auto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponsesReasoning {
    pub effort: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<ReasoningSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponsesRequestPolicy {
    pub level: Option<ThinkingLevel>,
    pub reasoning: Option<ResponsesReasoning>,
}

impl ResponsesRequestPolicy {
    pub fn reasoning_value(&self) -> Option<Value> {
        self.reasoning
            .as_ref()
            .map(|reasoning| serde_json::to_value(reasoning).expect("reasoning is JSON-safe"))
    }
}

pub fn responses_request_policy(
    model: &ModelInfo,
    requested: Option<ThinkingLevel>,
) -> ResponsesRequestPolicy {
    let Some(level) = requested else {
        return ResponsesRequestPolicy {
            level: None,
            reasoning: None,
        };
    };
    let resolved = resolve_model_thinking(model, level);
    let xai = model.provider == "xai";
    let reasoning = match resolved {
        ResolvedThinking::Disabled => None,
        ResolvedThinking::Effort(effort) => Some(ResponsesReasoning {
            effort,
            summary: (!xai).then_some(ReasoningSummary::Auto),
        }),
    };
    ResponsesRequestPolicy {
        level: Some(level),
        reasoning,
    }
}

pub fn effort(level: Option<&str>) -> Option<&'static str> {
    match level.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("off") => None,
        Some("minimal") => Some("low"),
        Some("low") => Some("low"),
        Some("medium") => Some("medium"),
        Some("high") => Some("high"),
        Some("xhigh") | Some("max") => Some("xhigh"),
        _ => None,
    }
}

pub fn apply_completions(body: &mut Value, level: Option<&str>) {
    if let Some(e) = effort(level) {
        body["reasoning_effort"] = json!(e);
    }
}

pub fn apply_responses(body: &mut Value, level: Option<&str>) {
    match effort(level) {
        Some(e) => {
            body["reasoning"] = json!({"effort": e, "summary": "auto"});
            body["include"] = json!(["reasoning.encrypted_content"]);
        }
        None => {
        }
    }
}

pub fn apply_codex(body: &mut Value, level: Option<&str>) {
    match effort(level) {
        Some(effort) => {
            body["reasoning"] = json!({"effort": effort, "summary": "auto"});
            body["include"] = json!(["reasoning.encrypted_content"]);
        }
        None if level.is_some_and(|level| level.trim().eq_ignore_ascii_case("off")) => {
            body["reasoning"] = json!({"effort": "none", "summary": "auto"});
            body["include"] = json!(["reasoning.encrypted_content"]);
        }
        None => {}
    }
}

pub fn apply_anthropic(body: &mut Value, level: Option<&str>) {
    let budget = match effort(level) {
        None => return,
        Some("low") => 2048,
        Some("medium") => 8192,
        Some("high") => 16384,
        Some("xhigh") => 32768,
        _ => 8192,
    };
    body["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
}

pub fn apply_google(body: &mut Value, level: Option<&str>) {
    let g = match effort(level) {
        None => return,
        Some("low") => "LOW",
        Some("medium") => "MEDIUM",
        Some("high") | Some("xhigh") => "HIGH",
        _ => return,
    };
    body["generationConfig"]["thinkingConfig"]["thinkingLevel"] = json!(g);
}

