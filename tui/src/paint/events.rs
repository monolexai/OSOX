use super::{json_u64, Transcript};
use crate::work::Live;
use crate::work::zone::Outcome;
use ox_protocol::ui::{
    MessageEndPayload, NoticeLevel, QueueSnapshot, Signal, ToolEndPayload,
};
use serde_json::Value;
use std::time::{Duration, Instant};

fn hook_key(event: &Value, name: &str) -> String {
    event["hook_run_id"].as_str().filter(|id| !id.is_empty())
        .map(|id| format!("hook-run:{id}"))
        .unwrap_or_else(|| format!("hook:{}:{name}", event["phase"].as_str().unwrap_or("")))
}

fn argument_string_preview(raw: &str) -> Option<(String, String)> {
    if !raw.trim_start().starts_with('{') { return None; }
    fn string_end(raw: &str, start: usize) -> Option<usize> {
        let mut escaped = false;
        for (offset, ch) in raw[start + 1..].char_indices() {
            if escaped { escaped = false; }
            else if ch == '\\' { escaped = true; }
            else if ch == '"' { return Some(start + 1 + offset + 1); }
        }
        None
    }
    fn partial_string(raw: &str) -> Option<String> {
        if let Ok(value) = serde_json::from_str::<String>(raw) { return Some(value); }
        let mut end = raw.len();
        for _ in 0..=12 {
            let candidate = format!("{}\"", &raw[..end]);
            if let Ok(value) = serde_json::from_str::<String>(&candidate) { return Some(value); }
            if end <= 1 { break; }
            end = raw[..end].char_indices().next_back()?.0;
        }
        None
    }
    let mut depth = 0usize;
    let mut offset = 0usize;
    let mut key_expected = false;
    let mut key: Option<String> = None;
    while offset < raw.len() {
        let ch = raw[offset..].chars().next()?;
        match ch {
            '"' => {
                let end = string_end(raw, offset);
                if depth == 1 && key_expected {
                    let end = end?;
                    key = serde_json::from_str(&raw[offset..end]).ok();
                    key_expected = false;
                } else if depth == 1 {
                    if let Some(field) = key.take().filter(|field| matches!(field.as_str(),
                        "content" | "command" | "newText" | "new_text" | "replacement" | "insert" | "code" | "patch")) {
                        let text = partial_string(&raw[offset..end.unwrap_or(raw.len())])?;
                        return Some((field, text));
                    }
                }
                offset = end.unwrap_or(raw.len());
                continue;
            }
            '{' | '[' => { depth += 1; if depth == 1 { key_expected = true; } }
            '}' | ']' => { depth = depth.checked_sub(1)?; }
            ',' if depth == 1 => { key_expected = true; key = None; }
            ':' => {}
            ch if !ch.is_whitespace() && depth == 0 => return None,
            _ => {}
        }
        offset += ch.len_utf8();
    }
    None
}

impl Transcript {
    pub fn apply(&mut self, signal: impl Into<Signal>) {
        let signal=signal.into();
        let native_hook_error=matches!(&signal,Signal::HookError(_));
        if !matches!(&signal,Signal::Prediction(_)|Signal::Response(_)|Signal::Hello(_)|Signal::Listening{..}|Signal::CanonicalReplayEnd) {
            self.work.set_prediction(None);
        }
        match signal {
            Signal::OutputTurnStarted(event) => {
                if let Some(turn) = crate::ui::output_lifecycle::start_turn(&event) {
                    if super::root_navigation::verified(&event, &self.session_id) { self.root_navigation.run(&turn.id); }
                    self.last_error = None;
                    self.finish_exploration();
                    self.output_turn = Some(turn);
                    self.pending_turn_usage = None;
                    self.output_separator_pending = false;
                }
            }
            Signal::OutputTurnCompleted(event) => {
                let matches = self.output_turn.as_ref().is_some_and(|turn|
                    Some(turn.id.as_str()) == event["turn_id"].as_str());
                if matches {
                    if super::root_navigation::verified(&event, &self.session_id) {
                        if let Some(id) = event["turn_id"].as_str() { self.root_navigation.end_run(id); }
                    }
                    self.flush_current();
                    self.finish_exploration();
                    if self.output_separator_pending || event["duration_ms"].as_u64().is_some_and(|ms| ms >= 61_000) {
                        if let Some(mut rule) = self.output_turn.as_ref().and_then(|turn|
                            crate::ui::output_lifecycle::completed_turn_rule(&event, turn)) {
                            if let Some((input, output)) = self.pending_turn_usage.take() {
                                let usage = crate::ui::output_lifecycle::turn_usage_label(input, output);
                                rule.prefix.rule_label = Some(match rule.prefix.rule_label.take() {
                                    Some(label) => format!("{label} · {usage}"), None => usage,
                                });
                            }
                            self.append_layout_lines(vec![rule.padded(self.output_pad)]);
                        }
                    }
                    if let Some((input, output)) = self.pending_turn_usage.take() {
                        self.append_layout_lines(vec![crate::ui::output_lifecycle::turn_usage_rule(input, output).padded(self.output_pad)]);
                    }
                    self.output_turn = None;
                    self.pending_turn_usage = None;
                    self.output_separator_pending = false;
                    self.forget_rows();
                }
            }
            Signal::ApprovalRequested(event) => {
                self.finish_exploration();
                if let Some(lines)=crate::ui::output_lifecycle::approval_request_lines(&event) {
                    self.show_output_lines(lines,false);
                }
            }
            Signal::ApprovalResolved(event) => {
                if let Some(lines)=crate::ui::output_lifecycle::approval_result_lines(&event) {
                    self.show_output_lines(lines,false);
                }
            }
            Signal::AgentDescendant(event) | Signal::SubagentStatus(event) => {
                if event["child_id"].is_string() {
                    self.task_observation(&event);
                    return;
                }
                if let Some(address) = event["address"].as_str() {
                    let status = event["status"].as_str().unwrap_or("unknown");
                    let text = format!("{} {address}: {status}",
                        ox_protocol::agent_address::depth_label(ox_protocol::agent_address::depth(address)));
                    if let Some(lines) = crate::ui::output_lifecycle::notice_lines(
                        &serde_json::json!({"type":"info","message":text})) {
                        self.show_output_lines(lines, false);
                    }
                } else if let Some(lines)=crate::ui::output_lifecycle::child_status_lines(&event) {
                    self.show_output_lines(lines,false);
                }
            }
            Signal::PlanUpdate(event) => {
                self.finish_exploration();
                if let Some(lines)=crate::ui::output_lifecycle::plan_lines(&event) {
                    self.show_output_lines(lines,false);
                }
            }
            Signal::Notice { level, raw } => {
                if raw["presentation"] == "turn_usage" && self.output_turn.is_some() {
                    if let (Some(input), Some(output)) = (raw["usage"]["input"].as_u64(), raw["usage"]["output"].as_u64()) {
                        let (previous_input, previous_output) = self.pending_turn_usage.unwrap_or_default();
                        self.pending_turn_usage = Some((previous_input.saturating_add(input), previous_output.saturating_add(output)));
                        return;
                    }
                }
                if let Some(lines) = crate::ui::output_lifecycle::notice_lines(&raw) {
                    self.show_output_lines(lines, level == NoticeLevel::Error);
                }
            }
            Signal::HookStart(event) => {
                if let Some(hook_name) = event["hook_name"].as_str() {
                    let key=hook_key(&event, hook_name);
                    self.work.start_transient(&key,&format!("Hook {hook_name}"));
                }
            }
            Signal::HookCompleted(event) | Signal::HookError(event) => {
                let outcome=match event["status"].as_str() {
                    Some("cancelled")=>Outcome::Cancelled,
                    Some("failed"|"error"|"timed_out"|"timeout")=>Outcome::Failure,
                    Some("completed") if native_hook_error
                        ||event["exit_code"].as_i64().is_some_and(|code|code!=0)
                        ||event["error"].as_str().is_some_and(|error|!error.is_empty())=>Outcome::Failure,
                    Some("completed")=>Outcome::Success,
                    Some(_)=>Outcome::Unknown,
                    None if native_hook_error=>Outcome::Failure,
                    None=>match event["exit_code"].as_i64() {
                        Some(0)=>Outcome::Success,Some(_)=>Outcome::Failure,None=>Outcome::Unknown,
                    },
                };
                if let Some(name)=event["hook_name"].as_str() {
                    let key=hook_key(&event, name);
                    self.work.finish_transient(&key,outcome);
                }
                let persist = outcome != Outcome::Success || event.get("details").is_some() || event["persist"] == true;
                if persist {
                    if let Some(lines) = crate::ui::output_lifecycle::hook_card_lines(&event) {
                        self.show_output_lines(lines, false);
                    }
                }
            }
            Signal::AgentGraphReceived(event)=>{let envelope=&event["envelope"];self.show_status(&format!("Mail from {} · {} · /agent receive",envelope["source"].as_str().unwrap_or("unknown"),envelope["kind"].as_str().unwrap_or("message")));}
            Signal::AgentGraphReceipt(event)=>{self.show_status(&format!("Mail {}: {}",event["id"].as_str().unwrap_or("unknown"),event["status"].as_str().unwrap_or("unknown")));}
            Signal::BranchSummaryStart => {
                self.streaming = true;
                self.set_live(Some(Live::BranchSummary));
            }
            Signal::BranchSummaryEnd => {
                self.streaming = false;
                if matches!(self.live(), Some(Live::BranchSummary)) {
                    self.work.finish_live(Some(Outcome::Unknown));
                    self.set_live(None);
                }
            }
            Signal::AgentStart | Signal::TurnStart => {
                self.last_error = None;
                self.pending_failure_status = None;
                self.first_retry_error = None;
                self.streaming = true;
                self.set_live(Some(Live::Working));
            }
            Signal::AgentSettled => {
                self.history_refresh_pending = true;
                self.finish_exploration();
                self.streaming = false;
                self.last_retry_attempt = 0;
                if matches!(self.live(), Some(Live::Working | Live::Retry { .. })) {
                    self.work.finish_live(None);
                    self.set_live(None);
                }
            }
            Signal::Busy { .. } => self.show_error("another client holds this session"),
            Signal::CompactionStart(event) => {
                if event["reason"] == "overflow" && (!self.current_text.is_empty() || !self.current_thinking.is_empty()) {
                    self.flush_current();
                    self.show_warning("Response interrupted by context limit; compacting before retry");
                }
                self.compaction_active = true;
                self.set_live(Some(Live::Compaction {
                    reason: event
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("threshold")
                        .to_string(),
                }));
            }
            Signal::CompactionEnd(event) => {
                self.compaction_active = false;
                if matches!(self.live(), Some(Live::Compaction { .. })) {
                    let outcome=if event["aborted"]==true {Outcome::Cancelled}
                        else if event["errorMessage"].is_string() {Outcome::Failure}
                        else if event["result"].is_object() {Outcome::Success}
                        else {Outcome::Unknown};
                    self.work.finish_live(Some(outcome));
                    self.set_live(self.streaming.then_some(Live::Working));
                }
                if event.get("aborted").and_then(Value::as_bool) == Some(true) {
                    if event.get("reason").and_then(Value::as_str) == Some("manual") {
                        self.show_error("Compaction cancelled");
                    } else {
                        self.show_status("Auto-compaction cancelled");
                    }
                } else if event.get("result").is_some_and(|value| !value.is_null()) {
                    self.last_context_tokens = None;
                    self.cache_prev = None;
                    self.maybe_compaction_cost(&event);
                    if let Some(summary) = event.pointer("/result/summary").and_then(Value::as_str)
                    {
                        let tokens = event
                            .pointer("/result/tokensBefore")
                            .and_then(json_u64)
                            .unwrap_or(0);
                        self.paint_compaction_facts(summary, tokens, &event["result"]);
                    }
                } else if let Some(msg) = event.get("errorMessage").and_then(Value::as_str) {
                    if event.get("reason").and_then(Value::as_str) == Some("manual") {
                        self.show_error(msg);
                    } else {
                        self.blank_before();
                        let lines = self.card_lines(vec![msg.to_string()]);
                        self.append_layout_lines(lines);
                    }
                }
            }
            Signal::AutoRetryStart(event) => {
                if self.first_retry_error.is_none() {
                    self.first_retry_error = Some(event["errorMessage"].as_str().unwrap_or("").to_owned());
                }
                let partial = !self.current_text.is_empty() || !self.current_thinking.is_empty();
                self.flush_current();
                if partial {
                    let reason = event["errorMessage"].as_str().unwrap_or("provider interrupted");
                    self.show_warning(&format!("Response interrupted; retrying: {reason}"));
                }
                self.count_down_retry(&event);
            }
            Signal::SummarizationRetryScheduled(event) => self.count_down_retry(&event),
            Signal::AutoRetryEnd(event) => {
                let attempt = event.get("attempt").and_then(json_u64).unwrap_or(self.last_retry_attempt);
                if matches!(self.live(),Some(Live::Retry {..})) {
                    self.work.finish_live(Some(match event["success"].as_bool() {Some(true)=>Outcome::Success,
                        Some(false)=>Outcome::Failure,None=>Outcome::Unknown}));
                }
                self.settle_retry();
                if event.get("success").and_then(Value::as_bool) == Some(true) && attempt > 0 {
                    let mut text = format!("Recovered after {attempt} {}", if attempt == 1 {"retry"} else {"retries"});
                    if let Some(reason) = self.first_retry_error.take().filter(|reason| !reason.trim().is_empty()) {
                        text.push_str(&format!(" · {reason}"));
                    }
                    if let Some(lines) = crate::ui::output_lifecycle::notice_lines(
                        &serde_json::json!({"type":"info","message":text})) {
                        self.show_output_lines(lines, false);
                    }
                }
                if event.get("success").and_then(Value::as_bool) == Some(false) {
                    let attempt = event.get("attempt").and_then(json_u64).unwrap_or(0);
                    let err = event
                        .get("finalError")
                        .and_then(Value::as_str)
                        .unwrap_or("Unknown error");
                    let mut text = format!("Retry failed after {attempt} attempts: {err}");
                    if let Some(reason) = self.first_retry_error.take().filter(|reason| !reason.trim().is_empty() && reason != err) {
                        text.push_str(&format!(" · {reason}"));
                    }
                    self.show_error(&text);
                }
            }
            Signal::SummarizationRetryFinished(event) => {
                if matches!(self.live(),Some(Live::Retry {..})) {
                    self.work.finish_live(Some(match event["success"].as_bool() {Some(true)=>Outcome::Success,
                        Some(false)=>Outcome::Failure,None=>Outcome::Unknown}));
                }
                self.settle_retry();
            },
            Signal::SummarizationRetryAttemptStart(event) => {
                if event.get("source").and_then(Value::as_str) == Some("branchSummary") {
                    self.set_live(Some(Live::BranchSummary));
                } else {
                    self.set_live(Some(Live::Compaction {
                        reason: event
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or("threshold")
                            .to_string(),
                    }));
                }
            }
            Signal::ThinkingLevelChanged { level } => {
                if !level.is_empty() {
                    self.thinking = level;
                }
            }
            Signal::MessageStart(event) => {
                if matches!(self.live(), Some(Live::Retry { .. })) {
                    self.set_live(Some(Live::Working));
                }
                self.on_message_start(&event)
            }
            Signal::MessageUpdate(event) => self.on_message_update(&event),
            Signal::MessageEnd(event) => {
                let message = MessageEndPayload::from_value(&event);
                if message.role=="assistant"&&matches!(self.live(),Some(Live::Working|Live::Retry {..})) {
                    let outcome=match message.end_kind.as_deref() {
                        Some("silent")=>Some(Outcome::Success),Some("failed")=>Some(Outcome::Failure),
                        Some("interrupted")=>Some(Outcome::Interrupted),Some("aborted")=>Some(Outcome::Aborted),
                        Some("truncated")=>Some(Outcome::Truncated),Some(_)=>Some(Outcome::Unknown),
                        None=>match message.stop_reason() {Some("stop")=>Some(Outcome::Success),Some("error")=>Some(Outcome::Failure),
                            Some("aborted")=>Some(Outcome::Aborted),Some("interrupted")=>Some(Outcome::Interrupted),
                            Some("length")=>Some(Outcome::Truncated),_=>None},
                    };
                    self.work.note_live_outcome(outcome);
                }
                self.on_message_end(&event, &message);
            }
            Signal::ToolStart(event) => {
                let tool = ToolEndPayload::from_value(&event);
                if let Some(id) = tool.tool_call_id.as_deref().filter(|id| !id.is_empty()) {
                    if super::root_navigation::verified(&event, &self.session_id) && !self.tool_states.contains_key(id) {
                        self.root_navigation.tool(id, tool.tool_name.as_deref().unwrap_or("tool"), event.get("args").or_else(|| event.get("arguments")).unwrap_or(&Value::Null));
                    }
                    let command = event["args"]["command"].as_str()
                        .or_else(|| event["arguments"]["command"].as_str())
                        .or_else(|| event["args"]["cmd"].as_str());
                    let label = command.and_then(|command| command.lines().next()).filter(|head| !head.trim().is_empty())
                        .map(|head| format!("Running {}", head.trim()))
                        .unwrap_or_else(|| tool.tool_name.as_deref().unwrap_or("Tool").to_owned());
                    self.work.start_transient(&format!("tool:{id}"),&label);
                    if let Some(turn) = self.output_turn.as_mut() { crate::ui::output_lifecycle::note_work(turn); }
                    self.output_separator_pending = true;
                    self.live.tool_start(id);
                }
                self.paint_tool(&tool, false);
            }
            Signal::ToolUpdate(event) => self.paint_tool_update(&event),
            Signal::ToolEnd(event) => {
                let tool = ToolEndPayload::from_value(&event);
                if let Some(id) = tool.tool_call_id.as_deref().filter(|id| !id.is_empty()) {
                    if super::root_navigation::verified(&event, &self.session_id) { self.root_navigation.finish_tool(id, &event); }
                    use ox_protocol::ui::ToolCardState as State;
                    let key=format!("tool:{id}");
                    if matches!(tool.card_state,Some(State::Pending|State::Background)) {
                        self.work.discard_transient(&key);
                    }else {
                        let outcome=match tool.card_state {Some(State::Success)=>Outcome::Success,
                            Some(State::Error|State::TimedOut)=>Outcome::Failure,Some(State::Cancelled)=>Outcome::Cancelled,
                            Some(State::Interrupted)=>Outcome::Interrupted,_=>Outcome::Unknown};
                        self.work.finish_transient(&key,outcome);
                    }
                    self.live.tool_end(id);
                }
                self.paint_tool(&tool, true);
            }
            Signal::BashUpdate { delta } => self.append_bash_delta(&delta),
            Signal::QueueUpdate(event) => {
                let queue = QueueSnapshot::from_value(&event);
                self.queue_accept(queue.revision, queue.steering, queue.follow_up);
            }
            Signal::SessionInfoChanged { name } => self.session_name = name,
            signal @ (Signal::SurfaceOpen { .. }
            | Signal::SurfaceRows { .. }
            | Signal::SurfaceClose { .. }) => self.host_surfaces.push(signal),
            Signal::Hello(_)
            | Signal::Listening { .. }
            | Signal::Response(_)
            | Signal::AgentEnd
            | Signal::CanonicalReplayEnd
            => {}
            Signal::TaskObservation(event) | Signal::ChildUsage(event) => {
                self.task_observation(&event);
            }
            Signal::PresentationCard(event) => self.observation_card(&event),
            Signal::LoopState(event)=>{
                if self.work.set_loop_state(&event,self.session_generation)&&event["active"]==false {
                    if let Some(reason)=event["reason"].as_str() {
                        if event["failed"]==true {self.show_status(&format!("Loop failed: {reason}"));}
                        else {self.show_status(&format!("Loop stopped: {reason}"));}
                    }
                }
            },
            Signal::Prediction(event)=>{
                if event["sessionGeneration"].as_u64()==Some(self.session_generation) {
                    self.work.set_prediction(event["text"].as_str()
                        .filter(|text|!text.trim().is_empty()&&*text!="__SKIP__"&&text.chars().count()<=500&&!text.chars().any(char::is_control))
                        .map(str::to_owned));
                }
            }
            Signal::PlanState(event)=>{
                if let Some(label)=match event["action"].as_str() {
                    Some("approve")=>Some("Approved"),Some("refine")=>Some("Refinement requested"),
                    Some("cancel")=>Some("Cancelled"),_=>None,
                } {
                    if event["documentId"].as_str().is_none_or(|id|
                        self.pending_plan.as_ref().is_some_and(|document|document["id"]==id)) {
                        if let Some(document)=self.pending_plan.take() {
                            if let Some(id)=document["id"].as_str() {
                                self.observation_card(&serde_json::json!({"id":format!("plan-{id}"),"family":"plan","verb":"Plan",
                                    "subject":label,"body":document["content"],"state":"complete"}));
                            }
                        }
                    }
                }
            }
            Signal::PlanProposed(event)=>{
                let document=&event["document"];
                if let (Some(id),Some(content))=(document["id"].as_str().filter(|id|!id.is_empty()&&id.len()<=128),
                    document["content"].as_str().filter(|content|content.len()<=256*1024)) {
                    self.observation_card(&serde_json::json!({"id":format!("plan-{id}"),"family":"plan","verb":"Plan",
                        "subject":"Awaiting review","body":content,"state":"complete"}));
                    self.pending_plan=Some(document.clone());
                }
            }
            Signal::ThinkingResolved(event) => {
                if let (Some(configured),Some(level))=(event["configured"].as_str(),event["level"].as_str()) {
                    self.configured_thinking=Some(configured.into());self.thinking=level.into();
                    if let Some(lines) = crate::ui::output_lifecycle::notice_lines(&serde_json::json!({
                        "type":"info", "message":format!("thinking: {configured} · {level}")})) {
                        self.show_output_lines(lines, false);
                    }
                }
            }
            Signal::TurnFailureFacts(event) => {
                self.pending_failure_status=event["facts"]["httpStatus"].as_u64()
                    .filter(|status|(100..=599).contains(status)).map(|status|status as u16);
            }
            Signal::ToolArgumentPreview(event) => {
                if let Some(id)=event["tool_call_id"].as_str() {
                    if !self.tool_states.contains_key(id) {
                        let anchor=format!("__arguments_{id}");
                        let raw=event["text"].as_str().unwrap_or("");
                        let Some((field, preview)) = argument_string_preview(raw) else { return; };
                        let text=super::safe_output(&preview);
                        let mut full=vec![format!("Arguments · being written · {field}")];
                        full.extend(text.lines().map(str::to_owned));
                        let lines=self.tool_layout(&anchor,&full);
                        let mut span=self.tool_spans.get(&anchor).copied();
                        self.replace_layout_span(&mut span,lines);
                        if let Some(span)=span {self.tool_spans.insert(anchor.clone(),span);}
                        self.tool_full.insert(anchor,full);
                    }
                }
            }
            Signal::Raw(_) => {}
        }
    }

    fn count_down_retry(&mut self, event: &Value) {
        let attempt = event.get("attempt").and_then(json_u64).unwrap_or(1);
        let reason = event["errorMessage"].as_str().and_then(|reason| reason.lines().map(str::trim).find(|line| !line.is_empty())).unwrap_or_default().to_owned();
        let delay = event.get("delayMs").and_then(json_u64).unwrap_or(0);
        self.last_retry_attempt = attempt;
        self.set_live(Some(Live::Retry {
            attempt,
            reason,
            until: Some(Instant::now() + Duration::from_millis(delay)),
        }));
    }

    fn settle_retry(&mut self) {
        if matches!(self.live(), Some(Live::Retry { .. })) {
            self.set_live(self.streaming.then_some(Live::Working));
        }
    }

    pub(crate) fn apply_stream(&mut self, signal: impl Into<Signal>) -> bool {
        let signal = signal.into();
        if let Signal::MessageUpdate(event) = &signal {
            if let Some(delta) = event
                .pointer("/assistantMessageEvent/delta")
                .and_then(Value::as_str)
            {
                match event
                    .pointer("/assistantMessageEvent/type")
                    .and_then(Value::as_str)
                {
                    Some("text_delta") => {
                        self.current_text.push_str(delta);
                        self.pending_text_paint = true;
                        self.stream_generation = self.stream_generation.wrapping_add(1);
                        return true;
                    }
                    Some("thinking_delta") => {
                        if self.thinking_start.is_none() {
                            self.thinking_start = Some(std::time::Instant::now());
                        }
                        self.current_thinking.push_str(delta);
                        self.pending_thinking_paint = true;
                        self.stream_generation = self.stream_generation.wrapping_add(1);
                        return true;
                    }
                    _ => {}
                }
            }
        }
        self.flush_deltas();
        self.apply(signal);
        self.stream_generation = self.stream_generation.wrapping_add(1);
        false
    }

    pub(crate) fn flush_deltas(&mut self) {
        if std::mem::take(&mut self.pending_thinking_paint) {
            self.upsert_thinking();
        }
        if std::mem::take(&mut self.pending_text_paint) {
            self.upsert_assistant();
        }
    }
}
