use super::{content_text_value, json_u64, parse_skill_block, parts_of, Transcript};
use serde_json::{json, Value};

impl Transcript {
    pub(crate) fn replay_appended<'a>(&mut self, nodes: impl IntoIterator<Item = &'a Value>) {
        for node in nodes {
            replay_entry(self, node.get("entry").unwrap_or(node));
        }
    }

    pub fn replay_session_path(&mut self, nodes: &[Value], leaf_id: &str) {
        self.native_turn_source=true;
        self.replay_users.clear();
        let path = if leaf_id.is_empty() {
            first_spine(nodes)
        } else {
            path_to_leaf(nodes, leaf_id).unwrap_or_else(|| first_spine(nodes))
        };
        for node in path {
            replay_entry(self, node.get("entry").unwrap_or(node));
        }
    }
}

fn first_spine(nodes: &[Value]) -> Vec<&Value> {
    crate::session_tree::Index::new(nodes).first_path()
}

fn path_to_leaf<'a>(nodes: &'a [Value], leaf: &str) -> Option<Vec<&'a Value>> {
    crate::session_tree::Index::new(nodes).path(leaf)
}

pub(super) fn replay_entry(transcript: &mut Transcript, entry: &Value) {
    let typ = entry.get("type").and_then(Value::as_str).unwrap_or("");
    match typ {
        "thinking_level_change" => {
            if entry["configured"].is_string() && entry["thinkingLevel"].is_string() {
                transcript.apply(json!({"type":"thinking_resolved", "configured":entry["configured"], "level":entry["thinkingLevel"]}));
            }
        }
        "model_change" if entry["role"].is_null() => {
            transcript.last_context_tokens = None;
        }
        "plan_document"=>transcript.apply(json!({"type":"plan_proposed","document":entry["document"]})),
        "plan_mode" if entry["cancelled"]==true=>transcript.apply(json!({"type":"plan_state","action":"cancel"})),
        "admission_recorded" if entry["planReview"].is_object()=>transcript.apply(json!({
            "type":"plan_state","action":entry["planReview"]["action"],"documentId":entry["planReview"]["documentId"]})),
        "compaction" => {
            let summary = entry.get("summary").and_then(Value::as_str).unwrap_or("");
            let tokens = entry.get("tokensBefore").and_then(json_u64).unwrap_or(0);
            let mut result = json!({
                "summary": summary,
                "tokensBefore": tokens
            });
            if let Some(usage) = entry.get("usage") {
                result["usage"] = usage.clone();
            }
            for field in ["tokensAfter","method","warning"] {
                if let Some(value)=entry.get(field) {result[field]=value.clone();}
            }
            transcript.apply(json!({
                "type":"compaction_end",
                "aborted": false,
                "result": result
            }));
        }
        "branch_summary" => {
            let summary = entry.get("summary").and_then(Value::as_str).unwrap_or("");
            let typed_label = entry["dividerLabel"].as_str();
            if let (Some(id),Some(name))=(entry["id"].as_str(),entry["name"].as_str()
                .filter(|name|typed_label.is_some() || !matches!(*name,"branch"|"branch_summary"))) {
                let label = typed_label.unwrap_or_else(|| match name {
                    "rewind" => "Rewound", "fork" => "Forked", "resume" => "Resumed",
                    "handoff" => "Handed off", _ => name,
                });
                transcript.observation_card(&json!({"id":id,"family":"divider","verb":"Event","subject":label,"body":summary,"state":"complete"}));
            } else {transcript.paint_branch_summary(summary);}
        }
        "handoff" => {
            if let Some(id)=entry["id"].as_str() {
                transcript.observation_card(&json!({"id":id,"family":"divider","verb":"Handoff","subject":"Handed off",
                    "body":entry["summary"].as_str().or_else(||entry["document"].as_str()).unwrap_or(""),"state":"complete"}));
            }
        }
        "custom_message" if entry["display"] != false => {
            let custom_type = entry
                .get("customType")
                .and_then(Value::as_str)
                .unwrap_or("custom");
            transcript.paint_custom_message(custom_type, &content_text_value(entry.get("content")));
        }
        "message" => {
            let Some(message) = entry.get("message") else {
                return;
            };
            let role = message.get("role").and_then(Value::as_str).unwrap_or("");
            if role == "bashExecution" {
                let cmd = message.get("command").and_then(Value::as_str).unwrap_or("");
                let excluded = message
                    .get("excludeFromContext")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                transcript.paint_user_bash(cmd, excluded);
                transcript.work.discard_transient(&format!("user-bash:{}", transcript.bash_card_serial));
                transcript.bash_running = false;
                transcript.bash_output = message
                    .get("output")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                transcript.bash_cancelled =
                    message.get("cancelled").and_then(Value::as_bool) == Some(true);
                transcript.bash_duration_ms = message.get("durationMs").and_then(Value::as_u64);
                transcript.bash_completeness = Some(super::responses::bash_completeness(
                    Some(message), message.get("output").and_then(Value::as_str).is_some(), &transcript.bash_output));
                transcript.bash_exit = message.get("exitCode").and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_u64().and_then(|n| i64::try_from(n).ok()))
                });
                transcript.rebuild_bash_card();
                return;
            }
            if role == "toolResult" {
                let id = message
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let err = message
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if transcript.native_turn_source { transcript.root_navigation.finish_tool(id, message); }
                transcript.apply(json!({
                    "type":"tool_execution_end",
                    "toolCallId": id,
                    "result": message,
                    "isError": err
                }));
                return;
            }
            let mut started=json!({"type":"message_start","message":message});
            if transcript.native_turn_source {started["nativeMessageId"]=entry["id"].clone();}
            transcript.apply(started);
            transcript.apply(json!({"type":"message_end","message": message}));
            if role == "user" {
                let text = parts_of(&json!({"message": message})).1;
                if !text.is_empty() {
                    transcript.replay_users.push(replay_history_text(&text));
                }
            }
            if role == "assistant" {
                if transcript.native_turn_source {
                    if let Some(id) = entry["id"].as_str() { transcript.root_navigation.message_run(id); }
                }
                if let Some(items) = message.get("content").and_then(Value::as_array) {
                    for item in items {
                        if item.get("type").and_then(Value::as_str) != Some("toolCall") {
                            continue;
                        }
                        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                        let name = item.get("name").and_then(Value::as_str).unwrap_or("tool");
                        let args = item.get("arguments").cloned().unwrap_or(Value::Null);
                        let (name, args) = ox_protocol::ui::server_call(name, &args).unwrap_or_else(|| (name.to_owned(), args));
                        if transcript.native_turn_source && !transcript.tool_states.contains_key(id) {
                            transcript.root_navigation.tool(id, &name, &args);
                        }
                        transcript.apply(json!({
                            "type":"tool_execution_start",
                            "toolCallId": id,
                            "toolName": name,
                            "args": args
                        }));
                    }
                }
            }
        }
        _ => {}
    }
}

fn replay_history_text(text: &str) -> String {
    if let Some(skill) = parse_skill_block(text) {
        skill
            .user_message
            .unwrap_or_else(|| format!("/skill:{}", skill.name))
    } else {
        text.to_string()
    }
}

pub fn count_compaction_entries(nodes: &[Value]) -> u64 {
    let mut count = 0;
    for node in crate::session_tree::Index::new(nodes).nodes {
        let entry = node.get("entry").unwrap_or(node);
        if entry.get("type").and_then(Value::as_str) == Some("compaction") {
            count += 1;
        }
    }
    count
}

