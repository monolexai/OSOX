use ox_protocol::canonical::{
    self,
    journal::{Event, Record, State},
};
use ox_protocol::ui::CanonicalFrontier;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::Path;

#[derive(Default)]
pub struct Display {
    state: State,
    replaying: bool,
    address: String,
    ordinals: std::collections::BTreeMap<String, usize>,
    journal: Option<std::path::PathBuf>,
    tasks: canonical::native_tasks::Projection,
    task_rows: std::collections::BTreeMap<String,Value>,
    task_order: Vec<String>,
}
impl Display {
    pub(crate) fn recorded_text(path: &Path) -> Result<String, String> {
        let display = Self::catch_up(path)?;
        let mut transcript = crate::paint::Transcript::default();
        for message in display.state.messages {
            let entry = json!({
                "type": "message",
                "id": message.message_id,
                "message": canonical::legacy_message(&message.message),
            });
            transcript.replay_appended([&entry]);
        }
        Ok(crate::paint::ansi_strip(&transcript.lines().join("\n")).into_owned())
    }

    pub fn catch_up(path: &Path) -> Result<Self, String> {
        Self::catch_up_with(path, || Ok(()))
    }

    pub fn catch_up_with(
        path: &Path,
        mut check: impl FnMut() -> Result<(), String>,
    ) -> Result<Self, String> {
        check()?;
        let mut display = Self::default();
        display.fold_journal_with(path, &mut check)?;
        display.journal = Some(path.to_path_buf());
        Ok(display)
    }

    pub fn fold_journal_with(
        &mut self,
        path: &Path,
        check: impl FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        visit_journal(path, check, |record| {
            if self.state.session_id.as_deref() != Some(&record.session_id)
                || record.sequence > self.state.sequence
            {
                self.fold(record)?;
            }
            Ok(false)
        })?;
        self.replaying = false;
        Ok(())
    }

    pub fn accept(&mut self, value: Value) -> Result<Vec<Value>, String> {
        if value["type"] == "response" && value["command"] == "controller_view" {
            return Ok(Vec::new());
        }
        if value["type"] == "response"
            && value["command"] == "get_bootstrap"
            && value["success"] == true
        {
            let frontier: CanonicalFrontier = serde_json::from_value(value["data"]["frontier"].clone())
                .map_err(|error| format!("canonical snapshot frontier: {error}"))?;
            let mut events = self.align_snapshot(&frontier)?;
            self.append_task_snapshot(&mut events);
            events.push(value);
            return Ok(events);
        }
        if value["type"] == "canonical_replay_end" {
            self.replaying = false;
            return Ok(vec![]);
        }
        if value["schema"] != canonical::journal::SCHEMA {
            if value["type"]=="response"&&value["success"]==true
                &&value["command"]=="get_tree" {
                let mut events=vec![value];self.append_task_snapshot(&mut events);
                return Ok(events);
            }
            return Ok(vec![value]);
        }
        let mut line = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        line.push(b'\n');
        let Ok(record) = Record::from_line(&line) else { return Ok(vec![]) };
        let folded = match self.fold(&record) {
            Ok(folded) => folded,
            Err(error) => return self.recover(&record).map_err(|recovery| {
                format!("canonical resync required: {error}; {recovery}")
            }),
        };
        if !folded {
            return Ok(vec![]);
        }
        if self.replaying {
            return Ok(vec![]);
        }
        self.semantic(&record)
    }

    fn append_task_snapshot(&mut self,events:&mut Vec<Value>) {
        let mut order=self.task_order.iter().filter(|id|self.task_rows.contains_key(id.as_str())).collect::<Vec<_>>();
        order.sort_by_key(|id|self.state.agents.children.get(id.as_str())
            .and_then(|child|self.ordinals.get(&child.request_id)).copied().unwrap_or(usize::MAX));
        for at in 0..order.len() {
            let Some(task)=self.task_rows.get(order[at].as_str()) else { continue };
            let mut task=task.clone();task["type"]=json!("task_observation");
            if let Some(usage)=task.pointer("/event/direct_usage").filter(|usage|!usage.is_null()).cloned() {task["usage"]=usage;}
            task["canonical"]=json!({"sessionId":self.state.session_id,
                "sequence":self.state.sequence,"digest":self.state.digest});
            events.push(task);
        }
    }

    fn align_snapshot(&mut self, frontier: &CanonicalFrontier) -> Result<Vec<Value>, String> {
        let Some(path) = self.journal.clone() else {
            return Ok(Vec::new());
        };
        if self.state.session_id.as_ref().is_some_and(|session| session != &frontier.session_id) {
            return Err("canonical resync required: snapshot session changed".into());
        }
        let observed_sequence = self.state.sequence;
        let through = frontier.sequence.max(observed_sequence);
        let mut sequence = 0;
        let mut events = Vec::new();
        visit_journal(&path, || Ok(()), |record| {
            if record.session_id != frontier.session_id {
                return Err("canonical journal gap or conflicting revision".into());
            }
            sequence = record.sequence;
            if record.sequence > self.state.sequence {
                if self.fold(record)? && !self.replaying {
                    events.extend(self.semantic(record)?);
                }
            }
            Ok(sequence == through)
        }).map_err(|error| format!("canonical resync required: {error}"))?;
        self.replaying = false;
        Ok(events)
    }

    fn recover(&mut self, incoming: &Record) -> Result<Vec<Value>, String> {
        let path = self.journal.clone().ok_or("no journal for gap recovery")?;
        if self.state.session_id.as_ref().is_some_and(|session| session != &incoming.session_id) {
            return Err("canonical journal session mismatch".into());
        }
        let observed_sequence = self.state.sequence;
        let through = incoming.sequence.max(observed_sequence);
        let mut sequence = 0;
        let mut found_incoming = false;
        let mut events = Vec::new();
        visit_journal(&path, || Ok(()), |record| {
            if record.session_id != incoming.session_id {
                return Err("canonical journal gap or conflicting revision".into());
            }
            sequence = record.sequence;
            if sequence == incoming.sequence {
                found_incoming = true;
            }
            if record.sequence > self.state.sequence && self.fold(record)? && !self.replaying {
                events.extend(self.semantic(record)?);
            }
            Ok(sequence == through)
        })?;
        if incoming.sequence > observed_sequence && !found_incoming {
            if self.fold(incoming)? && !self.replaying {
                events.extend(self.semantic(incoming)?);
            }
        }
        Ok(events)
    }

    fn child_task_event(&self, child:&str)->Option<Value> {
        let state=self.state.agents.children.get(child)?;
        let ordinal=*self.ordinals.get(&state.request_id)?;
        let spec=self.state.agents.requests.get(&state.request_id).map(|request|&request.spec);
        let resumed=state.resumes.values().find(|resume|resume.attempt_id==state.attempt_id);
        let child_state=serde_json::to_value(state).ok()?;
        Some(json!({"type":"subagent_status","child_id":child,"attempt_id":state.attempt_id,
            "address":ox_protocol::agent_address::child(&self.address,ordinal),
            "status":state.status,"closed":state.closed,"outcome":state.outcome,
            "parent_id":self.state.agents.parent_id,"task":resumed.map(|resume|&resume.task).or_else(||spec.map(|spec|&spec.task)),
            "model":resumed.is_none().then(||spec.map(|spec|&spec.model)).flatten(),
            "context":self.task_rows.get(child).and_then(|task|task.get("context")).or_else(||child_state.get("context")),
            "effort":resumed.is_none().then(||spec.and_then(|spec|spec.limits.as_ref()).and_then(|limits|limits.reasoning_effort.as_ref())).flatten()}))
    }

    fn semantic(&self, record: &Record) -> Result<Vec<Value>, String> {
        let mut events = match &record.body {
            Event::Agent { record } => {
                let value = serde_json::to_value(&record.event).map_err(|e| e.to_string())?;
                if let Some(child) = value["child_id"].as_str() {
                    self.child_task_event(child).into_iter().collect()
                } else {
                    vec![]
                }
            }
            Event::MessageStarted { message, .. } => {
                vec![json!({"type":"message_start","message":canonical::legacy_message(message)})]
            }
            Event::BlockDelta {
                message_id,
                block_index,
                text,
                ..
            } => {
                let delta_type = self
                    .state
                    .messages
                    .iter()
                    .find(|message| message.message_id == *message_id)
                    .and_then(|message| message.message.content.get(*block_index))
                    .map_or("text_delta", |block| {
                        if matches!(block, canonical::types::Block::Thinking { .. }) {
                            "thinking_delta"
                        } else {
                            "text_delta"
                        }
                    });
                vec![json!({"type":"message_update","assistantMessageEvent":{"type":delta_type,"delta":text}})]
            }
            Event::MessageRecorded {
                message,
                metadata,
                ..
            } => vec![json!({"type":"message_end","message":canonical::restore_message(message,metadata)})],
            Event::MessageCompleted { message_id } => self
                .state
                .messages
                .iter()
                .find(|m| m.message_id == *message_id)
                .map(|message| vec![json!({"type":"message_end","message":canonical::legacy_message(&message.message)})])
                .unwrap_or_default(),
            Event::MessageInterrupted { reason, .. } => vec![
                json!({"type":"auto_retry_start","attempt":0,"maxAttempts":0,"delayMs":0,"errorMessage":reason}),
            ],
            Event::ToolCompleted { invocation_id, .. } => {
                self.state.messages.iter().rev().find_map(|message|{
                    let metadata=&message.provenance.as_ref()?["metadata"];
                    (metadata["toolCallId"].as_str()==Some(invocation_id)).then(||{
                        let result=canonical::restore_message(&message.message,metadata);
                        vec![json!({"type":"tool_execution_end","toolCallId":invocation_id,"toolName":result["toolName"],"isError":result["isError"],"result":result})]
                    })
                }).unwrap_or_default()
            }
            Event::StateRecorded{name,value} if name=="plan_document"=>
                vec![json!({"type":"plan_proposed","document":value["document"]})],
            Event::StateRecorded{name,value} if name=="plan_mode"=>
                vec![json!({"type":"plan_state","enabled":value["enabled"],"action":if value["cancelled"]==true {"cancel"} else {"enter"}})],
            Event::StateRecorded{name,value} if name=="admission_recorded"&&value["planReview"].is_object()=>
                vec![json!({"type":"plan_state","action":value["planReview"]["action"],"documentId":value["planReview"]["documentId"]})],
            Event::Lifecycle { name, payload } => match name.as_str() {
                "agent_task_context" => payload["child_id"].as_str()
                    .and_then(|child|self.child_task_event(child)).into_iter().collect(),
                "diagnostics" => diagnostic_card(payload, &record.digest).into_iter().collect(),
                "tool_started" => vec![
                    json!({"type":"tool_execution_start","toolCallId":payload["id"],"toolName":payload["name"],"args":payload["arguments"]}),
                ],
                "tool_output" => vec![
                    json!({"type":"tool_execution_update","toolCallId":payload["invocation_id"],"delta":payload["text"]}),
                ],
                "tool_completed" => vec![
                    json!({"type":"tool_execution_end","toolCallId":payload["toolCallId"],"toolName":payload["toolName"],"isError":payload["isError"],"result":payload}),
                ],
                "agent_settled" => {
                    let mut result = vec![
                        json!({"type":"agent_end","messages":[],"willRetry":false}),
                        json!({"type":"agent_settled"}),
                    ];
                    if let Some(error) = payload["error"].as_str().filter(|error| !ox_protocol::aborted::is_abort(error)) {
                        result.insert(0,json!({"type":"response","command":"prompt","success":false,"error":error}));
                    }
                    result
                }
                _ => {
                    let mut event = payload.clone();
                    event["type"] = json!(name);
                    vec![event]
                }
            },
            _ => vec![],
        };
        let message_id = match &record.body {
            Event::MessageRecorded { message_id, .. }
            | Event::MessageStarted { message_id, .. }
            | Event::BlockDelta { message_id, .. }
            | Event::MessageCompleted { message_id }
            | Event::MessageInterrupted { message_id, .. } => Some(message_id),
            _ => None,
        };
        for event in &mut events {
            event["canonical"] = json!({
                "sessionId": record.session_id,
                "sequence": record.sequence,
                "digest": record.digest,
            });
            if let Some(message_id) = message_id {
                event["canonical"]["messageId"] = json!(message_id);
            }
        }
        Ok(events)
    }

    fn fold(&mut self, record: &Record) -> Result<bool, String> {
        if matches!(record.body, Event::SessionOpened { .. })
            && self.state.session_id.as_ref() != Some(&record.session_id)
        {
            self.state = State::default();
            self.replaying = true;
            self.address = record.session_id.clone();
            self.ordinals.clear();
            self.tasks=canonical::native_tasks::Projection::default();
            self.task_rows.clear();self.task_order.clear();
        }
        if !self.state.apply(record) {
            return Ok(false);
        }
        let task=match &record.body {
            Event::Agent{record}=>self.tasks.agent(record)?,
            Event::Lifecycle{name,payload} if name=="agent_task_context"=>self.tasks.context(payload)?,
            Event::Lifecycle{name,payload} if name=="child_usage"=>{
                self.tasks.usage(payload);
                self.tasks.current(payload["child_id"].as_str().unwrap_or_default())?
            },
            Event::MessageRecorded{message,..}=>{self.tasks.message(message);None},
            Event::MessageCompleted{message_id}=>{
                if let Some(message)=self.state.messages.iter().find(|m|m.message_id==*message_id) {self.tasks.message(&message.message);}
                None
            },
            _=>None,
        };
        if let Some(task)=task {
            if !self.task_rows.contains_key(&task.task_id) {self.task_order.push(task.task_id.clone());}
            self.task_rows.insert(task.task_id.clone(),serde_json::to_value(task).map_err(|error|error.to_string())?);
        }
        if let Event::Agent { record } = &record.body {
            if let canonical::agents::Event::SpawnRequested { request_id, .. } = &record.event {
                let ordinal = self.ordinals.len();
                self.ordinals.insert(request_id.clone(), ordinal);
            }
        }
        if let Event::Lifecycle { name, payload } = &record.body {
            if name == "agent_configuration" {
                if let Some(address) = payload["address"].as_str() {
                    self.address = address.into();
                }
            }
        }
        Ok(true)
    }
}

fn diagnostic_card(payload: &Value, id: &str) -> Option<Value> {
    crate::paint::diagnostics::card(payload, id)
}

fn visit_journal(
    path: &Path,
    mut check: impl FnMut() -> Result<(), String>,
    mut visit: impl FnMut(&Record) -> Result<bool, String>,
) -> Result<(), String> {
    check()?;
    let file = std::fs::File::open(path)
        .map_err(|error| format!("journal fold {}: {error}", path.display()))?;
    check()?;
    let mut reader = BufReader::new(file);
    loop {
        check()?;
        let mut line = Vec::new();
        let count = reader.read_until(b'\n', &mut line).map_err(|error| error.to_string())?;
        if count == 0 || !line.ends_with(b"\n") {
            break;
        }
        let Ok(line) = std::str::from_utf8(&line) else { continue };
        let line = line.trim_end_matches(['\n', '\r']);
        if !line.is_empty() {
            if let Some(record) = record_from_line(line) {
                if visit(&record)? {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn record_from_line(line: &str) -> Option<Record> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value["schema"] != canonical::journal::SCHEMA {
        return None;
    }
    let mut bytes = line.as_bytes().to_vec();
    bytes.push(b'\n');
    Record::from_line(&bytes).ok()
}

