#![forbid(unsafe_code)]
pub mod agent;
pub mod agent_address;
pub mod ai;
pub mod assistant_event;
pub mod auth;
pub mod paths;
pub mod request;
pub mod rpc;
pub mod session;
pub mod session_event;
pub mod session_name;

pub use ox_wire::{aborted, jsonl, management, prompt, role_child, ui};

pub use agent::{
    AgentEvent, AgentMessage, AgentStateSnapshot, AgentToolResult, BashExecutionMessage,
    BranchSummaryMessage, CompactionSummaryMessage, CustomMessage, QueueMode, ToolExecutionMode,
};
pub use ai::{
    Api, AssistantContent, AssistantMessage, AssistantRole, Context, DeferredHandle, InputContent,
    Message, Model, ModelCost, ModelCostRates, ModelCostTier, ModelInput, ModelThinkingLevel,
    ProviderEnv, ProviderHeaders, ProviderId, StopReason, TextPhase, TextSignatureV1,
    ThinkingLevel, Tool, ToolCall, ToolCallKind, ToolResultMessage, ToolResultRole, Usage,
    UsageCost, UserContent, UserMessage, UserRole,
};
pub use assistant_event::{
    AssistantMessageEvent, AssistantStreamState, ErrorStopReason, SuccessStopReason,
};
pub use auth::{
    AuthEvent, AuthEventRecord, AuthInfoLink, AuthPrompt, AuthPromptRecord, AuthResponse,
    AuthResponseType, AuthResult, AuthSelectOption, AuthType, Credential, CredentialInfo,
    ModelAuth,
};
pub use jsonl::{serialize_json_line, JsonlDecoder, JsonlError};
pub use request::{
    CacheRetention, DeferredRequest, DeferredWindow, ProviderResponse, SimpleStreamOptions,
    StreamOptions, ThinkingBudgets, ToolChoice, Transport,
};
pub use rpc::{
    RpcBootstrap, RpcBootstrapRecord, RpcBootstrapType, RpcClientHello, RpcCommand,
    RpcEnvelopeType, RpcEventEnvelope, RpcExtensionUiRequest, RpcExtensionUiResponse,
    RpcHelloErrorType, RpcHelloType, RpcProtocolError, RpcProtocolErrorCode, RpcRequestEnvelope,
    RpcResponse, RpcResponseEnvelope, RpcResponseType, RpcServerHello, RpcServerHelloError,
    RpcSessionState, RpcSlashCommand, RpcUiMethod, RpcUiRequestType, RpcUiResponseType,
    SlashCommandSource, StreamingBehavior, RPC_PROTOCOL_VERSION,
};
pub use session::{
    build_session_tree, SessionContext, SessionEntry, SessionHeader, SessionHeaderKind,
    SessionModelRef, SessionTreeNode, CURRENT_SESSION_VERSION,
};
pub use session_event::{AgentSessionEvent, CompactionReason, SummarizationSource};
pub mod canonical;

