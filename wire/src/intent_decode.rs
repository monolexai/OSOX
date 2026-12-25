use crate::ui::{Intent, SurfaceEventKind};
use serde_json::{Map, Value};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IntentParseError {
    Missing {
        kind: &'static str,
        field: &'static str,
    },
    Invalid {
        kind: &'static str,
        field: &'static str,
        expected: &'static str,
    },
}

impl fmt::Display for IntentParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { kind, field } => {
                write!(formatter, "{kind}: missing required field {field}")
            }
            Self::Invalid {
                kind,
                field,
                expected,
            } => write!(
                formatter,
                "{kind}: invalid field {field}; expected {expected}"
            ),
        }
    }
}

impl std::error::Error for IntentParseError {}

type Object = Map<String, Value>;
type Parsed<T> = Result<T, IntentParseError>;

fn required<'a>(kind: &'static str, object: &'a Object, field: &'static str) -> Parsed<&'a Value> {
    object
        .get(field)
        .ok_or(IntentParseError::Missing { kind, field })
}

fn invalid(kind: &'static str, field: &'static str, expected: &'static str) -> IntentParseError {
    IntentParseError::Invalid {
        kind,
        field,
        expected,
    }
}

fn string(kind: &'static str, object: &Object, field: &'static str) -> Parsed<String> {
    required(kind, object, field)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid(kind, field, "string"))
}

fn boolean(kind: &'static str, object: &Object, field: &'static str) -> Parsed<bool> {
    required(kind, object, field)?
        .as_bool()
        .ok_or_else(|| invalid(kind, field, "boolean"))
}

fn signed(kind: &'static str, object: &Object, field: &'static str) -> Parsed<i64> {
    required(kind, object, field)?
        .as_i64()
        .ok_or_else(|| invalid(kind, field, "signed 64-bit integer"))
}

fn unsigned(kind: &'static str, object: &Object, field: &'static str) -> Parsed<u64> {
    required(kind, object, field)?
        .as_u64()
        .ok_or_else(|| invalid(kind, field, "unsigned 64-bit integer"))
}

fn index(kind: &'static str, object: &Object, field: &'static str) -> Parsed<usize> {
    usize::try_from(unsigned(kind, object, field)?)
        .map_err(|_| invalid(kind, field, "platform-sized unsigned integer"))
}

fn array(kind: &'static str, object: &Object, field: &'static str) -> Parsed<Vec<Value>> {
    required(kind, object, field)?
        .as_array()
        .cloned()
        .ok_or_else(|| invalid(kind, field, "array"))
}

fn optional_string(
    kind: &'static str,
    object: &Object,
    field: &'static str,
) -> Parsed<Option<String>> {
    object
        .get(field)
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid(kind, field, "string"))
        })
        .transpose()
}

fn optional_boolean(
    kind: &'static str,
    object: &Object,
    field: &'static str,
) -> Parsed<Option<bool>> {
    object
        .get(field)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| invalid(kind, field, "boolean"))
        })
        .transpose()
}

fn optional_index(
    kind: &'static str,
    object: &Object,
    field: &'static str,
) -> Parsed<Option<usize>> {
    object
        .get(field)
        .map(|_| index(kind, object, field))
        .transpose()
}

fn nullable_string(
    kind: &'static str,
    object: &Object,
    field: &'static str,
) -> Parsed<Option<String>> {
    let value = required(kind, object, field)?;
    if value.is_null() {
        Ok(None)
    } else {
        value
            .as_str()
            .map(str::to_owned)
            .map(Some)
            .ok_or_else(|| invalid(kind, field, "string or null"))
    }
}

fn nullable_unsigned(
    kind: &'static str,
    object: &Object,
    field: &'static str,
) -> Parsed<Option<u64>> {
    let value = required(kind, object, field)?;
    if value.is_null() {
        Ok(None)
    } else {
        value
            .as_u64()
            .map(Some)
            .ok_or_else(|| invalid(kind, field, "unsigned 64-bit integer or null"))
    }
}

fn optional_images(kind: &'static str, object: &Object) -> Parsed<Vec<Value>> {
    object
        .get("images")
        .map(|_| array(kind, object, "images"))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn optional_delta(kind: &'static str, object: &Object) -> Parsed<Option<i8>> {
    object
        .get("delta")
        .map(|_| {
            i8::try_from(signed(kind, object, "delta")?)
                .map_err(|_| invalid(kind, "delta", "signed 8-bit integer"))
        })
        .transpose()
}

impl Intent {
    #[allow(clippy::too_many_lines)]
    pub fn parse(value: &Value) -> Result<Option<Self>, IntentParseError> {
        let Some(object) = value.as_object() else {
            return Ok(None);
        };
        let Some(kind) = object.get("type").and_then(Value::as_str) else {
            return Ok(None);
        };

        let intent = match kind {
            "abort" => Self::Abort,
            "abort_bash" => Self::AbortBash,
            "abort_compaction" => Self::AbortCompaction,
            "abort_retry" => Self::AbortRetry,
            "retry" => Self::Retry,
            "controller_delegate_models" => {
                let session_id = string("controller_delegate_models", object, "sessionId")?;
                Self::DelegateModelControls { session_id,
                    session_generation: unsigned("controller_delegate_models", object, "sessionGeneration")? }
            },
            "controller_view" => Self::ControllerView { shown: boolean("controller_view", object, "shown")? },
            "btw" => Self::SideQuestion {question:string("btw",object,"question")?},
            "set_prediction"=>Self::SetPrediction{enabled:boolean("set_prediction",object,"enabled")?,persist:optional_boolean("set_prediction",object,"persist")?.unwrap_or(false)},
            "set_cache_warming"=>Self::SetCacheWarming{mode:string("set_cache_warming",object,"mode")?,
                until_ms:object.get("untilMs").and_then(Value::as_u64)},
            "rewind_exact"=>{
                let entry_id=string("rewind_exact",object,"entryId")?;
                let expected=required("rewind_exact",object,"expected")?;
                let frontier=required("rewind_exact",object,"frontier")?;
                Self::RewindExact {entry_id,expected:expected.clone(),frontier:frontier.clone()}
            },
            "language_server"=>{
                let action:crate::language_server::Action=serde_json::from_value(required("language_server",object,"action")?.clone())
                    .map_err(|_|invalid("language_server","action","a closed language-server action"))?;
                let expected=required("language_server",object,"expected")?;
                Self::LanguageServer{action,expected:expected.clone()}
            },
            "loop"=>{
                let action=string("loop",object,"action")?;
                let expected=required("loop",object,"expected")?;
                let config=object.get("config").map(|config|if config.is_object(){Ok(config.clone())}else{Err(invalid("loop","config","a bounded configuration object"))}).transpose()?;
                Self::Loop{action,config,expected:expected.clone()}
            },
            "plan" => Self::PlanReview {
                action: serde_json::from_value(required("plan",object,"action")?.clone())
                    .map_err(|_|invalid("plan","action","status, enter, refine, approve or cancel"))?,
                notes: optional_string("plan",object,"notes")?,
                document_id: optional_string("plan",object,"documentId")?,
                expected: object.get("expected").map(|value| if value.is_object() {Ok(value.clone())}
                    else {Err(invalid("plan","expected","an exact runtime/session object"))}).transpose()?,
            },
            "agent" => Self::Agent {
                request: required("agent", object, "request")?.clone(),
            },
            "attach" => Self::Attach {
                search_path: optional_string("attach", object, "searchPath")?,
                environment: object.get("environment").cloned(),
            },
            "bash" => Self::Bash {
                command: string("bash", object, "command")?,
                exclude_from_context: boolean("bash", object, "excludeFromContext")?,
            },
            "cancel_admission" => Self::CancelAdmission {
                session_id: string("cancel_admission", object, "sessionId")?,
                admission_id: string("cancel_admission", object, "admissionId")?,
            },
            "clear_queue" => Self::ClearQueue,
            "client_command" => Self::ClientCommand {
                command: string("client_command", object, "command")?,
            },
            "clone" => Self::Clone,
            "compact" => Self::Compact {
                custom_instructions: optional_string("compact", object, "customInstructions")?,
            },
            "handoff" => Self::Handoff,
            "cycle_model" => Self::CycleModel,
            "cycle_thinking_level" => Self::CycleThinkingLevel,
            "delete_session" => Self::DeleteSession {
                session_path: string("delete_session", object, "sessionPath")?,
            },
            "execution_decision" => Self::ExecutionDecision {
                request_id: string("execution_decision", object, "request_id")?,
                allow: boolean("execution_decision", object, "allow")?,
            },
            "export_html" => Self::ExportHtml {
                output_path: optional_string("export_html", object, "outputPath")?,
            },
            "export_jsonl" => Self::ExportJsonl {
                output_path: string("export_jsonl", object, "outputPath")?,
            },
            "follow_up" => Self::FollowUp {
                message: string("follow_up", object, "message")?,
            },
            "fork" => Self::Fork {
                entry_id: string("fork", object, "entryId")?,
                share_cache: optional_boolean("fork", object, "shareCache")?.unwrap_or(true),
            },
            "get_admission" => Self::GetAdmission {
                session_id: string("get_admission", object, "sessionId")?,
                admission_id: string("get_admission", object, "admissionId")?,
            },
            "get_available_models" => Self::GetAvailableModels {
                refresh: optional_boolean("get_available_models", object, "refresh")?.unwrap_or(false),
            },
            "get_available_thinking_levels" => Self::GetAvailableThinkingLevels,
            "get_bootstrap" => Self::GetBootstrap,
            "get_fork_messages" => Self::GetForkMessages,
            "get_history" => Self::GetHistory {
                revision: signed("get_history", object, "revision")?,
                after: signed("get_history", object, "after")?,
                limit: unsigned("get_history", object, "limit")?,
                offset: object.get("offset").and_then(Value::as_u64),
            },
            "get_last_assistant_text" => Self::GetLastAssistantText,
            "get_session_stats" => Self::GetSessionStats,
            "confirm_session_selection" => Self::ConfirmSessionSelection {
                session_id: string("confirm_session_selection", object, "sessionId")?,
            },
            "get_sessions" => Self::GetSessions {
                after: optional_string("get_sessions", object, "after")?,
                limit: optional_index("get_sessions", object, "limit")?
                    .map(|limit| u32::try_from(limit).ok()
                        .ok_or_else(|| invalid("get_sessions", "limit", "integer from 1 to 100")))
                    .transpose()?,
            },
            "get_skills" => Self::GetSkills,
            "get_snapshot" => Self::GetSnapshot,
            "get_state" => Self::GetState,
            "get_templates" => Self::GetTemplates,
            "get_tree" => Self::GetTree,
            "import_jsonl" => Self::ImportJsonl {
                input_path: string("import_jsonl", object, "inputPath")?,
                cwd: optional_string("import_jsonl", object, "cwd")?,
            },
            "list_admissions" => Self::ListAdmissions {
                session_id: string("list_admissions", object, "sessionId")?,
                after: optional_string("list_admissions", object, "after")?,
                limit: optional_index("list_admissions", object, "limit")?,
            },
            "navigate_tree" => Self::NavigateTree {
                entry_id: string("navigate_tree", object, "entryId")?,
                summarize: optional_boolean("navigate_tree", object, "summarize")?,
            },
            "new_session" => Self::NewSession,
            "observe" => Self::Observe,
            "probe" => Self::Probe,
            "prompt" => Self::Prompt {
                message: string("prompt", object, "message")?,
                images: optional_images("prompt", object)?,
            },
            "rewind" => Self::Rewind {
                turn: optional_index("rewind", object, "turn")?,
            },
            "resume_admission" => Self::ResumeAdmission {
                session_id: string("resume_admission", object, "sessionId")?,
                admission_id: string("resume_admission", object, "admissionId")?,
            },
            "set_account_policy" => {
                let persist = optional_boolean("set_account_policy", object, "persist")?;
                if object.contains_key("pinCurrent") {
                    if !boolean("set_account_policy", object, "pinCurrent")?
                        || object.contains_key("policy")
                    {
                        return Err(invalid("set_account_policy", "pinCurrent", "true without policy"));
                    }
                    Self::PinCurrentAccount { persist }
                } else {
                    let policy = required("set_account_policy", object, "policy")?;
                    if !policy.is_object() {
                        return Err(invalid("set_account_policy", "policy", "object"));
                    }
                    Self::SetAccountPolicy { policy: policy.clone(), persist }
                }
            }
            "set_auth_dispatch_policy" => Self::SetAuthDispatchPolicy {
                policy: string("set_auth_dispatch_policy", object, "policy")?,
                persist: optional_boolean("set_auth_dispatch_policy", object, "persist")?,
            },
            "set_auto_compaction" => Self::SetAutoCompaction {
                enabled: boolean("set_auto_compaction", object, "enabled")?,
                persist: optional_boolean("set_auto_compaction", object, "persist")?,
            },
            "set_auto_retry" => Self::SetAutoRetry {
                enabled: boolean("set_auto_retry", object, "enabled")?,
                persist: optional_boolean("set_auto_retry", object, "persist")?,
            },
            "set_entry_label" => Self::SetEntryLabel {
                entry_id: string("set_entry_label", object, "entryId")?,
                label: string("set_entry_label", object, "label")?,
            },
            "set_follow_up_mode" => Self::SetFollowUpMode {
                mode: string("set_follow_up_mode", object, "mode")?,
                persist: optional_boolean("set_follow_up_mode", object, "persist")?,
            },
            "set_http_idle_timeout" => Self::SetHttpIdleTimeout {
                timeout_ms: nullable_unsigned("set_http_idle_timeout", object, "timeoutMs")?,
            },
            "set_model" if object.get("mode").and_then(Value::as_str)==Some("compact_first") => {
                Self::CompactFirstModel {
                provider:string("set_model",object,"provider")?,
                model_id:string("set_model",object,"modelId")?,
                }
            },
            "set_model" if object.contains_key("thinkingLevel")=>{
                Self::SetModelAndThinking{provider:string("set_model",object,"provider")?,model_id:string("set_model",object,"modelId")?,
                    level:string("set_model",object,"thinkingLevel")?}
            },
            "set_model" => Self::SetModel {
                provider: string("set_model", object, "provider")?,
                model_id: string("set_model", object, "modelId")?,
                persist: optional_boolean("set_model", object, "persist")?,
            },
            "set_model_thinking_level" => Self::SetModelThinkingLevel {
                model_key: string("set_model_thinking_level", object, "modelKey")?,
                level: nullable_string("set_model_thinking_level", object, "level")?,
                persist: boolean("set_model_thinking_level", object, "persist")?,
            },
            "set_project_trust" => Self::SetProjectTrust {
                choice: string("set_project_trust", object, "choice")?,
            },
            "set_session_name" => Self::SetSessionName {
                name: string("set_session_name", object, "name")?,
                session_path: optional_string("set_session_name", object, "sessionPath")?,
            },
            "set_steering_mode" => Self::SetSteeringMode {
                mode: string("set_steering_mode", object, "mode")?,
                persist: optional_boolean("set_steering_mode", object, "persist")?,
            },
            "set_thinking_level" => Self::SetThinkingLevel {
                level: string("set_thinking_level", object, "level")?,
                persist: optional_boolean("set_thinking_level", object, "persist")?,
            },
            "set_transport" => Self::SetTransport {
                transport: string("set_transport", object, "transport")?,
            },
            "shutdown" => Self::Shutdown,
            "steer" => Self::Steer {
                message: string("steer", object, "message")?,
                images: optional_images("steer", object)?,
            },
            "submit_queued" => Self::SubmitQueued {
                message: string("submit_queued", object, "message")?,
                images: array("submit_queued", object, "images")?,
                follow_up: boolean("submit_queued", object, "followUp")?,
                session_generation: unsigned("submit_queued", object, "sessionGeneration")?,
            },
            "surface_event" => {
                let event_kind = match string("surface_event", object, "kind")?.as_str() {
                    "click" => SurfaceEventKind::Click,
                    "key" => SurfaceEventKind::Key,
                    "scroll" => SurfaceEventKind::Scroll,
                    _ => return Err(invalid("surface_event", "kind", "click, key, or scroll")),
                };
                Self::SurfaceEvent {
                    surface: string("surface_event", object, "surface")?,
                    kind: event_kind,
                    row: index("surface_event", object, "row")?,
                    col: index("surface_event", object, "col")?,
                    key: optional_string("surface_event", object, "key")?,
                    delta: optional_delta("surface_event", object)?,
                }
            }
            "switch_session" => Self::SwitchSession {
                session_path: string("switch_session", object, "sessionPath")?,
                cwd_override: optional_string("switch_session", object, "cwdOverride")?,
            },
            _ => return Ok(None),
        };
        Ok(Some(intent))
    }
}

