use crate::agent::QueueMode;
use crate::ai::{InputContent, Model, ModelThinkingLevel};
use crate::auth::{AuthResponse, AuthType};
use crate::session::SessionEntry;
use crate::session_event::AgentSessionEvent;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const RPC_PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcHelloType {
    #[serde(rename = "hello")]
    Hello,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct RpcClientHello {
    #[serde(rename = "type")]
    pub kind: RpcHelloType,
    pub version: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcServerHello {
    #[serde(rename = "type")]
    pub kind: RpcHelloType,
    pub version: u32,
    pub connection_id: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RpcProtocolErrorCode {
    Version,
    Busy,
    SessionLocked,
    NotFound,
    InvalidRequest,
    NotImplemented,
    InternalError,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RpcProtocolError {
    pub code: RpcProtocolErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcHelloErrorType {
    #[serde(rename = "hello_error")]
    HelloError,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RpcServerHelloError {
    #[serde(rename = "type")]
    pub kind: RpcHelloErrorType,
    pub error: RpcProtocolError,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcBootstrap {
    pub revision: u64,
    pub session_generation: u64,
    pub state: RpcSessionState,
    pub entries: Vec<SessionEntry>,
    pub context_entries: Vec<SessionEntry>,
    pub leaf_id: Option<String>,
    pub cwd: String,
    pub steering: Vec<String>,
    pub follow_up: Vec<String>,
    pub available_models: Vec<Model>,
    pub available_thinking_levels: Vec<ModelThinkingLevel>,
    pub commands: Vec<RpcSlashCommand>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcBootstrapType {
    #[serde(rename = "bootstrap")]
    Bootstrap,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RpcBootstrapRecord {
    #[serde(rename = "type")]
    pub kind: RpcBootstrapType,
    pub bootstrap: RpcBootstrap,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RpcEnvelopeType {
    Request,
    Response,
    Event,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcRequestEnvelope {
    #[serde(rename = "type")]
    pub kind: RpcEnvelopeType,
    pub id: String,
    pub session_generation: u64,
    pub request: RpcCommand,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcResponseEnvelope {
    #[serde(rename = "type")]
    pub kind: RpcEnvelopeType,
    pub id: String,
    pub session_generation: u64,
    pub revision: u64,
    pub ok: bool,
    pub response: Option<RpcResponse>,
    pub error: Option<RpcProtocolError>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcEventEnvelope {
    #[serde(rename = "type")]
    pub kind: RpcEnvelopeType,
    pub connection_id: String,
    pub session_generation: u64,
    pub revision: u64,
    pub event: AgentSessionEvent,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum StreamingBehavior {
    #[serde(rename = "steer")]
    Steer,
    #[serde(rename = "followUp")]
    FollowUp,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RpcCommand {
    Prompt {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        images: Option<Vec<InputContent>>,
        #[serde(rename = "streamingBehavior", skip_serializing_if = "Option::is_none")]
        streaming_behavior: Option<StreamingBehavior>,
    },
    Steer {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        images: Option<Vec<InputContent>>,
    },
    FollowUp {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        images: Option<Vec<InputContent>>,
    },
    Abort {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    ClearQueue {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    NewSession {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "parentSession", skip_serializing_if = "Option::is_none")]
        parent_session: Option<String>,
    },
    GetState {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    SetModel {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        provider: String,
        #[serde(rename = "modelId")]
        model_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        persist: Option<bool>,
    },
    CycleModel {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetAvailableModels {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        refresh: Option<bool>,
    },
    SetThinkingLevel {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        level: ModelThinkingLevel,
        #[serde(skip_serializing_if = "Option::is_none")]
        persist: Option<bool>,
    },
    CycleThinkingLevel {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetAvailableThinkingLevels {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    SetSteeringMode {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        mode: QueueMode,
    },
    SetFollowUpMode {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        mode: QueueMode,
    },
    Compact {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "customInstructions", skip_serializing_if = "Option::is_none")]
        custom_instructions: Option<String>,
    },
    SetAutoCompaction {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        enabled: bool,
    },
    SetAutoRetry {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        enabled: bool,
    },
    AbortRetry {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Bash {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        command: String,
        #[serde(rename = "excludeFromContext", skip_serializing_if = "Option::is_none")]
        exclude_from_context: Option<bool>,
    },
    AbortBash {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetSessionStats {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetBootstrap {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    ExportHtml {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "outputPath", skip_serializing_if = "Option::is_none")]
        output_path: Option<String>,
    },
    SwitchSession {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "sessionPath")]
        session_path: String,
        #[serde(rename = "cwdOverride", skip_serializing_if = "Option::is_none")]
        cwd_override: Option<String>,
    },
    Fork {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "entryId")]
        entry_id: String,
    },
    Clone {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetForkMessages {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetEntries {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        since: Option<String>,
    },
    GetTree {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetLastAssistantText {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    SetSessionName {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        name: String,
        #[serde(default, rename = "sessionPath", skip_serializing_if = "Option::is_none")]
        session_path: Option<String>,
    },
    DeleteSession {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(rename = "sessionPath")]
        session_path: String,
    },
    GetMessages {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    GetCommands {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    AbortCompaction {
        id: Option<String>,
    },
    AbortBranchSummary {
        id: Option<String>,
    },
    NavigateTree {
        id: Option<String>,
        #[serde(rename = "entryId")]
        entry_id: String,
        summarize: Option<bool>,
        #[serde(rename = "customInstructions")]
        custom_instructions: Option<String>,
        label: Option<String>,
    },
    SetEntryLabel {
        id: Option<String>,
        #[serde(rename = "entryId")]
        entry_id: String,
        label: Option<String>,
    },
    Rewind {
        id: Option<String>,
        turn: Option<usize>,
    },
    Reload {
        id: Option<String>,
    },
    ExportJsonl {
        id: Option<String>,
        #[serde(rename = "outputPath")]
        output_path: Option<String>,
    },
    ImportJsonl {
        id: Option<String>,
        #[serde(rename = "inputPath")]
        input_path: String,
        cwd: Option<String>,
    },
    SetScopedModels {
        id: Option<String>,
        models: Vec<String>,
    },
    Login {
        id: Option<String>,
        provider: String,
        method: AuthType,
    },
    Logout {
        id: Option<String>,
        provider: String,
    },
    RefreshAuth {
        id: Option<String>,
        provider: Option<String>,
    },
    AuthResponse {
        id: Option<String>,
        response: AuthResponse,
    },
    GetTrust {
        id: Option<String>,
        cwd: String,
    },
    SetTrust {
        id: Option<String>,
        cwd: String,
        trusted: bool,
    },
}

impl RpcCommand {
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Prompt { id, .. }
            | Self::Steer { id, .. }
            | Self::FollowUp { id, .. }
            | Self::Abort { id }
            | Self::ClearQueue { id }
            | Self::NewSession { id, .. }
            | Self::GetState { id }
            | Self::SetModel { id, .. }
            | Self::CycleModel { id }
            | Self::GetAvailableModels { id, .. }
            | Self::SetThinkingLevel { id, .. }
            | Self::CycleThinkingLevel { id }
            | Self::GetAvailableThinkingLevels { id }
            | Self::SetSteeringMode { id, .. }
            | Self::SetFollowUpMode { id, .. }
            | Self::Compact { id, .. }
            | Self::SetAutoCompaction { id, .. }
            | Self::SetAutoRetry { id, .. }
            | Self::AbortRetry { id }
            | Self::Bash { id, .. }
            | Self::AbortBash { id }
            | Self::GetSessionStats { id }
            | Self::GetBootstrap { id }
            | Self::ExportHtml { id, .. }
            | Self::SwitchSession { id, .. }
            | Self::Fork { id, .. }
            | Self::Clone { id }
            | Self::GetForkMessages { id }
            | Self::GetEntries { id, .. }
            | Self::GetTree { id }
            | Self::GetLastAssistantText { id }
            | Self::SetSessionName { id, .. }
            | Self::DeleteSession { id, .. }
            | Self::GetMessages { id }
            | Self::GetCommands { id }
            | Self::AbortCompaction { id }
            | Self::AbortBranchSummary { id }
            | Self::NavigateTree { id, .. }
            | Self::SetEntryLabel { id, .. }
            | Self::Rewind { id, .. }
            | Self::Reload { id }
            | Self::ExportJsonl { id, .. }
            | Self::ImportJsonl { id, .. }
            | Self::SetScopedModels { id, .. }
            | Self::Login { id, .. }
            | Self::Logout { id, .. }
            | Self::RefreshAuth { id, .. }
            | Self::AuthResponse { id, .. }
            | Self::GetTrust { id, .. }
            | Self::SetTrust { id, .. } => id.as_deref(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcSessionState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,
    pub thinking_level: ModelThinkingLevel,
    pub is_streaming: bool,
    pub is_compacting: bool,
    pub steering_mode: QueueMode,
    pub follow_up_mode: QueueMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_file: Option<String>,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    pub auto_compaction_enabled: bool,
    pub message_count: u64,
    pub pending_message_count: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum SlashCommandSource {
    #[serde(rename = "extension")]
    Extension,
    #[serde(rename = "prompt")]
    Prompt,
    #[serde(rename = "skill")]
    Skill,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcSlashCommand {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub source: SlashCommandSource,
    pub source_info: Value,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcResponseType {
    #[serde(rename = "response")]
    Response,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RpcResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub kind: RpcResponseType,
    pub command: String,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcUiRequestType {
    #[serde(rename = "extension_ui_request")]
    ExtensionUiRequest,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcUiMethod {
    #[serde(rename = "select")]
    Select,
    #[serde(rename = "confirm")]
    Confirm,
    #[serde(rename = "input")]
    Input,
    #[serde(rename = "editor")]
    Editor,
    #[serde(rename = "notify")]
    Notify,
    #[serde(rename = "setStatus")]
    SetStatus,
    #[serde(rename = "setWidget")]
    SetWidget,
    #[serde(rename = "setTitle")]
    SetTitle,
    #[serde(rename = "set_editor_text")]
    SetEditorText,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcExtensionUiRequest {
    #[serde(rename = "type")]
    pub kind: RpcUiRequestType,
    pub id: String,
    pub method: RpcUiMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_lines: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_placement: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum RpcUiResponseType {
    #[serde(rename = "extension_ui_response")]
    ExtensionUiResponse,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RpcExtensionUiResponse {
    #[serde(rename = "type")]
    pub kind: RpcUiResponseType,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}
