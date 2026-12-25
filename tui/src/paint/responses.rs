use super::{json_u64, rpc_cancelled, Transcript};
use ox_protocol::ui::{AvailableModelsData, BashData, QueueSnapshot, SessionStatsData, StateData};
use serde_json::Value;
use crate::ui::card_design::{Completeness, State as CardState};

pub(super) fn bash_completeness(data: Option<&Value>, has_output: bool, retained_output: &str) -> Completeness {
    if data.and_then(|value| value.get("truncated")).and_then(Value::as_bool) == Some(true) {
        Completeness::Truncated("host output bound".into())
    } else if has_output {
        Completeness::Complete
    } else if !retained_output.is_empty() {
        Completeness::Partial
    } else {
        Completeness::Unavailable("output not recorded".into())
    }
}

pub(crate) fn prefill_notice(data: Option<&Value>) -> Option<String> {
    let data = data.filter(|data| data.get("editorText").is_none())?;
    let reason = match data.get("editorPrefillCode")?.as_str()? {
        "target_text_exceeds_prefill_limit" => "is too long to put in the editor".to_owned(),
        "target_text_unreadable" => "could not be read".to_owned(),
        code => format!("was not handed back ({code})"),
    };
    Some(format!("The selected message's text {reason}; the editor keeps its draft"))
}

impl Transcript {
    fn pending_model_label(value: &Value) -> Option<String> {
        let id = value["id"].as_str().or_else(||value["model"].as_str())?;
        let mut label = value["provider"].as_str().filter(|p|!p.is_empty())
            .map_or_else(||id.to_owned(), |provider|format!("{provider}/{id}"));
        if value["persist"]==true { label = format!("Default {label}"); }
        Some(label)
    }

    fn observe_model(
        &mut self,
        provider: Option<&str>,
        model: Option<&str>,
        window: Option<u64>,
        threshold: Option<u64>,
    ) {
        if model.is_some() || provider.is_some() || window.is_some() {
            self.auto_compaction_threshold_tokens = threshold;
        }
        if model.is_some_and(|id| id != self.model)
            || provider.is_some_and(|provider| provider != self.model_provider)
        {
            self.last_context_tokens = None;
            self.context_window = 0;
        }
        if let Some(provider) = provider {
            self.model_provider = provider.to_owned();
        }
        if let Some(model) = model {
            self.model = model.to_owned();
        }
        if let Some(window) = window {
            self.context_window = window;
        }
        let used = (self.model_provider.clone(), self.model.clone());
        if !used.1.is_empty() && self.recent_models.first() != Some(&used) {
            self.recent_models.retain(|known| *known != used);
            self.recent_models.insert(0, used);
        }
    }

    fn model_queued(&mut self, data: &Value) {
        self.refresh_model_after_turn = true;
        if let Some(change) = data.get("pendingSetting") {
            if let Some(label) = Self::pending_model_label(change) { self.queued_models.push(label); }
        } else {
            self.queued_models = Self::pending_model_label(data).into_iter().collect();
        }
        self.show_status(&self.queued_models.last().map_or_else(||"Model change queued for the next turn".into(),
            |model|format!("After reply  {model}")));
    }

    pub fn apply_response(&mut self, event: &Value) {
        if self.turn_response_id.as_deref().is_some_and(|id|event["id"].as_str()==Some(id)) {
            self.turn_response_id=None;
            self.turn_response=Some(event.clone());
            return;
        }
        if event["command"] == "set_project_trust" && event["data"].get("sessionId").is_some()
            && (event["data"]["sessionId"] != self.session_id
                || event["data"]["sessionGeneration"].as_u64() != Some(self.session_generation)) { return; }
        if matches!(event["command"].as_str(), Some("get_skills" | "get_templates")) {
            crate::resource_catalog::apply(self, event);
            return;
        }
        if event["success"] == true && matches!(event["command"].as_str(), Some("set_project_trust" | "set_skill_paths" | "set_template_paths")) {
            self.skill_catalog.generation = None;
            self.template_catalog.generation = None;
            if event["command"] == "set_project_trust" {
                self.skill_catalog.pending = None;
                self.template_catalog.pending = None;
            }
        }
        self.settle_submitted_draft(event);
        let navigation = self.pending_navigation.as_ref()
            .filter(|(id, _)| event["id"].as_str() == Some(id.as_str())).map(|(_, generation)| *generation);
        if navigation.is_some() { self.pending_navigation = None; }
        if let Some(generation) = event
            .pointer("/data/sessionGeneration")
            .and_then(Value::as_u64)
        {
            if generation < self.session_generation {
                return;
            }
            self.session_generation = generation;
        }
        if let Some(expected) = navigation {
            if event["success"] == false && expected != self.session_generation { return; }
            self.clear_busy();
            if event["success"] == true && !rpc_cancelled(event.get("data")) {
                self.navigation_refresh = Some((self.session_generation,
                    event.pointer("/data/editorText").and_then(Value::as_str).unwrap_or("").into()));
                self.navigation_notice = prefill_notice(event.get("data"));
            }
        }
        let bash_rpc_error = event["command"] == "bash"
            && event.get("error").and_then(Value::as_str).is_some_and(|error| !error.trim().is_empty());
        if event.get("success").and_then(Value::as_bool) == Some(false) || bash_rpc_error {
            let err = event
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("failed");
            let cmd = event.get("command").and_then(Value::as_str).unwrap_or("");
            if cmd == "submit_queued" {
                self.show_error(&format!("{err}; Alt+Up restores retained drafts"));
            } else if cmd == "bash" {
                let data = event.get("data");
                let bash = BashData::from_value(data.unwrap_or(&Value::Null));
                let has_output = bash.output.is_some();
                if let Some(output) = bash.output { self.bash_output = output; }
                self.bash_running = false;
                self.work.finish_transient(&format!("user-bash:{}", self.bash_card_serial), crate::work::zone::Outcome::Failure);
                self.bash_cancelled = bash.cancelled == Some(true);
                self.bash_exit = bash.exit_code;
                self.bash_duration_ms = bash.duration_ms;
                self.bash_outcome = Some(CardState::Failed);
                self.bash_completeness = Some(bash_completeness(data, has_output, &self.bash_output));
                self.operation_failed = true;
                self.rebuild_bash_card();
                self.show_error(&format!("Bash command failed: {err}"));
            } else if cmd=="prompt" || cmd=="retry" {
                if self.last_error.as_deref()!=Some(err) {
                    self.show_request_failure(err,self.pending_failure_status);
                }
            } else if cmd!="compact" || self.compaction_error.take().as_deref()!=Some(err) {
                self.show_error(err);
            }
            if cmd == "prompt" {
                self.clear_busy();
            }
            return;
        }
        let cmd = event.get("command").and_then(Value::as_str).unwrap_or("");
        let data = event.get("data");
        if let Some(defaults) = data.and_then(|value| value.get("savedDefaults")) {
            self.saved_defaults = defaults.clone();
        }
        let state = StateData::from_value(data.unwrap_or(&Value::Null));
        if let Some(data)=data.filter(|value|value.get("planMode").is_some()) {
            if data["planMode"]==true&&data["planDocument"].is_object() {
                self.apply(serde_json::json!({"type":"plan_proposed","document":data["planDocument"]}));
            } else {self.pending_plan=None;}
        }
        if let Some(configured)=&state.configured_thinking {self.configured_thinking=Some(configured.clone());}
        if let Some(kind)=data.and_then(|value|value["credentialKind"].as_str()) {
            self.credential_kind=Some(kind.into());
        }
        if cmd == "get_state" || state.supported_transports.is_some() {
            self.supported_transports = state.supported_transports.clone();
        }
        if cmd == "get_state" || state.settings_persistence.is_some() {
            self.settings_persistence = state.settings_persistence;
        }
        if cmd == "get_state" || state.settings_applies_to.is_some() {
            self.settings_applies_to = state.settings_applies_to;
        }
        if matches!(cmd, "get_state" | "set_auto_retry") {
            if let Some(enabled) = state.auto_retry_enabled {
                self.auto_retry_enabled = enabled;
            }
        }
        if matches!(cmd, "get_state" | "set_transport" | "set_http_idle_timeout") {
            if let Some(transport) = &state.transport {
                self.transport = transport.clone();
            }
            if let Some(timeout) = state.http_idle_timeout_ms {
                self.http_idle_timeout_ms = timeout;
            }
        }
        if matches!(cmd, "get_state" | "set_steering_mode" | "set_follow_up_mode") {
            if let Some(mode) = state.steering_mode.as_deref() {
                if matches!(mode, "all" | "one-at-a-time") { self.steering_all = mode == "all"; }
            }
            if let Some(mode) = state.follow_up_mode.as_deref() {
                if matches!(mode, "all" | "one-at-a-time") { self.follow_up_all = mode == "all"; }
            }
        }
        match cmd {
            "set_auto_compaction" => {
                if let Some(enabled) = state.auto_compaction_enabled {
                    self.auto_compact = enabled;
                    self.auto_compaction_threshold_tokens = state.auto_compaction_threshold_tokens;
                }
            }
            "loop"=>{
                if let Some(data)=data {
                    self.work.set_loop_state(data,self.session_generation);
                    if data["active"]!=true {
                        self.show_status(data["reason"].as_str().unwrap_or("Loop is inactive"));
                    }
                }
            }
            "get_state" => {
                if let Some(loop_state)=data.and_then(|data|data.get("loopState")) {
                    self.work.set_loop_state(loop_state,self.session_generation);
                }
                if let Some(cwd) = &state.cwd {
                    if *cwd != self.cwd {
                        self.cwd = cwd.clone();
                        self.forget_rows();
                    }
                }
                self.observe_model(
                    state.model.as_ref().map(|_| state.model_provider.as_deref().unwrap_or_default()),
                    state.model.as_deref(),
                    state.context_window,
                    state.auto_compaction_threshold_tokens,
                );
                if let Some(level) = &state.thinking_level {
                    self.thinking = level.clone();
                }
                if let Some(levels) = data.and_then(|data| data["thinkingLevels"].as_array()) {
                    self.thinking_levels = levels.iter().filter_map(Value::as_str).map(str::to_string).collect();
                }
                if let Some(name) = &state.session_name {
                    self.session_name = name.clone();
                }
                if let Some(id) = &state.session_id {
                    if !self.session_id.is_empty() && self.session_id != *id {
                        self.last_context_tokens = None;
                        self.queued_models.clear();
                        self.refresh_model_after_turn = false;
                    }
                    self.session_id = id.clone();
                }
                if let Some(data) = data {
                    let pending = !self.queued_models.is_empty();
                    if let Some(queue) = data["pendingSettings"].as_array() {
                        self.queued_models = queue.iter().filter(|setting|setting["kind"]=="model")
                            .filter_map(Self::pending_model_label).collect();
                        if !self.queued_models.is_empty() { self.refresh_model_after_turn=true; }
                    } else if data["isStreaming"]==false {
                        self.queued_models.clear();
                    }
                    if pending && self.queued_models.is_empty() {
                        if let Some(reason) = data["pendingSettingsError"].as_str() {
                            self.show_warning(reason);
                        } else {
                            self.show_status(&format!("Now {}",self.current_model()));
                        }
                    }
                }
                if let Some(file) = &state.session_file {
                    self.session_file = file.clone();
                }
                if let Some(enabled) = state.auto_compaction_enabled {
                    self.auto_compact = enabled;
                }
                if let Some(running) = state.is_bash_running {
                    self.bash_running = running;
                }
            }
            "get_available_models" => {
                let catalog = AvailableModelsData::from_value(data.unwrap_or(&Value::Null));
                if let Some(error) = &catalog.catalog_error {
                    self.show_error(&format!("Model catalog reload failed: {error}"));
                    return;
                }
                if !catalog.catalog_warnings.is_empty() {
                    self.show_status(&catalog.catalog_warnings.join("; "));
                }
                for model in data.and_then(|data| data["recentModels"].as_array()).into_iter().flatten().filter_map(Value::as_str) {
                    let Some(used) = model.split_once('/').map(|(provider, id)| (provider.to_owned(), id.to_owned())) else { continue };
                    if !self.recent_models.contains(&used) { self.recent_models.push(used); }
                }
                if let Some(models) = &catalog.models {
                    self.models = models
                        .iter()
                        .filter_map(|model| {
                            let id = model.id.as_deref()?;
                            let provider = model.provider.as_deref().filter(|provider| !provider.is_empty())?;
                            Some((provider.to_string(), id.to_string()))
                        })
                        .collect();
                    if let Some(window) = models.iter().find_map(|model| {
                        let id = model.id.as_deref()?;
                        if id == self.model && model.provider.as_deref() == Some(self.model_provider.as_str()) {
                            model.context_window
                        } else {
                            None
                        }
                    }) {
                        self.context_window = window;
                    }
                }
            }
            "get_available_thinking_levels" => {
                if let Some(levels) = data
                    .and_then(|value| value.get("levels"))
                    .and_then(Value::as_array)
                {
                    self.thinking_levels = levels
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                }
            }
            "set_thinking_level" | "cycle_thinking_level" => {
                if data.is_some_and(|value|value["pending"]==true) {
                    self.show_status("Thinking change queued for the next turn");return;
                }
                if let Some(level) = data
                    .and_then(|value| value.get("level"))
                    .and_then(Value::as_str)
                {
                    self.configured_thinking=Some(level.into());
                    self.thinking = if level=="auto" {data.and_then(|value|value["resolved"].as_str()).unwrap_or("").into()}
                        else {level.to_string()};
                }
            }
            "set_model" => {
                if let Some(value) = data.filter(|value| value["pending"] == true) {
                    self.model_queued(value);
                    return;
                }
                if let Some(level) = data.and_then(|value| value["thinkingLevel"].as_str()) {
                    self.thinking = level.into();
                }
                self.observe_model(
                    state.model_provider.as_deref(),
                    data.and_then(|value| value["id"].as_str()),
                    data.and_then(|value| json_u64(&value["contextWindow"])),
                    state.auto_compaction_threshold_tokens,
                );
            }
            "cycle_model" => {
                if let Some(value) = data.filter(|value| value["pending"] == true) {
                    self.model_queued(value);
                    return;
                }
                self.observe_model(
                    state.model_provider.as_deref(),
                    state.model.as_deref(),
                    state.context_window,
                    state.auto_compaction_threshold_tokens,
                );
                if let Some(level) = data
                    .and_then(|value| value.get("thinkingLevel"))
                    .and_then(Value::as_str)
                {
                    self.thinking = level.to_string();
                }
            }
            "handoff" => {
                if rpc_cancelled(data) {
                    return;
                }
                self.clear_session_view();
                self.streaming = false;
                self.reset_usage();
                self.navigation_refresh = Some((self.session_generation, String::new()));
                self.show_status("Handed off to linked session");
            }
            "new_session" => {
                if rpc_cancelled(data) {
                    return;
                }
                self.clear_session_view();
                self.show_status("✓ New session started");
                self.streaming = false;
                self.reset_usage();
            }
            "bash" => {
                let bash = BashData::from_value(data.unwrap_or(&Value::Null));
                let has_output = bash.output.is_some();
                self.bash_running = false;
                if let Some(output) = bash.output { self.bash_output = output; }
                self.bash_cancelled = bash.cancelled == Some(true);
                self.bash_exit = bash.exit_code;
                self.bash_duration_ms = bash.duration_ms;
                self.bash_outcome = Some(if self.bash_cancelled { CardState::Cancelled }
                    else if bash.timed_out { CardState::TimedOut }
                    else if self.bash_exit.is_some_and(|code| code != 0) { CardState::Failed }
                    else if self.bash_exit == Some(0) { CardState::Complete } else { CardState::Unknown });
                self.work.finish_transient(&format!("user-bash:{}", self.bash_card_serial),
                    if self.bash_cancelled { crate::work::zone::Outcome::Cancelled }
                    else if bash.timed_out || self.bash_exit.is_some_and(|code| code != 0) { crate::work::zone::Outcome::Failure }
                    else if self.bash_exit == Some(0) { crate::work::zone::Outcome::Success }
                    else { crate::work::zone::Outcome::Unknown });
                self.bash_completeness = Some(bash_completeness(data, has_output, &self.bash_output));
                self.operation_failed |=
                    self.bash_exit != Some(0) || self.bash_cancelled || bash.timed_out;
                self.rebuild_bash_card();
            }
            "fork" => {
                if !rpc_cancelled(data) {
                    self.clear_session_view();
                    self.show_status("Forked to new session");
                }
            }
            "steer" | "follow_up" | "submit_queued" => {
                if let Some(data) = data {
                    let queue = QueueSnapshot::from_value(data);
                    self.queue_accept(queue.revision, queue.steering, queue.follow_up);
                }
            }
            "clear_queue" => {
                if let Some(data) = data {
                    let queue = QueueSnapshot::from_value(data);
                    if self.queue_accept(queue.revision, Vec::new(), Vec::new()) {
                        self.queue_clear();
                    }
                }
            }
            "clone" => {
                if !rpc_cancelled(data) {
                    self.clear_session_view();
                    self.show_status("Cloned to new session");
                }
            }
            "navigate_tree" => {
                if !rpc_cancelled(data) {
                    self.clear_session_view();
                }
            }
            "abort_bash" => {
                self.bash_running = false;
                self.work.finish_transient(&format!("user-bash:{}", self.bash_card_serial), crate::work::zone::Outcome::Cancelled);
                self.bash_cancelled = true;
                self.bash_outcome = Some(CardState::Cancelled);
                self.bash_completeness = Some(if self.bash_output.is_empty() {
                    Completeness::Unavailable("output not recorded".into())
                } else { Completeness::Partial });
                self.rebuild_bash_card();
            }
            "switch_session" => {
                if rpc_cancelled(data) {
                    return;
                }
                self.clear_session_view();
            }
            "import_jsonl" => {
                if rpc_cancelled(data) {
                    return;
                }
                self.clear_session_view();
            }
            "export_html" => {
                let path = data
                    .and_then(|value| value.get("path"))
                    .and_then(Value::as_str)
                    .unwrap_or("session.html");
                self.show_status(&format!("Session exported to: {path}"));
            }
            "get_session_stats" => {
                if let Some(data) = data {
                    let stats = SessionStatsData::from_value(data);
                    self.ingest_stats(&stats);
                    self.dump_session_stats(&stats);
                }
            }
            _ => {}
        }
    }
}

