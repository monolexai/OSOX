use serde::{Deserialize, Serialize};

pub mod response_form;
pub use response_form::{Answer, AnswerValue, Decision, NoteInput, Question, QuestionKind, Response, ResponseForm, ResponseOption};
pub mod role_admission;
pub use role_admission::{RoleAdmission, RoleEntry, RolePreview};
pub mod role_observation;
pub use role_observation::{AppliedRoleObservation, RoleObservation};
pub mod config_role;
pub use config_role::{ConfigRoleEvidence, ConfigRoleObservation};

pub const VERSION: u32 = 1;
pub const MAX_PREVIEW: usize = 512;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub owner: String,
    pub provider: String,
    pub flavor: String,
    pub session_id: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    NeedsYou,
    Working,
    Ready,
    Inactive,
    #[default]
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Live,
    Snapshot,
    Stale,
    #[default]
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Open,
    New,
    Send,
    Steer,
    Interrupt,
    CancelQueued,
    Resume,
    Close,
    Respond,
    Fork,
    Archive,
    Unarchive,
    Delete,
    #[serde(other)]
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub action: ActionKind,
    pub available: bool,
    #[serde(default)]
    pub reason: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attention {
    pub target: Target,
    pub request_id: String,
    pub connection_id: String,
    #[serde(default)]
    pub turn_id: Option<String>,
    pub kind: String,
    pub preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_form: Option<ResponseForm>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub tokens: Option<u64>,
    pub includes_descendants: Option<bool>,
    #[serde(default)]
    pub input: Option<u64>,
    #[serde(default)]
    pub output: Option<u64>,
    #[serde(default)]
    pub cache_read: Option<u64>,
    #[serde(default)]
    pub cache_write: Option<u64>,
    #[serde(default)]
    pub reasoning: Option<u64>,
    #[serde(default)]
    pub complete: bool,
    pub source: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Operation {
    pub id: String,
    pub kind: Option<String>,
    pub status: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Admission {
    pub id: String,
    pub preview: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Continuation {
    pub operation_id: String,
    pub execution_id: String,
    pub revision: u64,
    pub boot: String,
    pub state: String,
    pub eligible: bool,
    pub reason: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelConfiguration {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub thinking: Option<String>,
}
impl ModelConfiguration {
    fn bound(&mut self) {
        self.provider = self.provider.as_deref().map(preview);
        self.model = self.model.as_deref().map(preview);
        self.thinking = self.thinking.as_deref().map(preview);
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    Admission,
    SessionPreference,
    #[default]
    Unavailable,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ModelObservation {
    pub source: ModelSource,
    pub admission_id: Option<String>,
    pub selected: Option<ModelConfiguration>,
    pub configured: Option<ModelConfiguration>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumeMode {
    Prompt,
    Load,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Task {
    pub target: Target,
    pub parent: Option<Target>,
    pub relation_kind: Option<String>,
    pub source_updated_at: Option<String>,
    pub source_revision: Option<String>,
    pub title: String,
    pub status: Status,
    pub raw_status: Option<String>,
    pub freshness: Freshness,
    pub observed_at_ms: Option<u64>,
    pub loaded: Option<bool>,
    pub current: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_action_owner: Option<String>,
    pub project: Option<String>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub model_observation: Option<ModelObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_observation: Option<RoleObservation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_role: Option<ConfigRoleObservation>,
    pub prompt: Option<String>,
    pub preview: Option<String>,
    pub usage: Option<Usage>,
    pub capabilities: Vec<Capability>,
    pub attention: Vec<Attention>,
    pub generation: Option<String>,
    pub turn_id: Option<String>,
    pub active_operation: Option<Operation>,
    pub queued_admissions: Vec<Admission>,
    pub continuation: Option<Continuation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_new: Option<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_mode: Option<ResumeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_progress: Option<DetailProgress>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DetailProgress {
    pub observed_bytes: u64,
    pub source_bytes: Option<u64>,
    pub more: bool,
    pub reason: Option<String>,
}
impl Task {
    pub fn allows(&self, action: ActionKind) -> bool {
        self.capabilities
            .iter()
            .any(|c| c.action == action && c.available)
    }
    pub fn allows_role_new(&self) -> bool {
        self.role_new.as_ref().is_some_and(|c| c.action == ActionKind::New && c.available)
    }
    pub fn bound(&mut self) {
        if let Some(observation) = &mut self.model_observation {
            observation.admission_id = observation.admission_id.as_deref().map(preview);
            for config in [&mut observation.selected, &mut observation.configured]
                .into_iter()
                .flatten()
            {
                config.bound();
            }
            if observation.source == ModelSource::Unavailable {
                observation.selected = None;
            }
            self.model = observation
                .selected
                .as_ref()
                .and_then(|config| config.model.clone());
        }
        self.title = preview(&self.title);
        self.prompt = self.prompt.as_deref().map(preview);
        self.preview = self.preview.as_deref().map(preview);
        if let Some(continuation) = &mut self.continuation {
            continuation.reason = continuation.reason.as_deref().map(preview);
        }
        for queued in &mut self.queued_admissions {
            queued.preview = queued.preview.as_deref().map(preview);
        }
        for attention in &mut self.attention {
            attention.preview = preview(&attention.preview);
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Query {
    List {
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default = "default_limit")]
        limit: usize,
    },
    Detail {
        target: Target,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<String>,
    },
    DetailMore {
        target: Target,
    },
    RoleCatalog {
        target: Target,
    },
    #[serde(rename_all = "camelCase")]
    RolePreview {
        target: Target,
        role_id: String,
        operation: String,
        text: String,
    },
}
fn default_limit() -> usize {
    100
}
impl Default for Query {
    fn default() -> Self {
        Self::List {
            cursor: None,
            limit: default_limit(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Snapshot {
    pub version: u32,
    pub scope: String,
    pub source_revision: Option<String>,
    pub tasks: Vec<Task>,
    pub total_roots: Option<usize>,
    pub loaded_roots: Option<usize>,
    pub next_cursor: Option<String>,
    pub observed_at_ms: Option<u64>,
    pub freshness: Freshness,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role_catalog: Option<Vec<RoleEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role_preview: Option<RolePreview>,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            version: VERSION,
            scope: String::new(),
            source_revision: None,
            tasks: vec![],
            total_roots: None,
            loaded_roots: None,
            next_cursor: None,
            observed_at_ms: None,
            freshness: Freshness::Unknown,
            warnings: vec![],
            role_catalog: None,
            role_preview: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    #[serde(default)]
    pub request_id: String,
    pub target: Target,
    pub action: ActionKind,
    #[serde(default)]
    pub expected_generation: Option<String>,
    #[serde(default)]
    pub expected_turn_id: Option<String>,
    #[serde(default)]
    pub target_operation_id: Option<String>,
    #[serde(default)]
    pub continuation: Option<Continuation>,
    #[serde(default)]
    pub attention: Option<Attention>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<RoleAdmission>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    Rejected,
    Completed,
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub target: Target,
    pub action: ActionKind,
    pub outcome: Outcome,
    pub message: String,
    #[serde(default)]
    pub owner_receipt: Option<String>,
}
pub fn preview(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(MAX_PREVIEW)
        .collect()
}

