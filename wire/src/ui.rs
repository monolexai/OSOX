use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub const UI_PROTOCOL: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostProfile {
    pub protocol: u32,
    pub host: HostIdentity,
    pub session: SessionInfo,
    pub history: History,
    pub stream: bool,
    pub capabilities: BTreeSet<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_operations: Option<BTreeSet<AgentOperation>>,
    #[serde(default)]
    pub commands: Vec<HostCommand>,
    #[serde(default)]
    pub header: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostIdentity {
    pub name: String,
    pub generation: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub cwd: String,
    pub attached: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum History {
    JournalFile {
        path: String,
    },
    Paged,
    Pushed,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostCommand {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub forward: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentOperation {
    List, Status, Network, Receive, Ack, Post, Report, AskParent, Escalate,
    Spawn, Wait, Close, Cancel, Resume, Send, RoleCatalog, RolePreview,
    #[serde(other)]
    Unknown,
}

impl AgentOperation {
    pub fn name(self) -> &'static str {
        match self {
            Self::List=>"list", Self::Status=>"status", Self::Network=>"network", Self::Receive=>"receive",
            Self::Ack=>"ack", Self::Post=>"post", Self::Report=>"report", Self::AskParent=>"ask_parent",
            Self::Escalate=>"escalate", Self::Spawn=>"spawn", Self::Wait=>"wait", Self::Close=>"close",
            Self::Cancel=>"cancel", Self::Resume=>"resume", Self::Send=>"send",
            Self::RoleCatalog=>"role_catalog", Self::RolePreview=>"role_preview", Self::Unknown=>"unknown",
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "list"=>Self::List, "status"=>Self::Status, "network"=>Self::Network, "receive"=>Self::Receive,
            "ack"=>Self::Ack, "post"=>Self::Post, "report"=>Self::Report, "ask_parent"=>Self::AskParent,
            "escalate"=>Self::Escalate, "spawn"=>Self::Spawn, "wait"=>Self::Wait, "close"=>Self::Close,
            "cancel"=>Self::Cancel, "resume"=>Self::Resume, "send"=>Self::Send,
            "role_catalog"=>Self::RoleCatalog, "role_preview"=>Self::RolePreview, _=>return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Prompt,
    Steer,
    FollowUp,
    Abort,
    Queue,
    Approval,
    Model,
    NativeModelDelegationV1,
    Thinking,
    Compact,
    Sessions,
    SessionPickerV1,
    SessionManageV1,
    SessionArchiveV1,
    HostSessionReopenV1,
    Tree,
    Fork,
    Bash,
    Trust,
    Resources,
    Auth,
    Export,
    Surfaces,
    BootstrapSnapshot,
    DurableAdmissionV1,
    ManualRetryV1,
    TurnRewindV1,
    CompactFirstModelV1,
    PlanReviewV1,
    SideQuestionV1,
    CacheWarming,
    PredictionV1,
    LoopControlV1,
    LanguageServerControlV1,
    CombinedModelThinkingV1,
    NerdFontV1,
    ModelTaskMentionV1,
    AuthDispatchPolicyV1,
    RoleChildSpawnV1,
    RoleChildNativeEvidenceV1,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalFrontier {
    pub session_id: String,
    pub sequence: u64,
    pub digest: String,
}

impl Capability {
    #[must_use]
    pub fn all() -> BTreeSet<Capability> {
        [
            Capability::Prompt,
            Capability::Steer,
            Capability::FollowUp,
            Capability::Abort,
            Capability::Queue,
            Capability::Approval,
            Capability::Model,
            Capability::Thinking,
            Capability::Compact,
            Capability::Sessions,
            Capability::Tree,
            Capability::Fork,
            Capability::Bash,
            Capability::Trust,
            Capability::Resources,
            Capability::Auth,
            Capability::Export,
            Capability::Surfaces,
        ]
        .into_iter()
        .collect()
    }
}

impl HostProfile {
    #[must_use]
    pub fn has(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    #[must_use]
    pub fn full(host: HostIdentity, session: SessionInfo, history: History) -> Self {
        Self {
            protocol: UI_PROTOCOL,
            host,
            session,
            history,
            stream: true,
            capabilities: Capability::all(),
            agent_operations: None,
            commands: Vec::new(),
            header: Vec::new(),
        }
    }

    pub fn to_hello(&self) -> Result<Value, String> {
        let mut value = serde_json::to_value(self).map_err(|error| error.to_string())?;
        let Some(map) = value.as_object_mut() else {
            return Err("host profile is not an object".to_owned());
        };
        map.insert("type".to_owned(), Value::from("hello"));
        Ok(value)
    }

    pub fn parse(value: &Value) -> Result<Self, String> {
        if value["type"].as_str() != Some("hello") {
            return Err("rpc handshake missing hello".to_owned());
        }
        let mut profile: Self = serde_json::from_value(value.clone())
            .map_err(|error| format!("host profile: {error}"))?;
        profile.capabilities.remove(&Capability::Unknown);
        if let Some(operations) = &mut profile.agent_operations { operations.remove(&AgentOperation::Unknown); }
        profile.commands.retain(|command| {
            !command.name.is_empty()
                && command
                    .name
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch == '-')
        });
        Ok(profile)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    Hello(Value),
    Listening {
        socket: String,
        raw: Value,
    },
    Busy {
        session_id: String,
    },
    Response(Response),
    AgentStart,
    TurnStart,
    AgentEnd,
    AgentSettled,
    MessageStart(Value),
    MessageUpdate(Value),
    MessageEnd(Value),
    ToolStart(Value),
    ToolUpdate(Value),
    ToolEnd(Value),
    BashUpdate {
        delta: String,
    },
    QueueUpdate(Value),
    SessionInfoChanged {
        name: String,
    },
    ThinkingLevelChanged {
        level: String,
    },
    CompactionStart(Value),
    CompactionEnd(Value),
    BranchSummaryStart,
    BranchSummaryEnd,
    AutoRetryStart(Value),
    AutoRetryEnd(Value),
    SummarizationRetryScheduled(Value),
    SummarizationRetryAttemptStart(Value),
    SummarizationRetryFinished(Value),
    ApprovalRequested(Value),
    ApprovalResolved(Value),
    OutputTurnStarted(Value),
    OutputTurnCompleted(Value),
    PlanUpdate(Value),
    PlanProposed(Value),
    PlanState(Value),
    Prediction(Value),
    LoopState(Value),
    ThinkingResolved(Value),
    ToolArgumentPreview(Value),
    TurnFailureFacts(Value),
    TaskObservation(Value),
    ChildUsage(Value),
    PresentationCard(Value),
    Notice {
        level: NoticeLevel,
        raw: Value,
    },
    SubagentStatus(Value),
    AgentDescendant(Value),
    AgentGraphReceived(Value),
    AgentGraphReceipt(Value),
    SurfaceOpen {
        surface: String,
        place: Option<SurfacePlace>,
        width: Option<usize>,
        height: Option<usize>,
    },
    SurfaceRows {
        surface: String,
        rows: Vec<String>,
    },
    SurfaceClose {
        surface: String,
    },
    HookStart(Value),
    HookCompleted(Value),
    HookError(Value),
    CanonicalReplayEnd,
    Raw(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SignalField<T> {
    Absent,
    Null,
    Present(T),
}

#[derive(Clone, Debug, PartialEq)]
pub enum OutboundSignal {
    ResponseSuccess {
        id: SignalField<Value>,
        command: SignalField<Value>,
        data: SignalField<Value>,
    },
    ResponseRefusal {
        id: SignalField<Value>,
        command: SignalField<Value>,
        error: String,
    },
    Info {
        message: String,
    },
    QueueUpdate {
        revision: SignalField<u64>,
        steering: Vec<String>,
        follow_up: Vec<String>,
    },
    AgentStart,
    AgentSettled,
    CompactionStart {
        reason: String,
    },
    CompactionEnd {
        reason: String,
        aborted: bool,
        will_retry: bool,
        result: SignalField<Value>,
        error_message: Option<String>,
    },
    MessageStart,
    MessageEnd,
    Busy {
        session_id: String,
    },
    Listening {
        cwd: String,
        session_file: String,
        session_id: String,
        socket: String,
    },
}

impl OutboundSignal {
    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut value = match self {
            Self::ResponseSuccess { .. } | Self::ResponseRefusal { .. } => {
                json!({"type":"response"})
            }
            Self::Info { message } => json!({"type":"info","message":message}),
            Self::QueueUpdate {
                steering,
                follow_up,
                ..
            } => json!({"type":"queue_update","steering":steering,"followUp":follow_up}),
            Self::AgentStart => json!({"type":"agent_start"}),
            Self::AgentSettled => json!({"type":"agent_settled"}),
            Self::CompactionStart { reason } => {
                json!({"type":"compaction_start","reason":reason})
            }
            Self::CompactionEnd {
                reason,
                aborted,
                will_retry,
                ..
            } => json!({"type":"compaction_end","reason":reason,
                "aborted":aborted,"willRetry":will_retry}),
            Self::MessageStart => {
                json!({"type":"message_start","message":{"role":"assistant","content":[]}})
            }
            Self::MessageEnd => {
                json!({"type":"message_end","message":{"role":"assistant","content":[]}})
            }
            Self::Busy { session_id } => json!({"type":"busy","sessionId":session_id}),
            Self::Listening {
                cwd,
                session_file,
                session_id,
                socket,
            } => json!({"type":"listening","cwd":cwd,"sessionFile":session_file,
                "sessionId":session_id,"socket":socket}),
        };
        let map = value.as_object_mut().expect("outbound signal is an object");
        match self {
            Self::ResponseSuccess { id, command, data } => {
                insert_signal_field(map, "id", id);
                insert_signal_field(map, "command", command);
                map.insert("success".to_owned(), Value::Bool(true));
                insert_signal_field(map, "data", data);
            }
            Self::ResponseRefusal { id, command, error } => {
                insert_signal_field(map, "id", id);
                insert_signal_field(map, "command", command);
                map.insert("success".to_owned(), Value::Bool(false));
                map.insert("error".to_owned(), Value::from(error.clone()));
            }
            Self::QueueUpdate { revision, .. } => {
                insert_signal_field(map, "queueRevision", revision);
            }
            Self::CompactionEnd {
                result,
                error_message,
                ..
            } => {
                insert_signal_field(map, "result", result);
                if let Some(error) = error_message {
                    map.insert("errorMessage".to_owned(), Value::from(error.clone()));
                }
            }
            Self::Info { .. }
            | Self::AgentStart
            | Self::AgentSettled
            | Self::CompactionStart { .. }
            | Self::MessageStart
            | Self::MessageEnd
            | Self::Busy { .. }
            | Self::Listening { .. } => {}
        }
        value
    }

    pub fn to_json_line(&self) -> Result<String, crate::JsonlError> {
        if let Self::ResponseRefusal {
            id: SignalField::Absent,
            command: SignalField::Absent,
            error,
        } = self
        {
            #[derive(Serialize)]
            struct UncorrelatedRefusal<'a> {
                #[serde(rename = "type")]
                kind: &'static str,
                success: bool,
                error: &'a str,
            }
            return crate::serialize_json_line(&UncorrelatedRefusal {
                kind: "response",
                success: false,
                error,
            });
        }
        crate::serialize_json_line(&self.to_value())
    }
}

fn insert_signal_field<T: Clone + Into<Value>>(
    map: &mut serde_json::Map<String, Value>,
    name: &str,
    field: &SignalField<T>,
) {
    match field {
        SignalField::Absent => {}
        SignalField::Null => {
            map.insert(name.to_owned(), Value::Null);
        }
        SignalField::Present(value) => {
            map.insert(name.to_owned(), value.clone().into());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub id: String,
    pub command: String,
    pub success: bool,
    pub error: Option<String>,
    pub data: Value,
    pub raw: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfacePlace {
    Left,
    Right,
    Board,
}

impl SurfacePlace {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Board => "board",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "board" => Some(Self::Board),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceEventKind {
    Click,
    Key,
    Scroll,
}

impl SurfaceEventKind {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Key => "key",
            Self::Scroll => "scroll",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

impl NoticeLevel {
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

fn text(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn count(value: &Value, field: &str) -> Option<usize> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|count| usize::try_from(count).ok())
}

fn rows(value: &Value) -> Vec<String> {
    value
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| row.as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

impl Signal {
    #[must_use]
    pub fn from_value(value: Value) -> Self {
        let Some(kind) = value.get("type").and_then(Value::as_str) else {
            return Self::Raw(value);
        };
        match kind {
            "hello" => Self::Hello(value),
            "listening" => {
                let socket = text(&value, "socket");
                Self::Listening { socket, raw: value }
            }
            "busy" => Self::Busy {
                session_id: text(&value, "sessionId"),
            },
            "response" => {
                let id = text(&value, "id");
                let command = text(&value, "command");
                let success = value
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let error = value
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let data = value.get("data").cloned().unwrap_or(Value::Null);
                Self::Response(Response {
                    id,
                    command,
                    success,
                    error,
                    data,
                    raw: value,
                })
            }
            "agent_start" => Self::AgentStart,
            "turn_start" => Self::TurnStart,
            "agent_end" => Self::AgentEnd,
            "agent_settled" => Self::AgentSettled,
            "message_start" => Self::MessageStart(value),
            "message_update" => Self::MessageUpdate(value),
            "message_end" => Self::MessageEnd(value),
            "tool_execution_start" => Self::ToolStart(by_server(value)),
            "tool_execution_update" => Self::ToolUpdate(value),
            "tool_execution_end" => Self::ToolEnd(by_server(value)),
            "bash_execution_update" => Self::BashUpdate {
                delta: text(&value, "delta"),
            },
            "queue_update" => Self::QueueUpdate(value),
            "session_info_changed" => Self::SessionInfoChanged {
                name: text(&value, "name"),
            },
            "thinking_level_changed" => Self::ThinkingLevelChanged {
                level: text(&value, "level"),
            },
            "compaction_start" => Self::CompactionStart(value),
            "compaction_end" => Self::CompactionEnd(value),
            "branch_summary_start" => Self::BranchSummaryStart,
            "branch_summary_end" => Self::BranchSummaryEnd,
            "auto_retry_start" => Self::AutoRetryStart(value),
            "auto_retry_end" => Self::AutoRetryEnd(value),
            "summarization_retry_scheduled" => Self::SummarizationRetryScheduled(value),
            "summarization_retry_attempt_start" => Self::SummarizationRetryAttemptStart(value),
            "summarization_retry_finished" => Self::SummarizationRetryFinished(value),
            "execution_approval_requested" => Self::ApprovalRequested(value),
            "execution_approval_resolved" => Self::ApprovalResolved(value),
            "output_turn_started" => Self::OutputTurnStarted(value),
            "output_turn_completed" => Self::OutputTurnCompleted(value),
            "plan_update" => Self::PlanUpdate(value),
            "plan_proposed"=>Self::PlanProposed(value),
            "plan_state"=>Self::PlanState(value),
            "prediction"=>Self::Prediction(value),
            "loop_state"=>Self::LoopState(value),
            "thinking_resolved"=>Self::ThinkingResolved(value),
            "tool_argument_preview"=>Self::ToolArgumentPreview(value),
            "turn_failure_facts"=>Self::TurnFailureFacts(value),
            "task_observation"=>Self::TaskObservation(value),
            "child_usage"=>Self::ChildUsage(value),
            "presentation_card"=>Self::PresentationCard(value),
            "info" => Self::Notice {
                level: NoticeLevel::Info,
                raw: value,
            },
            "warning" => Self::Notice {
                level: NoticeLevel::Warning,
                raw: value,
            },
            "error" => Self::Notice {
                level: NoticeLevel::Error,
                raw: value,
            },
            "subagent_status" => Self::SubagentStatus(value),
            "agent_descendant" => Self::AgentDescendant(value),
            "agent_graph_received" => Self::AgentGraphReceived(value),
            "agent_graph_receipt" => Self::AgentGraphReceipt(value),
            "surface_open" => Self::SurfaceOpen {
                surface: text(&value, "surface"),
                place: value
                    .get("place")
                    .and_then(Value::as_str)
                    .and_then(SurfacePlace::parse),
                width: count(&value, "width"),
                height: count(&value, "height"),
            },
            "surface_rows" => Self::SurfaceRows {
                surface: text(&value, "surface"),
                rows: rows(&value),
            },
            "surface_close" => Self::SurfaceClose {
                surface: text(&value, "surface"),
            },
            "hook_start" => Self::HookStart(value),
            "hook_completed" => Self::HookCompleted(value),
            "hook_error" => Self::HookError(value),
            "canonical_replay_end" => Self::CanonicalReplayEnd,
            _ => Self::Raw(value),
        }
    }

    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Hello(_) => "hello",
            Self::Listening { .. } => "listening",
            Self::Busy { .. } => "busy",
            Self::Response(_) => "response",
            Self::AgentStart => "agent_start",
            Self::TurnStart => "turn_start",
            Self::AgentEnd => "agent_end",
            Self::AgentSettled => "agent_settled",
            Self::MessageStart(_) => "message_start",
            Self::MessageUpdate(_) => "message_update",
            Self::MessageEnd(_) => "message_end",
            Self::ToolStart(_) => "tool_execution_start",
            Self::ToolUpdate(_) => "tool_execution_update",
            Self::ToolEnd(_) => "tool_execution_end",
            Self::BashUpdate { .. } => "bash_execution_update",
            Self::QueueUpdate(_) => "queue_update",
            Self::SessionInfoChanged { .. } => "session_info_changed",
            Self::ThinkingLevelChanged { .. } => "thinking_level_changed",
            Self::CompactionStart(_) => "compaction_start",
            Self::CompactionEnd(_) => "compaction_end",
            Self::BranchSummaryStart => "branch_summary_start",
            Self::BranchSummaryEnd => "branch_summary_end",
            Self::AutoRetryStart(_) => "auto_retry_start",
            Self::AutoRetryEnd(_) => "auto_retry_end",
            Self::SummarizationRetryScheduled(_) => "summarization_retry_scheduled",
            Self::SummarizationRetryAttemptStart(_) => "summarization_retry_attempt_start",
            Self::SummarizationRetryFinished(_) => "summarization_retry_finished",
            Self::ApprovalRequested(_) => "execution_approval_requested",
            Self::ApprovalResolved(_) => "execution_approval_resolved",
            Self::OutputTurnStarted(_) => "output_turn_started",
            Self::OutputTurnCompleted(_) => "output_turn_completed",
            Self::PlanUpdate(_) => "plan_update",
            Self::PlanProposed(_)=>"plan_proposed",
            Self::PlanState(_)=>"plan_state",
            Self::Prediction(_)=>"prediction",
            Self::LoopState(_)=>"loop_state",
            Self::ThinkingResolved(_)=>"thinking_resolved",
            Self::ToolArgumentPreview(_)=>"tool_argument_preview",
            Self::TurnFailureFacts(_)=>"turn_failure_facts",
            Self::TaskObservation(_)=>"task_observation",
            Self::ChildUsage(_)=>"child_usage",
            Self::PresentationCard(_)=>"presentation_card",
            Self::Notice { level, .. } => level.kind(),
            Self::SubagentStatus(_) => "subagent_status",
            Self::AgentDescendant(_) => "agent_descendant",
            Self::AgentGraphReceived(_) => "agent_graph_received",
            Self::AgentGraphReceipt(_) => "agent_graph_receipt",
            Self::SurfaceOpen { .. } => "surface_open",
            Self::SurfaceRows { .. } => "surface_rows",
            Self::SurfaceClose { .. } => "surface_close",
            Self::HookStart(_) => "hook_start",
            Self::HookCompleted(_) => "hook_completed",
            Self::HookError(_) => "hook_error",
            Self::CanonicalReplayEnd => "canonical_replay_end",
            Self::Raw(_) => "raw",
        }
    }
}

pub const TYPED_PAYLOADS: &[&str] = &[
    "get_state",
    "get_session_stats",
    "get_available_models",
    "get_tree",
    "queue_update",
    "steer",
    "follow_up",
    "clear_queue",
    "bash",
    "message_end",
    "tool_execution_end",
];

static NULL: Value = Value::Null;

fn string_field(value: &Value, field: &str) -> Option<String> {
    value.get(field).and_then(Value::as_str).map(str::to_owned)
}

fn bool_field(value: &Value, field: &str) -> Option<bool> {
    value.get(field).and_then(Value::as_bool)
}

fn loose_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| {
            value.as_f64().and_then(|n| {
                if n.is_finite() && n >= 0.0 {
                    Some(n as u64)
                } else {
                    None
                }
            })
        })
}

fn loose_u64_field(value: &Value, field: &str) -> Option<u64> {
    value.get(field).and_then(loose_u64)
}

fn counter(value: &Value, field: &str) -> u64 {
    loose_u64_field(value, field).unwrap_or(0)
}

fn loose_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_u64().map(|n| n as f64))
        .or_else(|| value.as_i64().map(|n| n as f64))
}

fn loose_f64_field(value: &Value, field: &str) -> Option<f64> {
    value.get(field).and_then(loose_f64)
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPersistence {
    Session,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAppliesTo {
    NextRequest,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StateData {
    pub auto_retry_enabled: Option<bool>,
    pub transport: Option<String>,
    pub supported_transports: Option<Vec<String>>,
    pub settings_persistence: Option<SettingsPersistence>,
    pub settings_applies_to: Option<SettingsAppliesTo>,
    pub http_idle_timeout_ms: Option<Option<u64>>,
    pub steering_mode: Option<String>,
    pub follow_up_mode: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub model_provider: Option<String>,
    pub context_window: Option<u64>,
    pub configured_thinking: Option<String>,
    pub thinking_level: Option<String>,
    pub session_name: Option<String>,
    pub session_id: Option<String>,
    pub session_file: Option<String>,
    pub auto_compaction_enabled: Option<bool>,
    pub auto_compaction_threshold_tokens: Option<u64>,
    pub is_bash_running: Option<bool>,
}

impl StateData {
    #[must_use]
    pub fn from_value(data: &Value) -> Self {
        Self {
            auto_retry_enabled: bool_field(data, "autoRetryEnabled"),
            transport: string_field(data, "transport"),
            supported_transports: data.get("supportedTransports").map(|value| {
                let Some(values)=value.as_array() else {return Vec::new();};
                values.iter().filter_map(Value::as_str).map(str::to_owned).collect()
            }),
            settings_persistence: data.get("settingsPersistence").map(|value| {
                if value.as_str() == Some("session") { SettingsPersistence::Session } else { SettingsPersistence::Unknown }
            }),
            settings_applies_to: data.get("appliesTo").map(|value| {
                if value.as_str() == Some("next_request") { SettingsAppliesTo::NextRequest } else { SettingsAppliesTo::Unknown }
            }),
            http_idle_timeout_ms: data.get("httpIdleTimeoutMs").and_then(|timeout| {
                (timeout.is_null() || timeout.is_u64()).then(|| timeout.as_u64())
            }),
            steering_mode: string_field(data, "steeringMode"),
            follow_up_mode: string_field(data, "followUpMode"),
            cwd: string_field(data, "cwd"),
            model: data.get("model").map(|model| {
                model
                    .get("id")
                    .and_then(Value::as_str)
                    .or_else(|| model.as_str())
                    .unwrap_or_default()
                    .to_owned()
            }),
            thinking_level: string_field(data, "thinkingLevel"),
            model_provider: data.pointer("/model/provider").and_then(Value::as_str).map(str::to_owned)
                .or_else(|| string_field(data, "provider")),
            context_window: data.pointer("/model/contextWindow").and_then(loose_u64),
            configured_thinking: string_field(data,"configuredThinking"),
            session_name: data
                .get("sessionName")
                .map(|name| name.as_str().unwrap_or_default().to_owned()),
            session_id: string_field(data, "sessionId"),
            session_file: string_field(data, "sessionFile"),
            auto_compaction_enabled: bool_field(data, "autoCompactionEnabled"),
            auto_compaction_threshold_tokens: data.get("autoCompactionThresholdTokens").and_then(Value::as_u64),
            is_bash_running: bool_field(data, "isBashRunning"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatsTokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContextUsage {
    pub context_window: Option<u64>,
    pub tokens: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionStatsData {
    pub tokens: Option<StatsTokens>,
    pub cost: Option<f64>,
    pub cost_available: Option<bool>,
    pub context_usage: Option<ContextUsage>,
    pub session_name: Option<String>,
    pub session_file: Option<String>,
    pub session_id: Option<String>,
    pub total_messages: Option<u64>,
    pub user_messages: Option<u64>,
    pub assistant_messages: Option<u64>,
    pub tool_calls: Option<u64>,
    pub tool_results: Option<u64>,
    pub usage_available: Option<bool>,
    pub usage_complete: Option<bool>,
}

impl SessionStatsData {
    #[must_use]
    pub fn from_value(data: &Value) -> Self {
        Self {
            tokens: data.get("tokens").map(|tokens| StatsTokens {
                input: counter(tokens, "input"),
                output: counter(tokens, "output"),
                cache_read: counter(tokens, "cacheRead"),
                cache_write: counter(tokens, "cacheWrite"),
                total: counter(tokens, "total"),
            }),
            cost: loose_f64_field(data, "cost"),
            cost_available: bool_field(data,"costAvailable"),
            context_usage: data.get("contextUsage").map(|context| ContextUsage {
                context_window: loose_u64_field(context, "contextWindow"),
                tokens: context
                    .get("tokens")
                    .and_then(loose_u64)
                    .filter(|tokens| *tokens > 0),
            }),
            session_name: string_field(data, "sessionName"),
            session_file: string_field(data, "sessionFile"),
            session_id: string_field(data, "sessionId"),
            total_messages: loose_u64_field(data, "totalMessages"),
            user_messages: loose_u64_field(data, "userMessages"),
            assistant_messages: loose_u64_field(data, "assistantMessages"),
            tool_calls: loose_u64_field(data, "toolCalls"),
            tool_results: loose_u64_field(data, "toolResults"),
            usage_available: bool_field(data, "usageAvailable"),
            usage_complete: bool_field(data, "usageComplete"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelEntry {
    pub id: Option<String>,
    pub provider: Option<String>,
    pub context_window: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AvailableModelsData {
    pub catalog_error: Option<String>,
    pub catalog_warnings: Vec<String>,
    pub models: Option<Vec<ModelEntry>>,
}

impl AvailableModelsData {
    #[must_use]
    pub fn from_value(data: &Value) -> Self {
        Self {
            catalog_error: string_field(data, "catalogError"),
            catalog_warnings: data.get("catalogWarnings").and_then(Value::as_array)
                .into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            models: data.get("models").and_then(Value::as_array).map(|models| {
                models
                    .iter()
                    .map(|model| ModelEntry {
                        id: string_field(model, "id"),
                        provider: string_field(model, "provider"),
                        context_window: loose_u64_field(model, "contextWindow"),
                    })
                    .collect()
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeData {
    pub leaf_id: Option<Option<String>>,
    pub tree: Option<Vec<Value>>,
}

impl TreeData {
    #[must_use]
    pub fn from_value(data: &Value) -> Self {
        Self {
            leaf_id: data.get("leafId").map(|leaf| {
                (!leaf.is_null()).then(|| leaf.as_str().unwrap_or_default().to_owned())
            }),
            tree: data.get("tree").and_then(Value::as_array).cloned(),
        }
    }

    #[must_use]
    pub fn leaf(&self) -> &str {
        self.leaf_id
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or_default()
    }

    #[must_use]
    pub fn leaf_is_null(&self) -> bool {
        matches!(self.leaf_id, Some(None))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueSnapshot {
    pub revision: Option<u64>,
    pub steering: Vec<String>,
    pub follow_up: Vec<String>,
}

impl QueueSnapshot {
    #[must_use]
    pub fn from_value(value: &Value) -> Self {
        Self {
            revision: value.get("queueRevision").and_then(Value::as_u64),
            steering: string_list(value.get("steering")),
            follow_up: string_list(value.get("followUp")),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BashData {
    pub output: Option<String>,
    pub cancelled: Option<bool>,
    pub exit_code: Option<i64>,
    pub timed_out: bool,
    pub duration_ms: Option<u64>,
}

impl BashData {
    #[must_use]
    pub fn from_value(data: &Value) -> Self {
        Self {
            output: string_field(data, "output"),
            cancelled: bool_field(data, "cancelled"),
            exit_code: data.get("exitCode").and_then(|code| {
                code.as_i64()
                    .or_else(|| code.as_u64().and_then(|n| i64::try_from(n).ok()))
            }),
            timed_out: data["timedOut"] == true,
            duration_ms: data.get("durationMs").and_then(Value::as_u64),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MessageUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub total_tokens: u64,
    pub cost: f64,
    pub cost_available: Option<bool>,
    pub cost_input: f64,
    pub cost_cache_read: f64,
    pub cost_cache_write: f64,
}

impl MessageUsage {
    #[must_use]
    pub fn from_value(usage: &Value) -> Self {
        let cost = usage.get("cost");
        Self {
            input: counter(usage, "input"),
            output: counter(usage, "output"),
            cache_read: counter(usage, "cacheRead"),
            cache_write: counter(usage, "cacheWrite"),
            total_tokens: counter(usage, "totalTokens"),
            cost: cost
                .and_then(|cost| loose_f64_field(cost, "total"))
                .unwrap_or(0.0),
            cost_available: bool_field(usage,"costAvailable"),
            cost_input: cost
                .and_then(|cost| loose_f64_field(cost, "input"))
                .unwrap_or(0.0),
            cost_cache_read: cost
                .and_then(|cost| loose_f64_field(cost, "cacheRead"))
                .unwrap_or(0.0),
            cost_cache_write: cost
                .and_then(|cost| loose_f64_field(cost, "cacheWrite"))
                .unwrap_or(0.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MessageEndPayload {
    pub role: String,
    pub message_stop_reason: Option<String>,
    pub stop_reason: Option<String>,
    pub message_error_message: Option<String>,
    pub error_message: Option<String>,
    pub end_kind: Option<String>,
    pub http_status: Option<u16>,
    pub error_kind: Option<String>,
    pub retryable: Option<bool>,
    pub abort_origin: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub timestamp: Option<u64>,
    pub usage: Option<MessageUsage>,
}

impl MessageEndPayload {
    #[must_use]
    pub fn from_value(event: &Value) -> Self {
        let message = event.pointer("/message").unwrap_or(&NULL);
        Self {
            role: message
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("assistant")
                .to_owned(),
            message_stop_reason: string_field(message, "stopReason"),
            stop_reason: string_field(event, "stopReason"),
            message_error_message: string_field(message, "errorMessage"),
            error_message: string_field(event, "errorMessage"),
            end_kind: string_field(message, "endKind").or_else(|| string_field(event, "endKind")),
            http_status: message.get("httpStatus").and_then(Value::as_u64)
                .filter(|status| (100..=599).contains(status))
                .or_else(|| event.get("httpStatus").and_then(Value::as_u64)
                    .filter(|status| (100..=599).contains(status)))
                .map(|status| status as u16),
            error_kind: string_field(message, "errorKind").or_else(|| string_field(event, "errorKind")),
            retryable: message.get("retryable").and_then(Value::as_bool)
                .or_else(|| event.get("retryable").and_then(Value::as_bool)),
            abort_origin: string_field(message, "abortOrigin").or_else(|| string_field(event, "abortOrigin")),
            provider: string_field(message, "provider"),
            model: string_field(message, "model"),
            timestamp: message.get("timestamp").and_then(loose_u64),
            usage: message
                .get("usage")
                .filter(|usage| usage.is_object())
                .map(MessageUsage::from_value),
        }
    }

    #[must_use]
    pub fn stop_reason(&self) -> Option<&str> {
        self.message_stop_reason
            .as_deref()
            .or(self.stop_reason.as_deref())
    }

    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        self.message_error_message
            .as_deref()
            .or(self.error_message.as_deref())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCardState {
    TimedOut,
    Background,
    Pending,
    SettledUnknown,
    Success,
    Error,
    Cancelled,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCardCompleteness {
    Complete,
    Partial,
    Truncated,
    Unavailable,
}

#[must_use]
pub fn server_call(tool: &str, arguments: &Value) -> Option<(String, Value)> {
    let plain = |key: &str| arguments[key].as_str().filter(|name| name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':')));
    let (server, own) = (plain("server")?, plain("tool")?);
    (tool == "mcp_call").then(|| (format!("{server}.{own}"), arguments["arguments"].clone()))
}

fn by_server(mut event: Value) -> Value {
    if let Some((tool, arguments)) = server_call(event["toolName"].as_str().unwrap_or_default(), &event["args"]) {
        event["toolName"] = tool.into();
        event["args"] = arguments;
    }
    event
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolEndPayload {
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub is_error: Option<bool>,
    pub args: Value,
    pub result: Option<Value>,
    pub result_is_error: bool,
    pub result_output: Option<String>,
    pub result_diff: Option<String>,
    pub process_tool: Option<String>,
    pub result_has_image: bool,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
    pub card_state: Option<ToolCardState>,
    pub card_completeness: Option<ToolCardCompleteness>,
    pub card_state_reason: Option<String>,
    pub card_completeness_reason: Option<String>,
    pub card_source_available: Option<bool>,
}

impl ToolEndPayload {
    #[must_use]
    pub fn from_value(event: &Value) -> Self {
        let result = event.get("result");
        let in_result = result.unwrap_or(&NULL);
        let exit_code = event.get("exitCode").and_then(Value::as_i64)
            .or_else(|| in_result.get("exit_code").and_then(Value::as_i64))
            .or_else(|| in_result.pointer("/details/exitCode").and_then(Value::as_i64))
            .or_else(|| in_result.get("exitCode").and_then(Value::as_i64).filter(|code| *code != 0));
        let explicit_state = event.get("cardState").or_else(|| in_result.get("cardState"))
            .and_then(|value| serde_json::from_value(value.clone()).ok());
        let explicit_completeness = event.get("cardCompleteness").or_else(|| in_result.get("cardCompleteness"))
            .and_then(|value| serde_json::from_value(value.clone()).ok());
        let pending = matches!(event.get("type").and_then(Value::as_str), Some("tool_execution_start" | "tool_execution_update"));
        let cancelled = in_result.pointer("/details/cancelled") == Some(&Value::Bool(true));
        let timed_out = in_result.pointer("/details/timedOut") == Some(&Value::Bool(true));
        let uncertain = in_result.pointer("/details/outcome").and_then(Value::as_str) == Some("uncertain");
        let truncated = in_result.pointer("/details/truncated") == Some(&Value::Bool(true));
        let card_state = explicit_state.or_else(|| {
            if pending { Some(ToolCardState::Pending) }
            else if cancelled { Some(ToolCardState::Cancelled) }
            else if uncertain { Some(ToolCardState::SettledUnknown) }
            else if timed_out { Some(ToolCardState::TimedOut) }
            else if bool_field(event, "isError") == Some(true) || bool_field(in_result, "isError") == Some(true)
                || exit_code.is_some_and(|code| code != 0) { Some(ToolCardState::Error) }
            else if bool_field(event, "isError") == Some(false) || bool_field(in_result, "isError") == Some(false)
                || exit_code == Some(0) { Some(ToolCardState::Success) }
            else if event.get("type").and_then(Value::as_str) == Some("tool_execution_end") { Some(ToolCardState::SettledUnknown) }
            else { None }
        });
        let card_completeness = explicit_completeness.or_else(|| {
            if truncated { Some(ToolCardCompleteness::Truncated) }
            else if event.get("type").and_then(Value::as_str) == Some("tool_execution_update") || event.get("partialResult").is_some() { Some(ToolCardCompleteness::Partial) }
            else if result.is_some() { Some(ToolCardCompleteness::Complete) }
            else if event.get("type").and_then(Value::as_str) == Some("tool_execution_end") { Some(ToolCardCompleteness::Unavailable) }
            else { None }
        });
        Self {
            tool_call_id: string_field(event, "toolCallId"),
            tool_name: string_field(event, "toolName"),
            is_error: bool_field(event, "isError"),
            args: event.get("args").cloned().unwrap_or(Value::Null),
            result: result.cloned(),
            result_is_error: in_result["isError"] == true,
            result_output: string_field(in_result, "output"),
            result_diff: ["/details/diff", "/details/tool/diff", "/diff"]
                .iter()
                .find_map(|path| in_result.pointer(path).and_then(Value::as_str))
                .map(str::to_owned),
            process_tool: in_result
                .pointer("/details/processTool")
                .and_then(Value::as_str)
                .map(str::to_owned),
            result_has_image: in_result
                .get("content")
                .and_then(Value::as_array)
                .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "image")),
            exit_code,
            duration_ms: event.get("durationMs").and_then(Value::as_u64)
                .or_else(|| in_result.get("duration_ms").and_then(Value::as_u64))
                .or_else(|| in_result.pointer("/details/durationMs").and_then(Value::as_u64)),
            card_state,
            card_completeness,
            card_state_reason: string_field(event, "cardStateReason").or_else(|| string_field(in_result, "cardStateReason"))
                .or_else(|| uncertain.then(|| "execution outcome uncertain".to_owned()))
                .or_else(|| timed_out.then(|| "timed out".to_owned())),
            card_completeness_reason: string_field(event, "cardCompletenessReason").or_else(|| string_field(in_result, "cardCompletenessReason"))
                .or_else(|| truncated.then(|| "tool output bound".to_owned()))
                .or_else(|| (card_completeness == Some(ToolCardCompleteness::Unavailable)).then(|| "result not recorded".to_owned())),
            card_source_available: bool_field(event, "cardSourceAvailable").or_else(|| bool_field(in_result, "cardSourceAvailable")),
        }
    }

    #[must_use]
    pub fn result(&self) -> &Value {
        self.result.as_ref().unwrap_or(&NULL)
    }
}

impl Response {
    #[must_use]
    pub fn state(&self) -> StateData {
        StateData::from_value(&self.data)
    }

    #[must_use]
    pub fn session_stats(&self) -> SessionStatsData {
        SessionStatsData::from_value(&self.data)
    }

    #[must_use]
    pub fn available_models(&self) -> AvailableModelsData {
        AvailableModelsData::from_value(&self.data)
    }

    #[must_use]
    pub fn tree(&self) -> TreeData {
        TreeData::from_value(&self.data)
    }

    #[must_use]
    pub fn queue(&self) -> QueueSnapshot {
        QueueSnapshot::from_value(&self.data)
    }

    #[must_use]
    pub fn bash(&self) -> BashData {
        BashData::from_value(&self.data)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanAction { Status, Enter, Refine, Approve, Cancel }
pub use crate::language_server::Action as LanguageServerAction;

#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    Abort,
    AbortBash,
    AbortCompaction,
    AbortRetry,
    Retry,
    CompactFirstModel {provider:String,model_id:String},
    PlanReview {action:PlanAction,notes:Option<String>,document_id:Option<String>,expected:Option<Value>},
    SideQuestion {question:String},
    SetPrediction {enabled:bool,persist:bool},
    SetCacheWarming {mode:String,until_ms:Option<u64>},
    Loop {action:String,config:Option<Value>,expected:Value},
    LanguageServer {action:crate::language_server::Action,expected:Value},
    SetModelAndThinking {provider:String,model_id:String,level:String},
    Agent {
        request: Value,
    },
    Attach {
        search_path: Option<String>,
        environment: Option<Value>,
    },
    Bash {
        command: String,
        exclude_from_context: bool,
    },
    CancelAdmission {
        session_id: String,
        admission_id: String,
    },
    ClearQueue,
    ClientCommand {
        command: String,
    },
    Clone,
    Compact {
        custom_instructions: Option<String>,
    },
    Handoff,
    CycleModel,
    CycleThinkingLevel,
    DelegateModelControls { session_id: String, session_generation: u64 },
    ControllerView { shown: bool },
    DeleteSession {
        session_path: String,
    },
    ExecutionDecision {
        request_id: String,
        allow: bool,
    },
    ExportHtml {
        output_path: Option<String>,
    },
    ExportJsonl {
        output_path: String,
    },
    FollowUp {
        message: String,
    },
    Fork {
        entry_id: String,
        share_cache: bool,
    },
    GetAdmission {
        session_id: String,
        admission_id: String,
    },
    GetAvailableModels { refresh: bool },
    GetAvailableThinkingLevels,
    GetBootstrap,
    GetForkMessages,
    GetHistory {
        revision: i64,
        after: i64,
        limit: u64,
        offset: Option<u64>,
    },
    GetLastAssistantText,
    GetSessionStats,
    GetSessions {
        after: Option<String>,
        limit: Option<u32>,
    },
    ConfirmSessionSelection { session_id: String },
    GetSkills,
    GetSnapshot,
    GetState,
    GetTemplates,
    GetTree,
    ImportJsonl {
        input_path: String,
        cwd: Option<String>,
    },
    ListAdmissions {
        session_id: String,
        after: Option<String>,
        limit: Option<usize>,
    },
    NavigateTree {
        entry_id: String,
        summarize: Option<bool>,
    },
    NewSession,
    Rewind {
        turn: Option<usize>,
    },
    RewindExact { entry_id: String, expected: Value, frontier: Value },
    Observe,
    Probe,
    Prompt {
        message: String,
        images: Vec<Value>,
    },
    ResumeAdmission {
        session_id: String,
        admission_id: String,
    },
    SetAccountPolicy {
        policy: Value,
        persist: Option<bool>,
    },
    PinCurrentAccount {
        persist: Option<bool>,
    },
    SetAuthDispatchPolicy {
        policy: String,
        persist: Option<bool>,
    },
    SetAutoCompaction {
        enabled: bool,
        persist: Option<bool>,
    },
    SetAutoRetry {
        enabled: bool,
        persist: Option<bool>,
    },
    SetEntryLabel {
        entry_id: String,
        label: String,
    },
    SetFollowUpMode {
        mode: String,
        persist: Option<bool>,
    },
    SetHttpIdleTimeout {
        timeout_ms: Option<u64>,
    },
    SetModel {
        provider: String,
        model_id: String,
        persist: Option<bool>,
    },
    SetModelThinkingLevel {
        model_key: String,
        level: Option<String>,
        persist: bool,
    },
    SetProjectTrust {
        choice: String,
    },
    SetSessionName {
        name: String,
        session_path: Option<String>,
    },
    SetSteeringMode {
        mode: String,
        persist: Option<bool>,
    },
    SetThinkingLevel {
        level: String,
        persist: Option<bool>,
    },
    SetTransport {
        transport: String,
    },
    Shutdown,
    Steer {
        message: String,
        images: Vec<Value>,
    },
    SubmitQueued {
        message: String,
        images: Vec<Value>,
        follow_up: bool,
        session_generation: u64,
    },
    SurfaceEvent {
        surface: String,
        kind: SurfaceEventKind,
        row: usize,
        col: usize,
        key: Option<String>,
        delta: Option<i8>,
    },
    SwitchSession {
        session_path: String,
        cwd_override: Option<String>,
    },
}

fn optional(mut value: Value, field: &str, present: Option<impl Into<Value>>) -> Value {
    if let Some(present) = present {
        value[field] = present.into();
    }
    value
}

impl Intent {
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Abort => "abort",
            Self::AbortBash => "abort_bash",
            Self::AbortCompaction => "abort_compaction",
            Self::AbortRetry => "abort_retry",
            Self::Retry => "retry",
            Self::CompactFirstModel{..}=>"set_model",
            Self::PlanReview{..}=>"plan",
            Self::SideQuestion{..}=>"btw",
            Self::SetPrediction{..}=>"set_prediction",
            Self::SetCacheWarming{..}=>"set_cache_warming",
            Self::Loop{..}=>"loop",
            Self::LanguageServer{..}=>"language_server",
            Self::SetModelAndThinking{..}=>"set_model",
            Self::Agent { .. } => "agent",
            Self::Attach { .. } => "attach",
            Self::Bash { .. } => "bash",
            Self::CancelAdmission { .. } => "cancel_admission",
            Self::ClearQueue => "clear_queue",
            Self::ClientCommand { .. } => "client_command",
            Self::Clone => "clone",
            Self::Compact { .. } => "compact",
            Self::Handoff => "handoff",
            Self::CycleModel => "cycle_model",
            Self::CycleThinkingLevel => "cycle_thinking_level",
            Self::DelegateModelControls { .. } => "controller_delegate_models",
            Self::ControllerView { .. } => "controller_view",
            Self::DeleteSession { .. } => "delete_session",
            Self::ExecutionDecision { .. } => "execution_decision",
            Self::ExportHtml { .. } => "export_html",
            Self::ExportJsonl { .. } => "export_jsonl",
            Self::FollowUp { .. } => "follow_up",
            Self::Fork { .. } => "fork",
            Self::GetAdmission { .. } => "get_admission",
            Self::GetAvailableModels { .. } => "get_available_models",
            Self::GetAvailableThinkingLevels => "get_available_thinking_levels",
            Self::GetBootstrap => "get_bootstrap",
            Self::GetForkMessages => "get_fork_messages",
            Self::GetHistory { .. } => "get_history",
            Self::GetLastAssistantText => "get_last_assistant_text",
            Self::GetSessionStats => "get_session_stats",
            Self::GetSessions { .. } => "get_sessions",
            Self::ConfirmSessionSelection { .. } => "confirm_session_selection",
            Self::GetSkills => "get_skills",
            Self::GetSnapshot => "get_snapshot",
            Self::GetState => "get_state",
            Self::GetTemplates => "get_templates",
            Self::GetTree => "get_tree",
            Self::ImportJsonl { .. } => "import_jsonl",
            Self::ListAdmissions { .. } => "list_admissions",
            Self::NavigateTree { .. } => "navigate_tree",
            Self::NewSession => "new_session",
            Self::Rewind { .. } => "rewind",
            Self::RewindExact { .. } => "rewind_exact",
            Self::Observe => "observe",
            Self::Probe => "probe",
            Self::Prompt { .. } => "prompt",
            Self::ResumeAdmission { .. } => "resume_admission",
            Self::SetAccountPolicy { .. } | Self::PinCurrentAccount { .. } => "set_account_policy",
            Self::SetAuthDispatchPolicy { .. } => "set_auth_dispatch_policy",
            Self::SetAutoCompaction { .. } => "set_auto_compaction",
            Self::SetAutoRetry { .. } => "set_auto_retry",
            Self::SetEntryLabel { .. } => "set_entry_label",
            Self::SetFollowUpMode { .. } => "set_follow_up_mode",
            Self::SetHttpIdleTimeout { .. } => "set_http_idle_timeout",
            Self::SetModel { .. } => "set_model",
            Self::SetModelThinkingLevel { .. } => "set_model_thinking_level",
            Self::SetProjectTrust { .. } => "set_project_trust",
            Self::SetSessionName { .. } => "set_session_name",
            Self::SetSteeringMode { .. } => "set_steering_mode",
            Self::SetThinkingLevel { .. } => "set_thinking_level",
            Self::SetTransport { .. } => "set_transport",
            Self::Shutdown => "shutdown",
            Self::Steer { .. } => "steer",
            Self::SubmitQueued { .. } => "submit_queued",
            Self::SurfaceEvent { .. } => "surface_event",
            Self::SwitchSession { .. } => "switch_session",
        }
    }

    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn to_value(&self) -> Value {
        let kind = self.kind();
        match self {
            Self::Abort
            | Self::AbortBash
            | Self::AbortCompaction
            | Self::AbortRetry
            | Self::Retry
            | Self::ClearQueue
            | Self::Clone
            | Self::Handoff
            | Self::CycleModel
            | Self::CycleThinkingLevel
            | Self::GetAvailableThinkingLevels
            | Self::GetBootstrap
            | Self::GetForkMessages
            | Self::GetLastAssistantText
            | Self::GetSessionStats
            | Self::GetSkills
            | Self::GetSnapshot
            | Self::GetState
            | Self::GetTemplates
            | Self::GetTree
            | Self::NewSession
            | Self::Observe
            | Self::Probe
            | Self::Shutdown => json!({ "type": kind }),
            Self::GetAvailableModels { refresh } => if *refresh {
                json!({"type":kind,"refresh":true})
            } else { json!({"type":kind}) },
            Self::DelegateModelControls { session_id, session_generation } => {
                json!({"type":kind,"sessionId":session_id,"sessionGeneration":session_generation})
            },
            Self::ControllerView { shown } => json!({"type":kind,"shown":shown}),
            Self::Agent { request } => json!({"type": kind, "request": request}),
            Self::Attach { search_path, environment } => optional(
                optional(json!({"type": kind}), "searchPath", search_path.clone()), "environment", environment.clone()),
            Self::Bash {
                command,
                exclude_from_context,
            } => json!({"type": kind, "command": command,
                        "excludeFromContext": exclude_from_context}),
            Self::CancelAdmission { session_id, admission_id }
            | Self::GetAdmission { session_id, admission_id }
            | Self::ResumeAdmission { session_id, admission_id } => {
                json!({"type": kind, "sessionId": session_id, "admissionId": admission_id})
            }
            Self::ClientCommand { command } => json!({"type": kind, "command": command}),
            Self::Compact {
                custom_instructions,
            } => optional(
                json!({ "type": kind }),
                "customInstructions",
                custom_instructions.clone(),
            ),
            Self::DeleteSession { session_path } => {
                json!({"type": kind, "sessionPath": session_path})
            }
            Self::ExecutionDecision { request_id, allow } => {
                json!({"type": kind, "request_id": request_id, "allow": allow})
            }
            Self::ExportHtml { output_path } => {
                optional(json!({ "type": kind }), "outputPath", output_path.clone())
            }
            Self::ExportJsonl { output_path } => json!({"type": kind, "outputPath": output_path}),
            Self::FollowUp { message } => json!({"type": kind, "message": message}),
            Self::Fork { entry_id, share_cache } => json!({"type":kind,"entryId":entry_id,"shareCache":share_cache}),
            Self::GetHistory {
                revision,
                after,
                limit,
                offset,
            } => optional(json!({"type": kind, "revision": revision, "after": after, "limit": limit}), "offset", *offset),
            Self::ImportJsonl { input_path, cwd } => optional(
                json!({"type": kind, "inputPath": input_path}),
                "cwd",
                cwd.clone(),
            ),
            Self::ListAdmissions { session_id, after, limit } => optional(
                optional(json!({"type": kind, "sessionId": session_id}), "after", after.clone()),
                "limit",
                *limit,
            ),
            Self::NavigateTree {
                entry_id,
                summarize,
            } => optional(
                json!({"type": kind, "entryId": entry_id}),
                "summarize",
                *summarize,
            ),
            Self::Rewind { turn } => optional(json!({"type": kind}), "turn", *turn),
            Self::RewindExact { entry_id, expected, frontier } => json!({"type":kind,"entryId":entry_id,"expected":expected,"frontier":frontier}),
            Self::Prompt { message, images } | Self::Steer { message, images } => optional(
                json!({"type": kind, "message": message}),
                "images",
                (!images.is_empty()).then(|| Value::from(images.clone())),
            ),
            Self::SetAccountPolicy { policy, persist } => {
                optional(json!({"type": kind, "policy": policy}), "persist", *persist)
            }
            Self::PinCurrentAccount { persist } => {
                optional(json!({"type": kind, "pinCurrent": true}), "persist", *persist)
            }
            Self::SetAuthDispatchPolicy { policy, persist } => {
                optional(json!({"type": kind, "policy": policy}), "persist", *persist)
            }
            Self::SetAutoCompaction { enabled, persist }
            | Self::SetAutoRetry { enabled, persist } => optional(
                json!({"type": kind, "enabled": enabled}),
                "persist",
                *persist,
            ),
            Self::SetEntryLabel { entry_id, label } => {
                json!({"type": kind, "entryId": entry_id, "label": label})
            }
            Self::SetFollowUpMode { mode, persist } | Self::SetSteeringMode { mode, persist } => {
                optional(json!({"type": kind, "mode": mode}), "persist", *persist)
            }
            Self::SetHttpIdleTimeout { timeout_ms } => {
                json!({"type": kind, "timeoutMs": timeout_ms})
            }
            Self::SetModel {
                provider,
                model_id,
                persist,
            } => optional(
                json!({"type": kind, "provider": provider, "modelId": model_id}),
                "persist",
                *persist,
            ),
            Self::CompactFirstModel{provider,model_id}=>json!({"type":kind,"provider":provider,
                "modelId":model_id,"mode":"compact_first","persist":false}),
            Self::PlanReview{action,notes,document_id,expected}=>{
                let mut value=json!({"type":kind,"action":action});
                if let Some(notes)=notes {value["notes"]=json!(notes);}
                if let Some(id)=document_id {value["documentId"]=json!(id);}
                if let Some(expected)=expected {value["expected"]=expected.clone();}
                value
            },
            Self::SideQuestion{question}=>json!({"type":kind,"question":question}),
            Self::SetPrediction{enabled,persist}=>json!({"type":kind,"enabled":enabled,"persist":persist}),
            Self::SetCacheWarming{mode,until_ms}=>optional(json!({"type":kind,"mode":mode}),"untilMs",*until_ms),
            Self::LanguageServer{action,expected}=>json!({"type":kind,"action":action,"expected":expected}),
            Self::Loop{action,config,expected}=>{
                let mut value=json!({"type":kind,"action":action,"expected":expected});
                if let Some(config)=config {value["config"]=config.clone();}
                value
            },
            Self::SetModelAndThinking{provider,model_id,level}=>json!({"type":kind,"provider":provider,"modelId":model_id,"thinkingLevel":level,"persist":false}),
            Self::SetModelThinkingLevel {
                model_key,
                level,
                persist,
            } => json!({"type": kind, "modelKey": model_key, "level": level,
                        "persist": persist}),
            Self::SetProjectTrust { choice } => json!({"type": kind, "choice": choice}),
            Self::SetSessionName { name, session_path } => optional(
                json!({"type": kind, "name": name}),
                "sessionPath",
                session_path.clone(),
            ),
            Self::SetThinkingLevel { level, persist } => {
                optional(json!({"type": kind, "level": level}), "persist", *persist)
            }
            Self::SetTransport { transport } => json!({"type": kind, "transport": transport}),
            Self::SubmitQueued {
                message,
                images,
                follow_up,
                session_generation,
            } => json!({"type": kind, "message": message, "images": images,
                        "followUp": follow_up, "sessionGeneration": session_generation}),
            Self::SurfaceEvent {
                surface,
                kind: event,
                row,
                col,
                key,
                delta,
            } => optional(
                optional(
                    json!({"type": kind, "surface": surface, "kind": event.name(),
                           "row": row, "col": col}),
                    "key",
                    key.clone(),
                ),
                "delta",
                *delta,
            ),
            Self::SwitchSession {
                session_path,
                cwd_override,
            } => optional(
                json!({"type": kind, "sessionPath": session_path}),
                "cwdOverride",
                cwd_override.clone(),
            ),
            Self::GetSessions { after, limit } => optional(
                optional(json!({"type": kind}), "after", after.clone()),
                "limit",
                *limit,
            ),
            Self::ConfirmSessionSelection { session_id } => json!({"type":kind,"sessionId":session_id}),
        }
    }

    pub fn raw_line(&self) -> Result<String, String> {
        crate::serialize_json_line(&self.to_value()).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListEntry {
    pub id: String,
    pub name: Option<String>,
    pub cwd: String,
    pub updated_at: Option<String>,
    pub current: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListData {
    pub sessions: Vec<SessionListEntry>,
    pub next_after: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionReconnect {
    pub socket_path: String,
    pub session_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTransitionData {
    pub cancelled: bool,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub reconnect: Option<SessionReconnect>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionArchiveData {
    pub path: String,
    pub archive: bool,
    pub all_branches: bool,
}

impl From<Value> for Signal {
    fn from(value: Value) -> Self {
        Self::from_value(value)
    }
}

impl From<&Value> for Signal {
    fn from(value: &Value) -> Self {
        Self::from_value(value.clone())
    }
}

