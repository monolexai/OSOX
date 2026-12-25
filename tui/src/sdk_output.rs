use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "monolex.sdk-output-preview.v2";
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_ROWS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub generation: u64,
    pub binding_id: String,
    pub subscription_id: String,
    pub epoch: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fragment {
    pub output_id: String,
    pub text: String,
    pub provider: Option<String>,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Content {
    pub fragments: Vec<Fragment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub schema: String,
    pub selector: String,
    pub source: Source,
    pub cursor: u64,
    pub content: Option<Content>,
}

pub fn canonical_available(selector: &str, value: &serde_json::Value) -> bool {
    crate::display::accept_source_display(Some(selector), value).is_ok_and(|read|
        !read.window().blocks.is_empty() || read.window().audit.as_ref().is_some_and(|audit|!audit.blocks.is_empty()))
}

pub const CANONICAL_SCHEMA: &str = "monolex.sdk-canonical-association.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalSource {
    pub generation: u64,
    pub binding_id: String,
    pub lease_generation: u64,
    pub resource_id: String,
    pub resource_generation: u64,
    pub owner_id: String,
    pub source_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Association {
    pub schema: String,
    pub logical_selector: String,
    pub canonical_selector: String,
    pub source: CanonicalSource,
}

#[derive(Default)]
pub(crate) struct CanonicalState {
    source: Option<CanonicalSource>,
    logical: Option<String>,
    current: Option<Association>,
}

impl CanonicalState {
    pub(crate) fn candidate(&self, association: &Association) -> Result<bool, String> {
        if let Some(source) = &self.source {
            if association.source.generation < source.generation {
                return Err("retired SDK canonical generation".into());
            }
            if association.source.generation == source.generation {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(crate) fn install(&mut self, association: Association) {
        self.source = Some(association.source.clone());
        self.logical = Some(association.logical_selector.clone());
        self.current = Some(association);
    }

    pub(crate) fn retire(&mut self) -> bool {
        self.current.take().is_some()
    }

    pub(crate) fn withdraw(&mut self, logical: &str, source: &CanonicalSource) -> bool {
        if self.logical.as_deref() != Some(logical)
            || self.source.as_ref() != Some(source) { return false; }
        self.retire()
    }
}

pub const CONTROL_SCHEMA: &str = "monolex.sdk-control-association.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlAssociation {
    pub schema: String,
    pub logical_selector: String,
    pub native_selector: String,
    pub source: CanonicalSource,
    pub native_binding: canonical_core::session_control::Binding,
}

#[derive(Default)]
pub(crate) struct ControlState {
    source: Option<CanonicalSource>,
    logical: Option<String>,
    current: Option<ControlAssociation>,
}
impl ControlState {
    pub(crate) fn seen(&self) -> bool { self.source.is_some() }
    pub(crate) fn current(&self) -> Option<&ControlAssociation> { self.current.as_ref() }
    pub(crate) fn candidate(&self, association: &ControlAssociation) -> Result<bool, String> {
        if let Some(source) = &self.source {
            if association.source.generation < source.generation {
                return Err("retired SDK control generation".into());
            }
            if association.source.generation == source.generation {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub(crate) fn install(&mut self, association: ControlAssociation) {
        self.source = Some(association.source.clone());
        self.logical = Some(association.logical_selector.clone());
        self.current = Some(association);
    }
    pub(crate) fn retire(&mut self) -> bool {
        self.current.take().is_some()
    }
    pub(crate) fn withdraw(&mut self, logical: &str, source: &CanonicalSource) -> bool {
        if self.logical.as_deref() != Some(logical)
            || self.source.as_ref() != Some(source) { return false; }
        self.retire()
    }
}

impl Preview {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(content) = &self.content {
            if content.fragments.iter().map(|fragment| fragment.text.len()).sum::<usize>() > MAX_TEXT_BYTES
                || content.fragments.iter().any(|fragment|
                    fragment.text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
                        || [&fragment.provider, &fragment.model].into_iter().flatten()
                            .any(|label| label.chars().any(|c| c.is_control()))) {
                return Err("invalid SDK preview content".into());
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct State {
    source: Option<Source>,
    cursor: Option<u64>,
    current: Option<Content>,
    retired: bool,
}

impl State {
    pub(crate) fn clear(&mut self) -> bool { self.current.take().is_some() }

    pub(crate) fn retire(&mut self) { self.clear(); self.retired = true; }

    pub(crate) fn update(&mut self, preview: Preview) -> bool {
        let same = if let Some(source) = &self.source {
            if preview.source.generation < source.generation { return false; }
            if preview.source.generation == source.generation {
                if self.retired { return false; }
                true
            } else { false }
        } else { false };
        if same && self.cursor.is_some_and(|cursor| preview.cursor < cursor) { return false; }
        if preview.validate().is_err() { return self.clear(); }
        if same && self.cursor == Some(preview.cursor) {
            return if preview.content.is_none() {
                self.clear()
            } else { false };
        }
        self.retired = false;
        self.source = Some(preview.source);
        self.cursor = Some(preview.cursor);
        self.current = preview.content;
        true
    }

    pub(crate) fn available(&self) -> bool { self.current.is_some() }

    pub(crate) fn rows(&self, width: usize) -> Option<Vec<String>> {
        let content = self.current.as_ref()?;
        let width = width.max(1);
        let mut rows = crate::paint::wrap_cols("SDK output · provisional · history unavailable", width);
        let mut segments: Vec<(Option<&str>, Option<&str>, String)> = Vec::new();
        for fragment in &content.fragments {
            let metadata = (fragment.provider.as_deref(), fragment.model.as_deref());
            if let Some(segment) = segments.last_mut()
                .filter(|segment| (segment.0, segment.1) == metadata) {
                segment.2.push_str(&fragment.text);
            } else {
                segments.push((metadata.0, metadata.1, fragment.text.clone()));
            }
        }
        for (index, (provider, model, text)) in segments.into_iter().enumerate() {
            if index != 0 { rows.push(String::new()); }
            let label = match (provider, model) {
                (Some(provider), Some(model)) => format!("Assistant output · {provider} · {model}"),
                (Some(provider), None) => format!("Assistant output · {provider}"),
                (None, Some(model)) => format!("Assistant output · {model}"),
                _ => "Assistant output".into(),
            };
            rows.extend(crate::paint::wrap_cols(&label, width));
            for line in text.lines() {
                rows.extend(crate::paint::wrap_cols(&line.replace('\t', "    "), width));
                if rows.len() >= MAX_ROWS {
                    rows.truncate(MAX_ROWS);
                    rows.extend(crate::paint::wrap_cols("SDK preview clipped", width));
                    return Some(rows);
                }
            }
        }
        Some(rows)
    }
}

