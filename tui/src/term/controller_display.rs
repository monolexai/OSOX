use super::*;

static STAMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
pub(super) struct Conversation {
    transcript: Transcript,
    applied: Vec<crate::display::Step>,
    wanted: Vec<canonical_core::live_view::display_wire::DisplayPayloadRequestV1>,
    seen: Option<(Option<u64>, bool)>,
    after: Vec<crate::display::Step>,
    held: Option<Vec<crate::display::Step>>,
    rewritten: Option<Instant>,
    stamp: u64,
    live: Option<LiveContent>,
}

#[derive(Clone, PartialEq)]
struct LiveContent {
    turn: serde_json::Value,
    content: Option<serde_json::Value>,
    tool: Option<serde_json::Value>,
}

struct ViewAnchor {
    origin: crate::paint::OriginLineAnchor,
    row: usize,
    stamp: u64,
}

enum StepReplacement {
    Card(crate::paint::BoundCardReplacement),
    User(crate::paint::BoundUserReplacement),
    Assistant(crate::paint::BoundAssistantReplacement),
}

impl StepReplacement {
    fn card(&self) -> Option<&crate::paint::BoundCardReplacement> {
        match self { Self::Card(card) => Some(card), Self::User(_) | Self::Assistant(_) => None }
    }
}

fn live_content(live: &serde_json::Value, steps: &[crate::display::Step],
    display: Option<&crate::display::DisplaySession>,
    wanted: &[canonical_core::live_view::display_wire::DisplayPayloadRequestV1], thoughts: bool) -> Option<LiveContent> {
    let content = live.pointer("/message/content").and_then(serde_json::Value::as_array)
        .map(|content| content.iter().filter_map(|part| live_part(part, display)).collect::<Vec<_>>())
        .filter(|content| !content.is_empty()).map(serde_json::Value::Array)
        .filter(|content| !holds(steps, content, thoughts));
    let tool = live.get("tool").filter(|tool| !tool.is_null()).and_then(|tool| {
        let id = tool.get("toolCallId")?.as_str().filter(|id| !id.is_empty())?;
        let mut matches = display.and_then(crate::display::DisplaySession::accepted_window)
            .into_iter().flat_map(|window| &window.tool_cards)
            .filter(|card| card.native_tool_id.as_deref() == Some(id));
        let card = matches.next();
        if matches.next().is_some() { return None; }
        if card.is_some_and(|card| !matches!(card.state.phase,
            canonical_core::projection::ToolPhaseV1::Unknown | canonical_core::projection::ToolPhaseV1::Pending
                | canonical_core::projection::ToolPhaseV1::InProgress) && !tool_result_wanted(card, wanted)) { return None; }
        let mut tool = tool.clone();
        tool["toolCallId"] = serde_json::Value::String(card.map_or_else(
            || format!("live-tool:{id}"), |card| card.id.as_str().to_owned()));
        Some(tool)
    });
    (content.is_some() || tool.is_some()).then(|| LiveContent { turn: live["turn"].clone(), content, tool })
}

fn live_part(part: &serde_json::Value, display: Option<&crate::display::DisplaySession>) -> Option<serde_json::Value> {
    let mut part = part.clone();
    if part["type"] == "toolCall" && part["arguments"].is_string() {
        let id = part["id"].as_str()?;
        if display.and_then(crate::display::DisplaySession::accepted_window)
            .is_some_and(|window| window.tool_cards.iter().any(|card| card.native_tool_id.as_deref() == Some(id))) { return None; }
        part["id"] = serde_json::Value::String(format!("live-tool:{id}"));
    }
    Some(part)
}

fn tool_result_wanted(card: &canonical_core::projection::ToolCardV1,
    wanted: &[canonical_core::live_view::display_wire::DisplayPayloadRequestV1]) -> bool {
    card.occurrences.iter().rev().find_map(|occurrence| match &occurrence.occurrence {
        canonical_core::projection::ToolOccurrenceKindV1::Result { value, .. } => Some(value), _ => None,
    }).is_some_and(|payload| matches!(payload.payload, canonical_core::projection::PayloadStorageV1::Handle { .. })
        && wanted.iter().any(|request| request.digest == payload.digest))
}

fn retain_deferred_tool_preview(steps: &mut [crate::display::Step],
    display: Option<&crate::display::DisplaySession>,
    wanted: &[canonical_core::live_view::display_wire::DisplayPayloadRequestV1],
    live: Option<&serde_json::Value>) {
    let Some(tool) = live.and_then(|value| value.get("tool")) else { return; };
    let Some(id) = tool.get("toolCallId").and_then(serde_json::Value::as_str) else { return; };
    let Some(partial) = tool.get("partial").and_then(serde_json::Value::as_str).filter(|text| !text.is_empty()) else { return; };
    let mut cards = display.and_then(crate::display::DisplaySession::accepted_window)
        .into_iter().flat_map(|window| &window.tool_cards)
        .filter(|card| card.native_tool_id.as_deref() == Some(id));
    let Some(card) = cards.next() else { return; };
    if cards.next().is_some() || !tool_result_wanted(card, wanted) { return; }
    for step in steps {
        let crate::display::Input::Signal(signal) = &mut step.input else { continue; };
        if signal["type"] == "tool_execution_end" && signal["toolCallId"] == card.id.as_str()
            && signal["result"]["cardCompleteness"] == "partial"
            && signal["result"]["cardSourceAvailable"] == false {
            signal["result"]["content"] = serde_json::json!([{"type":"text", "text":partial}]);
        }
    }
}

fn holds(steps: &[crate::display::Step], content: &serde_json::Value, thoughts: bool) -> bool {
    let words = |kind: &str, items: &[serde_json::Value]| {
        items.iter().filter(|item| item["type"] == kind).filter_map(|item| item[kind].as_str())
            .flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ")
    };
    let items = content.as_array().map_or(&[][..], Vec::as_slice);
    let (kind, live) = match words("text", items) {
        text if !text.is_empty() => ("text", text),
        _ if thoughts => ("thinking", words("thinking", items)),
        _ => return false,
    };
    !live.is_empty()
        && steps.iter().rev()
            .filter_map(|step| match &step.input {
                crate::display::Input::Entry(entry) => entry.get("message"),
                crate::display::Input::Signal(_) => None,
            })
            .take_while(|message| message["role"] != "user")
            .filter_map(|message| message["content"].as_array())
            .find(|items| items.iter().any(|item| item["type"] == kind))
            .is_some_and(|items| words(kind, items).starts_with(&live))
}

const REWRITE_HOLD: Duration = Duration::from_millis(300);

impl Conversation {
    pub(super) fn display_replaced(&mut self) {
        self.seen = None;
        self.rewritten = None;
    }

    pub(super) fn select_task_child(&mut self,key:&crate::work::zone::ChildKey)->bool {
        self.transcript.select_task_child(key)
    }
    pub(super) fn refresh_task_clocks(&mut self)->bool {
        if !self.transcript.refresh_task_clocks() {return false;}
        self.stamp=STAMP.fetch_add(1,std::sync::atomic::Ordering::Relaxed);true
    }
    fn capture_view(&self, width: usize, capacity: usize, scroll: usize) -> Option<ViewAnchor> {
        let at_the_end = scroll == 0 && !self.applied.iter().rev().any(|step| step.origin == crate::display::LATER);
        if at_the_end || capacity == 0 { return None; }
        let start = self.transcript.row_total(width).saturating_sub(capacity).saturating_sub(scroll);
        let line = self.transcript.line_at_row(start, width);
        Some(ViewAnchor { origin: self.transcript.capture_origin_line(line)?,
            row: start.saturating_sub(self.transcript.rows_before(line, width)), stamp: self.stamp })
    }

    fn restore_view(&self, anchor: &ViewAnchor, width: usize, capacity: usize) -> Option<(usize, usize, usize)> {
        if anchor.stamp == self.stamp { return None; }
        let line = self.transcript.resolve_origin_line(&anchor.origin)?;
        let rows = self.transcript.layout_line_shared(line, width);
        let row = anchor.row.min(rows.len().saturating_sub(1));
        let start = self.transcript.rows_before(line, width) + row;
        let max = self.transcript.row_total(width).saturating_sub(capacity);
        Some((max.saturating_sub(start.min(max)).max(usize::from(max > 0)), line, row))
    }

    pub(super) fn toggle_card_fold(&mut self,id:&str)->bool {
        let changed=self.transcript.toggle_card_fold(id);
        if changed {self.stamp=STAMP.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
        changed
    }

    pub(super) fn refresh(
        &mut self,
        display: Option<&crate::display::DisplaySession>,
        shell: &Transcript,
        cwd: &str,
        after: Vec<crate::display::Step>,
        live: Option<&serde_json::Value>,
    ) {
        if self.transcript.hide_tool_activity!=shell.hide_tool_activity {
            self.transcript.set_tools_hidden(shell.hide_tool_activity);
            self.stamp=STAMP.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        }
        let thoughts = !shell.hide_thinking;
        let look = self.stamp != 0 && self.transcript.same_look(shell) && self.transcript.cwd == cwd;
        let changes = display.map(crate::display::DisplaySession::changes);
        if !look || self.seen != Some((changes, thoughts)) || self.after != after {
            let (mut steps, wanted) = display
                .and_then(|display| display.conversation(thoughts, cwd))
                .map_or_else(Default::default, |said| (said.steps, said.wanted));
            steps.extend(after.iter().cloned());
            self.wanted = wanted;
            self.seen = Some((changes, thoughts));
            self.after = after;
            self.held = Some(steps);
        }
        if let Some(steps) = self.held.as_mut() {
            retain_deferred_tool_preview(steps, display, &self.wanted, live);
        }
        let live = live.and_then(|live| live_content(live,
            self.held.as_deref().unwrap_or(&self.applied[..]), display, &self.wanted, thoughts));
        let moved = self.live.as_ref().is_some_and(|shown| live.as_ref().is_none_or(|next|
            next.turn != shown.turn || shown.tool.as_ref().is_some_and(|tool|
                next.tool.as_ref().is_none_or(|next| next["toolCallId"] != tool["toolCallId"])
                    || next.content != shown.content)
                || shown.content.is_some() && next.content.is_none()));
        if self.live.is_some() && (moved || self.held.is_some()) {
            let steps = self.held.take().unwrap_or_else(|| self.applied.clone());
            self.write(steps, look, shell, cwd);
            self.live = None;
        }
        self.refresh_steps(look, shell, cwd);
        if self.held.is_none() && live.is_some() && live != self.live {
            self.paint_live(live);
        }
    }

    fn paint_live(&mut self, live: Option<LiveContent>) {
        let Some(live) = live else { return };
        if let Some(content) = &live.content {
            if self.live.as_ref().is_none_or(|shown| shown.content.is_none()) {
                self.transcript.apply(&serde_json::json!({"type": "message_start",
                    "message": {"role": "assistant", "content": []}}));
            }
            if self.live.as_ref().is_none_or(|shown| shown.content.as_ref() != Some(content)) {
                self.transcript.apply(&serde_json::json!({"type": "message_update",
                    "message": {"role": "assistant", "content": content}}));
                for call in content.as_array().into_iter().flatten()
                    .filter(|part| part["type"] == "toolCall" && part["arguments"].is_string()) {
                    self.transcript.apply(&serde_json::json!({"type": "tool_argument_preview",
                        "tool_call_id": call["id"], "tool_name": call["name"], "field": "arguments",
                        "offset": 0, "delta": call["arguments"]}));
                }
            }
        }
        if let Some(tool) = &live.tool {
            let retained=self.transcript.retain_deferred_execution_output(
                tool["toolCallId"].as_str().unwrap_or(""),tool["partial"].as_str().unwrap_or(""));
            if !retained {
            let name = match tool["toolName"].as_str().unwrap_or("tool") {
                "read" => "Read", "ls" => "List", "find" | "grep" => "Search", name => name,
            };
            if self.live.as_ref().and_then(|shown| shown.tool.as_ref())
                .is_none_or(|shown| shown["toolCallId"] != tool["toolCallId"]) {
                if let Some(content) = &live.content {
                    self.transcript.apply(&serde_json::json!({"type": "message_end",
                        "message": {"role": "assistant", "content": content}}));
                }
                self.transcript.apply(&serde_json::json!({"type": "tool_execution_start",
                    "toolCallId": tool["toolCallId"], "toolName": name, "args": tool["args"]}));
            }
            self.transcript.apply(&serde_json::json!({"type": "tool_execution_update",
                "toolCallId": tool["toolCallId"], "toolName": name, "args": tool["args"],
                "partialResult": {"content": [{"type": "text", "text": tool["partial"]}]}}));
            }
        }
        self.live = Some(live);
        self.stamp = STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn refresh_steps(&mut self, look: bool, shell: &Transcript, cwd: &str) {
        let Some(steps) = self.held.take() else {
            return;
        };
        if look && steps.starts_with(&self.applied) {
            let from = self.applied.len();
            for step in &steps[from..] {
                step.apply(&mut self.transcript);
            }
            if steps.len() > from {
                self.stamp = STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            self.applied = steps;
            return;
        }
        if look && self.replace_cards(&steps) {
            self.applied = steps;
            return;
        }
        let reading = !self.wanted.is_empty();
        if look && reading && self.rewritten.is_some_and(|at| at.elapsed() < REWRITE_HOLD) {
            self.held = Some(steps);
            return;
        }
        self.write(steps, look, shell, cwd);
    }

    fn replace_cards(&mut self, steps: &[crate::display::Step]) -> bool {
        use crate::display::Input;
        fn calls<'a>(steps: &'a [crate::display::Step], kind: &str, id: &str) -> Vec<(usize, &'a serde_json::Value)> {
            steps.iter().enumerate().filter_map(|(index, step)| match &step.input {
                Input::Signal(signal) if signal["type"] == kind && signal["toolCallId"] == id => Some((index, signal)),
                _ => None,
            }).collect()
        }
        if self.live.is_some() || steps.len() != self.applied.len()
            || !steps.iter().zip(&self.applied).all(|(next, old)| next.origin == old.origin) { return false; }
        let changed: Vec<_> = self.applied.iter().zip(steps).filter(|(old, next)| old != next).collect();
        if changed.is_empty() { return true; }
        if changed.len() > 64 { return false; }
        if steps.iter().any(|step| matches!(&step.input, Input::Entry(entry)
            if entry["message"]["role"] == "toolResult" || entry["message"]["content"].as_array()
                .is_some_and(|blocks| blocks.iter().any(|block| matches!(block["type"].as_str(), Some("toolCall" | "tool_use")))))) {
            return false;
        }
        let mut prepared = Vec::with_capacity(changed.len());
        for (old, next) in changed {
            if let (Input::Entry(old_entry), Input::Entry(next_entry)) = (&old.input, &next.input) {
                if old_entry["message"]["role"] == "assistant" {
                    let Some(replacement) = self.transcript.prepare_bound_assistant(&old.origin, old_entry, next_entry) else { return false; };
                    prepared.push(StepReplacement::Assistant(replacement));
                    continue;
                }
                if self.applied.iter().filter(|step| step.origin == old.origin).count() != 1 { return false; }
                if matches!(old_entry["type"].as_str(), Some("compaction" | "branch_summary" | "handoff")) {
                    let Some(replacement) = self.transcript.prepare_bound_summary(&old.origin, old_entry, next_entry) else { return false; };
                    prepared.push(StepReplacement::Card(replacement));
                    continue;
                }
                let index = self.applied.iter().position(|step| step.origin == old.origin).unwrap();
                let history = self.applied[..index].iter().filter(|step| match &step.input {
                    Input::Entry(entry) => crate::paint::bound_replayed_user(entry), _ => false,
                }).count();
                let Some(replacement) = self.transcript.prepare_bound_user(&old.origin, old_entry, next_entry, history) else { return false; };
                prepared.push(StepReplacement::User(replacement));
                continue;
            }
            let (Input::Signal(old), Input::Signal(next)) = (&old.input, &next.input) else { return false; };
            let candidate = if next["type"] == "tool_execution_start" {
                next["toolCallId"].as_str().map(str::to_owned)
            } else { crate::paint::bound_card_target(next) };
            if candidate.as_deref().is_some_and(|id| prepared.iter().any(|replacement: &StepReplacement|
                replacement.card().is_some_and(|card| card.id() == id))) {
                continue;
            }
            let replacement = if next["type"] == "tool_execution_start" {
                let Some(id) = next["toolCallId"].as_str() else { return false; };
                let old_starts = calls(&self.applied, "tool_execution_start", id);
                let new_starts = calls(steps, "tool_execution_start", id);
                let old_ends = calls(&self.applied, "tool_execution_end", id);
                let new_ends = calls(steps, "tool_execution_end", id);
                let ([(old_start, old_args)], [(new_start, new_args)], [(old_end, old_result)], [(new_end, new_result)]) =
                    (&old_starts[..], &new_starts[..], &old_ends[..], &new_ends[..]) else { return false; };
                if old_start != new_start || old_end != new_end || old_start >= old_end { return false; }
                self.transcript.prepare_bound_call(old_args, new_args, old_result, new_result)
            } else { self.transcript.prepare_bound_card(old, next) };
            let Some(replacement) = replacement else { return false; };
            for sequence in [&self.applied[..], steps] {
                if sequence.iter().filter(|step| match &step.input {
                    Input::Signal(signal) => crate::paint::bound_card_target(signal).as_deref() == Some(replacement.id()),
                    Input::Entry(_) => false,
                }).count() != 1 { return false; }
            }
            prepared.push(StepReplacement::Card(replacement));
        }
        for replacement in prepared {
            match replacement { StepReplacement::Card(card) => self.transcript.apply_bound_card(card),
                StepReplacement::User(user) => self.transcript.apply_bound_user(user),
                StepReplacement::Assistant(assistant) => self.transcript.apply_bound_assistant(assistant) }
        }
        self.stamp = STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        true
    }

    fn write(&mut self, steps: Vec<crate::display::Step>, look: bool, shell: &Transcript, cwd: &str) {
        let mut transcript = Transcript::default();
        transcript.take_look(shell);
        transcript.retain_card_folds(&self.transcript);
        transcript.cwd = cwd.to_owned();
        for step in &steps {
            step.apply_rewritten(&mut transcript);
        }
        transcript.retain_task_state(&self.transcript);
        if look {
            transcript.keep_rows_of(&self.transcript);
        }
        self.transcript = transcript;
        self.applied = steps;
        self.rewritten = Some(Instant::now());
        self.stamp = STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn set_card_design(&mut self, pack: Option<std::sync::Arc<lib_presentation::cards::ValidatedPack>>) {
        self.transcript.set_card_design(pack);
        self.stamp = STAMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn refresh_composer_keys(&mut self) {
        self.transcript.refresh_tool_cards();
        self.stamp=STAMP.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    pub(super) fn transcript_mut(&mut self) -> &mut Transcript {
        &mut self.transcript
    }

    pub(super) fn set_turn_outline(&mut self,origins:std::collections::BTreeSet<String>)->bool {
        self.transcript.set_turn_outline(origins)
    }

    pub(super) fn stamp(&self) -> u64 {
        self.stamp
    }

    pub(super) fn navigation_steps(&self) -> &[crate::display::Step] { &self.applied }

    pub(super) fn wanted(&self) -> Option<&canonical_core::live_view::display_wire::DisplayPayloadRequestV1> {
        self.wanted.first()
    }

    pub(super) fn waiting_for_live_tool(&self, display: &crate::display::DisplaySession,
        live: &serde_json::Value) -> bool {
        let Some(id) = live.pointer("/tool/toolCallId").and_then(serde_json::Value::as_str) else { return false; };
        let mut cards = display.accepted_window().into_iter().flat_map(|window| &window.tool_cards)
            .filter(|card| card.native_tool_id.as_deref() == Some(id));
        let Some(card) = cards.next() else { return false; };
        cards.next().is_none() && tool_result_wanted(card, &self.wanted)
    }

    pub(super) fn block_at(&self, row: usize, width: usize) -> Option<&str> {
        if row >= self.transcript.row_total(width) {
            return None;
        }
        let line = self.transcript.line_at_row(row, width);
        self.transcript.origin_at(line).map(|(_, origin)| origin)
    }

    pub(super) fn block_at_line(&self, line: usize) -> Option<&str> {
        if line >= self.transcript.lines().len() { return None; }
        self.transcript.origin_at(line).map(|(_, origin)| origin)
    }
}

impl UiLoop {
    pub(super) fn poll_display(&mut self) {
        self.poll_parked();
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() { return; }
        if self.bound.is_some() {
            self.poll_bound_chat();
        }
    }

    pub(super) fn refresh_conversation(&mut self) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() { return; }
        if self.preview_only() || self.sdk_output_available() {
            self.conversation = None;
            if self.bound.is_some() {self.transcript.clear_task_workzone();}
            return;
        }
        let after = self.bound.as_ref().map_or_else(Vec::new, |bound| bound.echoes.steps());
        let live = self.bound.as_ref().and_then(|bound| bound.live.as_ref());
        if self.display.is_none() && after.is_empty() && live.is_none() {
            self.conversation = None;
            if self.bound.is_some() {self.transcript.clear_task_workzone();}
            return;
        }
        let cwd = self.bound.as_ref().and_then(|bound| bound.path.as_deref()).unwrap_or_default();
        let chat_visible = self.native.is_none()
            && self.overlay.as_ref().is_none_or(|overlay| overlay.kind == Kind::Search)
            && self.management.is_none()
            && self.frontend.pairing.is_none() && !self.bound_interaction_open() && !self.create_context_waiting()
            && self.offer_step.is_none() && self.create_chooser.is_none() && self.create_review.is_none()
            && self.role_child.as_ref().is_none_or(|panel| panel.dismissed);
        let width = self.view.main_width().max(1);
        let capacity = self.content_geometry.as_ref().map_or(self.prev_body, |geometry| geometry.capacity);
        let looking = self.scroll == 0 && self.bound.as_ref().is_some_and(|bound| bound.looking_for_message());
        let anchor = (chat_visible && !looking && self.card_scroll_hold.is_none()).then(|| self.conversation.as_ref()
            .and_then(|conversation| conversation.capture_view(width, capacity, self.scroll))).flatten();
        self.conversation
            .get_or_insert_with(Conversation::default)
            .refresh(self.display.as_ref(), &self.transcript, cwd, after, live);
        if let Some((scroll, line, row)) = anchor.as_ref().and_then(|anchor| self.conversation.as_ref()
            .and_then(|conversation| conversation.restore_view(anchor, width, capacity))) {
            self.scroll = scroll;
            if scroll == 0 { self.hold_bound_card_line(line, row, capacity); }
        }
        if let Some(conversation)=self.conversation.as_ref().filter(|_|self.bound.is_some()) {
            self.transcript.copy_task_workzone(conversation.transcript());
        }
    }

    pub(super) fn conversation_key(&mut self, key: KeyEvent) -> Result<bool, String> {
        use lib_terminal_io::event::KeyModifiers;
        if self.native.is_some() || self.display.is_none() || self.palette.is_some() {
            return Ok(false);
        }
        let Some(chat) = self.conversation.as_ref().map(Conversation::transcript) else {
            return Ok(false);
        };
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::F(4) => {
                let history = chat.response_history();
                match history.last().cloned() {
                    Some(source) => {
                        self.overlay = Some(Overlay::detail_history(source, history));
                        self.select.clear();
                    }
                    None => self.transcript.show_error("No completed response or tool result to inspect"),
                }
            }
            KeyCode::Up if control => crate::term::jump_user_prompt(chat, &mut self.scroll, -1, self.view),
            KeyCode::Down if control => crate::term::jump_user_prompt(chat, &mut self.scroll, 1, self.view),
            KeyCode::End if !control && !self.device.info().scroll
                && self.display.as_ref().is_some_and(crate::display::DisplaySession::more_after) => {
                if let Some(display) = self.display.as_mut() { display.leave_pages(); }
                self.conversation = None;
                self.scroll = 0;
            }
            KeyCode::Char('f') if control && key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.overlay = Some(Overlay::search(chat));
            }
            KeyCode::Char('x') if control && self.selection_copy_text().is_none() => {
                let answer = chat.last_assistant_source.clone();
                if answer.is_empty() {
                    self.transcript.show_error("No agent messages to copy yet.");
                } else {
                    copy_selection_text(&mut self.transcript, &answer)?;
                }
            }
            _ => return Ok(false),
        }
        self.dirty = true;
        Ok(true)
    }
}
