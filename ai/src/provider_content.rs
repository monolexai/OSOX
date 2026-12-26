use crate::types::{Api, ProviderOrigin};
use serde::{Deserialize, Deserializer, Serialize};
use std::io::{self, Write};

pub const PROVIDER_ORIGIN_MAX_MODEL_BYTES: usize = 512;
pub const PROVIDER_CONTENT_MAX_JSON_NODES: usize = 262_144;
pub const GOOGLE_PROVIDER_CONTENT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const RESPONSES_PROVIDER_CONTENT_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const ANTHROPIC_PROVIDER_CONTENT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const COMPLETIONS_PROVIDER_CONTENT_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const BEDROCK_PROVIDER_CONTENT_MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionsReasoningField {
    ReasoningContent,
    Reasoning,
    ReasoningText,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(transparent)]
pub struct ProviderContent(ProviderContentWire);

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ProviderContentWire {
    Google {
        parts: Vec<serde_json::Value>,
    },
    GoogleOrigin {
        origin: ProviderOrigin,
        parts: Vec<serde_json::Value>,
    },
    Responses {
        origin: ProviderOrigin,
        items: Vec<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    Anthropic {
        origin: ProviderOrigin,
        blocks: Vec<serde_json::Value>,
    },
    Completions {
        origin: ProviderOrigin,
        field: CompletionsReasoningField,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        details: Vec<serde_json::Value>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        request_level_effort: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        in_text: bool,
    },
    Bedrock {
        origin: ProviderOrigin,
        blocks: Vec<serde_json::Value>,
    },
}

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ProviderContentRef<'a> {
    Google {
        parts: &'a [serde_json::Value],
    },
    GoogleOrigin {
        origin: &'a ProviderOrigin,
        parts: &'a [serde_json::Value],
    },
    Responses {
        origin: &'a ProviderOrigin,
        items: &'a [serde_json::Value],
    },
    Anthropic {
        origin: &'a ProviderOrigin,
        blocks: &'a [serde_json::Value],
    },
    Completions {
        origin: &'a ProviderOrigin,
        field: CompletionsReasoningField,
        text: &'a str,
    },
    Bedrock {
        origin: &'a ProviderOrigin,
        blocks: &'a [serde_json::Value],
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderContentError {
    EncodedBytesExceeded {
        kind: &'static str,
        maximum: usize,
    },
    Serialization {
        kind: &'static str,
        message: String,
    },
}

impl std::fmt::Display for ProviderContentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EncodedBytesExceeded { kind, maximum } => write!(
                f,
                "{kind} provider content encoded bytes exceed {maximum}"
            ),
            Self::Serialization { kind, message } => {
                write!(f, "could not encode {kind} provider content: {message}")
            }
        }
    }
}

impl std::error::Error for ProviderContentError {}

impl<'de> Deserialize<'de> for ProviderContent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Self(ProviderContentWire::deserialize(deserializer)?))
    }
}

impl ProviderOrigin {
    pub fn new(
        provider: impl Into<String>,
        model: impl Into<String>,
        api: Api,
    ) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
            api,
        }
    }

    pub fn matches_exact(&self, provider: &str, model: &str, api: Api) -> bool {
        self.provider == provider && self.model == model && self.api == api
    }
}

pub fn validate_google_legacy(
    parts: &[serde_json::Value],
) -> Result<(), ProviderContentError> {
    encoded_len_at_most(
        "google",
        &ProviderContentRef::Google { parts },
        GOOGLE_PROVIDER_CONTENT_MAX_BYTES,
    )
    .map(|_| ())
}

pub fn validate_google(
    origin: &ProviderOrigin,
    parts: &[serde_json::Value],
) -> Result<(), ProviderContentError> {
    encoded_len_at_most(
        "google_origin",
        &ProviderContentRef::GoogleOrigin { origin, parts },
        GOOGLE_PROVIDER_CONTENT_MAX_BYTES,
    )
    .map(|_| ())
}

pub fn validate_responses(
    origin: &ProviderOrigin,
    items: &[serde_json::Value],
) -> Result<(), ProviderContentError> {
    encoded_len_at_most(
        "responses",
        &ProviderContentRef::Responses { origin, items },
        RESPONSES_PROVIDER_CONTENT_MAX_BYTES,
    )
    .map(|_| ())
}

pub fn validate_anthropic(
    origin: &ProviderOrigin,
    blocks: &[serde_json::Value],
) -> Result<(), ProviderContentError> {
    encoded_len_at_most(
        "anthropic",
        &ProviderContentRef::Anthropic { origin, blocks },
        ANTHROPIC_PROVIDER_CONTENT_MAX_BYTES,
    )
    .map(|_| ())
}

pub fn validate_completions(
    origin: &ProviderOrigin,
    field: CompletionsReasoningField,
    text: &str,
) -> Result<(), ProviderContentError> {
    encoded_len_at_most(
        "completions",
        &ProviderContentRef::Completions {
            origin,
            field,
            text,
        },
        COMPLETIONS_PROVIDER_CONTENT_MAX_BYTES,
    )
    .map(|_| ())
}

pub fn validate_bedrock(
    origin: &ProviderOrigin,
    blocks: &[serde_json::Value],
) -> Result<(), ProviderContentError> {
    encoded_len_at_most(
        "bedrock",
        &ProviderContentRef::Bedrock { origin, blocks },
        BEDROCK_PROVIDER_CONTENT_MAX_BYTES,
    )
    .map(|_| ())
}

impl ProviderContent {
    pub fn google_legacy(
        parts: Vec<serde_json::Value>,
    ) -> Result<Self, ProviderContentError> {
        validate_google_legacy(&parts)?;
        Ok(Self(ProviderContentWire::Google { parts }))
    }

    pub fn google_for(
        origin: ProviderOrigin,
        parts: Vec<serde_json::Value>,
    ) -> Result<Self, ProviderContentError> {
        validate_google(&origin, &parts)?;
        Ok(Self(ProviderContentWire::GoogleOrigin { origin, parts }))
    }

    pub fn responses(
        origin: ProviderOrigin,
        items: Vec<serde_json::Value>,
    ) -> Result<Self, ProviderContentError> {
        validate_responses(&origin, &items)?;
        Ok(Self(ProviderContentWire::Responses { origin, items, effort: None }))
    }

    pub fn anthropic(
        origin: ProviderOrigin,
        blocks: Vec<serde_json::Value>,
    ) -> Result<Self, ProviderContentError> {
        validate_anthropic(&origin, &blocks)?;
        Ok(Self(ProviderContentWire::Anthropic { origin, blocks }))
    }

    pub fn completions(
        origin: ProviderOrigin,
        field: CompletionsReasoningField,
        text: impl Into<String>,
    ) -> Result<Self, ProviderContentError> {
        let text = text.into();
        validate_completions(&origin, field, &text)?;
        Ok(Self(ProviderContentWire::Completions {
            origin,
            field,
            text,
            details: Vec::new(),
            request_level_effort: false,
            effort: None,
            in_text: false,
        }))
    }

    pub(crate) fn told_in_text(mut self, told: bool) -> Self {
        if let ProviderContentWire::Completions { in_text, .. } = &mut self.0 { *in_text = told; }
        self
    }

    pub(crate) fn in_text(&self, destination: &ProviderOrigin) -> bool {
        matches!(&self.0, ProviderContentWire::Completions { origin, in_text: true, .. } if origin == destination)
    }

    pub(crate) fn chat_details(&self, destination: &ProviderOrigin) -> &[serde_json::Value] {
        match &self.0 {
            ProviderContentWire::Completions { origin, details, .. } if origin == destination => details,
            _ => &[],
        }
    }

    pub(crate) fn with_chat_details(mut self, blocks: Vec<serde_json::Value>) -> Self {
        if let ProviderContentWire::Completions { details, .. } = &mut self.0 {
            *details = blocks;
        }
        self
    }

    pub(crate) fn request_level_effort(&self, destination: &ProviderOrigin) -> bool {
        matches!(&self.0, ProviderContentWire::Completions { origin, request_level_effort: true, .. } if origin == destination)
    }

    pub(crate) fn record_request_level_effort(&mut self) {
        if let ProviderContentWire::Completions { request_level_effort, .. } = &mut self.0 { *request_level_effort = true; }
    }

    pub fn bedrock(
        origin: ProviderOrigin,
        blocks: Vec<serde_json::Value>,
    ) -> Result<Self, ProviderContentError> {
        validate_bedrock(&origin, &blocks)?;
        Ok(Self(ProviderContentWire::Bedrock { origin, blocks }))
    }

    pub fn origin(&self) -> Option<&ProviderOrigin> {
        match &self.0 {
            ProviderContentWire::Google { .. } => None,
            ProviderContentWire::GoogleOrigin { origin, .. } => Some(origin),
            ProviderContentWire::Responses { origin, .. }
            | ProviderContentWire::Anthropic { origin, .. }
            | ProviderContentWire::Completions { origin, .. }
            | ProviderContentWire::Bedrock { origin, .. } => Some(origin),
        }
    }

    pub fn as_google(&self) -> Option<(Option<&ProviderOrigin>, &[serde_json::Value])> {
        match &self.0 {
            ProviderContentWire::Google { parts } => Some((None, parts)),
            ProviderContentWire::GoogleOrigin { origin, parts } => Some((Some(origin), parts)),
            _ => None,
        }
    }

    pub fn as_responses(&self) -> Option<(&ProviderOrigin, &[serde_json::Value])> {
        match &self.0 {
            ProviderContentWire::Responses { origin, items, .. } => Some((origin, items)),
            _ => None,
        }
    }

    pub(crate) fn record_effort(&mut self, level: &str) {
        if let ProviderContentWire::Responses { effort, .. } | ProviderContentWire::Completions { effort, .. } = &mut self.0 {
            *effort = Some(level.to_owned());
        }
    }

    pub(crate) fn effort(&self, destination: &ProviderOrigin) -> Option<&str> {
        match &self.0 {
            ProviderContentWire::Responses { origin, effort, .. } | ProviderContentWire::Completions { origin, effort, .. }
                if origin == destination => effort.as_deref(),
            _ => None,
        }
    }

    pub fn as_anthropic(&self) -> Option<(&ProviderOrigin, &[serde_json::Value])> {
        match &self.0 {
            ProviderContentWire::Anthropic { origin, blocks } => Some((origin, blocks)),
            _ => None,
        }
    }

    pub fn as_completions(
        &self,
    ) -> Option<(&ProviderOrigin, CompletionsReasoningField, &str)> {
        match &self.0 {
            ProviderContentWire::Completions {
                origin,
                field,
                text,
                ..
            } => Some((origin, *field, text)),
            _ => None,
        }
    }

    pub fn as_bedrock(&self) -> Option<(&ProviderOrigin, &[serde_json::Value])> {
        match &self.0 {
            ProviderContentWire::Bedrock { origin, blocks } => Some((origin, blocks)),
            _ => None,
        }
    }
}

pub(crate) fn effort_history<'a>(origin: &ProviderOrigin, messages: &'a [crate::LlmMsg], selected: &'a str)
    -> (&'a str, Vec<(usize, &'a str)>)
{
    let mut baseline = None;
    let mut previous = None;
    let mut changes = Vec::new();
    let mut start = 0;
    for (index, message) in messages.iter().enumerate().filter(|(_, message)| message.role == "assistant") {
        let recorded = message.provider_content.as_deref().and_then(|content| content.effort(origin));
        if let Some(level) = recorded {
            baseline.get_or_insert(level);
            if previous.is_some_and(|last| last != level) {
                changes.push((start, level));
            }
        } else {
            baseline = None;
            changes.clear();
        }
        previous = recorded;
        start = index + 1;
    }
    if previous.is_some_and(|last| last != selected) {
        changes.push((start, selected));
    }
    (baseline.unwrap_or(selected), changes)
}

fn encoded_len_at_most<T: Serialize + ?Sized>(
    kind: &'static str,
    value: &T,
    maximum: usize,
) -> Result<usize, ProviderContentError> {
    let mut writer = BoundedCounter {
        written: 0,
        maximum,
        exceeded: false,
    };
    match serde_json::to_writer(&mut writer, value) {
        Ok(()) => Ok(writer.written),
        Err(_) if writer.exceeded => Err(ProviderContentError::EncodedBytesExceeded {
            kind,
            maximum,
        }),
        Err(error) => Err(ProviderContentError::Serialization {
            kind,
            message: error.to_string(),
        }),
    }
}

struct BoundedCounter {
    written: usize,
    maximum: usize,
    exceeded: bool,
}

impl Write for BoundedCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(next) = self.written.checked_add(bytes.len()) else {
            self.exceeded = true;
            return Err(io::Error::new(io::ErrorKind::Other, "encoded byte limit"));
        };
        if next > self.maximum {
            self.exceeded = true;
            return Err(io::Error::new(io::ErrorKind::Other, "encoded byte limit"));
        }
        self.written = next;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

