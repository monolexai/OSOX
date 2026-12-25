use crate::models::{ModelInfo, ThinkingLevel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub const CODEX_PROVIDER: &str = "openai-codex";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogError {
    Io { operation: &'static str, detail: String },
    Invalid { layer: &'static str, detail: String },
    Limit { layer: &'static str, detail: String },
    Auth(&'static str),
    Network,
    Http(u16),
    Busy,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { operation, detail } => write!(formatter, "{operation}: {detail}"),
            Self::Invalid { layer, detail } => write!(formatter, "invalid {layer}: {detail}"),
            Self::Limit { layer, detail } => write!(formatter, "{layer} exceeds limit: {detail}"),
            Self::Auth(detail) => write!(formatter, "invalid Codex catalog auth: {detail}"),
            Self::Network => formatter.write_str("Codex model catalog request failed"),
            Self::Http(status) => write!(formatter, "Codex model catalog HTTP {status}"),
            Self::Busy => formatter.write_str("Codex model catalog refresh is already active"),
        }
    }
}

impl std::error::Error for CatalogError {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub model: ModelInfo,
    pub supported_thinking_levels: Vec<String>,
    pub default_thinking: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_thinking_level_map: BTreeMap<String, Option<String>>,
}

impl CatalogModel {
    pub fn provider(&self) -> &str {
        &self.model.provider
    }

    pub fn id(&self) -> &str {
        &self.model.id
    }

    pub fn provider_thinking_level<'a>(&'a self, level: &'a str) -> Option<&'a str> {
        if let Some(parsed) = parse_builtin_thinking_level(level) {
            return self
                .model
                .thinking_level_map
                .as_ref()
                .map_or(Some(level), |levels| match levels.get(&parsed) {
                    Some(Some(mapped)) => Some(mapped.as_str()),
                    Some(None) => None,
                    None => Some(level),
                });
        }
        self.extra_thinking_level_map
            .get(level)
            .and_then(Option::as_deref)
    }

    pub fn from_embedded(model: ModelInfo) -> Result<Self, CatalogError> {
        let supported = embedded_supported_levels(&model);
        let default = embedded_default_level(&model, &supported);
        let catalog = Self {
            model,
            supported_thinking_levels: supported,
            default_thinking: default,
            extra_thinking_level_map: BTreeMap::new(),
        };
        validate_catalog_model(&catalog, "embedded model")?;
        Ok(catalog)
    }
}

fn embedded_supported_levels(model: &ModelInfo) -> Vec<String> {
    if !model.reasoning {
        return vec!["off".to_string()];
    }
    let mut supported = Vec::new();
    for level in ThinkingLevel::ALL {
        let explicit = model
            .thinking_level_map
            .as_ref()
            .and_then(|levels| levels.get(&level));
        let available = match level {
            ThinkingLevel::Off
            | ThinkingLevel::Minimal
            | ThinkingLevel::Low
            | ThinkingLevel::Medium
            | ThinkingLevel::High => !matches!(explicit, Some(None)),
            ThinkingLevel::Xhigh | ThinkingLevel::Max => matches!(explicit, Some(Some(_))),
        };
        if available {
            supported.push(level.as_str().to_string());
        }
    }
    if supported.is_empty() {
        supported.push("off".to_string());
    }
    supported
}

fn embedded_default_level(model: &ModelInfo, supported: &[String]) -> String {
    let preferred = if model.provider == "xai" {
        if model.id.starts_with("grok-4.3") {
            "off"
        } else {
            "high"
        }
    } else if model.provider == CODEX_PROVIDER {
        if model.id.contains("sol") {
            "low"
        } else if model.id.contains("spark") {
            "high"
        } else {
            "medium"
        }
    } else if supported.iter().any(|level| level == "off") {
        "off"
    } else {
        "high"
    };
    if supported.iter().any(|level| level == preferred) {
        preferred.to_string()
    } else {
        supported[0].clone()
    }
}

fn validate_catalog_model(model: &CatalogModel, layer: &'static str) -> Result<(), CatalogError> {
    model
        .model
        .validate()
        .map_err(|detail| invalid(layer, detail))?;
    Ok(())
}

fn parse_builtin_thinking_level(level: &str) -> Option<ThinkingLevel> {
    ThinkingLevel::parse(level).ok()
}

fn invalid(layer: &'static str, detail: impl fmt::Display) -> CatalogError {
    CatalogError::Invalid {
        layer,
        detail: detail.to_string(),
    }
}

