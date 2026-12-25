use super::Transcript;
use crate::ui::layout::Line;
use crate::work::{self, Live};
use ox_protocol::ui::{MessageEndPayload, QueueSnapshot};
use serde_json::Value;

impl Transcript {
    pub(crate) fn work_view(
        &self,
        input: &work::Input<'_>,
        width: usize,
        budget: usize,
    ) -> work::View {
        self.work.view(input, width, budget)
    }

    pub(crate) fn work_state_rows(&self, width: usize) -> Vec<String> {
        self.work.state_rows(width, true)
    }

    pub(crate) fn work_settled_rows(&self, width: usize) -> Vec<String> {
        self.work.state_rows(width, false)
    }

    pub(crate) fn work_notice(&self) -> Option<&str> {
        self.work.notice()
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn record<I: IntoIterator<Item = String>>(&mut self, rows: I) {
        self.lines.extend(rows);
    }

    pub(crate) fn work_next_frame(&self) -> Option<std::time::Duration> {
        self.work.next_frame()
    }

    pub(crate) fn work_cadence_frame(&self) -> Option<std::time::Duration> {
        self.work.cadence_frame()
    }

    pub(crate) fn expire_work_notice(&mut self) -> bool {
        self.work.expire_notice()
    }

    #[must_use]
    pub fn has_status(&self) -> bool {
        self.work.is_live()
    }

    pub(crate) fn asks(&self) -> bool {
        self.asking_tool().is_some()
    }

    fn asking_tool(&self) -> Option<&String> {
        if !self.has_status() { return None; }
        self.tool_names.iter().find(|(id, name)| *name == crate::sidebar::source::ASKS
            && self.tool_states.get(*id).is_some_and(|(running, _)| *running)).map(|(id, _)| id)
    }

    pub(crate) fn question(&self) -> Option<crate::program_status::Question> {
        use crate::program_status::Question;
        if let Some(id) = self.permissions.first() {
            return Some(Question { kind: "permission", words: self.permission_words.get(id).cloned().unwrap_or_default() });
        }
        let id = self.asking_tool()?;
        let words = self.tool_args.get(id).and_then(|args| args["questions"][0]["prompt"].as_str());
        Some(Question { kind: "question", words: words.unwrap_or_default().to_owned() })
    }

    pub(crate) fn set_live(&mut self, live: Option<Live>) {
        self.work.set_live(live);
    }

    pub(crate) fn live(&self) -> Option<&Live> {
        self.work.live()
    }

    pub(crate) fn restore_snapshot_activity(&mut self, state: &Value) {
        self.work.clear_transients();
        self.streaming = state["isStreaming"] == true;
        self.bash_running = state["isBashRunning"] == true;
        self.compaction_active = state["isCompacting"] == true;
        self.last_retry_attempt = state["retryAttempt"].as_u64().unwrap_or(0);
        let live = if state["isRetrying"] == true {
            Some(Live::Retry {
                attempt: self.last_retry_attempt,
                reason: String::new(),
                until: None,
            })
        } else if self.compaction_active {
            Some(Live::Compaction { reason: state["compactionReason"].as_str().unwrap_or("manual").into() })
        } else if self.streaming || self.bash_running || state["hasInFlightWork"] == true {
            Some(Live::Working)
        } else {
            None
        };
        self.set_live(live);
        if let Some(queue) = state.get("queue") {
            let queue = QueueSnapshot::from_value(queue);
            self.queue_accept(queue.revision, queue.steering, queue.follow_up);
        }
        if let Some(request) = state["pendingApproval"].as_str() {
            self.work.notify_attention(&format!("Approval pending: {request}"));
        }
    }

    pub(crate) fn live_marker(&self, width: usize) -> Option<String> {
        self.work.live_marker(width)
    }
    pub(crate) fn set_prediction(&mut self,text:Option<String>) {self.work.set_prediction(text);}
    pub(crate) fn take_prediction(&mut self)->Option<String> {self.work.take_prediction()}

    pub(crate) fn activity_line(&self) -> Option<&crate::status_style::Line> {
        self.work.activity_line()
    }

    pub(crate) fn activity_estimate(&self) -> Option<crate::statusline::Estimate> {
        use crate::statusline::{Estimate, EstimateTone};
        use crate::status_style::Role;
        self.work.activity_line().map(|line| Estimate { text: line.text.clone(), tone: match line.role {
            Role::Attention => EstimateTone::Attention,
            Role::Interrupted => EstimateTone::Interrupted,
            Role::Unavailable | Role::Ready => EstimateTone::Quiet,
            _ => EstimateTone::Working,
        } })
    }

    pub(crate) fn set_activity_status(&mut self, activity: Option<crate::status_style::Line>, nerd: bool) -> bool {
        let icons_changed = self.work.set_status_icons(nerd);
        self.work.set_activity(activity) || icons_changed
    }

    pub(crate) fn set_native_attention(&mut self, attention: Option<crate::status_style::Line>) -> bool {
        self.work.set_attention(attention)
    }

    pub(crate) fn set_board(&mut self, board: Option<crate::work::Board>) {
        self.work.set_board(board);
    }

    pub(crate) fn board(&self) -> Option<&crate::work::Board> {
        self.work.board()
    }

    pub(crate) fn take_host_surfaces(&mut self) -> Vec<ox_protocol::ui::Signal> {
        std::mem::take(&mut self.host_surfaces)
    }

    pub(crate) fn queue_accept(
        &mut self,
        revision: Option<u64>,
        steering: Vec<String>,
        follow_up: Vec<String>,
    ) -> bool {
        self.work.queue_mut().accept(revision, steering, follow_up)
    }

    pub(crate) fn queue_clear(&mut self) {
        self.work.queue_mut().clear();
    }

    pub(crate) fn retry_attempt(&self) -> u64 {
        match self.work.live() {
            Some(Live::Retry { attempt, .. }) => *attempt,
            _ => self.last_retry_attempt,
        }
    }

    pub fn show_status(&mut self, message: &str) {
        self.work.notify(message);
    }

    pub(crate) fn show_status_forms(&mut self, message: &str, shorter: Vec<String>) {
        self.work.notify_forms(message, shorter);
    }

    pub(crate) fn withdraw_status(&mut self, message: &str, at: std::time::Instant) {
        self.work.withdraw(message, at);
    }

    pub(crate) fn status_said_at(&self) -> Option<std::time::Instant> {
        self.work.notice_said_at()
    }

    pub(super) fn show_output_lines(&mut self, lines: Vec<Line>, failed: bool) {
        if lines.is_empty() {
            return;
        }
        if failed {
            self.operation_failed = true;
        }
        self.blank_before();
        let lines = lines
            .into_iter()
            .map(|line| line.padded(self.output_pad))
            .collect();
        self.append_layout_lines(lines);
    }

    pub fn show_error(&mut self, message: &str) {
        let event = serde_json::json!({"type":"error","message":message});
        if let Some(lines) = crate::ui::output_lifecycle::notice_lines(&event) {
            self.show_output_lines(lines, true);
        }
    }

    pub(crate) fn show_request_failure(&mut self, message: &str, status: Option<u16>) {
        self.show_request_failure_kind(message, status, None);
    }

    fn show_request_failure_kind(&mut self, message: &str, status: Option<u16>, kind: Option<&str>) {
        self.work.finish_live(Some(crate::work::zone::Outcome::Failure));
        let safe = super::safe_output(message);
        let candidates: Vec<_> = safe.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        let mut body: Vec<String> = candidates.iter().enumerate()
            .filter(|(index, line)| !candidates[index + 1..].iter().any(|later| *later == **line))
            .map(|(_, line)| (*line).to_owned()).collect();
        if body.is_empty() { body.push("Unknown error".into()); }
        self.last_error = Some(body.join("\n"));
        self.operation_failed = true;
        self.error_serial += 1;
        let id = format!("__turn_error_{}", self.error_serial);
        let mut title = status.map(|status| format!("Request failed · HTTP {status}"))
            .unwrap_or_else(|| "Request failed".into());
        if let Some(kind) = kind.filter(|kind| !kind.trim().is_empty()) {
            title.push_str(&format!(" · {}", super::safe_output(kind)));
        }
        let mut full = vec![title];
        full.extend(body);
        let mut actions = vec!["/copy (copy error)"];
        if self.failure_model_action { actions.push("/model"); }
        if self.failure_retry_action { actions.push("/retry"); }
        full.push(actions.join(" · "));
        self.remember_card(crate::ui::card_design::CardSnapshot::structured(&id,
            lib_presentation::cards::Family::TurnOutcome,"Request",&full[0],&full[1..].join("\n"),
            crate::ui::card_design::State::Failed,crate::ui::card_design::Completeness::Complete,None));
        self.blank_before();
        let lines = self.tool_layout(&id, &full);
        let start = self.lines.len();
        self.append_layout_lines(lines);
        self.tool_spans.insert(id.clone(), (start, self.lines.len()));
        self.tool_sources.insert(id.clone(), std::sync::Arc::from(self.last_error.as_deref().unwrap_or("")));
        self.tool_full.insert(id, full);
    }

    pub fn show_warning(&mut self, message: &str) {
        let event = serde_json::json!({"type":"warning","message":message});
        if let Some(lines) = crate::ui::output_lifecycle::notice_lines(&event) {
            self.show_output_lines(lines, false);
        }
    }

    #[must_use]
    pub fn is_compacting(&self) -> bool {
        self.compaction_active
    }

    pub fn auto_compaction_enabled(&self) -> bool {
        self.auto_compact
    }

    pub fn http_timeout_display(&self) -> String {
        match self.http_idle_timeout_ms {
            None => "disabled".into(),
            Some(30000) => "30 sec".into(),
            Some(60000) => "1 min".into(),
            Some(120000) => "2 min".into(),
            Some(300000) => "5 min".into(),
            Some(ms) => format!("{ms} ms"),
        }
    }

    #[must_use]
    pub fn is_retrying(&self) -> bool {
        matches!(self.work.live(), Some(Live::Retry { .. }))
    }

    pub fn clear_busy(&mut self) {
        self.work.finish_live(None);
        self.compaction_active = false;
        self.work.set_live(None);
        self.streaming = false;
        self.bash_running = false;
    }

    pub fn paint_runtime_stderr(&mut self, line: &str) {
        if line.contains("RUST_BACKTRACE") {
            return;
        }
        let text = shorten_stderr(line);
        if text.is_empty() {
            return;
        }
        self.show_error(&text);
    }

    pub(super) fn paint_assistant_stop(&mut self, event: &Value, message: &MessageEndPayload) {
        if message.end_kind.as_deref() == Some("silent") { return; }
        let Some(reason) = message.stop_reason() else {
            return;
        };
        let has_tools = message_has_tool_call(event);
        let line = match reason {
            "length" => "Response was truncated before completion.".to_owned(),
            "interrupted" if !has_tools => "Request interrupted by user".to_owned(),
            "aborted" if !has_tools => abort_copy(message, self.retry_attempt()),
            "error" if !has_tools => {
                let err = message.error_message().unwrap_or("Unknown error");
                self.show_request_failure_kind(err, message.http_status, message.error_kind.as_deref());
                return;
            }
            "stop" if self.current_text.trim().is_empty() && message_is_wordless(event) => {
                let mut line = "The model ended without an answer".to_owned();
                if self.failure_retry_action { line.push_str(" · /retry"); }
                if self.failure_model_action { line.push_str(" · /model"); }
                line
            }
            _ => return,
        };
        self.blank_before();
        let lines = self.card_lines(vec![line]);
        self.append_layout_lines(lines);
    }
}

pub(super) fn stop_line(event: &Value, message: &MessageEndPayload) -> Option<String> {
    if message.end_kind.as_deref() == Some("silent") { return None; }
    let reason = message.stop_reason()?;
    match reason {
        "length" => Some(reason.to_owned()),
        "aborted" | "error" if !message_has_tool_call(event) => {
            Some(format!("{reason}\n{}", message.error_message().unwrap_or("")))
        }
        _ => None,
    }
}

fn abort_copy(message: &MessageEndPayload, retry_attempt: u64) -> String {
    if retry_attempt > 0 {
        let plural = if retry_attempt > 1 { "s" } else { "" };
        return format!("Aborted after {retry_attempt} retry attempt{plural}");
    }
    let msg = message.error_message().unwrap_or("");
    if !msg.is_empty() && msg != "Request was aborted" {
        msg.to_string()
    } else {
        "Operation aborted".into()
    }
}

fn message_has_tool_call(event: &Value) -> bool {
    event
        .pointer("/message/content")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|item| item.get("type").and_then(Value::as_str) == Some("toolCall"))
        })
}

fn message_is_wordless(event: &Value) -> bool {
    event.pointer("/message/content").and_then(Value::as_array)
        .is_none_or(|items| items.iter().all(|item| matches!(item["type"].as_str(), Some("text" | "thinking"))))
}

fn shorten_stderr(line: &str) -> String {
    let line = line.trim();
    if line.is_empty() {
        return String::new();
    }
    let end = line
        .char_indices()
        .nth(160)
        .map(|(index, _)| index)
        .unwrap_or(line.len());
    if end < line.len() {
        format!("{}…", &line[..end])
    } else {
        line.to_string()
    }
}
