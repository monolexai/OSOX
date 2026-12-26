use super::payload::{PayloadCache, PayloadRender};
use canonical_core::live_view::display_wire::DisplayPayloadRequestV1;
use canonical_core::live_view::display_block::{
    DisplayBlockKindV1, DisplayBlockV1, DisplayTurnBlockV1, DisplayTurnV1, LiveDisplayWindowV1,
};
use canonical_core::projection::{
    BoundedPayloadV1, LifecycleClassV1, PayloadStorageV1, ToolCardV1, ToolEvidenceClassV1,
    ToolOccurrenceKindV1, ToolPhaseV1, TurnPresentationV1,
};
use canonical_core::record::TimeQualityV1;
use canonical_core::types::Role;
use serde_json::{json, Map, Value};
use ox_protocol::ui::{ToolCardCompleteness, ToolCardState};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Input {
    Entry(Value),
    Signal(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
    pub origin: String,
    pub input: Input,
}

impl Step {
    pub(crate) fn apply_rewritten(&self, transcript: &mut crate::paint::Transcript) {
        if let Input::Signal(event)=&self.input {
            if event["family"]=="diagnostics" && event["arrival"]=="late" {
                let mut event=event.clone();
                event["placement"]=json!("under_file");
                transcript.mark_origin(&self.origin);
                transcript.apply(event);
                return;
            }
        }
        self.apply(transcript);
    }

    pub(crate) fn apply(&self, transcript: &mut crate::paint::Transcript) {
        transcript.mark_origin(&self.origin);
        match &self.input {
            Input::Entry(entry) => transcript.replay_appended([entry]),
            Input::Signal(signal) => transcript.apply(signal),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Translation {
    pub steps: Vec<Step>,
    pub wanted: Vec<DisplayPayloadRequestV1>,
}

pub(crate) const EARLIER: &str = "window:earlier";

pub(crate) const EARLIER_AUDIT: &str = "window:earlier-audit";

pub(crate) const LATER: &str = "window:later";

const EARLIER_TOOL_CALL: &str = "earlier tool call";

const FILE_PREVIEW_BYTES: usize = 50 * 1024;

pub(crate) fn is_conversation_turn(turn: &DisplayTurnV1) -> bool {
    turn.presentation == TurnPresentationV1::Visible
        && turn.role != Role::System
        && (turn.role != Role::User || turn.human_user)
}

pub(super) fn translate(
    window: &LiveDisplayWindowV1<canonical_core::source::CanonicalSessionKeyOpenV1>,
    payloads: &PayloadCache,
    chunk_bytes: u32,
    thoughts: bool,
    cwd: &str,
    refused: &BTreeMap<String, String>,
    partial_cards: &BTreeSet<String>,
    partial: &Value,
    partial_required: bool,
) -> Translation {
    let mut flow: Vec<canonical_core::source::SourceResourceIdV1> = Vec::new();
    for block in window.blocks.iter().filter(|block| in_flow(block)) {
        if !flow.contains(&block.evidence.source.resource_id) {
            flow.push(block.evidence.source.resource_id.clone());
        }
    }
    let mut translator = Translator {
        payloads,
        chunk_bytes,
        thoughts,
        cwd,
        refused,
        partial_cards,
        primary_outside: partial["tool_cards"].as_array().into_iter().flatten()
            .filter(|entry|entry["primary_visible"].as_bool()==Some(false))
            .filter_map(|entry|entry["tool_card_id"].as_str()).collect(),
        cards: window.tool_cards.iter().map(|card| (card.id.as_str(), card)).collect(),
        said: BTreeSet::new(),
        steps: Vec::new(),
        wanted: Vec::new(),
        turns: Vec::new(),
        turn_serial: 0,
        item_turns: item_turns(window),
        abandoned: BTreeSet::new(),
        plans: BTreeMap::new(),
        pending_compaction: None,
        previous_model: None,
        provider: window.session.provider.clone(),
        flow,
    };
    if window.range.start_index > 0 {
        translator.notice(EARLIER, "info", "Earlier conversation is not shown");
    }
    if partial_required && (!partial.is_object() || !partial["turns"].is_array() || !partial["tool_cards"].is_array()) {
        translator.notice("window:partial-unavailable","warning","Partial window details unavailable");
    }
    if let Some(audit) = &window.audit {
        let missing = audit.total.saturating_sub(audit.blocks.len() as u64);
        if missing > 0 {
            translator.notice(
                EARLIER_AUDIT,
                "info",
                &format!(
                    "{missing} earlier tool calls, results, events and attachments of this conversation are not shown"
                ),
            );
        }
    }
    let omitted_tools=partial["omitted_tool_cards"].as_u64().unwrap_or(0);
    if omitted_tools>0 {translator.notice("window:partial-tools","warning",&format!("Tool cards omitted: {omitted_tools}"));}
    if partial.get("omitted_tool_cards").is_some_and(|value|!value.is_u64()) {
        translator.notice("window:partial-tools","warning","Omitted tool card details unavailable");
    }
    let mut destinations=(0u64,0u64,0u64);
    let invalid_records=partial.get("records").is_some_and(|value|!value.is_array());
    for record in partial["records"].as_array().into_iter().flatten() {
        destinations.0=destinations.0.saturating_add(record["omitted_item_ids"].as_u64().unwrap_or(0));
        destinations.1=destinations.1.saturating_add(record["omitted_tool_card_ids"].as_u64().unwrap_or(0));
        destinations.2=destinations.2.saturating_add(record["omitted_state_fields"].as_u64().unwrap_or(0));
    }
    if destinations!=(0,0,0) {translator.notice("window:partial-records","warning",&format!(
        "Source record links omitted: {} items, {} tool cards, {} state fields",destinations.0,destinations.1,destinations.2));}
    if invalid_records {translator.notice("window:partial-records","warning","Source record link details unavailable");}
    let mut turns=BTreeMap::new();
    for turn in partial["turns"].as_array().into_iter().flatten() {
        if let Some(id)=turn["source_item_id"].as_str() {
            turns.insert(id,turn);
        }
    }
    let placed = placed(window, &translator);
    translator.abandoned = abandoned(&placed, &translator.cards, &translator.flow);
    for block in placed {
        let id=block.source_item_id.as_str();
        let details=turns.get(id).copied();
        let turn=matches!(&block.block,DisplayBlockKindV1::Turn{..});
        if let Some(details)=details {translator.partial_turn(block.id.as_str(),details,true);}
        else if partial_required && turn {
            translator.notice(block.id.as_str(),"warning","Turn partial details unavailable");
        }
        translator.block(block);
        if let Some(details)=details {translator.partial_turn(block.id.as_str(),details,false);}
    }
    translator.flush_compaction();
    if window.range.has_newer {
        translator.notice(LATER, "info", "Later conversation is not shown");
    }
    let mut seen = BTreeSet::new();
    let mut wanted = translator.wanted;
    wanted.reverse();
    wanted.retain(|request| seen.insert(request.digest.clone()));
    Translation {
        steps: translator.steps,
        wanted,
    }
}

fn placed<'a>(window: &'a LiveDisplayWindowV1<canonical_core::source::CanonicalSessionKeyOpenV1>, translator: &Translator<'_>) -> Vec<&'a DisplayBlockV1> {
    let order = window
        .records
        .iter()
        .enumerate()
        .map(|(index, record)| (record.record_id.as_str(), index))
        .collect::<BTreeMap<_, _>>();
    let (flow, mut aside): (Vec<_>, Vec<_>) = window.blocks.iter().partition(|block| in_flow(block));
    aside.extend(window.audit.iter().flat_map(|audit| audit.blocks.iter()));
    let mut before = vec![Vec::new(); flow.len() + 1];
    for block in aside.into_iter().filter(|block| translator.says_something(block)) {
        let at = flow
            .iter()
            .position(|next| recorded_before(block, next, &order))
            .unwrap_or(flow.len());
        before[at].push(block);
    }
    for group in &mut before {
        group.sort_by(|a, b| {
            if recorded_before(a, b, &order) {
                std::cmp::Ordering::Less
            } else if recorded_before(b, a, &order) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
    }
    let mut blocks = Vec::with_capacity(flow.len() + before.iter().map(Vec::len).sum::<usize>());
    let mut before = before.into_iter();
    for block in flow {
        blocks.extend(before.next().into_iter().flatten());
        blocks.push(block);
    }
    blocks.extend(before.flatten());
    blocks
}

fn abandoned(
    blocks: &[&DisplayBlockV1],
    cards: &BTreeMap<&str, &ToolCardV1>,
    flow: &[canonical_core::source::SourceResourceIdV1],
) -> BTreeSet<String> {
    let mut anchored: Vec<(usize, &str)> = Vec::new();
    let mut last_moved_on: Option<usize> = None;
    for (at, block) in blocks.iter().enumerate() {
        match &block.block {
            DisplayBlockKindV1::Turn { turn } => {
                if turn.role == Role::User && is_conversation_turn(turn) {
                    last_moved_on = Some(at);
                }
                for part in &turn.blocks {
                    if let DisplayTurnBlockV1::ToolCardAnchor { tool_card_id, .. } = part {
                        anchored.push((at, tool_card_id.as_str()));
                    }
                }
            }
            DisplayBlockKindV1::ToolCardAnchor { tool_card_id, .. } => anchored.push((at, tool_card_id.as_str())),
            DisplayBlockKindV1::ToolEvidenceMarker { .. } => {
                if let Some(id) = flow_mark(block, cards, flow) {
                    anchored.push((at, id));
                }
            }
            DisplayBlockKindV1::Divider { class, .. } if matches!(class, LifecycleClassV1::Compaction) => {
                last_moved_on = Some(at);
            }
            DisplayBlockKindV1::Event { name, .. }
                if matches!(turn_boundary(name), Some(Boundary::End)) || name == "turn_aborted" =>
            {
                last_moved_on = Some(at);
            }
            _ => {}
        }
    }
    let Some(last) = last_moved_on else {
        return BTreeSet::new();
    };
    anchored
        .into_iter()
        .filter(|(at, id)| *at < last && cards.get(id).is_some_and(|card| unanswered(card)))
        .map(|(_, id)| id.to_owned())
        .collect()
}

fn unanswered(card: &ToolCardV1) -> bool {
    let answered = card
        .occurrences
        .iter()
        .any(|occurrence| matches!(occurrence.occurrence, ToolOccurrenceKindV1::Result { .. }));
    !answered && matches!(card.state.phase, ToolPhaseV1::Unknown | ToolPhaseV1::Pending | ToolPhaseV1::InProgress)
}

fn flow_mark<'a>(
    block: &'a DisplayBlockV1,
    cards: &BTreeMap<&str, &ToolCardV1>,
    flow: &[canonical_core::source::SourceResourceIdV1],
) -> Option<&'a str> {
    let DisplayBlockKindV1::ToolEvidenceMarker { tool_card_id, .. } = &block.block else {
        return None;
    };
    (cards.contains_key(tool_card_id.as_str()) && flow.contains(&block.evidence.source.resource_id))
        .then_some(tool_card_id.as_str())
}

fn in_flow(block: &DisplayBlockV1) -> bool {
    match &block.block {
        DisplayBlockKindV1::Turn { turn } => is_conversation_turn(turn),
        DisplayBlockKindV1::Divider { .. } => true,
        _ => false,
    }
}

fn recorded_before(a: &DisplayBlockV1, b: &DisplayBlockV1, order: &BTreeMap<&str, usize>) -> bool {
    let (from, to) = (&a.evidence.source, &b.evidence.source);
    if from.resource_id == to.resource_id {
        return (from.resource_ordinal, from.sub_ordinal) < (to.resource_ordinal, to.sub_ordinal);
    }
    let known = |block: &DisplayBlockV1| {
        matches!(block.time.quality, TimeQualityV1::Exact | TimeQualityV1::ProviderDerived)
            .then_some(block.time.value)
            .flatten()
    };
    match (known(a), known(b)) {
        (Some(at), Some(then)) if at != then => at < then,
        _ => order.get(a.evidence.record_id.as_str()) < order.get(b.evidence.record_id.as_str()),
    }
}

enum Read<T> {
    Known(T),
    Reading(u64),
    Refused(u64, String),
}

struct Translator<'a> {
    payloads: &'a PayloadCache,
    chunk_bytes: u32,
    thoughts: bool,
    cwd: &'a str,
    refused: &'a BTreeMap<String, String>,
    partial_cards: &'a BTreeSet<String>,
    primary_outside: BTreeSet<&'a str>,
    cards: BTreeMap<&'a str, &'a ToolCardV1>,
    said: BTreeSet<String>,
    steps: Vec<Step>,
    wanted: Vec<DisplayPayloadRequestV1>,
    turns: Vec<OpenTurn>,
    turn_serial: usize,
    item_turns: BTreeSet<String>,
    abandoned: BTreeSet<String>,
    plans: BTreeMap<String, Vec<PlanItem>>,
    pending_compaction: Option<(String, Value)>,
    previous_model: Option<String>,
    provider: canonical_core::RuntimeId,
    flow: Vec<canonical_core::source::SourceResourceIdV1>,
}

#[derive(Clone)]
struct PlanItem {
    id: Option<String>,
    step: String,
    status: &'static str,
}

enum Plan {
    Signal(Value),
    Unkept(usize),
    None,
}

const COMPACTION_SUMMARY_OPENING: &str = "This session is being continued from a previous conversation that ran out of context";

const PHASE_COMPACT_SUMMARY: &str = "claude_compact_summary";
const PHASE_INTERRUPTION_CLAUDE: &str = "claude_interruption";
const PHASE_INTERRUPTION_CODEX: &str = "codex_interruption";
const PHASE_LOCAL_COMMAND: &str = "claude_local_command";

struct OpenTurn {
    id: String,
    started_ms: Option<i64>,
    had_work: bool,
    by_prompt: bool,
}

#[derive(Clone, Copy)]
enum Boundary {
    Start,
    End,
}

fn turn_boundary(name: &str) -> Option<Boundary> {
    match name {
        "task_started" | "turn_start" => Some(Boundary::Start),
        "task_complete" | "turn_end" | "turn_completed" => Some(Boundary::End),
        _ => None,
    }
}

fn item_turns(window: &LiveDisplayWindowV1<canonical_core::source::CanonicalSessionKeyOpenV1>) -> BTreeSet<String> {
    window
        .tool_cards
        .iter()
        .filter(|card| {
            !card.occurrences.iter().any(|occurrence| {
                matches!(occurrence.occurrence, ToolOccurrenceKindV1::Call { .. } | ToolOccurrenceKindV1::Result { .. })
            })
        })
        .flat_map(|card| card.occurrences.iter())
        .filter(|occurrence| codex_item_payload(&occurrence.occurrence).is_some())
        .filter_map(|occurrence| occurrence.evidence.links.request_id.clone())
        .collect()
}

fn codex_item_payload(occurrence: &ToolOccurrenceKindV1) -> Option<&BoundedPayloadV1> {
    match occurrence {
        ToolOccurrenceKindV1::Evidence { name, class: ToolEvidenceClassV1::Timing, payload, .. } if name == "timing" => {
            Some(payload)
        }
        _ => None,
    }
}

impl Translator<'_> {
    fn entry(&mut self, origin: &str, entry: Value) {
        self.steps.push(Step {
            origin: origin.to_owned(),
            input: Input::Entry(entry),
        });
    }

    fn signal(&mut self, origin: &str, signal: Value) {
        self.steps.push(Step {
            origin: origin.to_owned(),
            input: Input::Signal(signal),
        });
    }

    fn notice(&mut self, origin: &str, level: &str, message: &str) {
        self.signal(origin, json!({"type": level, "message": message}));
    }

    fn partial_turn(&mut self, origin: &str, details: &Value, before: bool) {
        let range=details["start"].as_u64().zip(details["end"].as_u64()).zip(details["total"].as_u64());
        if before {
            match range {
                Some(((start,_),_)) => {
                    if start>0 {self.notice(origin,"warning",&format!("Earlier turn parts omitted: {start}"));}
                }
                _ => self.notice(origin,"warning","Turn range is incomplete or unavailable"),
            }
            if details.get("omitted_metadata_fields").is_some_and(|value|!value.is_array()) {
                self.notice(origin,"warning","Turn metadata details unavailable");
            }
            let metadata=details["omitted_metadata_fields"].as_array().map_or(0,Vec::len);
            if metadata>0 {
                let labels:Vec<_>=details["omitted_metadata_fields"].as_array().into_iter().flatten()
                    .filter_map(Value::as_str).filter(|name|matches!(*name,"model"|"phase"|"attribution"|"facts"|"usage"))
                    .take(5).collect();
                let detail=if labels.len()==metadata {format!(" ({})",labels.join(", "))} else {String::new()};
                self.notice(origin,"warning",&format!("Turn metadata fields omitted: {metadata}{detail}"));
            }
            match details["omitted_related_tool_cards"].as_u64() {
                Some(tools) => {
                    if tools>0 {self.notice(origin,"warning",&format!("Related tool cards omitted: {tools}"));}
                }
                _ => self.notice(origin,"warning","Related tool card details unavailable"),
            }
        } else if let Some(((_,end),total))=range {
            if end<total {
                self.notice(origin,"warning",&format!("Later turn parts omitted: {}",total-end));
            }
        }
    }

    fn unread<T>(&mut self, origin: &str, what: &str, read: &Read<T>) {
        match read {
            Read::Known(_) => {}
            Read::Reading(bytes) => self.notice(origin, "info", &format!("… reading {what} ({})", size(*bytes))),
            Read::Refused(bytes, why) => {
                self.notice(origin, "warning", &format!("{what} not read ({}): {why}", size(*bytes)));
            }
        }
    }

    fn preview_words(&mut self, origin: &str, what: &str, payload: &BoundedPayloadV1, assistant: bool) {
        let PayloadStorageV1::Handle { preview, .. } = &payload.payload else { return; };
        if let Some(text) = text_preview(preview).map(|text| {
            let visible = if assistant { ox_output::visible_assistant_text(&text, true).into_owned() } else { text };
            clean(&visible)
        }).filter(|text| !text.trim().is_empty()) {
            self.notice(origin,"info",&format!("Partial {what} preview · unverified:\n{text}"));
        }
    }

    fn read(&mut self, payload: &BoundedPayloadV1, want: bool) -> Read<Value> {
        match self.payloads.render(payload, true, self.chunk_bytes) {
            PayloadRender::Inline(value) => Read::Known(value.clone()),
            PayloadRender::Ready(bytes) => Read::Known(
                serde_json::from_slice(bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(bytes).into_owned())),
            ),
            PayloadRender::Deferred { total, request, .. } => {
                if let Some(why) = self.refused.get(&payload.digest) {
                    return Read::Refused(total, why.clone());
                }
                if want {
                    self.wanted.extend(request);
                }
                Read::Reading(total)
            }
        }
    }

    fn words(&mut self, payload: &BoundedPayloadV1, want: bool) -> Read<String> {
        match self.read(payload, want) {
            Read::Known(value) => Read::Known(clean(&text_of(&value))),
            Read::Reading(bytes) => Read::Reading(bytes),
            Read::Refused(bytes, why) => Read::Refused(bytes, why),
        }
    }

    fn says_something(&self, block: &DisplayBlockV1) -> bool {
        match &block.block {
            DisplayBlockKindV1::Turn { turn } => {
                turn.blocks.iter().any(|block| matches!(block, DisplayTurnBlockV1::ToolCardAnchor { .. }))
                    || (turn.role == Role::User && turn.presentation == TurnPresentationV1::Visible && !turn.human_user)
            }
            DisplayBlockKindV1::ToolCardAnchor { .. } => true,
            DisplayBlockKindV1::ToolEvidenceMarker { tool_card_id, .. } =>
                flow_mark(block, &self.cards, &self.flow).is_some()
                    || (self.partial_cards.contains(tool_card_id.as_str()) && self.flow.contains(&block.evidence.source.resource_id)),
            DisplayBlockKindV1::Event { name, .. } => name==canonical_core::presentation_facts::DIAGNOSTICS
                || turn_boundary(name).is_some() || self.notice_of(block).is_some(),
            DisplayBlockKindV1::Residue { .. } => self.notice_of(block).is_some(),
            _ => false,
        }
    }

    fn notice_of(&self, block: &DisplayBlockV1) -> Option<(&'static str, String)> {
        let (name, payload) = match &block.block {
            DisplayBlockKindV1::Event { name, payload } => (Some(name.as_str()), payload),
            DisplayBlockKindV1::Residue { body, .. } => (None, body),
            _ => return None,
        };
        let PayloadRender::Inline(value) = self.payloads.render(payload, false, self.chunk_bytes) else {
            return None;
        };
        match name {
            Some(name) => event_notice(name, value),
            None => residue_notice(value),
        }
    }

    fn block(&mut self, block: &DisplayBlockV1) {
        let origin = block.id.as_str();
        if let Some(summary) = self.compaction_summary(block) {
            if let Some((origin, mut entry)) = self.pending_compaction.take() {
                entry["summary"] = Value::String(summary);
                self.entry(&origin, entry);
            }
            return;
        }
        self.flush_compaction();
        match &block.block {
            DisplayBlockKindV1::Turn { turn } => self.turn(origin, turn, block.time.value.map(|at| at.timestamp_millis())),
            DisplayBlockKindV1::ToolCardAnchor { tool_card_id, .. } => self.card(origin, tool_card_id.as_str()),
            DisplayBlockKindV1::ToolEvidenceMarker { tool_card_id, .. } => {
                if let Some(id) = flow_mark(block, &self.cards, &self.flow) {
                    self.card(origin, id);
                } else if self.partial_cards.contains(tool_card_id.as_str())
                    && self.flow.contains(&block.evidence.source.resource_id) {
                    self.card(origin, tool_card_id.as_str());
                }
            }
            DisplayBlockKindV1::Divider { class, payload, .. } if matches!(class, LifecycleClassV1::Compaction) => {
                let payload = match self.read(payload, false) {
                    Read::Known(value) => value,
                    _ => Value::Null,
                };
                let tokens = payload
                    .get("tokensBefore")
                    .or_else(|| payload.pointer("/compactMetadata/preTokens"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let summary = payload
                    .get("summary")
                    .or_else(|| payload.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.pending_compaction =
                    Some((origin.to_owned(), json!({"type": "compaction", "summary": summary, "tokensBefore": tokens,
                        "tokensAfter":payload.get("tokensAfter"),"method":payload.get("method"),"warning":payload.get("warning")})));
            }
            DisplayBlockKindV1::Divider { class, name, payload, .. } => {
                if let Read::Known(value) = self.read(payload, true) {
                    let label = match class {
                        LifecycleClassV1::Rewind => Some("Rewound"),
                        LifecycleClassV1::Fork => Some("Forked"),
                        LifecycleClassV1::Resume => Some("Resumed"),
                        LifecycleClassV1::Other if name == "handoff" => Some("Handed off"),
                        _ => None,
                    };
                    let summary = value.get("summary").or_else(|| value.get("content")).and_then(Value::as_str).unwrap_or("");
                    self.entry(origin, json!({"type":"branch_summary","id":origin,"summary":summary,"name":name,
                        "lifecycleClass":class,"dividerLabel":label,"payload":value}));
                }
            }
            DisplayBlockKindV1::Event { name, payload } => {
                if self.presentation_event(origin, name, payload) { return; }
                if let Some(boundary) = turn_boundary(name) {
                    self.turn_boundary(origin, block, boundary, payload);
                }
                if let Some((level, message)) = self.notice_of(block) {
                    self.notice(origin, level, &message);
                }
            }
            DisplayBlockKindV1::Residue { .. } => {
                if let Some((level, message)) = self.notice_of(block) {
                    self.notice(origin, level, &message);
                }
            }
            _ => {}
        }
    }

    fn presentation_event(&mut self, origin: &str, name: &str, payload: &BoundedPayloadV1) -> bool {
        use canonical_core::presentation_facts::*;
        if !matches!(name, HUMAN_EXECUTION | DIAGNOSTICS | MODEL_SELECTION | "served_model_substitution" | "thinking_resolved") {
            return false;
        }
        let value = match self.read(payload, true) {
            Read::Known(value) => value,
            unread => { self.unread(origin, "this observation", &unread); return true; }
        };
        match name {
            HUMAN_EXECUTION => if let Ok(fact) = serde_json::from_value::<HumanExecutionV1>(value) {
                self.entry(origin, json!({"type":"message","message":{
                    "role":"bashExecution","command":fact.code,"language":fact.language,
                    "output":fact.output,"exitCode":fact.exit_code,"cancelled":fact.cancelled,
                    "excludeFromContext":fact.excluded,"truncated":fact.truncated,"durationMs":fact.duration_ms,
                    "startedAt":fact.started_at,"endedAt":fact.ended_at
                }}));
            },
            DIAGNOSTICS => if let Some(mut diagnostic) = crate::paint::diagnostics::card(&value, origin) {
                diagnostic["tool_card_id"]=Value::Null;
                if let Some(native)=value["tool_call_id"].as_str() {
                    let candidates:Vec<_>=self.cards.values().copied().filter(|card|
                        card.native_tool_id.as_deref()==Some(native)
                            && card.state.association==canonical_core::projection::ToolAssociationV1::Linked).collect();
                    if let [card]=candidates.as_slice() {
                        let changes=self.file_changes(card);
                        let path=value["path"].as_str();
                        let index=changes.iter().position(|change|change["path"].as_str()==path);
                        let target=match index {
                            Some(0)|None=>card.id.as_str().to_owned(),
                            Some(index)=>format!("{}#{index}",card.id.as_str()),
                        };
                        diagnostic["tool_card_id"]=json!(target);
                    }
                }
                crate::paint::diagnostics::key_for_target(&mut diagnostic);
                self.signal(origin, diagnostic);
            },
            MODEL_SELECTION => if let Ok(fact) = serde_json::from_value::<ModelSelectionV1>(value) {
                let role = fact.role.unwrap_or_default();
                let detail = format!("{role}{}",if fact.fallback==Some(true) {" · fallback"} else {""});
                self.signal(origin,json!({"type":"presentation_card","id":origin,"family":"model-change",
                    "verb":"Model","subject":format!("{}/{}",fact.provider,fact.model),"body":detail.trim_matches([' ','·']),"state":"complete"}));
            },
            "thinking_resolved" => {
                if let (Some(configured),Some(level))=(value["configured"].as_str(),value["level"].as_str()) {
                    self.notice(origin,"info",&format!("thinking: {configured} · {level}"));
                }
            }
            "served_model_substitution" => {
                if let (Some(requested),Some(served),Some(provider)) =
                    (value["requested"].as_str(),value["served"].as_str(),value["provider"].as_str()) {
                    let host = value["upstream_host"].as_str().map(|host|format!("/{host}")).unwrap_or_default();
                    self.notice(origin, "warning", &format!("served {served} · requested {requested} · via {provider}{host}"));
                }
            }
            _ => {}
        }
        true
    }

    fn flush_compaction(&mut self) {
        if let Some((origin, entry)) = self.pending_compaction.take() {
            self.entry(&origin, entry);
        }
    }

    fn compaction_summary(&mut self, block: &DisplayBlockV1) -> Option<String> {
        self.pending_compaction.as_ref()?;
        let DisplayBlockKindV1::Turn { turn } = &block.block else {
            return None;
        };
        if turn.role != Role::User || turn.presentation != TurnPresentationV1::Visible {
            return None;
        }
        let value = turn.blocks.iter().find_map(|part| match part {
            DisplayTurnBlockV1::Text { value, .. } => Some(value),
            _ => None,
        })?;
        if turn.phase.as_deref() != Some(PHASE_COMPACT_SUMMARY) && !payload_opens_with(value, COMPACTION_SUMMARY_OPENING) {
            return None;
        }
        Some(match self.words(value, true) {
            Read::Known(text) => text,
            _ => String::new(),
        })
    }

    fn open_prompt_turn(&mut self, origin: &str, at_ms: Option<i64>) {
        if self.provider != canonical_core::types::Provider::Grok {
            return;
        }
        if self.turns.last().is_some_and(|turn| turn.by_prompt) {
            self.turns.pop();
        }
        self.turn_serial += 1;
        let id = format!("window-turn-{}", self.turn_serial);
        self.turns.push(OpenTurn { id: id.clone(), started_ms: at_ms, had_work: false, by_prompt: true });
        self.signal(
            origin,
            json!({"type": "output_turn_started", "schema": "ox.output_turn.v1", "source": "window", "turn_id": id}),
        );
    }

    fn turn_boundary(&mut self, origin: &str, block: &DisplayBlockV1, boundary: Boundary, payload: &BoundedPayloadV1) {
        let payload = match self.payloads.render(payload, false, self.chunk_bytes) {
            PayloadRender::Inline(value) => value.clone(),
            _ => Value::Null,
        };
        let at_ms = payload
            .pointer("/params/_meta/agentTimestampMs")
            .and_then(Value::as_i64)
            .or_else(|| block.time.value.map(|at| at.timestamp_millis()));
        let named = payload.get("turn_id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_owned);
        match boundary {
            Boundary::Start => {
                if self.turns.last().is_some_and(|turn| turn.by_prompt) {
                    self.turns.pop();
                }
                self.turn_serial += 1;
                let id = named.unwrap_or_else(|| format!("window-turn-{}", self.turn_serial));
                self.turns.push(OpenTurn { id: id.clone(), started_ms: at_ms, had_work: false, by_prompt: false });
                self.signal(
                    origin,
                    json!({"type": "output_turn_started", "schema": "ox.output_turn.v1", "source": "window", "turn_id": id}),
                );
            }
            Boundary::End => {
                let index = match &named {
                    Some(id) => self.turns.iter().rposition(|turn| &turn.id == id),
                    None => self.turns.len().checked_sub(1),
                };
                let Some(turn) = index.map(|index| self.turns.remove(index)) else {
                    return;
                };
                let outcome = payload.get("outcome").and_then(Value::as_str);
                let completed = outcome.is_none_or(|outcome| outcome == "completed")
                    && payload.get("error").is_none_or(Value::is_null);
                let recorded = payload
                    .get("duration_ms")
                    .or_else(|| payload.pointer("/params/update/elapsed_ms"))
                    .or_else(|| payload.get("elapsed_ms"))
                    .and_then(|value| value.as_u64().or_else(|| value.as_str().and_then(|text| text.parse().ok())));
                let elapsed = match (turn.started_ms, at_ms) {
                    (Some(start), Some(end)) if end >= start => u64::try_from(end - start).ok(),
                    _ => None,
                };
                let Some(duration_ms) = recorded.or(elapsed).filter(|_| completed) else {
                    return;
                };
                self.signal(
                    origin,
                    json!({
                        "type": "output_turn_completed", "schema": "ox.output_turn.v1", "source": "window",
                        "turn_id": turn.id, "duration_ms": duration_ms, "had_work": turn.had_work, "status": "completed"
                    }),
                );
            }
        }
    }

    fn start(&mut self, origin: &str, id: &str, name: &str, args: &Value) {
        self.start_state(origin, id, name, args, ToolCardState::Pending);
    }

    fn start_state(&mut self, origin: &str, id: &str, name: &str, args: &Value, state: ToolCardState) {
        if let Some(turn) = self.turns.last_mut() {
            turn.had_work = true;
        }
        self.signal(
            origin,
            json!({"type": "tool_execution_start", "toolCallId": id, "toolName": name, "args": args, "cardState": state}),
        );
    }

    fn end(&mut self, origin: &str, id: &str, name: &str, answer: Value, failed: bool) {
        self.signal(
            origin,
            json!({"type": "tool_execution_end", "toolCallId": id, "toolName": name, "result": answer, "isError": failed}),
        );
    }

    fn turn(&mut self, origin: &str, turn: &DisplayTurnV1, at_ms: Option<i64>) {
        match turn.role {
            Role::User if is_conversation_turn(turn) => self.user(origin, turn, at_ms),
            Role::User if turn.presentation == TurnPresentationV1::Visible => self.machine_user(origin, turn),
            Role::Assistant if is_conversation_turn(turn) => {
                if let Some(model) = &turn.model {
                    if self.previous_model.as_ref().is_some_and(|previous| previous != model) {
                        self.notice(origin, "info", &format!("model: {model}"));
                    }
                    self.previous_model = Some(model.clone());
                }
                let mut text = String::new();
                let mut unavailable = false;
                for (index, block) in turn.blocks.iter().enumerate() {
                    if let DisplayTurnBlockV1::Text { value, .. } = block {
                        match self.words(value, true) {
                            Read::Known(part) if !unavailable => text.push_str(&part),
                            Read::Known(_) => {},
                            unread => {
                                text.clear();
                                unavailable = true;
                                self.unread(origin, "this answer", &unread);
                                let adjacent = index.checked_sub(1).and_then(|i|turn.blocks.get(i))
                                    .is_some_and(|part|matches!(part,DisplayTurnBlockV1::Text {..}))
                                    || turn.blocks.get(index+1).is_some_and(|part|matches!(part,DisplayTurnBlockV1::Text {..}));
                                if !adjacent { self.preview_words(origin, "answer", value, true); }
                            }
                        }
                        continue;
                    }
                    self.assistant_text_run(origin, &mut text);
                    unavailable = false;
                    match block {
                        DisplayTurnBlockV1::Thinking { value, .. } => match self.words(value, self.thoughts) {
                            Read::Known(text) if text.trim().is_empty() => {}
                            Read::Known(text) => self.assistant(origin, json!({"type": "thinking", "thinking": text})),
                            _ if !self.thoughts => self.assistant(origin, json!({"type": "thinking", "thinking": "…"})),
                            unread => self.unread(origin, "this thought", &unread),
                        },
                        DisplayTurnBlockV1::ImageSlot { mime, .. } => {
                            self.assistant(origin, json!({"type": "text", "text": format!("[image · {mime}]")}));
                        }
                        DisplayTurnBlockV1::ToolCardAnchor { tool_card_id, .. } => self.card(origin, tool_card_id.as_str()),
                        _ => {}
                    }
                }
                if turn.related_tool_card_ids.is_empty() && turn.facts.as_ref().and_then(|facts| facts.end.as_ref())
                    .is_some_and(|end| end.kind == canonical_core::record::TurnEndKindV1::Failed
                        && end.label.as_deref().is_some_and(|label| label.trim() == text.trim())) {
                    text.clear();
                }
                self.assistant_text_run(origin, &mut text);
                if let Some(usage) = &turn.usage {
                    self.signal(origin, json!({"type":"info","presentation":"turn_usage",
                        "usage":{"input":usage.input,"output":usage.output}}));
                }
                if turn.related_tool_card_ids.is_empty() {
                    if let Some(end) = turn.facts.as_ref().and_then(|facts| facts.end.as_ref()) {
                        use canonical_core::record::TurnEndKindV1;
                        let reason = match end.kind {
                            TurnEndKindV1::Silent => "silent", TurnEndKindV1::Interrupted => "interrupted",
                            TurnEndKindV1::Aborted => "aborted", TurnEndKindV1::Failed => "error",
                            TurnEndKindV1::Truncated => "length",
                        };
                        self.signal(origin, json!({"type":"message_end","message":{
                            "role":"assistant","content":[],"stopReason":reason,
                            "errorMessage":end.label,"httpStatus":end.status,"endKind":reason,"retryable":end.retryable,
                            "errorKind":end.error_kind,"abortOrigin":end.abort_origin
                        }}));
                    }
                }
            }
            _ => {
                for block in &turn.blocks {
                    if let DisplayTurnBlockV1::ToolCardAnchor { tool_card_id, .. } = block {
                        self.card(origin, tool_card_id.as_str());
                    }
                }
            }
        }
    }

    fn assistant_text_run(&mut self, origin: &str, text: &mut String) {
        let text = std::mem::take(text);
        if !text.trim().is_empty() {
            self.assistant(origin, json!({"type": "text", "text": text}));
        }
    }

    fn assistant(&mut self, origin: &str, item: Value) {
        self.entry(origin, json!({"type": "message", "message": {"role": "assistant", "content": [item]}}));
    }

    fn user(&mut self, origin: &str, turn: &DisplayTurnV1, at_ms: Option<i64>) {
        if let Some(author) = turn.attribution.as_ref().and_then(|attribution| attribution.author.as_deref()) {
            self.notice(origin, "info", author);
        }
        let (mut images, mut visible, mut raw, mut unread) = (0usize, Vec::new(), Vec::new(), Vec::new());
        for block in &turn.blocks {
            match block {
                DisplayTurnBlockV1::Text { value, .. } => match self.words(value, true) {
                    Read::Known(text) => {
                        let human = canonical_core::authorship::human_visible_user_text_from_content(
                            Role::User,
                            &[canonical_core::types::Block::Text { value: text.clone() }],
                        );
                        visible.extend(human);
                        raw.push(text);
                    }
                    other => {
                        self.preview_words(origin, "message", value, false);
                        unread.push(other)
                    },
                },
                DisplayTurnBlockV1::ImageSlot { .. } => images += 1,
                _ => {}
            }
        }
        let phase = turn.phase.as_deref();
        let note = match phase {
            Some(PHASE_INTERRUPTION_CLAUDE | PHASE_INTERRUPTION_CODEX) => Some(
                raw.first().and_then(|text| machine_note(text)).unwrap_or_else(|| {
                    MachineNote::Note("info", "Request interrupted by user".to_owned())
                }),
            ),
            Some(PHASE_LOCAL_COMMAND) => Some(raw.first().and_then(|text| machine_note(text)).unwrap_or(MachineNote::Silent)),
            Some(PHASE_COMPACT_SUMMARY) => {
                let summary = raw.join("\n\n");
                self.entry(origin, json!({"type": "compaction", "summary": summary, "tokensBefore": 0}));
                Some(MachineNote::Silent)
            }
            _ if images == 0 && raw.len() == 1 => machine_note(&raw[0]),
            _ => None,
        };
        if let Some(note) = note {
            if let MachineNote::Note(level, message) = note {
                self.notice(origin, level, &message);
            }
            for read in &unread {
                self.unread(origin, "this message", read);
            }
            return;
        }
        let said = if visible.is_empty() && images == 0 { raw } else { visible };
        let text = said.join("\n\n");
        if images > 0 || !text.trim().is_empty() {
            let mut content = vec![json!({"type": "image"}); images];
            content.push(json!({"type": "text", "text": text}));
            self.entry(origin, json!({"type": "message", "message": {"role": "user", "content": content,
                "steered": turn.phase.as_deref() == Some("steered")}}));
            self.open_prompt_turn(origin, at_ms);
        }
        for read in &unread {
            self.unread(origin, "this message", read);
        }
    }

    fn machine_user(&mut self, origin: &str, turn: &DisplayTurnV1) {
        let interruption = matches!(turn.phase.as_deref(), Some(PHASE_INTERRUPTION_CLAUDE | PHASE_INTERRUPTION_CODEX));
        for block in &turn.blocks {
            match block {
                DisplayTurnBlockV1::Text { value, .. } => {
                    if let Read::Known(text) = self.words(value, false) {
                        let note = machine_note(&text).or_else(|| {
                            interruption.then(|| MachineNote::Note("info", "Request interrupted by user".to_owned()))
                        });
                        if let Some(MachineNote::Note(level, message)) = note {
                            self.notice(origin, level, &message);
                        }
                    }
                }
                DisplayTurnBlockV1::ToolCardAnchor { tool_card_id, .. } => self.card(origin, tool_card_id.as_str()),
                _ => {}
            }
        }
    }

    fn card(&mut self, origin: &str, id: &str) {
        if !self.said.insert(id.to_owned()) {
            return;
        }
        let Some(card) = self.cards.get(id).copied() else {
            self.notice(origin, "warning", "Tool details unavailable: partial history");
            return;
        };
        if self.primary_outside.contains(id) {
            self.notice(origin,"info","Tool's primary location is outside this window");
        }
        if self.partial_cards.contains(id) {
            self.partial_card(origin, card);
            return;
        }
        let task_occurrences:Vec<_>=card.occurrences.iter().filter_map(|occurrence|match &occurrence.occurrence {
            ToolOccurrenceKindV1::Evidence{task:Some(task),payload,..}=>Some((task,payload)),_=>None,
        }).collect();
        if !task_occurrences.is_empty() {
            for (task,payload) in task_occurrences {
                let mut value=serde_json::to_value(task).unwrap_or(Value::Null);
                value["type"]=json!("task_observation");
                if let Read::Known(payload)=self.read(payload,true) {
                    if let Some(usage)=payload.pointer("/event/direct_usage").filter(|value|value.is_object()) {
                        value["usage"]=usage.clone();
                    }
                    for field in ["started_at_ms","observed_at_ms","duration_ms","exit_code","truncated","output_ref","session"] {
                        if let Some(recorded)=payload.get("event").and_then(|event|event.get(field)) {
                            value[field]=recorded.clone();
                        }
                    }
                    if let Some(output)=payload.get("output_ref").filter(|value|value.is_object()) {
                        value["output_ref"]=output.clone();
                    }
                }
                self.signal(origin,value);
            }
            return;
        }
        let call = card.occurrences.iter().find_map(|occurrence| match &occurrence.occurrence {
            ToolOccurrenceKindV1::Call { canonical, native } => Some((canonical, native.as_ref())),
            _ => None,
        });
        let result = card.occurrences.iter().rev().find_map(|occurrence| match &occurrence.occurrence {
            ToolOccurrenceKindV1::Result { value, is_error } => Some((value, *is_error)),
            _ => None,
        });
        let called = match call {
            Some((canonical, native)) => self.call(origin, card, canonical, native),
            None if result.is_some() => Called {
                name: EARLIER_TOOL_CALL.to_owned(),
                args: Value::Null,
                kind: None,
                canonical: Value::Null,
            },
            None => {
                self.item_card(origin, card);
                return;
            }
        };
        let Called { name, mut args, kind, canonical } = called;
        clean_strings(&mut args);
        let mut name = clean(&name);
        if call.is_some()
            && self.provider == canonical_core::types::Provider::Codex
            && matches!(card.display_name.as_str(), "exec" | "js" | "js_reset" | "Bash")
            && turn_of(card).is_some_and(|turn| self.item_turns.contains(&turn))
        {
            return;
        }
        if call.is_some() && !result.is_some_and(|(_, failed)| failed) {
            match self.plan(&card.display_name, &args) {
                Plan::Signal(plan) => {
                    self.signal(origin, plan);
                    return;
                }
                Plan::Unkept(steps) => {
                    args = json!({"update": format!("{steps} {} updated", if steps == 1 { "step" } else { "steps" })});
                }
                Plan::None => {}
            }
        }
        let interrupted = self.abandoned.contains(id);
        let mut card_state = match card.state.phase {
            ToolPhaseV1::TimedOut => ToolCardState::TimedOut,
            ToolPhaseV1::Background => ToolCardState::Background,
            ToolPhaseV1::Cancelled => ToolCardState::Cancelled,
            ToolPhaseV1::Stopped => ToolCardState::Interrupted,
            _ if interrupted => ToolCardState::Interrupted,
            ToolPhaseV1::Failed => ToolCardState::Error,
            _ if result.is_some_and(|(_, failed)| failed) => ToolCardState::Error,
            ToolPhaseV1::Completed => ToolCardState::Success,
            _ if result.is_some() => ToolCardState::Success,
            ToolPhaseV1::Pending | ToolPhaseV1::InProgress => ToolCardState::Pending,
            ToolPhaseV1::Unknown => ToolCardState::SettledUnknown,
        };
        let state_reason = if card.state.phase == ToolPhaseV1::Stopped { Some("stopped") }
            else if interrupted { Some("session moved on without a result") } else { None };
        let mut completeness = ToolCardCompleteness::Unavailable;
        let mut completeness_reason = Some("result not recorded".to_owned());
        let mut source_available = false;
        let pending = result.is_none()
            && !interrupted
            && matches!(card.state.phase, ToolPhaseV1::Unknown | ToolPhaseV1::Pending | ToolPhaseV1::InProgress | ToolPhaseV1::Background);
        if matches!(name.as_str(), "read" | "find" | "grep" | "ls" | "edit" | "write") {
            if let Some(path) = args.get("path").and_then(Value::as_str).map(|path| self.from_cwd(path).to_owned()) {
                args["path"] = Value::String(path);
            }
        }
        if exploring(&name, &args) && (pending || result.is_some_and(|(_, failed)| failed)
            || matches!(card.state.phase, ToolPhaseV1::Failed | ToolPhaseV1::Cancelled | ToolPhaseV1::Stopped | ToolPhaseV1::TimedOut)) {
            name = match name.as_str() { "read" => "Read", "ls" => "List", _ => "Search" }.to_owned();
        }
        if call.is_some() {
            self.start_state(origin, id, &name, &args, card_state);
        }
        let (text, images, failed) = match result {
            Some((value, failed)) => {
                let exploring = exploring(&name, &args);
                let (text, images) = match self.read(value, !exploring) {
                    Read::Known(value) => {
                        completeness = ToolCardCompleteness::Complete;
                        completeness_reason = None;
                        source_available = true;
                        (clean_output(&tool_output_text(&value)), image_count(&value))
                    }
                    Read::Reading(bytes) => {
                        completeness = ToolCardCompleteness::Partial;
                        completeness_reason = Some("output is being read".to_owned());
                        (if exploring { String::new() } else { format!("… reading output ({})", size(bytes)) }, 0)
                    }
                    Read::Refused(bytes, why) => {
                        completeness_reason = Some(why.clone());
                        (if exploring { String::new() } else { format!("output not read ({}): {why}", size(bytes)) }, 0)
                    }
                };
                (text, images, failed)
            }
            None => match card.state.phase {
                ToolPhaseV1::Completed => (String::new(), 0, false),
                ToolPhaseV1::Failed => (String::new(), 0, true),
                ToolPhaseV1::Cancelled => ("cancelled".to_owned(), 0, true),
                ToolPhaseV1::Stopped => ("stopped".to_owned(), 0, true),
                ToolPhaseV1::TimedOut => ("timed out".to_owned(), 0, true),
                ToolPhaseV1::Unknown | ToolPhaseV1::Pending | ToolPhaseV1::InProgress | ToolPhaseV1::Background => {
                    if interrupted {
                        ("interrupted".to_owned(), 0, true)
                    } else {
                        return;
                    }
                }
            },
        };
        let text = if card.display_name == "run_terminal_command" { without_exit_header(&text) } else { text };
        let text = if self.provider == canonical_core::types::Provider::Antigravity {
            without_antigravity_lead(&text)
        } else {
            text
        };
        let envelope = matches!(card.display_name.as_str(), "terminal" | "execute_code" | "patch")
            .then(|| result_envelope(&text)).flatten();
        if let Some(envelope) = &envelope {
            if let Some(state) = envelope.card_state.filter(|_| !matches!(card_state, ToolCardState::Cancelled | ToolCardState::Interrupted | ToolCardState::TimedOut)) {
                card_state = state;
            }
            if let Some(reason) = &envelope.truncation_reason {
                completeness = ToolCardCompleteness::Truncated;
                completeness_reason = Some(reason.clone());
            }
        }
        let (text, failed, recorded_diff, mut metadata) = match envelope {
            Some(envelope) => (clean_output(&envelope.text), failed || envelope.failed, envelope.diff, envelope.metadata),
            None => (text, failed, None, crate::ui::execution::Metadata::default()),
        };
        for occurrence in &card.occurrences {
            if let ToolOccurrenceKindV1::Evidence{payload,..}=&occurrence.occurrence {
                if let Read::Known(value)=self.read(payload,false) {
                    let normalized=&value["execution_metadata"];
                    if let Some(exit)=normalized["exit_code"].as_i64(){metadata.exit_code=Some(exit);}
                    if let Some(duration)=normalized["duration_ms"].as_u64(){metadata.duration_ms=Some(duration);}
                }
            }
        }
        let mut changes = Vec::new();
        if !failed && matches!(kind.as_deref(), Some("edit" | "write" | "apply_patch")) {
            changes = self.file_changes(card);
            if changes.is_empty() {
                if let (Some(diff), Some(path)) = (recorded_diff.as_deref(), canonical.get("path").and_then(Value::as_str)) {
                    changes.push(update(path, None, diff));
                } else {
                    changes.extend(call_change(kind.as_deref(), &canonical));
                }
            }
            for change in &mut changes {
                clean_strings(change);
                for (path, shown) in [("path", "displayPath"), ("movePath", "movePath")] {
                    if let Some(named) = change.get(path).and_then(Value::as_str).map(|path| self.from_cwd(path).to_owned()) {
                        change[shown] = Value::String(named);
                    }
                }
            }
        }
        let mut answer = answer_of(&text, images, failed);
        let mut more = changes.drain(..);
        if let Some(change) = more.next() {
            answer["details"] = json!({"fileChange": change});
        }
        output_metadata(&mut answer, metadata);
        output_card_evidence(&mut answer, card_state, completeness, state_reason, completeness_reason.as_deref());
        answer["cardSourceAvailable"] = json!(source_available);
        let more = more.collect::<Vec<_>>();
        self.end(origin, id, &name, answer, failed);
        for (index, change) in more.into_iter().enumerate() {
            let id = format!("{id}#{}", index + 1);
            let name = if change["kind"] == "add" { "write" } else { "edit" };
            let args = json!({"path": change["displayPath"].as_str().or(change["path"].as_str()).unwrap_or("")});
            self.start(origin, &id, name, &args);
            let mut answer = answer_of("", 0, false);
            answer["details"] = json!({"fileChange": change});
            self.end(origin, &id, name, answer, false);
        }
    }

    fn partial_card(&mut self, origin: &str, card: &ToolCardV1) {
        self.notice(origin, "warning", "Partial tool history; latest result is unknown");
        let call = card.occurrences.iter().find_map(|occurrence| match &occurrence.occurrence {
            ToolOccurrenceKindV1::Call {canonical,native} => Some((canonical,native.as_ref())), _ => None,
        });
        let result = card.occurrences.iter().rev().find_map(|occurrence| match &occurrence.occurrence {
            ToolOccurrenceKindV1::Result {value,is_error} => Some((value,*is_error)), _ => None,
        });
        let (name,args)=call.map(|(canonical,native)| {
            let called=self.call(origin,card,canonical,native);
            (clean(&called.name),called.args)
        }).unwrap_or_else(|| (clean(&card.display_name),Value::Null));
        let id=card.id.as_str();
        self.start_state(origin,id,&name,&args,ToolCardState::SettledUnknown);
        let recorded_error=result.is_some_and(|(_,is_error)|is_error);
        let (mut text,source_available)=match result.map(|(value,_)|self.read(value,true)) {
            Some(Read::Known(value)) => (format!("Partial tool evidence; latest result unknown\n{}",clean_output(&tool_output_text(&value))),true),
            Some(Read::Reading(bytes)) => (format!("Partial tool evidence; reading output ({})",size(bytes)),false),
            Some(Read::Refused(bytes,why)) => (format!("Partial tool evidence; output not read ({}): {why}",size(bytes)),false),
            None => ("Partial tool evidence; result unavailable".to_owned(),false),
        };
        if recorded_error { text.push_str("\nRetained result reported an error; latest result is unknown"); }
        let mut answer=answer_of(&text,0,false);
        output_card_evidence(&mut answer,ToolCardState::SettledUnknown,ToolCardCompleteness::Partial,
            Some("partial tool history"),Some("latest result unknown"));
        answer["cardSourceAvailable"]=json!(source_available);
        self.end(origin,id,&name,answer,false);
    }

    fn item_card(&mut self, origin: &str, card: &ToolCardV1) {
        let Some(payload) = card.occurrences.iter().find_map(|occurrence| codex_item_payload(&occurrence.occurrence)) else {
            return;
        };
        let item = match self.read(payload, true) {
            Read::Known(payload) => payload.get("item").cloned().unwrap_or(Value::Null),
            unread => {
                self.unread(origin, "this tool call", &unread);
                return;
            }
        };
        let id = card.id.as_str().to_owned();
        let status = item.get("status").and_then(Value::as_str).unwrap_or("");
        let done = !matches!(status, "" | "pending" | "in_progress" | "inProgress" | "running");
        let failed = matches!(status, "failed" | "cancelled" | "stopped" | "declined" | "error");
        let interrupted = !done && self.abandoned.contains(&id);
        let done = done || interrupted;
        let failed = failed || interrupted;
        match item.get("type").and_then(Value::as_str) {
            Some("CommandExecution") => {
                let exit = item.get("exit_code").and_then(Value::as_i64);
                let done = done || exit.is_some();
                let failed = failed || exit.is_some_and(|code| code != 0);
                let parsed = item.get("parsed_cmd").and_then(Value::as_array).cloned().unwrap_or_default();
                let explored = !parsed.is_empty()
                    && parsed.iter().all(|step| matches!(step.get("type").and_then(Value::as_str), Some("read" | "list_files" | "search")));
                if explored && done && !failed {
                    for (index, step) in parsed.iter().enumerate() {
                        let id = format!("{id}#{index}");
                        let text = |key: &str| step.get(key).and_then(Value::as_str).filter(|value| !value.is_empty());
                        let path = text("path").map(|path| self.from_cwd(path).to_owned());
                        let (name, args) = match step.get("type").and_then(Value::as_str) {
                            Some("read") => {
                                let mut args=crate::ui::exploration::parsed_read_args(step,text("path").map(str::to_owned));
                                if let Some(path)=args["path"].as_str().map(|path|self.from_cwd(path).to_owned()) {
                                    args["path"]=json!(path);
                                }
                                ("read",args)
                            },
                            Some("list_files") => ("ls", json!({"path": path.or_else(|| text("cmd").map(str::to_owned)).unwrap_or_else(|| ".".to_owned())})),
                            _ => {
                                let mut args = json!({"pattern": text("query").or_else(|| text("cmd")).unwrap_or_default()});
                                if let Some(path) = path {
                                    args["path"] = Value::String(path);
                                }
                                ("grep", args)
                            }
                        };
                        let mut args = args;
                        clean_strings(&mut args);
                        self.start(origin, &id, name, &args);
                        self.end(origin, &id, name, answer_of("", 0, failed), failed);
                    }
                    return;
                }
                let words = item
                    .get("command")
                    .and_then(Value::as_array)
                    .map(|words| words.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default();
                let mut args = json!({"command": shell_script(&words)});
                clean_strings(&mut args);
                self.start(origin, &id, "bash", &args);
                if !done {
                    return;
                }
                let output = item
                    .get("aggregated_output")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("stdout").and_then(Value::as_str))
                    .unwrap_or("");
                let output = if interrupted && output.is_empty() { "interrupted" } else { output };
                let mut answer = answer_of(&clean_output(output), 0, failed);
                output_metadata(&mut answer, crate::ui::execution::Metadata {
                    exit_code: exit,
                    duration_ms: item.get("duration_ms").or_else(|| item.get("durationMs")).and_then(Value::as_u64),
                });
                let card_state = if interrupted { ToolCardState::Interrupted }
                    else if status == "cancelled" { ToolCardState::Cancelled }
                    else if status == "stopped" { ToolCardState::Interrupted }
                    else if failed { ToolCardState::Error }
                    else if exit == Some(0) || matches!(status, "completed" | "success" | "succeeded") { ToolCardState::Success }
                    else { ToolCardState::SettledUnknown };
                output_card_evidence(&mut answer, card_state, ToolCardCompleteness::Complete,
                    (status == "stopped").then_some("stopped"), None);
                self.end(origin, &id, "bash", answer, failed);
            }
            Some("FileChange") => {
                let changes = item
                    .get("changes")
                    .and_then(Value::as_object)
                    .map(|changes| changes.iter().filter_map(|(path, change)| codex_file_change(path, change)).collect::<Vec<_>>())
                    .unwrap_or_default();
                if !done {
                    return;
                }
                let error = item.get("stdout").and_then(Value::as_str).unwrap_or("");
                let error = if interrupted && error.is_empty() { "interrupted" } else { error };
                for (index, mut change) in changes.into_iter().enumerate() {
                    let id = if index == 0 { id.clone() } else { format!("{id}#{index}") };
                    clean_strings(&mut change);
                    for (path, shown) in [("path", "displayPath"), ("movePath", "movePath")] {
                        if let Some(named) = change.get(path).and_then(Value::as_str).map(|path| self.from_cwd(path).to_owned()) {
                            change[shown] = Value::String(named);
                        }
                    }
                    let name = if change["kind"] == "add" { "write" } else { "edit" };
                    let args = json!({"path": change["displayPath"].as_str().or(change["path"].as_str()).unwrap_or("")});
                    self.start(origin, &id, name, &args);
                    let mut answer = answer_of(if failed { error } else { "" }, 0, failed);
                    if !failed {
                        answer["details"] = json!({"fileChange": change});
                    }
                    self.end(origin, &id, name, answer, failed);
                }
            }
            Some("McpToolCall") => {
                let server = item.get("server").and_then(Value::as_str).unwrap_or("");
                let tool = item.get("tool").and_then(Value::as_str).unwrap_or("");
                let name = clean(&if server.is_empty() { tool.to_owned() } else { format!("{server}.{tool}") });
                let mut args = item.get("arguments").filter(|arguments| arguments.is_object()).cloned().unwrap_or_else(|| json!({}));
                clean_strings(&mut args);
                self.start(origin, &id, &name, &args);
                if !done {
                    return;
                }
                let result = item.get("result").cloned().unwrap_or(Value::Null);
                let failed = failed || result.get("isError").and_then(Value::as_bool) == Some(true);
                let (text, images) = match result.get("content").and_then(Value::as_array) {
                    Some(blocks) => (
                        clean_output(
                            &blocks
                                .iter()
                                .filter_map(|block| match block.get("type").and_then(Value::as_str) {
                                    Some("text") => block.get("text").and_then(Value::as_str).map(str::to_owned),
                                    Some("image") => Some(format!("[image · {}]", block.get("mimeType").and_then(Value::as_str).unwrap_or("image"))),
                                    _ => None,
                                })
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ),
                        blocks.iter().filter(|block| block.get("type").and_then(Value::as_str) == Some("image")).count(),
                    ),
                    None => (clean_output(&text_of(&result)), 0),
                };
                let text = if interrupted && result.is_null() { "interrupted".to_owned() } else { text };
                self.end(origin, &id, &name, answer_of(&text, images, failed), failed);
            }
            _ => {}
        }
    }

    fn call(
        &mut self,
        origin: &str,
        card: &ToolCardV1,
        canonical: &BoundedPayloadV1,
        native: Option<&BoundedPayloadV1>,
    ) -> Called {
        let own = card.display_name.clone();
        let native = native
            .and_then(|native| match self.read(native, false) {
                Read::Known(native) => Some(native),
                _ => None,
            })
            .unwrap_or(Value::Null);
        let call = match self.read(canonical, true) {
            Read::Known(call) => call,
            unread => {
                self.unread(origin, "tool input", &unread);
                return Called { name: own, args: json!({}), kind: None, canonical: Value::Null };
            }
        };
        let kind = call.get("kind").and_then(Value::as_str).map(str::to_owned);
        let pick = |keys: &[(&str, &str)]| {
            Value::Object(
                keys.iter()
                    .filter_map(|(from, to)| {
                        call.get(*from)
                            .filter(|value| !value.is_null())
                            .map(|value| ((*to).to_owned(), value.clone()))
                    })
                    .collect::<Map<_, _>>(),
            )
        };
        let (name, args) = match kind.as_deref() {
            Some("bash") => {
                let mut args = pick(&[("cmd", "command")]);
                if args["command"].as_str().is_none_or(str::is_empty) {
                    if let Some(line) = argv(&native) {
                        args["command"] = Value::String(line);
                    }
                }
                ("bash".to_owned(), args)
            }
            Some("read") => ("read".to_owned(), pick(&[("path", "path"), ("offset", "offset"), ("limit", "limit")])),
            Some("glob") => {
                let listing_tool = matches!(
                    own.to_ascii_lowercase().as_str(),
                    "list_dir" | "ls" | "list_files" | "list_directory" | "read_dir"
                );
                let default_pattern = matches!(call.get("pattern").and_then(Value::as_str), Some("*" | "**/*"));
                let names_pattern = native
                    .get("args")
                    .and_then(Value::as_object)
                    .is_some_and(|args| ["pattern", "glob_pattern", "glob"].iter().any(|key| args.contains_key(*key)));
                if listing_tool || (default_pattern && !names_pattern) {
                    let path = call
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|path| !path.is_empty())
                        .or_else(|| {
                            ["target_directory", "path", "DirectoryPath", "directory"]
                                .iter()
                                .find_map(|key| native.pointer(&format!("/args/{key}")).and_then(Value::as_str))
                                .filter(|path| !path.is_empty())
                        })
                        .unwrap_or(".");
                    ("ls".to_owned(), json!({"path": path}))
                } else {
                    ("find".to_owned(), pick(&[("pattern", "pattern"), ("path", "path")]))
                }
            }
            Some("grep") => ("grep".to_owned(), pick(&[("pattern", "pattern"), ("path", "path")])),
            Some("edit") => ("edit".to_owned(), pick(&[("path", "path")])),
            Some("write") => ("write".to_owned(), pick(&[("path", "path")])),
            Some("web_search") => ("WebSearch".to_owned(), pick(&[("query", "query")])),
            Some("web_fetch") => {
                let mut args = pick(&[("url", "url"), ("prompt", "prompt")]);
                if native.pointer("/args/action/type").and_then(Value::as_str) == Some("find_in_page") {
                    if let Some(pattern) = args.as_object_mut().and_then(|fields| fields.remove("prompt")) {
                        args["find"] = pattern;
                    }
                }
                ("WebFetch".to_owned(), args)
            }
            Some("mcp") => {
                let server = call.get("server").and_then(Value::as_str).unwrap_or("");
                let tool = call.get("tool").and_then(Value::as_str).unwrap_or("");
                let name = match (server.is_empty(), tool.is_empty()) {
                    (false, false) => format!("{server}.{tool}"),
                    (false, true) => server.to_owned(),
                    (true, false) => tool.to_owned(),
                    (true, true) => own,
                };
                let args = call
                    .get("args")
                    .filter(|args| args.is_object())
                    .cloned()
                    .or_else(|| native.get("args").filter(|args| args.is_object()).cloned())
                    .unwrap_or_else(|| json!({}));
                (name, args)
            }
            Some("await") => {
                let ids = call
                    .get("ids")
                    .and_then(Value::as_array)
                    .map(|ids| ids.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default();
                let mut args = native
                    .get("args")
                    .filter(|args| args.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !ids.is_empty() {
                    args["ids"] = Value::String(ids);
                }
                (own, args)
            }
            _ => {
                let mut theirs = native
                    .get("args")
                    .filter(|args| args.is_object())
                    .cloned()
                    .or_else(|| call.get("raw_args").filter(|args| args.is_object()).cloned())
                    .unwrap_or_else(|| {
                        let mut call = call.clone();
                        if let Some(fields) = call.as_object_mut() {
                            fields.remove("kind");
                        }
                        call
                    });
                if own == "sleep" {
                    if let Some(ms) = theirs.get("duration_ms").and_then(Value::as_u64) {
                        theirs = json!({"duration": seconds_of(ms)});
                    }
                }
                let batched = theirs.get("calls").and_then(Value::as_array).map(|calls| {
                    calls.iter().filter_map(|call| call.get("name").and_then(Value::as_str)).collect::<Vec<_>>().join(", ")
                });
                if let Some(names) = batched.filter(|names| !names.is_empty()) {
                    theirs["calls"] = Value::String(names);
                }
                (own, theirs)
            }
        };
        Called { name, args, kind, canonical: call }
    }

    fn from_cwd<'p>(&self, path: &'p str) -> &'p str {
        let cwd = self.cwd.trim_end_matches('/');
        if cwd.is_empty() {
            return path;
        }
        path.strip_prefix(cwd)
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|rest| !rest.is_empty())
            .unwrap_or(path)
    }

    fn file_changes(&mut self, card: &ToolCardV1) -> Vec<Value> {
        card.occurrences
            .iter()
            .find_map(|occurrence| match &occurrence.occurrence {
                ToolOccurrenceKindV1::Evidence {
                    class: ToolEvidenceClassV1::Completion,
                    payload,
                    ..
                } => match self.read(payload, true) {
                    Read::Known(evidence) => {
                        let changes = claude_change(&evidence).map(|change| vec![change]).unwrap_or_else(|| codex_changes(&evidence));
                        (!changes.is_empty()).then_some(changes)
                    }
                    _ => None,
                },
                _ => None,
            })
            .unwrap_or_default()
    }
}

struct Called {
    name: String,
    args: Value,
    kind: Option<String>,
    canonical: Value,
}

fn turn_of(card: &ToolCardV1) -> Option<String> {
    card.occurrences
        .iter()
        .find(|occurrence| matches!(occurrence.occurrence, ToolOccurrenceKindV1::Call { .. }))
        .and_then(|occurrence| occurrence.evidence.links.request_id.clone())
}

fn argv(native: &Value) -> Option<String> {
    let words = native
        .pointer("/args/command")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    (!words.is_empty()).then(|| shell_script(&words))
}

fn shell_script(words: &[&str]) -> String {
    if let [shell, flag, script] = words {
        let shell = shell.rsplit('/').next().unwrap_or(shell);
        if matches!(shell, "sh" | "bash" | "zsh" | "dash" | "fish") && matches!(*flag, "-lc" | "-c" | "-lic" | "-ic") {
            return (*script).to_owned();
        }
    }
    words.join(" ")
}

fn answer_of(text: &str, images: usize, failed: bool) -> Value {
    let mut content = vec![json!({"type": "text", "text": text})];
    content.extend(std::iter::repeat(json!({"type": "image"})).take(images));
    json!({"content": content, "isError": failed})
}

fn image_count(value: &Value) -> usize {
    match value.get("kind").and_then(Value::as_str) {
        Some("image") => 1,
        Some("mixed") => value
            .get("blocks")
            .and_then(Value::as_array)
            .map(|blocks| blocks.iter().filter(|block| block.get("type").and_then(Value::as_str) == Some("image")).count())
            .unwrap_or(0),
        _ => 0,
    }
}

fn without_exit_header(text: &str) -> String {
    let Some((first, rest)) = text.split_once('\n').map(|(first, rest)| (first, Some(rest))).or_else(|| Some((text, None))) else {
        return text.to_owned();
    };
    let Some(after) = first.strip_prefix("exit:") else {
        return text.to_owned();
    };
    let after = after.trim_start();
    let digits = after.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || !after[digits..].is_empty() && !after[digits..].starts_with(' ') {
        return text.to_owned();
    }
    let note = after[digits..].trim();
    match (note.is_empty(), rest) {
        (true, None) => String::new(),
        (true, Some(rest)) => rest.to_owned(),
        (false, None) => note.to_owned(),
        (false, Some(rest)) => format!("{note}\n{rest}"),
    }
}

struct Envelope {
    text: String,
    failed: bool,
    diff: Option<String>,
    metadata: crate::ui::execution::Metadata,
    card_state: Option<ToolCardState>,
    truncation_reason: Option<String>,
}

fn result_envelope(text: &str) -> Option<Envelope> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let object = serde_json::from_str::<Value>(trimmed).ok()?;
    let fields = object.as_object()?;
    let string = |key: &str| fields.get(key).and_then(Value::as_str);
    let output = string("output");
    let diff = string("diff").filter(|diff| diff.lines().any(|line| line.starts_with("@@")));
    if output.is_none() && diff.is_none() {
        return None;
    }
    let failed = fields.get("exit_code").and_then(Value::as_i64).is_some_and(|code| code != 0)
        || matches!(string("status"), Some("error" | "failed" | "failure" | "denied" | "cancelled"))
        || fields.get("success") == Some(&Value::Bool(false))
        || string("error").is_some_and(|error| !error.trim().is_empty());
    let mut shown = output.unwrap_or_default().to_owned();
    for key in ["truncation_note", "error"] {
        if let Some(note) = string(key).map(str::trim).filter(|note| !note.is_empty()) {
            if !shown.is_empty() && !shown.ends_with('\n') {
                shown.push('\n');
            }
            shown.push_str(note);
        }
    }
    let card_state = if string("status") == Some("cancelled") { Some(ToolCardState::Cancelled) }
        else if string("status") == Some("timed_out") { Some(ToolCardState::TimedOut) }
        else if matches!(string("status"), Some("stopped" | "interrupted")) { Some(ToolCardState::Interrupted) }
        else if failed { Some(ToolCardState::Error) }
        else if fields.get("exit_code").and_then(Value::as_i64) == Some(0)
            || fields.get("success") == Some(&Value::Bool(true))
            || matches!(string("status"), Some("success" | "completed" | "succeeded")) { Some(ToolCardState::Success) }
        else { None };
    Some(Envelope { text: shown, failed, diff: diff.map(str::to_owned), card_state,
        truncation_reason: string("truncation_note").filter(|note| !note.trim().is_empty()).map(str::to_owned),
        metadata: crate::ui::execution::Metadata {
        exit_code: fields.get("exit_code").and_then(Value::as_i64),
        duration_ms: fields.get("duration_ms").and_then(Value::as_u64),
    } })
}

fn output_card_evidence(answer: &mut Value, state: ToolCardState, completeness: ToolCardCompleteness,
    state_reason: Option<&str>, completeness_reason: Option<&str>) {
    answer["cardState"] = json!(state);
    answer["cardCompleteness"] = json!(completeness);
    if let Some(reason) = state_reason { answer["cardStateReason"] = json!(reason); }
    if let Some(reason) = completeness_reason { answer["cardCompletenessReason"] = json!(reason); }
}

fn output_metadata(answer: &mut Value, metadata: crate::ui::execution::Metadata) {
    if metadata.exit_code.is_none() && metadata.duration_ms.is_none() { return; }
    if !answer["details"].is_object() { answer["details"] = json!({}); }
    if let Some(code) = metadata.exit_code { answer["details"]["exitCode"] = json!(code); }
    if let Some(ms) = metadata.duration_ms { answer["details"]["durationMs"] = json!(ms); }
}

impl Translator<'_> {
    fn plan(&mut self, display_name: &str, args: &Value) -> Plan {
        let (items, step_key) = match display_name {
            "update_plan" => (args.get("plan").and_then(Value::as_array), "step"),
            "TodoWrite" | "todo_write" => (args.get("todos").and_then(Value::as_array), "content"),
            _ => return Plan::None,
        };
        let Some(items) = items else {
            return Plan::None;
        };
        let merge = args.get("merge").and_then(Value::as_bool) == Some(true);
        let mut parsed = Vec::with_capacity(items.len());
        for item in items {
            let Some(status) = item.get("status").and_then(Value::as_str).and_then(known_status) else {
                return Plan::None;
            };
            let id = item.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_owned);
            let step = item
                .get(step_key)
                .and_then(Value::as_str)
                .filter(|step| !step.trim().is_empty())
                .map(str::to_owned);
            parsed.push((id, step, status));
        }
        let whole = !merge && parsed.iter().all(|(_, step, _)| step.is_some());
        let plan = if whole {
            let plan = parsed
                .into_iter()
                .map(|(id, step, status)| PlanItem { id, step: step.unwrap_or_default(), status })
                .collect::<Vec<_>>();
            self.plans.insert(display_name.to_owned(), plan.clone());
            plan
        } else {
            let changed = parsed.len();
            let Some(kept) = self.plans.get_mut(display_name) else {
                return Plan::Unkept(changed);
            };
            for (id, step, status) in parsed {
                match kept.iter_mut().find(|item| item.id.is_some() && item.id == id) {
                    Some(item) => {
                        item.status = status;
                        if let Some(step) = step {
                            item.step = step;
                        }
                    }
                    None => {
                        if let Some(step) = step {
                            kept.push(PlanItem { id, step, status });
                        }
                    }
                }
            }
            kept.clone()
        };
        let steps = plan.iter().map(|item| json!({"step": item.step, "status": item.status})).collect::<Vec<_>>();
        let mut signal = json!({"type": "plan_update", "plan": steps});
        if let Some(explanation) = args.get("explanation").and_then(Value::as_str).filter(|text| !text.trim().is_empty()) {
            signal["explanation"] = Value::String(explanation.to_owned());
        }
        Plan::Signal(signal)
    }
}

fn known_status(status: &str) -> Option<&'static str> {
    match status {
        "completed" => Some("completed"),
        "in_progress" | "inProgress" => Some("in_progress"),
        "pending" => Some("pending"),
        _ => None,
    }
}

enum MachineNote {
    Silent,
    Note(&'static str, String),
}

fn machine_note(text: &str) -> Option<MachineNote> {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("[Request interrupted by user") {
        let suffix = rest.split(']').next().unwrap_or("").trim();
        let message = if suffix.is_empty() {
            "Request interrupted by user".to_owned()
        } else {
            format!("Request interrupted by user {suffix}")
        };
        return Some(MachineNote::Note("info", message));
    }
    let one_line = |words: &str| words.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(echo) = tagged(trimmed, "local-command-stdout") {
        let words = one_line(echo);
        return Some(if words.is_empty() { MachineNote::Silent } else { MachineNote::Note("info", words) });
    }
    if let Some(name) = tagged(trimmed, "command-name") {
        let words = one_line(&format!("{name} {}", tagged(trimmed, "command-args").unwrap_or_default()));
        return Some(if words.is_empty() { MachineNote::Silent } else { MachineNote::Note("info", words) });
    }
    if trimmed.starts_with("<local-command-caveat>") {
        return Some(MachineNote::Silent);
    }
    None
}

fn tagged<'t>(text: &'t str, tag: &str) -> Option<&'t str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close).map_or(text.len(), |at| start + at);
    Some(&text[start..end])
}

fn payload_opens_with(payload: &BoundedPayloadV1, marker: &str) -> bool {
    match &payload.payload {
        PayloadStorageV1::Inline { value } => value.as_str().is_some_and(|text| text.trim_start().starts_with(marker)),
        PayloadStorageV1::Handle { preview, .. } => preview.trim_start_matches(['"', '\\', ' ']).starts_with(marker),
    }
}

fn without_antigravity_lead(text: &str) -> String {
    let mut lines = text.lines().peekable();
    let mut led = false;
    while let Some(line) = lines.peek() {
        let lead = line.starts_with("Created At: ")
            || line.starts_with("Completed At: ")
            || line.starts_with("The command exited with code ")
            || *line == "Output:"
            || (led && line.trim().is_empty());
        if !lead {
            break;
        }
        led = true;
        lines.next();
    }
    lines.collect::<Vec<_>>().join("\n")
}

fn seconds_of(ms: u64) -> String {
    if ms < 10_000 && ms % 1000 != 0 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}s", ms / 1000)
    }
}

fn call_change(kind: Option<&str>, canonical: &Value) -> Option<Value> {
    let path = canonical.get("path").and_then(Value::as_str)?;
    match kind {
        Some("edit") => {
            let old = canonical.get("old").and_then(Value::as_str)?;
            let new = canonical.get("new").and_then(Value::as_str)?;
            let mut diff = String::new();
            for line in old.lines() {
                diff.push('-');
                diff.push_str(line);
                diff.push('\n');
            }
            for line in new.lines() {
                diff.push('+');
                diff.push_str(line);
                diff.push('\n');
            }
            Some(json!({
                "kind": "update",
                "path": path,
                "diff": diff,
                "addedLines": new.lines().count(),
                "removedLines": old.lines().count(),
                "unnumbered": true,
            }))
        }
        Some("write") => Some(whole_file("add", path, canonical.get("content").and_then(Value::as_str)?)),
        _ => None,
    }
}

fn exploring(name: &str, args: &Value) -> bool {
    let has = |key: &str| args.get(key).and_then(Value::as_str).is_some_and(|value| !value.is_empty());
    match name {
        "read" => has("path"),
        "ls" => true,
        "find" | "grep" => has("pattern"),
        _ => false,
    }
}

fn claude_change(evidence: &Value) -> Option<Value> {
    let path = evidence.get("filePath")?.as_str()?;
    let hunks = evidence.get("structuredPatch")?.as_array()?;
    if hunks.is_empty() {
        if evidence.get("type").and_then(Value::as_str) != Some("create") {
            return None;
        }
        return Some(whole_file("add", path, evidence.get("content")?.as_str()?));
    }
    let mut patch = String::new();
    for hunk in hunks {
        let number = |key: &str| hunk.get(key).and_then(Value::as_u64);
        patch.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            number("oldStart")?,
            number("oldLines")?,
            number("newStart")?,
            number("newLines")?
        ));
        for line in hunk.get("lines")?.as_array()? {
            patch.push_str(line.as_str()?);
            patch.push('\n');
        }
    }
    Some(update(path, None, &patch))
}

fn codex_changes(evidence: &Value) -> Vec<Value> {
    evidence
        .get("changes")
        .and_then(Value::as_object)
        .map(|changes| changes.iter().filter_map(|(path, change)| codex_file_change(path, change)).collect())
        .unwrap_or_default()
}

fn codex_file_change(path: &str, change: &Value) -> Option<Value> {
    match change.get("type")?.as_str()? {
        "update" => Some(update(
            path,
            change.get("move_path").and_then(Value::as_str),
            change.get("unified_diff")?.as_str()?,
        )),
        "add" => Some(whole_file("add", path, change.get("content")?.as_str()?)),
        "delete" => Some(whole_file("delete", path, change.get("content")?.as_str()?)),
        _ => None,
    }
}

fn update(path: &str, moved_to: Option<&str>, patch: &str) -> Value {
    let count = |sign: char, header: &str| {
        patch
            .lines()
            .filter(|line| line.starts_with(sign) && !line.starts_with(header))
            .count()
    };
    let mut change = json!({
        "kind": if moved_to.is_some() { "move" } else { "update" },
        "path": path,
        "patch": patch,
        "diff": patch,
        "addedLines": count('+', "+++"),
        "removedLines": count('-', "---"),
    });
    if let Some(moved_to) = moved_to {
        change["movePath"] = Value::String(moved_to.to_owned());
    }
    change
}

fn whole_file(kind: &str, path: &str, content: &str) -> Value {
    let lines = content.lines().count();
    let mut end = content.len().min(FILE_PREVIEW_BYTES);
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    let (added, removed) = if kind == "add" { (lines, 0) } else { (0, lines) };
    json!({
        "kind": kind,
        "path": path,
        "content": &content[..end],
        "contentTruncated": end < content.len(),
        "addedLines": added,
        "removedLines": removed,
    })
}

pub(crate) fn clean(text: &str) -> String {
    crate::paint::ansi_strip(text)
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .collect()
}

fn text_preview(preview: &str) -> Option<String> {
    let source = preview.strip_suffix('…').unwrap_or(preview);
    let mut chars = source.chars().take(4096).peekable();
    let mut json = String::new();
    while let Some(ch) = chars.next() {
        if ch != '\\' { json.push(ch); continue; }
        let Some(escaped) = chars.next() else { break; };
        match escaped {
            '\\' => json.push('\\'), '"' => json.push('"'), '\'' => json.push('\''),
            'n' => json.push('\n'), 'r' => json.push('\r'), 't' => json.push('\t'), '0' => json.push('\0'),
            'u' => {
                if chars.next() != Some('{') { break; }
                let mut hex = String::new();
                let mut closed = false;
                for part in chars.by_ref() {
                    if part == '}' { closed = true; break; }
                    if !part.is_ascii_hexdigit() || hex.len() >= 6 { return None; }
                    hex.push(part);
                }
                if !closed { break; }
                let value = u32::from_str_radix(&hex,16).ok().and_then(char::from_u32)?;
                json.push(value);
            },
            _ => break,
        }
    }
    if !json.starts_with('"') { return None; }
    if let Ok(value) = serde_json::from_str::<String>(&json) { return Some(value); }
    while json.len() > 1 {
        if let Ok(value) = serde_json::from_str::<String>(&format!("{json}\"")) { return Some(value); }
        json.pop();
    }
    None
}

pub(crate) fn clean_output(text: &str) -> String { crate::paint::safe_output(text) }

fn clean_strings(value: &mut Value) {
    match value {
        Value::String(text) => *text = clean(text),
        Value::Array(items) => items.iter_mut().for_each(clean_strings),
        Value::Object(fields) => fields.values_mut().for_each(clean_strings),
        _ => {}
    }
}

fn notice_line(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(|text| clean(text).split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
}

fn residue_notice(value: &Value) -> Option<(&'static str, String)> {
    let parsed = value.get("parsed")?;
    (parsed.get("type").and_then(Value::as_str) == Some("error"))
        .then(|| notice_line(parsed.get("message")))
        .flatten()
        .map(|message| ("error", message))
}

fn event_notice(name: &str, value: &Value) -> Option<(&'static str, String)> {
    if name == "api_error" {
        let cause = ["/error/message", "/error/error/message", "/error/error/error/message", "/cause/code"]
            .iter()
            .find_map(|pointer| notice_line(value.pointer(pointer)));
        let mut line = cause.map_or_else(|| "API error".to_owned(), |cause| format!("API error: {cause}"));
        if let (Some(attempt), Some(most)) = (
            value.get("retryAttempt").and_then(Value::as_u64),
            value.get("maxRetries").and_then(Value::as_u64),
        ) {
            line.push_str(&format!(" · retry {attempt} of {most}"));
        }
        return Some(("warning", line));
    }
    if let Some(error) = notice_line(value.pointer("/error/message")).or_else(|| notice_line(value.get("error"))) {
        return Some(("error", error));
    }
    match name {
        "turn_aborted" => Some((
            "info",
            notice_line(value.get("reason"))
                .map_or_else(|| "turn aborted".to_owned(), |reason| format!("turn aborted: {reason}")),
        )),
        "informational" | "away_summary" | "bridge_status" => {
            notice_line(value.get("content")).map(|content| ("info", content))
        }
        _ => None,
    }
}

fn tool_output_text(value: &Value) -> String {
    let image = |value: &Value| format!("[image · {}]", value.get("mime").and_then(Value::as_str).unwrap_or("image"));
    match value.get("kind").and_then(Value::as_str) {
        Some("text") => value.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
        Some("image") => image(value),
        Some("mixed") => value
            .get("blocks")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|block| match block.get("type").and_then(Value::as_str) {
                        Some("text") => block.get("value").and_then(Value::as_str).map(str::to_owned),
                        Some("image") => Some(image(block)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default(),
        _ => text_of(value),
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{} KB", (bytes + 512) / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
