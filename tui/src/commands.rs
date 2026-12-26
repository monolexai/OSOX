use crate::paint::Transcript;
use crate::rpc::RuntimeClient;
use crate::rpc_events::{request, wait_response};
use crate::session_commands::set_or_show_name;
use crate::term::{frame_line, DeviceInfo, Viewport};
use ox_protocol::ui::{Intent, SessionStatsData, TreeData};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition {
    pub target: ox_protocol::ui::SessionReconnect,
    pub status: Option<String>,
    pub record: Option<String>,
    pub editor: Option<String>,
    pub compact: bool,
}

impl Transition {
    #[must_use]
    pub fn to(target: ox_protocol::ui::SessionReconnect) -> Self {
        Self { target, status: None, record: None, editor: None, compact: false }
    }

    #[must_use]
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    #[must_use]
    pub fn status(mut self, text: impl Into<String>) -> Self {
        self.status = Some(text.into());
        self
    }

    #[must_use]
    pub fn record(mut self, text: impl Into<String>) -> Self {
        self.record = Some(text.into());
        self
    }

    #[must_use]
    pub fn editor(mut self, text: impl Into<String>) -> Self {
        self.editor = Some(text.into());
        self
    }
}

pub enum Action {
    EditorialMenu { title: String, items: Vec<crate::selector::Item> },
    ReadEditorial { title: String, markdown: String },
    Prompt(String),
    Login(Option<String>),
    PickLogin(String),
    Logout(Option<String>),
    PickLogout(String),
    Quit,
    Done,
    KeepDraft,
    PickThinking,
    PickModel(String),
    PickTree,
    PickResume,
    Reconnect(Transition),
    PickFork { share_cache: bool },
    PickTrust,
    PickSettings,
    PickDetail,
    PickScoped,
    PickImport(String),
    PickHelp,
    ToggleRoots,
    Management,
    RoleChild(Option<String>),
    ToggleWatch,
    NewRoot,
    Menu,
    Sidebar {
        verb: String,
        text: String,
    },
}

pub fn cycle_model(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    reverse: bool,
) -> Result<(), String> {
    let before = (transcript.model_provider.clone(), transcript.model.clone());
    let enabled = crate::settings::enabled_models();
    let models: Vec<_> = transcript
        .models
        .iter()
        .filter(|(provider, id)| {
            enabled
                .as_ref()
                .is_none_or(|list| list.contains(&format!("{provider}/{id}")))
        })
        .cloned()
        .collect();
    if let Some((provider, model_id)) = next_model(&models, &transcript.current_model(), reverse) {
        request(
            client,
            transcript,
            Intent::SetModel {
                provider,
                model_id,
                persist: None,
            },
        )?;
    } else {
        request(client, transcript, Intent::CycleModel)?;
    }
    if (transcript.model_provider.clone(), transcript.model.clone()) == before {
        let msg = if transcript.models.len() <= 1 {
            "Only one model available"
        } else {
            "Only one model in scope"
        };
        transcript.show_status(msg);
    } else {
        transcript.show_status(&switched_to_status(&transcript.model, &transcript.thinking));
    }
    refresh_levels(client, transcript)
}

fn switched_to_status(model: &str, thinking: &str) -> String {
    let model = crate::paint::short_model(model);
    if thinking.is_empty() || thinking == "off" {
        format!("Switched to {model}")
    } else {
        format!("Switched to {model} (thinking: {thinking})")
    }
}

pub fn cycle_thinking(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<(), String> {
    request(client, transcript, Intent::CycleThinkingLevel)?;
    if transcript.thinking.is_empty() {
        transcript.show_status("Current model does not support thinking");
    } else {
        transcript.show_status(&format!("Thinking level: {}", transcript.thinking));
    }
    Ok(())
}

pub fn paint_dequeue_status(transcript: &mut Transcript, restored: usize) {
    if restored == 0 {
        transcript.show_status("No queued messages to restore");
    } else {
        let plural = if restored > 1 { "s" } else { "" };
        transcript.show_status(&format!(
            "Restored {restored} queued message{plural} to editor"
        ));
    }
}

pub fn flush_compaction_queue(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    _will_retry: bool,
) -> Result<(), String> {
    let queued = transcript.take_compaction_queue();
    if queued.is_empty() {
        return Ok(());
    }
    let mut queued = queued.into_iter();
    while let Some(item) = queued.next() {
        match client.send(Intent::SubmitQueued {
            message: item.text.clone(),
            images: item.images.clone(),
            follow_up: item.follow_up,
            session_generation: transcript.session_generation,
        }) {
            Ok(id) => transcript.track_submitted_draft(id, item),
            Err(error) => {
                transcript.retain_rejected_drafts(std::iter::once(item).chain(queued));
                return Err(error);
            }
        }
    }
    Ok(())
}

pub fn take_queue_drafts(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<Vec<crate::paint::CompactionQueued>, String> {
    let id = client.send(Intent::ClearQueue)?;
    let response = wait_response(client, transcript, &id)?;
    if response
        .pointer("/data/sessionGeneration")
        .and_then(Value::as_u64)
        .is_some_and(|generation| generation < transcript.session_generation)
    {
        return Ok(Vec::new());
    }
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        return Err(response["error"]
            .as_str()
            .unwrap_or("could not restore queued input")
            .into());
    }
    transcript.apply_response(&response);
    let data = response.get("data");
    let mut drafts = Vec::new();
    for (key, image_key, follow_up) in [
        ("steering", "steeringImages", false),
        ("followUp", "followUpImages", true),
    ] {
        if let Some(rows) = data.and_then(|value| value[key].as_array()) {
            for (index, row) in rows.iter().enumerate() {
                let images = data
                    .and_then(|value| value[image_key][index].as_array())
                    .cloned()
                    .unwrap_or_default();
                drafts.push(crate::paint::CompactionQueued {
                    text: row.as_str().unwrap_or_default().into(),
                    images,
                    follow_up,
                });
            }
        }
    }
    drafts.extend(transcript.take_compaction_queue());
    drafts.extend(transcript.take_rejected_drafts());
    transcript.queue_clear();
    Ok(drafts)
}

pub fn toggle_hide_thinking(transcript: &mut Transcript) -> Result<(), String> {
    let next = if transcript.hide_thinking {
        "false"
    } else {
        "true"
    };
    apply_setting(transcript, "hide-thinking", next)?;
    let state = if transcript.hide_thinking {
        "hidden"
    } else {
        "visible"
    };
    transcript.show_status(&format!("Thinking blocks: {state}"));
    Ok(())
}

#[must_use]
pub fn parse_bang(text: &str) -> Option<(bool, String)> {
    let rest = text.strip_prefix('!')?;
    let excluded = rest.starts_with('!');
    let command = rest.strip_prefix('!').unwrap_or(rest).trim();
    if command.is_empty() {
        None
    } else {
        Some((excluded, command.to_string()))
    }
}

#[must_use]
pub fn bash_rpc(command: &str, excluded: bool) -> Intent {
    Intent::Bash {
        command: command.to_owned(),
        exclude_from_context: excluded,
    }
}

#[must_use]
pub fn user_turn_rpc(streaming: bool, text: &str, images: Vec<Value>) -> Intent {
    let message = text.to_owned();
    if streaming {
        Intent::Steer { message, images }
    } else {
        Intent::Prompt { message, images }
    }
}

pub fn follow_up_rpc(streaming: bool, text: &str) -> Option<Intent> {
    let text = text.trim();
    if streaming && !text.is_empty() {
        Some(Intent::FollowUp {
            message: text.to_owned(),
        })
    } else {
        None
    }
}

#[must_use]
pub fn next_model(
    models: &[(String, String)],
    current: &str,
    reverse: bool,
) -> Option<(String, String)> {
    if models.is_empty() {
        return None;
    }
    let Some(i) = models
        .iter()
        .position(|(provider, id)| format!("{provider}/{id}") == current
            || (id == current && models.iter().filter(|(_, candidate)| candidate == id).count() == 1))
    else {
        return if reverse {
            models.last().cloned()
        } else {
            models.first().cloned()
        };
    };
    let n = models.len();
    let j = if reverse {
        i.checked_sub(1).unwrap_or(n - 1)
    } else {
        (i + 1) % n
    };
    Some(models[j].clone())
}

fn refresh_levels(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    if client
        .profile()
        .has(ox_protocol::ui::Capability::Thinking)
    {
        let levels_id = client.send(Intent::GetAvailableThinkingLevels)?;
        let levels = wait_response(client, transcript, &levels_id)?;
        transcript.apply_response(&levels);
    }
    Ok(())
}

pub fn refresh_state(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<(), String> {
    let state_id = client.send(Intent::GetState)?;
    let state = wait_response(client, transcript, &state_id)?;
    transcript.apply_response(&state);
    if client.profile().has(ox_protocol::ui::Capability::Model) {
        let models_id = client.send(Intent::GetAvailableModels { refresh: false })?;
        let models = wait_response(client, transcript, &models_id)?;
        transcript.apply_response(&models);
    }
    refresh_levels(client, transcript)?;
    let stats_id = client.send(Intent::GetSessionStats)?;
    let stats = wait_response(client, transcript, &stats_id)?;
    if stats.get("success").and_then(Value::as_bool) != Some(false) {
        if let Some(data) = stats.get("data") {
            transcript.ingest_stats(&SessionStatsData::from_value(data));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
enum RuntimeContractView {
    Admissions,
    Admission,
    AccountPolicy,
    AuthDispatchPolicy,
}

#[derive(Debug)]
struct RuntimeContractCommand {
    intent: Intent,
    view: RuntimeContractView,
}

const ADMISSIONS_USAGE: &str = "Usage: /admissions [--after ID] [--limit 1..128]";

fn admission_id(value: &str) -> Result<String, String> {
    if value.is_empty()
        || value.len() > 256
        || !value
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"._:-".contains(&ch))
    {
        return Err("Admission ID must be 1..256 ASCII letters, digits, dots, underscores, colons or hyphens".into());
    }
    Ok(value.to_owned())
}

fn runtime_contract_command(
    session_id: &str,
    name: &str,
    arg: &str,
) -> Result<Option<RuntimeContractCommand>, String> {
    if crate::slash::runtime_contract_capability(name).is_none() {
        return Ok(None);
    }
    let parts: Vec<_> = arg.split_whitespace().collect();
    let (intent, view) = match name {
        "admissions" => {
            let mut after = None;
            let mut limit = None;
            let mut parts = parts.into_iter();
            while let Some(flag) = parts.next() {
                let value = parts.next().ok_or(ADMISSIONS_USAGE)?;
                match flag {
                    "--after" if after.is_none() => after = Some(admission_id(value)?),
                    "--limit" if limit.is_none() => {
                        let count = value.parse::<usize>().map_err(|_| ADMISSIONS_USAGE)?;
                        if !(1..=128).contains(&count) {
                            return Err(ADMISSIONS_USAGE.into());
                        }
                        limit = Some(count);
                    }
                    _ => return Err(ADMISSIONS_USAGE.into()),
                }
            }
            (
                Intent::ListAdmissions {
                    session_id: session_id.into(),
                    after,
                    limit,
                },
                RuntimeContractView::Admissions,
            )
        }
        "admission" => {
            let [id] = parts.as_slice() else {
                return Err("Usage: /admission ID".into());
            };
            (
                Intent::GetAdmission {
                    session_id: session_id.into(),
                    admission_id: admission_id(id)?,
                },
                RuntimeContractView::Admission,
            )
        }
        "recover" => {
            let intent = match parts.as_slice() {
                [id] => Intent::GetAdmission {
                    session_id: session_id.into(),
                    admission_id: admission_id(id)?,
                },
                [id, "resume"] => Intent::ResumeAdmission {
                    session_id: session_id.into(),
                    admission_id: admission_id(id)?,
                },
                [id, "cancel"] => Intent::CancelAdmission {
                    session_id: session_id.into(),
                    admission_id: admission_id(id)?,
                },
                _ => return Err("Usage: /recover ID [resume|cancel]".into()),
            };
            (intent, RuntimeContractView::Admission)
        }
        "account-policy" => {
            let intent = match parts.as_slice() {
                [] => Intent::GetState,
                ["follow"] => Intent::SetAccountPolicy {
                    policy: json!({"mode":"follow_owner_selection"}),
                    persist: Some(false),
                },
                ["pin"] => Intent::PinCurrentAccount { persist: Some(false) },
                _ => return Err("Usage: /account-policy [follow|pin] (active session; pin uses the selected provider's current account)".into()),
            };
            (intent, RuntimeContractView::AccountPolicy)
        }
        "auth-dispatch" => {
            let intent = match parts.as_slice() {
                [] => Intent::GetState,
                ["capture"] => Intent::SetAuthDispatchPolicy {
                    policy: "capture_time".into(),
                    persist: Some(false),
                },
                ["send"] => Intent::SetAuthDispatchPolicy {
                    policy: "send_time".into(),
                    persist: Some(false),
                },
                _ => return Err("Usage: /auth-dispatch [capture|send] (active session)".into()),
            };
            (intent, RuntimeContractView::AuthDispatchPolicy)
        }
        _ => unreachable!("runtime contract capability names have a parser"),
    };
    Ok(Some(RuntimeContractCommand { intent, view }))
}

fn runtime_contract_data(response: &Value) -> Result<&Value, String> {
    if response["success"] != true {
        return Err(response["error"]
            .as_str()
            .unwrap_or("Runtime command was refused")
            .to_owned());
    }
    response
        .get("data")
        .filter(|data| data.is_object())
        .ok_or_else(|| "Runtime command returned no readable receipt".into())
}

fn contract_text(value: &str) -> String {
    value
        .chars()
        .take(512)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn rejected_runtime_command(transcript: &mut Transcript, error: &str) -> Action {
    transcript.show_error(&contract_text(error));
    Action::KeepDraft
}

fn receipt_summary(data: &Value) -> Result<String, String> {
    let state = data["state"]
        .as_str()
        .ok_or("Admission receipt has no state")?;
    let durability = data["durability"]
        .as_str()
        .ok_or("Admission receipt has no durability")?;
    let label = if state == "historical" {
        let origin = data["originMessageId"]
            .as_str()
            .ok_or("Historical receipt has no origin message ID")?;
        format!("Historical message {}", contract_text(origin))
    } else {
        let id = data["admissionId"]
            .as_str()
            .ok_or("Admission receipt has no admission ID")?;
        format!("Admission {}", contract_text(id))
    };
    let uncertain = match data["effectUncertain"].as_bool() {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    Ok(format!(
        "{label}: {} · {} · effect uncertainty: {uncertain}",
        contract_text(state),
        contract_text(durability)
    ))
}

fn admission_outcome_lines(outcome: &Value) -> Vec<String> {
    if let Some(outcome) = outcome.as_str() {
        return vec![format!("Outcome: {}", contract_text(outcome))];
    }
    let Some(outcome) = outcome.as_object() else { return Vec::new(); };
    let mut lines = Vec::new();
    for (key, label, nullable) in [
        ("reason", "reason", false),
        ("error", "error", true),
        ("lastAssistantEntryId", "last assistant entry", true),
    ] {
        match outcome.get(key) {
            Some(Value::String(value)) => lines.push(format!("Outcome {label}: {}", contract_text(value))),
            Some(Value::Null) if nullable => lines.push(format!("Outcome {label}: none")),
            _ => {}
        }
    }
    for (key, label) in [("aborted", "aborted"), ("effectsReconciled", "effects reconciled")] {
        if let Some(value) = outcome.get(key).and_then(Value::as_bool) {
            lines.push(format!("Outcome {label}: {value}"));
        }
    }
    lines
}

fn runtime_contract_lines(view: RuntimeContractView, data: &Value) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    match view {
        RuntimeContractView::Admissions => {
            let admissions = data["admissions"]
                .as_array()
                .ok_or("Runtime returned no admission list")?;
            let session = data["sessionId"]
                .as_str()
                .ok_or("Admission list has no session ID")?;
            lines.push(format!("Admissions · session {}", contract_text(session)));
            if admissions.is_empty() {
                lines.push("No admissions in this page".into());
            }
            for receipt in admissions {
                lines.push(receipt_summary(receipt).unwrap_or_else(|_|
                    "Receipt unavailable in this page; other rows retained".into()));
            }
            match data.get("next") {
                Some(Value::Null) => {}
                Some(Value::String(next)) => lines.push(format!("Next page: /admissions --after {next}")),
                _ => lines.push("Partial page: continuation unknown; refresh first page".into()),
            }
        }
        RuntimeContractView::Admission => {
            lines.push(receipt_summary(data)?);
            for (key, label) in [
                ("sessionId", "Session"),
                ("operationId", "Operation"),
                ("entryId", "Entry"),
                ("disposition", "Disposition"),
                ("retryAdvice", "Retry advice"),
            ] {
                if let Some(value) = data[key].as_str() {
                    lines.push(format!("{label}: {}", contract_text(value)));
                }
            }
            lines.extend(admission_outcome_lines(&data["outcome"]));
            if let (Some(session), Some(sequence)) = (
                data["cursor"]["sessionId"].as_str(),
                data["cursor"]["sequence"].as_u64(),
            ) {
                lines.push(format!(
                    "Canonical cursor: {}:{sequence}",
                    contract_text(session)
                ));
            }
            if data["state"] == "historical" || data["durability"] == "record_only" {
                lines.push("Inspection only; this record cannot be resumed".into());
            } else if data["effectUncertain"] == true || data["state"] == "uncertain" {
                lines.push("Resume is unavailable while effects are uncertain".into());
            } else if data["state"] == "paused" && data["effectUncertain"] == false {
                if let Some(id) = data["admissionId"].as_str() {
                    lines.push(format!(
                        "Explicit recovery: /recover {} resume | /recover {} cancel",
                        id,
                        id
                    ));
                }
            }
        }
        RuntimeContractView::AccountPolicy => {
            let policy = &data["accountPolicy"];
            match policy["mode"].as_str() {
                Some("follow_owner_selection") => lines
                    .push("Account policy: follow auth owner's selection (active session)".into()),
                Some("pinned_account") => {
                    let provider = policy["providerId"]
                        .as_str()
                        .ok_or("Pinned account policy has no provider ID")?;
                    let scope = policy["ownerScope"]
                        .as_str()
                        .ok_or("Pinned account policy has no owner scope")?;
                    let account = policy["accountRef"]
                        .as_str()
                        .ok_or("Pinned account policy has no opaque account reference")?;
                    lines.push(format!(
                        "Account policy: pinned (active session) · provider {}",
                        contract_text(provider)
                    ));
                    lines.push(format!(
                        "Owner scope: {} · account reference: {}",
                        contract_text(scope),
                        contract_text(account)
                    ));
                }
                other => lines.push(format!("Account policy: {}", contract_text(other.unwrap_or_default()))),
            }
        }
        RuntimeContractView::AuthDispatchPolicy => {
            let policy = match data["authDispatchPolicy"].as_str() {
                Some("capture_time") => "use the account captured when each provider request is prepared".into(),
                Some("send_time") => "recheck the captured account immediately before each provider send".into(),
                other => contract_text(other.unwrap_or_default()),
            };
            lines.push(format!("Auth dispatch: {policy} (active session)"));
        }
    }
    Ok(lines)
}

#[allow(clippy::too_many_lines)]
pub fn handle_input(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    text: &str,
    tty: bool,
    frame: Option<(Viewport, DeviceInfo)>,
) -> Result<Action, String> {
    if text == "/quit" {
        return Ok(Action::Quit);
    }
    let (verb, named) = text.split_once(' ').unwrap_or((text, ""));
    if matches!(verb, "/approve" | "/deny") {
        let waiting = transcript.permissions.clone();
        let request_id = match (named.trim(), waiting.as_slice()) {
            ("", []) => {
                transcript.show_status("Nothing waits for your permission");
                return Ok(Action::Done);
            }
            ("", [only]) => only.clone(),
            ("", several) => {
                transcript.show_warning(&format!("Several wait, name one: {}", several.join(", ")));
                return Ok(Action::KeepDraft);
            }
            (named, _) => named.to_owned(),
        };
        let id = client.send(Intent::ExecutionDecision { request_id, allow: verb == "/approve" })?;
        let response = wait_response(client, transcript, &id)?;
        if response["success"] != true {
            transcript.show_error(response["error"].as_str().unwrap_or("Decision refused"));
        } else {
            transcript.show_status("Execution decision accepted");
        }
        return Ok(Action::Done);
    }
    if text == "/agent role-pending" {
        return Ok(Action::RoleChild(None));
    }
    if text == "/agent spawn-role" || text.starts_with("/agent spawn-role ") {
        let task = text.strip_prefix("/agent spawn-role").unwrap_or("").trim();
        if task.is_empty() {
            transcript.show_warning("Usage: /agent spawn-role TASK");
            return Ok(Action::KeepDraft);
        }
        if !tty {
            transcript.show_warning("Role child chooser requires the interactive UI");
            return Ok(Action::KeepDraft);
        }
        return Ok(Action::RoleChild(Some(task.into())));
    }
    if text == "/agent" {
        transcript.record([crate::slash::agent_operations_description(client.profile()).unwrap_or_else(|| "Usage: /agents | /agent spawn TASK | /agent wait|cancel|close CHILD_ID | /agent resume CHILD_ID TASK".into())]);
        return Ok(Action::Done);
    }
    if text == "/agents" || text.starts_with("/agent ") {
        let operation = if text == "/agents" {
            json!({"operation":"list"})
        } else {
            let mut parts = text.trim_start_matches("/agent ").splitn(2, ' ');
            let command = parts.next().unwrap_or("");
            let value = parts.next().unwrap_or("").trim();
            match command {
                "list" if value.is_empty()=>json!({"operation":"list"}),
                "status" if !value.is_empty()=>json!({"operation":"status","child_id":value}),
                "network"=>json!({"operation":"network","offset":if value.is_empty(){0}else{value.parse::<usize>().map_err(|_|"network offset must be a number")?}}),
                "receive"=>json!({"operation":"receive"}),
                "ack" if !value.is_empty()=>json!({"operation":"ack","delivery_keys":value.split_whitespace().collect::<Vec<_>>()}),
                "post"=>{let(to,message)=value.split_once(' ').ok_or("Usage: /agent post ADDRESS MESSAGE")?;json!({"operation":"post","message_id":format!("graph-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()),"to":to,"text":message})},
                "report"|"ask_parent"|"escalate" if !value.is_empty()=>json!({"operation":command,"message_id":format!("graph-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()),"text":value}),
                "spawn" if !value.is_empty()=>json!({"operation":"spawn","request_id":format!("ui-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()),"task":value}),
                "wait"|"close" if !value.is_empty()=>json!({"operation":command,"child_id":value,"timeout_ms":if command=="wait"{Some(10000)}else{None}}),
                "cancel" if !value.is_empty()=>json!({"operation":"cancel","child_id":value,"request_id":format!("cancel-{value}")}),
                "resume"=>{let (id,task)=value.split_once(' ').ok_or("Usage: /agent resume CHILD_ID TASK")?;json!({"operation":"resume","child_id":id,"request_id":format!("resume-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()),"task":task})},
                "send"=>{let (id,message)=value.split_once(' ').ok_or("Usage: /agent send CHILD_ID MESSAGE")?;json!({"operation":"send","child_id":id,"delivery_id":format!("send-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos()),"text":message})},
                _=>return Err("Usage: /agents | /agent spawn TASK | /agent wait|cancel|close CHILD_ID | /agent resume CHILD_ID TASK".into()),
            }
        };
        let mut operation = operation;
        if operation["operation"] == "close" {
            operation.as_object_mut().unwrap().remove("timeout_ms");
        }
        let id = client.send(Intent::Agent { request: operation.clone() })?;
        let mut response = wait_response(client, transcript, &id)?;
        while response["success"] == true {
            let Some(cursor) = response["data"]["next_cursor"].as_str().map(str::to_owned) else {
                break;
            };
            let mut next = operation.clone();
            next["cursor"] = json!(cursor);
            let id = client.send(Intent::Agent { request: next })?;
            let page = wait_response(client, transcript, &id)?;
            if page["success"] != true {
                transcript.show_error(page["error"].as_str().unwrap_or("Agent request failed"));
                break;
            }
            for key in ["children", "requests"] {
                if let (Some(listed), Some(more)) =
                    (response["data"][key].as_object_mut(), page["data"][key].as_object())
                {
                    listed.extend(more.clone());
                }
            }
            if let (Some(listed), Some(more)) = (
                response["data"]["policy"]["active_descendants"].as_object_mut(),
                page["data"]["policy"]["active_descendants"].as_object(),
            ) {
                listed.extend(more.clone());
            }
            response["data"]["next_cursor"] = page["data"]["next_cursor"].clone();
        }
        if response["success"] != true {
            transcript.show_error(response["error"].as_str().unwrap_or("Agent request failed"));
        } else {
            let data = &response["data"];
            if let Some(children) = data["children"].as_object() {
                let mut rows: Vec<_> = children
                    .iter()
                    .flat_map(|(id, child)| crate::agent_view::rows(id, child))
                    .collect();
                if let Some(descendants) = data["policy"]["active_descendants"].as_object() {
                    rows.extend(descendants.iter().map(|(id, node)| {
                        let address = node["address"].as_str().unwrap_or(id);
                        format!(
                            "{}  {}  {}",
                            ox_protocol::agent_address::depth_label(
                                ox_protocol::agent_address::depth(address)
                            ),
                            address,
                            node["status"].as_str().unwrap_or("unknown")
                        )
                    }));
                }
                if rows.is_empty() {
                    rows.push("No child agents".into());
                }
                if data["policy"].is_object() {
                    rows.push(format!(
                        "Agent scope: {}, subtree slots {}, reserved {}, direct limit {}",
                        data["policy"]["depth_label"].as_str().unwrap_or("OX"),
                        data["policy"]["scope"]["slots"],
                        data["policy"]["reserved_slots"],
                        data["policy"]["scope"]["config"]["max_children_per_agent"]
                    ));
                }
                transcript.record(rows);
            } else if data.get("peers").is_some()
                || data.get("messages").is_some()
                || data.get("acked").is_some()
                || data.get("id").is_some()
            {
                transcript.record(
                    serde_json::to_string_pretty(data)
                        .map_err(|e| e.to_string())?
                        .lines()
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                );
            } else {
                let value = if data["timed_out"] == true {
                    &data["child"]
                } else {
                    data
                };
                transcript.record(crate::agent_view::rows(
                    value["child_id"].as_str().unwrap_or("unknown"),
                    value,
                ));
                let mut status = String::new();
                if !value["task"].is_string() {
                    status = format!(
                        "Agent {}: {}",
                        value["child_id"].as_str().unwrap_or("unknown"),
                        value["state"]["status"].as_str().unwrap_or("unknown")
                    );
                }
                if data["timed_out"] == true {
                    status.push_str(" (still running)");
                }
                if let Some(result) = value["state"]["outcome"].as_str() {
                    status.push('\n');
                    status.push_str(result);
                }
                if let Some(path) = value["session_file"].as_str() {
                    status.push_str("\nSession: ");
                    status.push_str(path);
                }
                transcript.record(status.lines().map(str::to_string).collect::<Vec<_>>());
            }
        }
        return Ok(Action::Done);
    }
    if text == "/login" || text.starts_with("/login ") {
        let arg = text.strip_prefix("/login").unwrap_or("").trim();
        if tty {
            return Ok(Action::PickLogin(arg.to_string()));
        }
        return Ok(Action::Login(if arg.is_empty() {
            None
        } else {
            Some(arg.to_string())
        }));
    }
    if text == "/logout" || text.starts_with("/logout ") {
        let arg = text.strip_prefix("/logout").unwrap_or("").trim();
        if tty {
            return Ok(Action::PickLogout(arg.to_string()));
        }
        return Ok(Action::Logout(if arg.is_empty() {
            None
        } else {
            Some(arg.to_string())
        }));
    }
    if let Some((excluded, command)) = parse_bang(text) {
        if transcript.bash_running {
            transcript
                .show_warning("Bash is busy. Esc cancels the active command.");
            return Ok(Action::Done);
        }
        transcript.paint_user_bash(&command, excluded);
        transcript.bash_running = true;
        if tty {
            client.send(bash_rpc(&command, excluded))?;
        } else {
            request(client, transcript, bash_rpc(&command, excluded))?;
        }
        return Ok(Action::Done);
    }
    if !text.starts_with('/') {
        return Ok(Action::Prompt(text.to_string()));
    }
    let (name, arg) = split_slash(text);
    let command = match runtime_contract_command(&transcript.session_id, name, arg) {
        Ok(command) => command,
        Err(error) => return Ok(rejected_runtime_command(transcript, &error)),
    };
    if let Some(command) = command {
        let id = client.send(command.intent)?;
        let response = wait_response(client, transcript, &id)?;
        let lines = match runtime_contract_data(&response).and_then(|data| runtime_contract_lines(command.view, data)) {
            Ok(lines) => lines,
            Err(error) => return Ok(rejected_runtime_command(transcript, &error)),
        };
        transcript.apply_response(&response);
        transcript.record(lines);
        return Ok(Action::Done);
    }
    if name.starts_with("skill:") {
        return Ok(Action::Prompt(text.to_owned()));
    }
    if let Some(command) = client
        .profile()
        .commands
        .iter()
        .find(|command| command.name == name)
        .cloned()
    {
        match command.forward {
            Some(forward) => return run_host_command(client, transcript, &forward, arg),
            None if crate::slash::builtin(name).is_none() && name != "help" => {
                return Ok(Action::Done)
            }
            None => {}
        }
    }
    match name {
        "thinking" => {
            if arg.is_empty() {
                if tty {
                    return Ok(Action::PickThinking);
                }
                request(client, transcript, Intent::CycleThinkingLevel)?;
            } else {
                let normalized = arg.trim();
                let id = client.send(Intent::SetThinkingLevel {
                    level: normalized.to_owned(),
                    persist: None,
                })?;
                let response = wait_response(client, transcript, &id)?;
                transcript.apply_response(&response);
                if response["success"] == true {
                    transcript.thinking = normalized.to_string();
                }
            }
            Ok(Action::Done)
        }
        "model" => {
            if arg.trim() == "-" {
                let current = (transcript.model_provider.clone(), transcript.model.clone());
                let before = transcript.recent_models.iter().find(|model| **model != current && transcript.models.contains(model)).cloned();
                match before {
                    Some((provider, model_id)) => set_model(client, transcript, &provider, &model_id, None)?,
                    None => transcript.show_status("No model before this one"),
                }
                return Ok(Action::Done);
            }
            if let Some(target)=arg.strip_prefix("--compact-first ") {
                let Some((provider,model_id))=target.trim().split_once('/').filter(|(p,m)|!p.is_empty()&&!m.is_empty()) else {
                    transcript.show_error("Use /model --compact-first provider/model");return Ok(Action::KeepDraft);
                };
                request(client,transcript,Intent::CompactFirstModel{provider:provider.into(),model_id:model_id.into()})?;
                return Ok(Action::Done);
            }
            if let Some(role)=arg.strip_prefix('@').filter(|role|matches!(*role,"task"|"compact"|"plan")) {
                let Some(target)=transcript.saved_defaults["modelRoles"][role].as_str().map(str::to_owned) else {
                    transcript.show_error("This model role is not configured.");return Ok(Action::KeepDraft);
                };
                let Some((provider,model_id))=target.split_once('/') else {return Ok(Action::KeepDraft);};
                set_model(client,transcript,provider,model_id,None)?;
                return Ok(Action::Done);
            }
            match model_text_decision(tty,arg,&transcript.models) {
                ModelTextDecision::Pick(query)=>return Ok(if query.is_empty() || !client.profile().has(ox_protocol::ui::Capability::Auth)
                    || transcript.models.iter().any(|(provider,id)|crate::slash::fuzzy_query_score(&query,
                        &crate::slash::model_selector_search_text(provider,id,None)).is_some()) {Action::PickModel(query)}else{Action::PickLogin(query)}),
                ModelTextDecision::Cycle=>cycle_model(client,transcript,false)?,
                ModelTextDecision::Set{provider,model_id}=>set_model(client,transcript,&provider,&model_id,None)?,
                ModelTextDecision::SetAndThinking{provider,model_id,level}=>{
                let said=format!("Model: {} {level}",crate::paint::short_model(&model_id));
                let id=client.send(Intent::SetModelAndThinking{provider,model_id,level})?;
                let response=wait_response(client,transcript,&id)?;transcript.apply_response(&response);
                if response["success"]!=true {return Ok(Action::KeepDraft);}
                if response["data"]["pending"]!=true {transcript.show_status(&said);}
                refresh_levels(client,transcript)?;
                return Ok(Action::Done);
                },
                ModelTextDecision::Refuse(message)=>{
                    transcript.show_error(&message);
                    return Ok(Action::KeepDraft);
                },
            }
            Ok(Action::Done)
        }
        "new" if client.is_unattached() => Ok(Action::NewRoot),
        "new" => {
            let id = client.send(Intent::NewSession)?;
            let response = wait_response(client, transcript, &id)?;
            if crate::session_commands::native_picker(client.profile()) {
                return match crate::session_commands::reconnect_response(&response) {
                    Ok(Some(target)) => Ok(Action::Reconnect(Transition::to(target).status("✓ New session started"))),
                    Ok(None) => Ok(Action::KeepDraft),
                    Err(error) => { transcript.show_warning(&error); Ok(Action::KeepDraft) }
                };
            }
            transcript.apply_response(&response);
            if response["success"] == true && !crate::paint::rpc_cancelled(response.get("data")) {
                refresh_state(client, transcript)?;
            }
            Ok(Action::Done)
        }
        "rewind" => {
            let turn = if arg.trim().is_empty() {
                None
            } else {
                Some(
                    arg.trim()
                        .parse::<usize>()
                        .map_err(|_| "turn must be a number")?,
                )
            };
            let id = client.send(Intent::Rewind { turn })?;
            let response = wait_response(client, transcript, &id)?;
            transcript.apply_response(&response);
            if response["success"] == true {
                let data = &response["data"];
                let files_count = data["restored_files"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or(0);
                let turn_num = data["turn"].as_u64().unwrap_or(1);
                transcript.show_status(&format!(
                    "✓ Rewound to Turn {turn_num} ({files_count} files restored)"
                ));
                refresh_state(client, transcript)?;
                let profile = client.profile().clone();
                let _ = crate::history::replay(client, transcript, &profile)?;
                let kept: Vec<&str> = data["skipped_files"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
                let unsaved = data["unrestored_calls"].as_array().map(|a| a.len()).unwrap_or(0);
                if !kept.is_empty() || unsaved > 0 {
                    transcript.show_warning(&format!(
                        "Not restored: {} file(s) keep their current content ({}); {unsaved} edit(s) had no saved copy",
                        kept.len(),
                        kept.join("; ")
                    ));
                }
            } else {
                let err = response["error"].as_str().unwrap_or("Rewind failed");
                transcript.show_error(err);
            }
            Ok(Action::Done)
        }
        "compact" => {
            let handoff = arg.trim() == "handoff";
            if handoff && crate::session_commands::native_picker(client.profile()) {
                return open_copy(client, transcript, "Handed off to a new session", true);
            }
            let body = if handoff {
                Intent::Handoff
            } else {
                Intent::Compact {
                    custom_instructions: (!arg.is_empty()).then(|| arg.to_owned()),
                }
            };
            if tty {
                client.send(body)?;
            } else {
                request(client, transcript, body)?;
                if handoff && transcript.navigation_refresh.take().is_some() {
                    refresh_state(client, transcript)?;
                    let profile = client.profile().clone();
                    let _ = crate::history::replay(client, transcript, &profile)?;
                }
            }
            Ok(Action::Done)
        }
        "session" => {
            request(client, transcript, Intent::GetSessionStats)?;
            Ok(Action::Done)
        }
        "tree" => {
            if tty {
                return Ok(Action::PickTree);
            }
            dump_tree(client, transcript)?;
            Ok(Action::Done)
        }
        "resume" => {
            if tty {
                return Ok(Action::PickResume);
            }
            if crate::session_commands::native_picker(client.profile()) {
                let overlay = crate::session_commands::native_resume_overlay(client, transcript)?;
                transcript.record(overlay.filtered().iter().map(|item|
                    format!("{} · {} · {}", item.value, item.label, item.copy)).collect::<Vec<_>>());
            } else {
                dump_resume(transcript);
            }
            Ok(Action::Done)
        }
        "clone" => {
            if crate::session_commands::native_picker(client.profile()) {
                return open_copy(client, transcript, "Cloned to new session", false);
            }
            let id = client.send(Intent::Clone)?;
            let response = wait_response(client, transcript, &id)?;
            transcript.apply_response(&response);
            if response["success"] == true && !crate::paint::rpc_cancelled(response.get("data")) {
                refresh_state(client, transcript)?;
                let profile = client.profile().clone();
                let _ = crate::history::replay(client, transcript, &profile)?;
            }
            Ok(Action::Done)
        }
        "fork" => {
            if tty {
                return Ok(Action::PickFork { share_cache: arg.trim() != "--no-share-cache" });
            }
            dump_fork(client, transcript)?;
            Ok(Action::Done)
        }
        "trust" => {
            if tty {
                return Ok(Action::PickTrust);
            }
            if crate::resource_catalog::native_trust::required(client.profile()) {
                let summary=crate::resource_catalog::native_trust::summary(transcript)?;
                transcript.record([summary]);
            } else { dump_trust(transcript); }
            Ok(Action::Done)
        }
        "settings" => {
            if tty {
                return Ok(Action::PickSettings);
            }
            dump_settings(transcript);
            Ok(Action::Done)
        }
        "detail" => {
            if transcript.response_history().is_empty() {
                transcript.show_error("No completed response or tool result to inspect");
                return Ok(Action::Done);
            }
            if tty {
                return Ok(Action::PickDetail);
            }
            transcript.show_error("Response detail requires interactive mode");
            Ok(Action::Done)
        }
        "news" | "changelog" if crate::editorial::is_ox(client.profile()) => {
            if tty && arg.is_empty() {
                let items=crate::editorial::articles(client.profile(), name=="changelog");
                if !items.is_empty() { return Ok(Action::EditorialMenu { title: crate::editorial::reader_title(name=="changelog"), items }); }
            }
            let document = match crate::editorial::document(client.profile(), name == "changelog", arg) {
                Ok(document) => document,
                Err(error) => { transcript.show_warning(&error); return Ok(Action::KeepDraft); }
            };
            crate::hotkeys::refresh_header(transcript, client.profile());
            if tty { return Ok(Action::ReadEditorial { title: document.0, markdown: document.1 }); }
            transcript.record(crate::editorial::render(&document.1));
            Ok(Action::Done)
        }
        "changelog" => {
            crate::changelog::dump(transcript);
            Ok(Action::Done)
        }
        "fold"=>{
            transcript.show_status("Use /fold in an interactive conversation to choose a card");
            Ok(Action::KeepDraft)
        }
        "hide-tools" => {
            let hidden=match arg {""=>!transcript.hide_tool_activity,"on"=>true,"off"=>false,
                _=>{transcript.show_error("Use /hide-tools [on|off]");return Ok(Action::KeepDraft);}};
            transcript.set_tools_hidden(hidden);
            Ok(Action::Done)
        }
        "hotkeys" => {
            crate::hotkeys::dump(transcript, client.profile());
            Ok(Action::Done)
        }
        "copy" => {
            copy_last(client, transcript, false)?;
            Ok(Action::Done)
        }
        "lsp"=>{
            use ox_protocol::ui::LanguageServerAction as Lsp;
            let words:Vec<_>=arg.split_whitespace().collect();
            let (operation,server)=match &words[..] {
                []|["status"] => ("status",None), ["start",server] => ("start",Some(*server)),
                ["stop",server] => ("stop",Some(*server)), _ => {
                    transcript.show_error("Use /lsp [status | start <server> | stop <server>]"); return Ok(Action::KeepDraft);
                }
            };
            let generation=transcript.session_generation; let session=transcript.session_id.clone();
            let id=client.send(Intent::GetState)?; let response=wait_response(client,transcript,&id)?; let data=&response["data"];
            if response["success"]!=true {
                transcript.show_error("Session changed; refresh before controlling its language servers"); return Ok(Action::KeepDraft);
            }
            let expected=json!({"instanceId":data["runtimeIdentity"]["instanceId"],"sessionId":session,"sessionGeneration":generation});
            let action=match operation {
                "start"=>Lsp::Start{server_id:server.unwrap().into(),operation_id:uuid::Uuid::new_v4().to_string()},
                "stop"=>{
                    let id=client.send(Intent::LanguageServer{action:Lsp::Status{operation_id:None},expected:expected.clone()})?;
                    let response=wait_response(client,transcript,&id)?;
                    if response["success"]!=true {
                        transcript.show_error("Language-server status changed or could not be read"); return Ok(Action::KeepDraft);
                    }
                    let epoch=response["data"]["servers"].as_array().and_then(|servers| servers.iter()
                        .find(|entry|entry["server"]==server.unwrap())).and_then(|entry|entry["epoch"].as_str());
                    let Some(epoch)=epoch else {transcript.show_status("That language server has no owned process"); return Ok(Action::KeepDraft);};
                    Lsp::Stop{server_id:server.unwrap().into(),epoch:epoch.into()}
                }
                _=>Lsp::Status{operation_id:None},
            };
            if action.validate().is_err() {transcript.show_error("Invalid configured language-server name"); return Ok(Action::KeepDraft);}
            let id=client.send(Intent::LanguageServer{action,expected})?; let response=wait_response(client,transcript,&id)?;
            if response["success"]!=true {transcript.show_error(response["error"].as_str().unwrap_or("Language-server control failed")); return Ok(Action::KeepDraft);}
            let data=&response["data"];
            if let (Some(server),Some(phase))=(data["server"].as_str(),data["phase"].as_str()) {
                let said=format!("{server}: {phase}");
                if phase.starts_with("not running") {transcript.show_error(&said);} else {transcript.show_status(&said);}
            } else {
                let owned=data["servers"].as_array().cloned().unwrap_or_default();
                let mut labels:Vec<_>=owned.iter().filter_map(|entry|Some(format!("{}: {}",entry["server"].as_str()?,entry["phase"].as_str()?))).collect();
                for entry in data["configured"].as_array().into_iter().flatten() {
                    if let Some(id)=entry["id"].as_str().filter(|id|!owned.iter().any(|entry|entry["server"]==*id)) {labels.push(format!("{id}: not started"));}
                }
                if let Some(error)=data["configurationError"].as_str() {labels.push(error.into());}
                if labels.is_empty() {transcript.show_status("No language servers in the settings · ox lsp says how to add one");} else {transcript.record(labels);}
            }
            Ok(Action::Done)
        }
        "loop"=>{
            let (action,config)=match crate::loop_control::parse(arg) {Ok(parsed)=>parsed,Err(error)=>{
                transcript.show_error(&error);return Ok(Action::KeepDraft);
            }};
            let generation=transcript.session_generation;
            let session=transcript.session_id.clone();
            let id=client.send(Intent::GetState)?;
            let response=wait_response(client,transcript,&id)?;
            let data=&response["data"];
            if response["success"]!=true {
                transcript.show_error("Session changed; refresh before controlling its loop");return Ok(Action::KeepDraft);
            }
            let expected=json!({"instanceId":data["runtimeIdentity"]["instanceId"],"sessionId":session,"sessionGeneration":generation});
            request(client,transcript,Intent::Loop{action:action.into(),config,expected})?;
            Ok(Action::Done)
        }
        "prediction"=>{
            let enabled=match arg.trim() {"on"=>true,"off"=>false,_=>{
                transcript.show_status("Use /prediction on|off; on adds one model request after each completed turn");return Ok(Action::KeepDraft);
            }};
            request(client,transcript,Intent::SetPrediction{enabled,persist:false})?;
            if !enabled {transcript.set_prediction(None);}
            Ok(Action::Done)
        }
        "cache-warm" => {
            let (mode, until_ms) = match arg.trim() {
                "off" => ("off", None),
                "active" => ("active", None),
                span => {
                    let until = span.strip_suffix('m').and_then(|s|s.parse::<u64>().ok())
                        .and_then(|minutes|minutes.checked_mul(60_000))
                        .and_then(|ms|u64::try_from(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis()).ok()?.checked_add(ms));
                    let Some(until) = until else {
                        transcript.show_status("Usage: /cache-warm off|active|<minutes>m");
                        return Ok(Action::KeepDraft);
                    };
                    ("until", Some(until))
                }
            };
            request(client,transcript,Intent::SetCacheWarming{mode:mode.into(),until_ms})?;
            transcript.show_status(&format!("Cache warming: {mode}"));
            Ok(Action::Done)
        }
        "retry" => {
            request(client, transcript, Intent::Retry)?;
            Ok(Action::Done)
        }
        "name" => {
            set_or_show_name(client, transcript, arg)?;
            Ok(Action::Done)
        }
        "export" => {
            export_session(client, transcript, path_command_argument(arg))?;
            Ok(Action::Done)
        }
        "import" => {
            let arg = path_command_argument(arg);
            if arg.is_empty() {
                transcript.show_error("Usage: /import <path.jsonl>");
                return Ok(Action::Done);
            }
            if tty {
                return Ok(Action::PickImport(arg.to_string()));
            }
            if crate::session_commands::native_archive(client.profile()) {
                return match crate::session_commands::import_native(client, transcript, arg) {
                    Ok(Some(target)) => Ok(Action::Reconnect(
                        Transition::to(target).record(format!("Session imported from: {arg}")))),
                    Ok(None) => Ok(Action::KeepDraft),
                    Err(error) => { transcript.show_error(&error); Ok(Action::KeepDraft) }
                };
            }
            if import_session(client, transcript, arg)?.is_some() {
                transcript.show_status("Import cancelled");
            }
            Ok(Action::Done)
        }
        "debug" => {
            match frame {
                Some((view, device)) => dump_debug(client, transcript, view, device)?,
                None => dump_debug_at(
                    transcript,
                    NO_DEVICE_COLS,
                    NO_DEVICE_ROWS,
                    "none (no device)",
                ),
            }
            Ok(Action::Done)
        }
        "roots" => Ok(Action::ToggleRoots),
        "tasks" => Ok(Action::Management),
        "watch" => Ok(Action::ToggleWatch),
        "new-root" => Ok(Action::NewRoot),
        "menu" => Ok(Action::Menu),
        "sidebar" => {
            let (verb, text) = sidebar_line(arg);
            Ok(Action::Sidebar { verb, text })
        }
        "scoped-models" => {
            if tty {
                return Ok(Action::PickScoped);
            }
            dump_scoped(transcript);
            Ok(Action::Done)
        }
        "share" => {
            share_session(client, transcript)?;
            Ok(Action::Done)
        }
        "reload" => {
            reload_resources(client, transcript)?;
            Ok(Action::Done)
        }
        "help" => {
            if tty {
                return Ok(Action::PickHelp);
            }
            transcript.record([help_line(client.profile())]);
            Ok(Action::Done)
        }
        _ => Ok(Action::Prompt(text.to_owned())),
    }
}

fn open_copy(client: &mut RuntimeClient, transcript: &mut Transcript, status: &str, compact: bool) -> Result<Action, String> {
    let id = client.send(Intent::Clone)?;
    let response = wait_response(client, transcript, &id)?;
    match crate::session_commands::reconnect_response(&response) {
        Ok(Some(target)) => Ok(Action::Reconnect(Transition::to(target).status(status).compact(compact))),
        Ok(None) => Ok(Action::KeepDraft),
        Err(error) => { transcript.show_warning(&error); Ok(Action::KeepDraft) }
    }
}

pub(crate) fn sidebar_line(arg: &str) -> (String, String) {
    let arg = arg.trim();
    let (verb, text) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
    (verb.to_owned(), text.trim().to_owned())
}

const HELP_ORDER: &[&str] = &[
    "thinking",
    "model",
    "agents",
    "agent",
    "admissions",
    "admission",
    "recover",
    "new",
    "compact",
    "session",
    "tree",
    "resume",
    "fork",
    "trust",
    "clone",
    "settings",
    "changelog",
    "news",
    "hotkeys",
    "copy",
    "retry",
    "name",
    "export",
    "import",
    "scoped-models",
    "share",
    "reload",
    "debug",
    "login",
    "logout",
    "account-policy",
    "auth-dispatch",
    "quit",
];

fn help_line(profile: &ox_protocol::ui::HostProfile) -> String {
    let mut line = String::from("commands");
    for name in HELP_ORDER {
        let offered = crate::slash::builtin(name)
            .map(|capability| crate::slash::offers(profile, name, capability));
        if offered == Some(true) {
            line.push_str(&format!(" /{name}"));
        }
    }
    for command in &profile.commands {
        if crate::slash::runtime_contract_capability(&command.name).is_some() {
            continue;
        }
        line.push_str(&format!(" /{}", command.name));
    }
    if profile.has(ox_protocol::ui::Capability::Bash) {
        line.push_str(" !cmd");
    }
    line
}

fn run_host_command(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    forward: &str,
    arg: &str,
) -> Result<Action, String> {
    let command = match (forward.trim(), arg.trim()) {
        ("", "") => "help".to_owned(),
        ("", arguments) => arguments.to_owned(),
        (forward, "") => forward.to_owned(),
        (forward, arguments) => format!("{forward} {arguments}"),
    };
    let id = client.send(Intent::ClientCommand { command })?;
    let response = wait_response(client, transcript, &id)?;
    if response["success"] != true {
        transcript.show_error(response["error"].as_str().unwrap_or("Host command failed"));
        return Ok(Action::Done);
    }
    if let Some(lines) = response["data"]["lines"].as_array() {
        transcript.record(
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
    } else if let Some(text) = response["data"]["text"].as_str() {
        transcript.record(text.lines().map(str::to_owned).collect::<Vec<_>>());
    }
    Ok(Action::Done)
}

pub enum PickOutcome {
    Reconnect(Transition),
    None,
    Restore(String),
    Offer(String),
    Overlay(crate::selector::Overlay),
}

pub(crate) fn chosen_at_start(
    models: &[(String, String)],
    model: Option<String>,
    level: Option<String>,
) -> Result<Option<Intent>, String> {
    let chosen = match model {
        Some(model) => Some(
            model.split_once('/')
                .map(|(provider, id)| (provider.to_owned(), id.to_owned()))
                .or_else(|| models.iter().find(|(_, id)| *id == model).cloned())
                .ok_or_else(|| format!("No model named {model}"))?,
        ),
        None => None,
    };
    Ok(match (chosen, level) {
        (Some((provider, model_id)), Some(level)) => Some(Intent::SetModelAndThinking { provider, model_id, level }),
        (Some((provider, model_id)), None) => Some(Intent::SetModel { provider, model_id, persist: None }),
        (None, Some(level)) => Some(Intent::SetThinkingLevel { level, persist: None }),
        (None, None) => None,
    })
}

fn set_model(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    provider: &str,
    model_id: &str,
    persist: Option<bool>,
) -> Result<(), String> {
    let id = client.send(Intent::SetModel { provider: provider.to_owned(), model_id: model_id.to_owned(), persist })?;
    let response = wait_response(client, transcript, &id)?;
    transcript.apply_response(&response);
    if response["success"] != true {
        return if persist.is_some() { Err(response["error"].as_str().unwrap_or("Model change unanswered").to_owned()) }
            else { Ok(()) };
    }
    if response["data"]["pending"] != true {
        transcript.show_status(&if persist == Some(true) {
            format!("New chats use {provider}/{model_id} · Chat unchanged")
        } else {
            format!("Model: {}", crate::paint::short_model(model_id))
        });
    }
    if let Err(reason) = refresh_levels(client, transcript) { transcript.show_warning(&reason); }
    Ok(())
}

pub fn confirm_pick(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    kind: crate::selector::Kind,
    value: &str,
    persist: bool,
) -> Result<PickOutcome, String> {
    match kind {
        crate::selector::Kind::Thinking => {
            let id=client.send(Intent::SetThinkingLevel{level:value.to_owned(),persist:persist.then_some(true)})?;
            let response=wait_response(client,transcript,&id)?;
            transcript.apply_response(&response);
            if response["success"]!=true || response["data"]["pending"]==true {return Ok(PickOutcome::None);}
            if !persist {
                let level=response.pointer("/data/level").and_then(Value::as_str).unwrap_or(value);
                transcript.thinking=if level=="auto" {response.pointer("/data/resolved").and_then(Value::as_str).unwrap_or("").into()}
                    else {level.into()};
            }
            let msg=if persist {format!("Default thinking level for new sessions: {value}")} else {format!("Thinking level: {}",transcript.thinking)};
            transcript.show_status(&msg);
            Ok(PickOutcome::None)
        }
        crate::selector::Kind::Model => {
            let (provider, model_id) = split_model(value);
            set_model(client,transcript,provider,model_id,Some(persist))?;
            Ok(PickOutcome::None)
        }
        crate::selector::Kind::Tree | crate::selector::Kind::Fork { .. } => {
            let tree = kind == crate::selector::Kind::Tree;
            if tree && persist {
                if transcript.pending_navigation.is_some() {
                    transcript.show_error("A branch summary is already running");
                    return Ok(PickOutcome::None);
                }
                let id = client.send(Intent::NavigateTree {
                    entry_id: value.to_owned(),
                    summarize: Some(true),
                })?;
                transcript.pending_navigation = Some((id, transcript.session_generation));
                transcript.streaming = true;
                return Ok(PickOutcome::None);
            }
            let entry_id = value.to_owned();
            let command = if tree { Intent::NavigateTree { entry_id, summarize: None } }
                else { Intent::Fork { entry_id, share_cache: matches!(kind, crate::selector::Kind::Fork { share_cache: true }) } };
            let id = client.send(command)?;
            let response = wait_response(client, transcript, &id)?;
            if !tree && crate::session_commands::native_picker(client.profile()) {
                let text = response.pointer("/data/text").and_then(Value::as_str).unwrap_or("").to_owned();
                return match crate::session_commands::reconnect_response(&response) {
                    Ok(Some(target)) => Ok(PickOutcome::Reconnect(
                        Transition::to(target).status("Forked to new session").editor(text))),
                    Ok(None) => Ok(PickOutcome::None),
                    Err(error) => { transcript.show_warning(&error); Ok(PickOutcome::None) }
                };
            }
            transcript.apply_response(&response);
            if response["success"] != true || crate::paint::rpc_cancelled(response.get("data")) {
                return Ok(PickOutcome::None);
            }
            refresh_state(client, transcript)?;
            let profile = client.profile().clone();
            let _ = crate::history::replay(client, transcript, &profile)?;
            if tree {
                let notice = crate::paint::prefill_notice(response.get("data"));
                transcript.show_status(notice.as_deref().unwrap_or("Navigated session tree"));
            }
            let text = response
                .get("data")
                .and_then(|data| data.get(if tree { "editorText" } else { "text" }))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok(if !tree {
                PickOutcome::Restore(text)
            } else if text.is_empty() {
                PickOutcome::None
            } else {
                PickOutcome::Offer(text)
            })
        }
        crate::selector::Kind::Resume => {
            let id = client.send(Intent::SwitchSession {
                session_path: value.to_owned(),
                cwd_override: None,
            })?;
            let response = wait_response(client, transcript, &id)?;
            if crate::session_commands::native_picker(client.profile()) {
                return match crate::session_commands::reconnect_response(&response) {
                    Ok(Some(target)) => Ok(PickOutcome::Reconnect(Transition::to(target).status("Resumed session"))),
                    Ok(None) => Ok(PickOutcome::None),
                    Err(error) => { transcript.show_warning(&error); Ok(PickOutcome::None) }
                };
            }
            if let Some(target) = writer_elsewhere(&response, value, transcript) {
                return Ok(PickOutcome::Reconnect(Transition::to(target).status("Resumed session")));
            }
            if let Some(issue) = missing_session_cwd(&response) {
                return Ok(PickOutcome::Overlay(cwd_overlay("resume", value, &issue)));
            }
            transcript.apply_response(&response);
            if response["success"] != true || crate::paint::rpc_cancelled(response.get("data")) {
                return Ok(PickOutcome::None);
            }
            refresh_state(client, transcript)?;
            let profile = client.profile().clone();
            crate::hotkeys::paint_header(transcript, &profile);
            if profile.has(ox_protocol::ui::Capability::Model) {
                crate::hotkeys::paint_model_scope(transcript);
            }
            let catalog = crate::plugins::scan_painter();
            crate::plugins::paint_startup(transcript, &catalog, &profile);
            let _ = crate::history::replay(client, transcript, &profile)?;
            transcript.show_status("Resumed session");
            Ok(PickOutcome::None)
        }
        crate::selector::Kind::Trust => {
            let native=crate::resource_catalog::native_trust::required(client.profile());
            if native { crate::resource_catalog::native_trust::summary(transcript)?; }
            let id = client.send(Intent::SetProjectTrust {
                choice: value.to_owned(),
            })?;
            let response = wait_response(client, transcript, &id)?;
            if response["success"] == false { transcript.apply_response(&response); }
            else {
                if native {
                    crate::resource_catalog::native_trust::accept_mutation(transcript,&response["data"])?;
                }
                let trusted = response.pointer("/data/trusted").and_then(Value::as_bool).ok_or("missing accepted trust decision")?;
                transcript.apply_response(&response);
                transcript.show_status(if trusted { "Saved trust decision: trusted" } else { "Saved trust decision: untrusted" });
            }
            Ok(PickOutcome::None)
        }
        crate::selector::Kind::RuntimeSetup => Ok(PickOutcome::None),
        crate::selector::Kind::Settings
        | crate::selector::Kind::Scoped
        | crate::selector::Kind::Skills
        | crate::selector::Kind::Search
        | crate::selector::Kind::Login
        | crate::selector::Kind::Logout
        | crate::selector::Kind::Key
        | crate::selector::Kind::Host
        | crate::selector::Kind::StopRoot
        | crate::selector::Kind::Help
        | crate::selector::Kind::Menu
        | crate::selector::Kind::RuntimePlugins
        | crate::selector::Kind::Runtimes
        | crate::selector::Kind::Input
        | crate::selector::Kind::Browse
        | crate::selector::Kind::Jev => Ok(PickOutcome::None),
        crate::selector::Kind::Confirm => {
            if value.is_empty() {
                transcript.show_status("Import cancelled");
            } else if crate::session_commands::native_archive(client.profile()) {
                return match crate::session_commands::import_native(client, transcript, value) {
                    Ok(Some(target)) => Ok(PickOutcome::Reconnect(
                        Transition::to(target).record(format!("Session imported from: {value}")))),
                    Ok(None) => Ok(PickOutcome::None),
                    Err(error) => { transcript.show_error(&error); Ok(PickOutcome::None) }
                };
            } else if let Some(path) = value.strip_prefix("resume:") {
                if let Some(target) = resume_with_cwd_override(client, transcript, path)? {
                    return Ok(PickOutcome::Reconnect(Transition::to(target).status("Resumed session")));
                }
            } else if let Some(path) = value.strip_prefix("import:") {
                import_session_with_override(client, transcript, path)?;
            } else if let Some(overlay) = import_session(client, transcript, value)? {
                return Ok(PickOutcome::Overlay(overlay));
            }
            Ok(PickOutcome::None)
        }
    }
}

struct CwdIssue {
    session_cwd: String,
    fallback_cwd: String,
}

fn missing_session_cwd(response: &Value) -> Option<CwdIssue> {
    if response.get("success").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    if response.get("command").and_then(Value::as_str) != Some("switch_session") {
        return None;
    }
    let data = response.get("data")?;
    if data.get("code").and_then(Value::as_str) != Some("missing_session_cwd") {
        return None;
    }
    Some(CwdIssue {
        session_cwd: data
            .get("sessionCwd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        fallback_cwd: data
            .get("fallbackCwd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

fn format_missing_session_cwd_prompt(issue: &CwdIssue) -> String {
    format!(
        "cwd from session file does not exist\n{}\n\ncontinue in current cwd\n{}",
        issue.session_cwd, issue.fallback_cwd
    )
}

fn cwd_overlay(kind: &str, path: &str, issue: &CwdIssue) -> crate::selector::Overlay {
    let cancel = if kind == "resume" {
        "Resume cancelled"
    } else {
        "Import cancelled"
    };
    crate::selector::Overlay::yes_no_status(
        "Session cwd not found",
        &format_missing_session_cwd_prompt(issue),
        &format!("{kind}:{path}"),
        cancel,
    )
}

fn current_cwd() -> Result<String, String> {
    env::current_dir()
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

fn writer_elsewhere(
    response: &Value,
    requested: &str,
    transcript: &mut Transcript,
) -> Option<ox_protocol::ui::SessionReconnect> {
    writer_elsewhere_by(response, requested, transcript, crate::live::writer_root)
}

fn writer_elsewhere_by(
    response: &Value,
    requested: &str,
    transcript: &mut Transcript,
    writer_root: impl FnOnce(&str) -> Result<Option<ox_protocol::ui::SessionReconnect>, String>,
) -> Option<ox_protocol::ui::SessionReconnect> {
    if response["success"] != false
        || !response["error"].as_str().is_some_and(|error| error.contains(ox_protocol::session::LIVE_WRITER_REFUSAL))
    {
        return None;
    }
    writer_root(requested).unwrap_or_else(|error| {
        transcript.show_warning(&error);
        None
    })
}

fn resume_with_cwd_override(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    path: &str,
) -> Result<Option<ox_protocol::ui::SessionReconnect>, String> {
    let cwd = current_cwd()?;
    let id = client.send(Intent::SwitchSession {
        session_path: path.to_owned(),
        cwd_override: Some(cwd),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if let Some(target) = writer_elsewhere(&response, path, transcript) {
        return Ok(Some(target));
    }
    transcript.apply_response(&response);
    if crate::paint::rpc_cancelled(response.get("data")) {
        return Ok(None);
    }
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        return Ok(None);
    }
    refresh_state(client, transcript)?;
    let profile = client.profile().clone();
    crate::hotkeys::paint_header(transcript, &profile);
    if profile.has(ox_protocol::ui::Capability::Model) {
        crate::hotkeys::paint_model_scope(transcript);
    }
    let catalog = crate::plugins::scan_painter();
    crate::plugins::paint_startup(transcript, &catalog, &profile);
    let _ = crate::history::replay(client, transcript, &profile)?;
    transcript.show_status("Resumed session in current cwd");
    Ok(None)
}

fn apply_and_save_setting(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    setting: impl Fn(Option<bool>) -> Intent,
) -> Result<(), String> {
    let id = client.send(setting(None))?;
    let response = wait_response(client, transcript, &id)?;
    transcript.apply_response(&response);
    if response["success"] != true {
        return Ok(());
    }
    request(client, transcript, setting(Some(true)))
}

pub fn apply_setting_rpc(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    id: &str,
    value: &str,
) -> Result<(), String> {
    if id == "resume-rename" {
        return crate::session_commands::rename_selected(client, transcript, value);
    }
    if matches!(id, "autocompact" | "auto-retry") {
        let enabled = match value {
            "true" => true,
            "false" => false,
            _ => return Err("automatic policy must be true or false".into()),
        };
        return if id == "autocompact" {
            apply_and_save_setting(client, transcript, |persist| Intent::SetAutoCompaction {
                enabled,
                persist,
            })
        } else {
            apply_and_save_setting(client, transcript, |persist| Intent::SetAutoRetry {
                enabled,
                persist,
            })
        };
    }
    match id {
        "model-thinking" => {
            let body: Value = serde_json::from_str(value).map_err(|e| e.to_string())?;
            request(
                client,
                transcript,
                Intent::SetModelThinkingLevel {
                    model_key: body["modelKey"].as_str().unwrap_or_default().to_owned(),
                    level: body["level"].as_str().map(str::to_owned),
                    persist: true,
                },
            )
        }
        "transport" => request(
            client,
            transcript,
            Intent::SetTransport {
                transport: value.to_owned(),
            },
        ),
        "http-idle-timeout" => {
            let timeout = match value {
                "30 sec" => Some(30000),
                "1 min" => Some(60000),
                "2 min" => Some(120000),
                "5 min" => Some(300000),
                "disabled" => None,
                _ => return Err("invalid HTTP idle timeout".into()),
            };
            request(
                client,
                transcript,
                Intent::SetHttpIdleTimeout {
                    timeout_ms: timeout,
                },
            )
        }
        "steering-mode" => {
            apply_and_save_setting(client, transcript, |persist| Intent::SetSteeringMode {
                mode: value.to_owned(),
                persist,
            })
        }
        "follow-up-mode" => {
            apply_and_save_setting(client, transcript, |persist| Intent::SetFollowUpMode {
                mode: value.to_owned(),
                persist,
            })
        }
        _ => apply_setting(transcript, id, value),
    }
}

pub fn apply_setting(transcript: &mut Transcript, id: &str, value: &str) -> Result<(), String> {
    if id == "scoped-persist" {
        persist_scoped(value)?;
        transcript.show_status("Model selection saved to settings");
        return Ok(());
    }
    crate::settings::set_display(id, value)?;
    if matches!(id, "theme" | "code-theme" | "color-depth" | "composer-background" | "new-compact") {
        if let Some(problem) = crate::theme::load() {
            transcript.show_error(&problem);
        }
        if id != "composer-background" {
            transcript.refresh_code_theme();
            transcript.refresh_tool_cards();
        }
    }
    if id == "output-view" {
        transcript.output_view = value.to_owned();
        transcript.refresh_tool_cards();
    }
    if id == "output-format" {
        transcript.output_format = value.to_owned();
        transcript.refresh_tool_cards();
    }
    if id == "output-padding" {
        transcript.output_pad = crate::settings::output_pad();
    }
    if id == "tool-output-limit" {
        transcript.tool_output_limit = crate::settings::tool_output_limit();
        transcript.refresh_tool_cards();
    }
    if id == "hide-thinking" {
        transcript.hide_thinking = value == "true";
    }
    if id == "mermaid-rendering" {
        transcript.mermaid_mode = value.to_string();
    }
    if id == "math-rendering" {
        transcript.math_source = value != "true";
    }
    if id == "cache-miss-notices" {
        transcript.show_cache_miss = value == "true";
    }
    Ok(())
}

pub fn scoped_overlay(transcript: &Transcript) -> crate::selector::Overlay {
    crate::selector::Overlay::scoped(scoped_items(&transcript.models))
}

fn persist_scoped(value: &str) -> Result<(), String> {
    if value == "*" {
        return crate::settings::set_enabled_models(None);
    }
    let ids: Vec<String> = value
        .split(',')
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    crate::settings::set_enabled_models(Some(&ids))
}

fn dump_scoped(transcript: &mut Transcript) {
    use crate::{
        paint,
        palette::{self, Style},
        selector::presentation,
    };
    let items = scoped_items(&transcript.models);
    let col_w = items
        .iter()
        .map(|item| paint::cells(&item.label))
        .max()
        .unwrap_or(12)
        .min(38);
    let gap = crate::glyphs::pick(" │ ", " │ ", " | ");
    let coloured = palette::colour_allowed();
    let theme = crate::theme::current();
    let title = if coloured {
        palette::styled_on("Model Configuration", Style::Accent, None, true)
    } else {
        "Model Configuration".to_string()
    };
    let rows = std::iter::once(title).chain(items.into_iter().map(|item| {
        let label = presentation::pad_cell(&item.label, col_w);
        if coloured {
            format!(
                "  {}{}{}",
                palette::styled(&label, Style::Normal),
                palette::styled(gap, Style::Border),
                presentation::paint_value(&item.description, None, false, true, &theme),
            )
        } else {
            format!("  {label}{gap}{}", item.description)
        }
    }));
    transcript.record(rows);
}

fn scoped_items(models: &[(String, String)]) -> Vec<crate::selector::Item> {
    let enabled = crate::settings::enabled_models();
    models
        .iter()
        .map(|(provider, id)| {
            let full = format!("{provider}/{id}");
            let on = enabled
                .as_ref()
                .is_none_or(|list| list.iter().any(|item| item == &full));
            crate::selector::Item {
                value: full,
                label: id.clone(),
                description: if on { "on".into() } else { "off".into() },
                help: provider.clone(),
                ..Default::default()
            }
        })
        .collect()
}

fn context_use(transcript: &Transcript) -> String {
    let usage = match transcript.context_measurement() {
        Some((used,window,threshold)) => {
            let mut s=format!("Last request  {used} / {window} tokens\n{} left before output",window.saturating_sub(used));
            if let Some(threshold)=threshold { s.push_str(&format!("\nAuto-compact threshold  {threshold} tokens")); }
            s
        }
        None => transcript.observed_context_tokens().map_or_else(||"Usage not reported".into(),|n|format!("Last request  {n} tokens · Window unknown")),
    };
    format!("{usage}\nPer-skill token usage is not reported.")
}

pub fn skills_overlay(transcript: &Transcript) -> crate::selector::Overlay {
    let selection = ox_resources::skills::Selection::load(&crate::settings::skills_config());
    let catalog = &transcript.skill_catalog;
    let state = |on: bool| if on { "on" } else { "off" }.to_owned();
    let row = |name: &String, indent: &str| crate::selector::Item {
        value: name.clone(),
        label: format!("{indent}{name}"),
        description: state(!selection.disabled.contains(name)),
        help: catalog.metadata.get(name).map(|(description, _)| format!("{description}\nDescription  {} bytes · Tokens unknown",description.len())).unwrap_or_default(),
        ..Default::default()
    };
    let mut items = vec![crate::selector::Item {
        value: "*".into(),
        label: "All skills".into(),
        description: state(!selection.all_off),
        help: format!("{}\n{}", if catalog.stacks.is_empty() { "Off omits the list and keeps individual choices" }
            else { "Off sends enabled stacks and keeps individual choices" },context_use(transcript)),
        ..Default::default()
    }];
    let mut grouped: Vec<&String> = Vec::new();
    for (name, stack) in &catalog.stacks {
        let at = items.len();
        for member in std::iter::once(name).chain(stack) {
            if catalog.entries.iter().any(|(entry, _)| entry == member) && !grouped.contains(&member) {
                items.push(row(member, "  "));
                grouped.push(member);
            }
        }
        items.insert(at, crate::selector::Item {
            value: format!("stack:{name}"),
            label: format!("{name} stack"),
            description: state(selection.stacks.contains(name)),
            help: format!("Sends the skills under it ({}) while All skills is off", items.len() - at),
            ..Default::default()
        });
    }
    items.extend(catalog.entries.iter().map(|(name, _)| name).filter(|name| !grouped.contains(name)).map(|name| row(name, "")));
    crate::selector::Overlay::skills(items)
}

pub(crate) fn persist_skills(value: &str, transcript: &Transcript) -> Result<String, String> {
    let config = crate::settings::skills_config();
    let mut chosen: ox_resources::skills::Selection = serde_json::from_str(value).map_err(|error| error.to_string())?;
    let shown = |name: &String| transcript.skill_catalog.entries.iter().any(|(entry, _)| entry == name);
    let kept = ox_resources::skills::Selection::load(&config);
    chosen.disabled.extend(kept.disabled.into_iter().filter(|name| !shown(name)));
    chosen.stacks.extend(kept.stacks.into_iter().filter(|name| !transcript.skill_catalog.stacks.iter().any(|(stack, _)| stack == name)));
    chosen.save(&config)?;
    Ok(crate::settings::skills_summary(&chosen))
}

pub fn settings_overlay(transcript: &crate::paint::Transcript, profile: &ox_protocol::ui::HostProfile) -> crate::selector::Overlay {
    let mut items = crate::settings::items();
    if !profile.has(ox_protocol::ui::Capability::Resources) {
        items.retain(|item| item.value != "skills");
    }
    if let Some(item) = items.iter_mut().find(|item| item.value == "card-design") {
        item.description = crate::card_designs::active_label(transcript);
    }
    if let Some(item) = items.iter_mut().find(|item| item.value == "auto-retry") {
        item.description = transcript.auto_retry_enabled.to_string();
    }
    for item in &mut items {
        if item.value == "transport" {
            project_transport_setting(item, transcript);
        } else if item.value == "http-idle-timeout" {
            item.description = transcript.http_timeout_display();
            item.help = "Maximum idle gap between response body chunks. Resets when you quit.".into();
        }
    }
    for item in &mut items {
        let all = match item.value.as_str() {
            "steering-mode" => Some(transcript.steering_all),
            "follow-up-mode" => Some(transcript.follow_up_all),
            _ => None,
        };
        if let Some(all) = all {
            item.description = if all { "all" } else { "one-at-a-time" }.into();
            item.help.push_str(" Saved for subsequent launches.");
        }
    }
    if let Some(item) = items.iter_mut().find(|item| item.value == "autocompact") {
        item.description = transcript.auto_compaction_enabled().to_string();
        item.help = "Compact before model requests when context gets too large. Saved for subsequent launches.".into();
    }
    for item in &mut items { project_settings_persistence(item, transcript); }
    for item in items.iter_mut().filter(|item|matches!(item.value.as_str(),"autocompact"|"skills")) {
        item.help.push_str(&format!("\n\n{}",context_use(transcript)));
    }
    let mut overlay = crate::selector::Overlay::settings_with_models(items, &transcript.models);
    overlay.accept_model_defaults(&transcript.saved_defaults);
    overlay
}

fn project_settings_persistence(item: &mut crate::selector::Item, transcript: &Transcript) {
    if !matches!(item.value.as_str(), "auto-retry" | "autocompact" | "steering-mode" | "follow-up-mode" | "transport" | "http-idle-timeout") {
        return;
    }
    let Some(persistence) = transcript.settings_persistence else { return; };
    item.help = item.help.replace(" Saved for subsequent launches.", "").replace(" Resets when you quit.", "");
    match persistence {
        ox_protocol::ui::SettingsPersistence::Session => item.help.push_str(" Saved for this session, including after reopening."),
        ox_protocol::ui::SettingsPersistence::Unknown => item.help.push_str(" Persistence scope is not confirmed by this host."),
    }
    if !matches!(item.value.as_str(), "steering-mode" | "follow-up-mode")
        && transcript.settings_applies_to == Some(ox_protocol::ui::SettingsAppliesTo::NextRequest)
    {
        item.help.push_str(" Applies to the next request.");
    }
}

fn project_transport_setting(item: &mut crate::selector::Item, transcript: &Transcript) {
    item.description = transcript.transport.clone();
    match &transcript.supported_transports {
        None => {
            item.help = "Current provider transport. This host does not report supported choices; legacy choices are shown. Resets when you quit.".into();
        }
        Some(supported) => {
            item.choices = supported.clone();
            item.help = if supported.is_empty() {
                "Current transport is shown; this host provided no valid selectable transports. Changing transport is disabled.".into()
            } else if !supported.contains(&transcript.transport) {
                format!("Current transport is not in this provider's supported list. Choose from: {}. No change is made until selection.", supported.join(", "))
            } else {
                format!("Supported by the selected provider: {}. Resets when you quit.", supported.join(", "))
            };
        }
    }
}

pub fn tree_overlay(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<Option<crate::selector::Overlay>, String> {
    let (items, leaf) = load_tree_items(client, transcript)?;
    if items.is_empty() {
        transcript.show_status("No entries in session");
        return Ok(None);
    }
    Ok(Some(crate::selector::Overlay::tree(
        items,
        &leaf,
        &crate::settings::tree_filter_mode(),
    )))
}

pub fn import_overlay(path: &str) -> crate::selector::Overlay {
    crate::selector::Overlay::yes_no(
        "Import session",
        &format!("Replace current session with {path}?"),
        path,
    )
}

pub fn native_import_overlay(path: &str) -> crate::selector::Overlay {
    crate::selector::Overlay::yes_no(
        "Import session",
        &format!("Import {path} into a new session and open it?"),
        path,
    )
}

pub fn fork_overlay(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    share_cache: bool,
) -> Result<Option<crate::selector::Overlay>, String> {
    let items = load_fork_items(client, transcript)?;
    if items.is_empty() {
        transcript.show_status("No messages to fork from");
        return Ok(None);
    }
    let current = items
        .last()
        .map(|item| item.value.clone())
        .unwrap_or_default();
    Ok(Some(crate::selector::Overlay::fork(items, &current, share_cache)))
}

pub fn trust_overlay(transcript: &Transcript, profile: &ox_protocol::ui::HostProfile) -> Result<crate::selector::Overlay, String> {
    if crate::resource_catalog::native_trust::required(profile) {
        return crate::resource_catalog::native_trust::overlay(transcript);
    }
    let cwd = PathBuf::from(&transcript.cwd);
    Ok(crate::selector::Overlay::trust(crate::trust::trust_options(&cwd), &cwd))
}

pub fn resume_overlay(transcript: &Transcript) -> crate::selector::Overlay {
    let all = crate::sessions::list_all_resume_items();
    crate::selector::Overlay::resume(
        crate::sessions::list_current_resume_items(Path::new(&transcript.cwd), &all),
        all,
    )
}

fn dump_tree(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    let (items, _) = load_tree_items(client, transcript)?;
    if items.is_empty() {
        transcript.show_status("No entries in session");
        return Ok(());
    }
    transcript.record(
        items
            .into_iter()
            .map(|item| format!("{} {}", item.label.trim(), item.value)),
    );
    Ok(())
}

fn dump_fork(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    let items = load_fork_items(client, transcript)?;
    if items.is_empty() {
        transcript.show_status("No messages to fork from");
        return Ok(());
    }
    transcript.record(
        items
            .into_iter()
            .map(|item| format!("{} {}", item.value, item.label)),
    );
    Ok(())
}

fn dump_trust(transcript: &mut Transcript) {
    let cwd = PathBuf::from(&transcript.cwd);
    transcript.record(
        crate::trust::trust_options(&cwd)
            .into_iter()
            .map(|item| item.label),
    );
}

fn dump_settings(transcript: &mut Transcript) {
    transcript.record(crate::settings::dump_lines());
}

fn export_session(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    arg: &str,
) -> Result<(), String> {
    if Path::new(arg)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
    {
        return export_jsonl(client, transcript, arg);
    }
    if Path::new(arg)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        let profile = client.profile();
        let journal = match &profile.history {
            ox_protocol::ui::History::JournalFile { path } => Some(Path::new(path).to_path_buf()),
            _ => None,
        };
        let (id, cwd) = (profile.session.id.clone(), profile.session.cwd.clone());
        return export_markdown(transcript, &id, journal.as_deref(), &cwd, arg);
    }
    request(
        client,
        transcript,
        Intent::ExportHtml {
            output_path: (!arg.is_empty()).then(|| arg.to_owned()),
        },
    )
}

fn export_markdown(
    transcript: &mut Transcript,
    session_id: &str,
    journal: Option<&Path>,
    cwd: &str,
    arg: &str,
) -> Result<(), String> {
    use crate::term::controller::canonical_save::ox_document;
    let dest = resolve_export_path(arg)?;
    let written = ox_document(session_id, cwd, journal)
        .and_then(|body| fs::write(&dest, body).map_err(|error| error.to_string()));
    match written {
        Ok(()) => transcript.record(vec![format!("Session exported to: {}", dest.display())]),
        Err(error) => transcript.show_error(&format!("Export failed: {error}")),
    }
    Ok(())
}

fn share_session(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    let bin = env::var("OX_SHARE_BIN").unwrap_or_else(|_| "gh".into());
    let dest = env::temp_dir().join(format!("ox-share-{}.html", std::process::id()));
    let id = client.send(Intent::ExportHtml {
        output_path: Some(dest.display().to_string()),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        let err = response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Unknown error");
        transcript.show_error(&format!("Failed to export session: {err}"));
        let _ = fs::remove_file(&dest);
        return Ok(());
    }
    if !dest.is_file() {
        transcript.show_error("Failed to export session: Unknown error");
        return Ok(());
    }
    let output = Command::new(&bin)
        .args(["gist", "create", "--public=false"])
        .arg(&dest)
        .output();
    let _ = fs::remove_file(&dest);
    match output {
        Err(_) => {
            transcript.show_error(
                "OX could not find gh. Get the GitHub CLI at https://cli.github.com/",
            );
        }
        Ok(output) if !output.status.success() => {
            let err = String::from_utf8_lossy(&output.stderr);
            let err = err.trim();
            if err.contains("not logged") || err.contains("auth") {
                transcript.show_error("Sign in to GitHub with 'gh auth login' and try again.");
            } else {
                transcript.show_error(&format!(
                    "Failed to create gist: {}",
                    if err.is_empty() { "Unknown error" } else { err }
                ));
            }
        }
        Ok(output) => {
            let url = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if url.is_empty() {
                transcript.show_error("Failed to parse gist ID from gh output");
            } else {
                transcript.record(vec![share_success_status(&url)]);
            }
        }
    }
    Ok(())
}

#[must_use]
pub(crate) fn share_success_status(gist_url: &str) -> String {
    const READABLE: &str = "anyone with this address can read it, command output included";
    let gist_id = gist_url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    match env::var("OX_SHARE_VIEWER_URL") {
        Ok(base) if !base.trim().is_empty() && !gist_id.is_empty() => {
            let base = base.trim().trim_end_matches('/');
            format!("Share URL: {base}#{gist_id} · {READABLE}\nGist: {gist_url}")
        }
        _ => format!("Share URL: {gist_url} · {READABLE}"),
    }
}

fn paint_reloading(transcript: &mut Transcript) {
    transcript.record([
        String::new(),
        "Reloading display settings, skills, and prompt templates. Context files refresh on the next request."
            .to_string(),
    ]);
}

fn reload_resources(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    paint_reloading(transcript);
    transcript.hide_thinking = crate::settings::hide_thinking();
    transcript.mermaid_mode = crate::settings::mermaid_mode();
    transcript.math_source = !crate::settings::math_rendering();
    crate::resource_catalog::request(client, transcript, true)?;
    Ok(())
}

const NO_DEVICE_COLS: u16 = 80;
const NO_DEVICE_ROWS: u16 = 24;

pub(crate) fn dump_debug(
    _client: &mut RuntimeClient,
    transcript: &mut Transcript,
    view: Viewport,
    device: DeviceInfo,
) -> Result<(), String> {
    let frame = frame_line(device, view);
    dump_debug_at(transcript, view.cols, view.rows, &frame);
    Ok(())
}

fn dump_debug_at(transcript: &mut Transcript, cols: u16, rows: u16, frame: &str) {
    let dir = crate::sessions::agent_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("ox-debug.log");
    let mut body = String::new();
    body.push_str(&format!("Debug output at {}\n", iso_stamp()));
    body.push_str(&format!("Terminal: {cols}x{rows}\n"));
    body.push_str(&format!("Frame: {frame}\n"));
    body.push_str(&format!("Total lines: {}\n\n", transcript.lines().len()));
    body.push_str(&format!(
        "Streaming: {}\nSession generation: {}\n",
        transcript.streaming, transcript.session_generation
    ));
    body.push_str("=== Rendered line widths (content omitted) ===\n");
    for (idx, line) in transcript.lines().iter().enumerate() {
        let width = crate::paint::cells(line);
        body.push_str(&format!("[{idx}] (w={width})\n"));
    }
    body.push('\n');
    match fs::write(&path, body) {
        Ok(()) => {
            transcript.record([
                String::new(),
                " ✓ Debug log written".to_string(),
                path.display().to_string(),
            ]);
        }
        Err(error) => transcript.show_error(&error.to_string()),
    }
}

fn iso_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = i64::try_from(dur.as_secs()).unwrap_or(0);
    let millis = dur.subsec_millis();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u64;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_unix_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z")
}

fn civil_from_unix_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = i32::try_from(i64::from(yoe) + era * 400).unwrap_or(1970);
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

fn import_session(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    arg: &str,
) -> Result<Option<crate::selector::Overlay>, String> {
    if arg.is_empty() {
        transcript.show_error("Usage: /import <path.jsonl>");
        return Ok(None);
    }
    let src = resolve_export_path(arg)?;
    if !src.is_file() {
        transcript.show_error(&format!(
            "Failed to import session: file not found: {}",
            src.display()
        ));
        return Ok(None);
    }
    switch_imported(client, transcript, &src, None)
}

fn import_session_with_override(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    arg: &str,
) -> Result<(), String> {
    let src = resolve_export_path(arg)?;
    let cwd = current_cwd()?;
    let _ = switch_imported(client, transcript, &src, Some(&cwd))?;
    Ok(())
}

fn switch_imported(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    src: &std::path::Path,
    cwd_override: Option<&str>,
) -> Result<Option<crate::selector::Overlay>, String> {
    let id = client.send(Intent::ImportJsonl {
        input_path: src.display().to_string(),
        cwd: cwd_override.map(str::to_owned),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if cwd_override.is_none() {
        if let Some(issue) = missing_session_cwd(&response) {
            return Ok(Some(cwd_overlay(
                "import",
                &src.display().to_string(),
                &issue,
            )));
        }
    }
    transcript.apply_response(&response);
    if response.get("success").and_then(Value::as_bool) == Some(false)
        || crate::paint::rpc_cancelled(response.get("data"))
    {
        return Ok(None);
    }
    refresh_state(client, transcript)?;
    let profile = client.profile().clone();
    crate::hotkeys::paint_header(transcript, &profile);
    if profile.has(ox_protocol::ui::Capability::Model) {
        crate::hotkeys::paint_model_scope(transcript);
    }
    let catalog = crate::plugins::scan_painter();
    crate::plugins::paint_startup(transcript, &catalog, &profile);
    let _ = crate::history::replay(client, transcript, &profile)?;
    transcript.record(vec![format!("Session imported from: {}", src.display())]);
    Ok(None)
}

fn export_jsonl(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    arg: &str,
) -> Result<(), String> {
    if crate::session_commands::native_archive(client.profile()) {
        if let Err(error) = crate::session_commands::export_native(client, transcript, arg) {
            transcript.show_error(&error);
        }
        return Ok(());
    }
    let dest = resolve_export_path(arg)?;
    let id = client.send(Intent::ExportJsonl {
        output_path: dest.display().to_string(),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        transcript.apply_response(&response);
        return Ok(());
    }
    transcript.record(vec![format!("Session exported to: {}", dest.display())]);
    Ok(())
}

fn resolve_export_path(arg: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(arg);
    if path.is_absolute() {
        return Ok(path);
    }
    Ok(env::current_dir()
        .map_err(|error| error.to_string())?
        .join(path))
}

pub(crate) fn copy_last(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    flash: bool,
) -> Result<(), String> {
    copy_last_by(client, transcript, flash, queue_clipboard)
}

fn copy_last_by(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    flash: bool,
    copy: impl FnOnce(&mut Transcript, &str) -> Result<bool, String>,
) -> Result<(), String> {
    if let Some(error) = transcript.last_error.clone() {
        match copy(transcript, &error) {
            Ok(true) => paint_copy_ok(transcript, flash),
            Ok(false) => transcript.show_status(crate::clipboard::TERMINAL_QUEUED),
            Err(error) => transcript.show_error(&error),
        }
        return Ok(());
    }
    let id = client.send(Intent::GetLastAssistantText)?;
    let response = wait_response(client, transcript, &id)?;
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        transcript.apply_response(&response);
        return Ok(());
    }
    let raw = response
        .get("data")
        .and_then(|data| data.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let projected = ox_output::visible_assistant_text(raw, false);
    let text = if !raw.is_empty() && projected.trim().is_empty() {
        transcript.last_assistant_source.clone()
    } else {
        projected.into_owned()
    };
    if text.is_empty() {
        transcript.show_error("No agent messages to copy yet.");
        return Ok(());
    }
    match copy(transcript, &text) {
        Ok(true) => paint_copy_ok(transcript, flash),
        Ok(false) => transcript.show_status(crate::clipboard::TERMINAL_QUEUED),
        Err(error) => transcript.show_error(&error),
    }
    Ok(())
}

fn paint_copy_ok(transcript: &mut Transcript, flash: bool) {
    transcript.show_status(if flash {
        "Copied!"
    } else {
        "Copied last agent message to clipboard"
    });
}

pub(crate) fn write_clipboard(text: &str) -> Result<crate::clipboard::CopyRequest, String> {
    if let Ok(path) = env::var("OX_COPY_PATH") {
        if !path.is_empty() {
            return fs::write(path, text).map(|_| crate::clipboard::CopyRequest::Native)
                .map_err(|error| error.to_string());
        }
    }
    crate::clipboard::write_text(text)
}

fn queue_clipboard(transcript: &mut Transcript, text: &str) -> Result<bool, String> {
    match write_clipboard(text)? {
        crate::clipboard::CopyRequest::Native => Ok(true),
        crate::clipboard::CopyRequest::Terminal(copy) => {
            use std::io::IsTerminal;
            if !std::io::stdout().is_terminal() {
                return Err("terminal clipboard requires an active terminal".into());
            }
            transcript.pending_terminal_copy = Some(copy);
            Ok(false)
        }
    }
}

fn dump_resume(transcript: &mut Transcript) {
    let items = crate::sessions::list_resume_items();
    if items.is_empty() {
        transcript.record(["No sessions".to_string()]);
        return;
    }
    transcript.record(
        items
            .into_iter()
            .map(|item| format!("{} {}", item.label, item.description)),
    );
}

fn load_fork_items(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<Vec<crate::selector::Item>, String> {
    let id = client.send(Intent::GetForkMessages)?;
    let response = wait_response(client, transcript, &id)?;
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        transcript.apply_response(&response);
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    if let Some(messages) = response
        .get("data")
        .and_then(|data| data.get("messages"))
        .and_then(Value::as_array)
    {
        for message in messages {
            let Some(entry_id) = message.get("entryId").and_then(Value::as_str) else {
                continue;
            };
            let text = message.get("text").and_then(Value::as_str).unwrap_or("");
            let snippet: String = text.replace('\n', " ").chars().take(40).collect();
            let selected=&message["modelSelection"];
            let model=selected["model"].as_str().filter(|id| !id.is_empty()).unwrap_or("Unknown");
            let provider=selected["provider"].as_str().filter(|id|!id.is_empty()).unwrap_or("Unknown");
            let effort=selected["thinking"].as_str().filter(|level|!level.is_empty()).unwrap_or("Unknown");
            items.push(crate::selector::Item {
                value: entry_id.to_string(),
                label: snippet,
                description: model.to_owned(),
                help:format!("Model  {model}\nProvider  {provider}\nEffort  {effort}\nKeep earlier history. Restore this draft.\n\nEntry  {entry_id}"),
                copy: text.to_string(),
                ..Default::default()
            });
        }
    }
    Ok(items)
}

fn load_tree_items(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<(Vec<crate::selector::Item>, String), String> {
    let id = client.send(Intent::GetTree)?;
    let response = wait_response(client, transcript, &id)?;
    if response.get("success").and_then(Value::as_bool) == Some(false) {
        transcript.apply_response(&response);
        return Ok((Vec::new(), String::new()));
    }
    let read = TreeData::from_value(response.get("data").unwrap_or(&Value::Null));
    let mut items = Vec::new();
    if let Some(tree) = &read.tree {
        flatten_tree(tree, 0, &mut items);
    }
    Ok((items, read.leaf().to_string()))
}

fn flatten_tree(nodes: &[Value], depth: usize, out: &mut Vec<crate::selector::Item>) {
    for (node, node_depth) in crate::session_tree::Index::new(nodes).preorder() {
        let entry = node.get("entry").cloned().unwrap_or(Value::Null);
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let label = node
            .get("label")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| tree_preview(&entry));
        let indent = "  ".repeat(depth.saturating_add(node_depth).min(12));
        let named = node
            .get("label")
            .or_else(|| entry.get("label"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        out.push(crate::selector::Item {
            value: id,
            label: format!("{indent}{label}"),
            tree_role: Some(
                entry
                    .pointer("/message/role")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| entry["type"].as_str().unwrap_or(""))
                    .to_string(),
            ),
            description: String::new(),
            copy: entry_copy_text(&entry),
            help: named,
            ..Default::default()
        });
    }
}

fn entry_copy_text(entry: &Value) -> String {
    let typ = entry.get("type").and_then(Value::as_str).unwrap_or("");
    let raw = match typ {
        "compaction" | "branch_summary" => entry
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        "custom_message" => content_text(entry.get("content")),
        _ => {
            let role = entry
                .pointer("/message/role")
                .and_then(Value::as_str)
                .unwrap_or("");
            if role == "bashExecution" {
                entry
                    .pointer("/message/command")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                let mut text = content_text(entry.pointer("/message/content"));
                if text.trim().is_empty() && role == "assistant" {
                    text = entry
                        .pointer("/message/errorMessage")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                }
                text
            }
        }
    };
    raw.trim().to_string()
}

fn content_text(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(text) = content.as_str() {
        return text.to_string();
    }
    content
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| {
                    if part.get("type").and_then(Value::as_str) == Some("text") {
                        part.get("text").and_then(Value::as_str)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

pub fn copy_selection_text(transcript: &mut Transcript, text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    match queue_clipboard(transcript, text) {
        Ok(true) => transcript.show_status("Copied!"),
        Ok(false) => transcript.show_status(crate::clipboard::TERMINAL_QUEUED),
        Err(error) => transcript.show_error(&error),
    }
    Ok(())
}

pub fn copy_selected_overlay(
    transcript: &mut Transcript,
    text: Option<&str>,
) -> Result<(), String> {
    let Some(text) = text.filter(|value| !value.trim().is_empty()) else {
        transcript.show_error("There is no text in this selection.");
        return Ok(());
    };
    match queue_clipboard(transcript, text) {
        Ok(true) => transcript.show_status("Copied selected message to clipboard"),
        Ok(false) => transcript.show_status(crate::clipboard::TERMINAL_QUEUED),
        Err(error) => transcript.show_error(&error),
    }
    Ok(())
}

fn tree_preview(entry: &Value) -> String {
    let role = entry
        .pointer("/message/role")
        .and_then(Value::as_str)
        .unwrap_or(entry.get("type").and_then(Value::as_str).unwrap_or("entry"));
    let text = entry
        .pointer("/message/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or("");
    let snippet: String = text.chars().take(40).collect();
    if snippet.is_empty() {
        role.to_string()
    } else {
        format!("{role} {snippet}")
    }
}

fn split_slash(text: &str) -> (&str, &str) {
    let rest = text.trim_start_matches('/');
    match rest.split_once(char::is_whitespace) {
        Some((name, arg)) => (name, arg.trim()),
        None => (rest, ""),
    }
}

fn split_model(arg: &str) -> (&str, &str) {
    match arg.split_once('/') {
        Some((provider, model_id)) => (provider, model_id),
        None => ("xai", arg),
    }
}

#[must_use]
pub fn path_command_argument(arg: &str) -> &str {
    let arg = arg.trim_start();
    if arg.is_empty() {
        return arg;
    }
    let first = arg.as_bytes()[0];
    if first == b'"' || first == b'\'' {
        let quote = first as char;
        if let Some(end) = arg[1..].find(quote) {
            return &arg[1..1 + end];
        }
        return "";
    }
    match arg.split_once(char::is_whitespace) {
        Some((path, _)) => path,
        None => arg,
    }
}

#[must_use]
#[allow(dead_code)]
pub fn exact_login_match<'a>(providers: &'a [(String, String)], spec: &str) -> Option<&'a str> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.to_ascii_lowercase();
    let by_id: Vec<&(String, String)> = providers
        .iter()
        .filter(|(id, _)| id.to_ascii_lowercase() == normalized)
        .collect();
    if let Some((id, _)) = by_id.first() {
        if by_id.iter().all(|(other, _)| other == id) {
            return Some(id.as_str());
        }
        return None;
    }
    let by_name: Vec<&(String, String)> = providers
        .iter()
        .filter(|(_, name)| name.to_ascii_lowercase() == normalized)
        .collect();
    if let Some((id, _)) = by_name.first() {
        if by_name.iter().all(|(other, _)| other == id) {
            Some(id.as_str())
        } else {
            None
        }
    } else {
        None
    }
}

enum ModelTextDecision {
    Pick(String),
    Cycle,
    Set{provider:String,model_id:String},
    SetAndThinking{provider:String,model_id:String,level:String},
    Refuse(String),
}

fn model_text_decision(tty:bool,arg:&str,models:&[(String,String)])->ModelTextDecision {
    let arg=arg.trim();
    if arg.is_empty() {
        return if tty {ModelTextDecision::Pick(String::new())}else{ModelTextDecision::Cycle};
    }
    if let Some((provider,model_id))=exact_model_match(models,arg) {
        return ModelTextDecision::Set{provider:provider.into(),model_id:model_id.into()};
    }
    if let Some((provider,model_id,level))=model_and_level(models,arg) {
        return ModelTextDecision::SetAndThinking{provider,model_id,level};
    }
    if tty {ModelTextDecision::Pick(arg.into())}
    else {ModelTextDecision::Refuse(format!("unknown or ambiguous model {arg}; use provider/id"))}
}

fn model_and_level(models:&[(String,String)],reference:&str)->Option<(String,String,String)> {
    let reference=reference.trim();
    if models.iter().any(|(provider,id)|reference.eq_ignore_ascii_case(id)||reference.eq_ignore_ascii_case(&format!("{provider}/{id}"))) {return None;}
    let (model,level)=reference.rsplit_once(':')?;
    if level.is_empty()||level.len()>32{return None;}
    let (provider,id)=exact_model_match(models,model)?;
    Some((provider.into(),id.into(),level.into()))
}

pub fn exact_model_match<'a>(
    models: &'a [(String, String)],
    reference: &str,
) -> Option<(&'a str, &'a str)> {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.to_ascii_lowercase();
    let canonical: Vec<&(String, String)> = models
        .iter()
        .filter(|(provider, id)| format!("{provider}/{id}").to_ascii_lowercase() == normalized)
        .collect();
    if canonical.len() == 1 {
        return Some((canonical[0].0.as_str(), canonical[0].1.as_str()));
    }
    if canonical.len() > 1 {
        return None;
    }
    if let Some((provider, model_id)) = trimmed.split_once('/') {
        let provider = provider.trim();
        let model_id = model_id.trim();
        if !provider.is_empty() && !model_id.is_empty() {
            let matches: Vec<&(String, String)> = models
                .iter()
                .filter(|(p, id)| {
                    p.eq_ignore_ascii_case(provider) && id.eq_ignore_ascii_case(model_id)
                })
                .collect();
            if matches.len() == 1 {
                return Some((matches[0].0.as_str(), matches[0].1.as_str()));
            }
            if matches.len() > 1 {
                return None;
            }
        }
    }
    let id_matches: Vec<&(String, String)> = models
        .iter()
        .filter(|(_, id)| id.eq_ignore_ascii_case(&normalized))
        .collect();
    if id_matches.len() == 1 {
        Some((id_matches[0].0.as_str(), id_matches[0].1.as_str()))
    } else {
        None
    }
}

