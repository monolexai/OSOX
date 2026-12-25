use super::{json_u64, usage::ParsedUsage, Transcript};
use ox_protocol::ui::MessageEndPayload;
use serde_json::Value;

impl Transcript {
    fn write_identified_user(&mut self,event:&Value,text:&str) {
        let verified=super::root_navigation::verified(event,&self.session_id);
        let navigation_id=event.pointer("/canonical/messageId").filter(|_|verified)
            .or_else(|| event.get("historyEntryId"))
            .or_else(|| event.get("nativeMessageId").filter(|_|self.native_turn_source))
            .and_then(Value::as_str)
            .filter(|_|event.pointer("/message/authorship").and_then(Value::as_str)!=Some("machine_context"));
        let native=event.pointer("/canonical/messageId").or_else(||event.get("nativeMessageId"))
            .and_then(Value::as_str)
            .filter(|_|self.native_turn_source)
            .filter(|_|event.pointer("/message/authorship").and_then(Value::as_str)!=Some("machine_context"));
        let claimed=self.last_user_start.and_then(|start|self.root_navigation.user_at(start)
            .or_else(||self.origins.get(&start).and_then(|origin|origin.strip_prefix("__native_user:"))));
        let distinct=navigation_id.or(native).zip(claimed).is_some_and(|(new,old)|new!=old);
        self.write_user_mode(text,!distinct);
        if let (Some(id),Some(start))=(native,self.last_user_start) {
            self.origins.insert(start,std::sync::Arc::from(format!("__native_user:{id}")));
        }
        if let (Some(id),Some(start))=(navigation_id,self.last_user_start) {
            self.root_navigation.user(id,start,text);
        }
        if (event.pointer("/message/steered").and_then(Value::as_bool) == Some(true)
            || event.pointer("/message/phase").and_then(Value::as_str) == Some("steered"))
            && event.pointer("/message/authorship").and_then(Value::as_str) != Some("machine_context") {
            if let Some(start) = self.last_user_start {
                let label = self.line_prefixes.range(start..self.lines.len())
                    .find(|(index, prefix)| prefix.prompt && self.lines[**index] == prefix.first)
                    .map(|(index, _)| *index);
                if let Some(index) = label {
                    let tag = format!("{}steered", " ".repeat(self.output_pad));
                    if self.lines[index] != tag {
                        self.lines[index] = tag.clone();
                        if let Some(prefix) = self.line_prefixes.get_mut(&index) { prefix.first = tag; }
                        self.forget_rows_from(index);
                    }
                }
            }
        }
    }

    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub(super) fn on_message_start(&mut self, event: &Value) {
        self.flush_current();
        let role = role_of(event);
        if role == "assistant" && super::root_navigation::verified(event,&self.session_id) {
            if let Some(id)=event.pointer("/canonical/messageId").and_then(Value::as_str) {self.root_navigation.message_run(id);}
        }
        if role == "compactionSummary" {
            let summary = event
                .pointer("/message/summary")
                .and_then(Value::as_str)
                .unwrap_or("");
            let tokens = event
                .pointer("/message/tokensBefore")
                .and_then(json_u64)
                .unwrap_or(0);
            self.paint_compaction_facts(summary, tokens, &event["message"]);
            self.clear_current();
            return;
        }
        if role == "branchSummary" {
            let summary = event
                .pointer("/message/summary")
                .and_then(Value::as_str)
                .unwrap_or("");
            self.paint_branch_summary(summary);
            self.clear_current();
            return;
        }
        self.current_role = Some(role.clone());
        let (thinking, text) = if role == "user" {
            (String::new(), user_display_of(event))
        } else {
            parts_of(event)
        };
        self.current_thinking = thinking;
        self.current_text = text;
        if role == "user" && !self.current_text.is_empty() {
            self.write_identified_user(event,&self.current_text.clone());
            self.clear_current();
        }
    }

    pub(super) fn on_message_update(&mut self, event: &Value) {
        let ev = event
            .pointer("/assistantMessageEvent/type")
            .and_then(Value::as_str);
        let delta = event
            .pointer("/assistantMessageEvent/delta")
            .and_then(Value::as_str);
        match ev {
            Some("thinking_delta") => {
                if self.thinking_start.is_none() {
                    self.thinking_start = Some(std::time::Instant::now());
                }
                if let Some(delta) = delta {
                    self.current_thinking.push_str(delta);
                }
                self.upsert_thinking();
            }
            Some("text_delta") => {
                if let Some(delta) = delta {
                    self.current_text.push_str(delta);
                }
                self.upsert_assistant();
            }
            _ => {
                let (thinking, text) = parts_of(event);
                if !thinking.is_empty() {
                    self.current_thinking = thinking;
                    self.thinking_settled.forget();
                    self.upsert_thinking();
                }
                if !text.is_empty() {
                    self.current_text = text;
                    self.assistant_settled.forget();
                    self.upsert_assistant();
                }
            }
        }
    }

    pub(super) fn on_message_end(&mut self, event: &Value, message: &MessageEndPayload) {
        let role = message.role.as_str();
        if role == "assistant" && super::root_navigation::verified(event,&self.session_id) {
            if let Some(id)=event.pointer("/canonical/messageId").and_then(Value::as_str) {self.root_navigation.message_run(id);}
        }
        let (thinking, text) = if role == "user" {
            (String::new(), user_display_of(event))
        } else {
            parts_of(event)
        };
        if role == "user" {
            if !text.is_empty() {
                self.live.user(&text);
                self.write_identified_user(event,&text);
            }
        } else if role == "assistant" {
            if let Some(model) = &message.model {
                let identity = message.provider.as_ref().map(|provider|format!("{provider}/{model}"))
                    .unwrap_or_else(||model.clone());
                if self.answered_model.as_ref().is_some_and(|previous| previous != &identity) {
                    if let Some(lines) = crate::ui::output_lifecycle::notice_lines(
                        &serde_json::json!({"type":"info","message":format!("model: {identity}")})) {
                        self.show_output_lines(lines, false);
                    }
                }
                self.answered_model = Some(identity);
            }
            if !thinking.is_empty() {
                self.current_thinking = thinking;
            }
            if !text.is_empty() {
                self.current_text = text;
            }
            if message.stop_reason() == Some("error")
                && message.error_message().is_some_and(|label| label.trim() == self.current_text.trim()) {
                self.current_text.clear();
            }
            self.live.assistant(
                &self.current_text,
                &self.current_thinking,
                super::status::stop_line(event, message),
                message.usage.is_some(),
            );
            self.upsert_thinking_finish();
            self.upsert_assistant_finish();
            self.paint_assistant_stop(event, message);
        }
        if role == "assistant" || role == "toolResult" {
            if let Some(usage) = message.usage.as_ref().map(ParsedUsage::from) {
                self.add_usage(&usage, role == "assistant");
                if role == "assistant" {
                    if message.model.as_deref().is_none_or(|model| self.model.is_empty() || model == self.model)
                        && message.provider.as_deref().is_none_or(|provider| self.model_provider.is_empty() || provider == self.model_provider)
                    {
                        self.observe_context_usage(&usage);
                    }
                    self.maybe_cache_miss(&usage, message);
                    if self.output_turn.is_some() {
                        let (input, output) = self.pending_turn_usage.unwrap_or_default();
                        self.pending_turn_usage = Some((input.saturating_add(usage.input), output.saturating_add(usage.output)));
                    } else {
                        self.append_layout_lines(vec![crate::ui::output_lifecycle::turn_usage_rule(
                            usage.input, usage.output).padded(self.output_pad)]);
                    }
                }
            }
        }
        self.clear_current();
    }
}

fn role_of(event: &Value) -> String {
    event
        .pointer("/message/role")
        .and_then(Value::as_str)
        .unwrap_or("assistant")
        .to_string()
}

pub(super) fn parts_of(event: &Value) -> (String, String) {
    if let Some(text) = event.pointer("/message/content").and_then(Value::as_str) {
        return (String::new(), text.to_owned());
    }
    let mut thinking = String::new();
    let mut text = String::new();
    if let Some(items) = event.pointer("/message/content").and_then(Value::as_array) {
        for item in items {
            match item.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(part) = item.get("text").and_then(Value::as_str) {
                        text.push_str(part);
                    }
                }
                Some("thinking") => {
                    if let Some(part) = item.get("thinking").and_then(Value::as_str) {
                        thinking.push_str(part);
                    }
                }
                _ => {}
            }
        }
    }
    (thinking, text)
}

pub(super) fn user_display_of(event: &Value) -> String {
    if let Some(text) = event.pointer("/message/content").and_then(Value::as_str) {
        return text.to_owned();
    }
    let Some(items) = event.pointer("/message/content").and_then(Value::as_array) else {
        return String::new();
    };
    let mut text = String::new();
    let mut image_count = 0usize;
    for item in items {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(part) = item.get("text").and_then(Value::as_str) {
                    text.push_str(part);
                }
            }
            Some("image") => image_count = image_count.saturating_add(1),
            _ => {}
        }
    }
    if image_count == 0 {
        return text;
    }
    let mut display = (1..=image_count)
        .map(|index| format!("[Image #{index}]"))
        .collect::<Vec<_>>()
        .join("\n");
    if !text.is_empty() {
        display.push_str("\n\n");
        display.push_str(&text);
    }
    display
}

