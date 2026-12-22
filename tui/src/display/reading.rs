use canonical_core::live_view::{
    display_wire::{display_payloads, AcceptedDisplayWindowV1, DisplayWindowWireV1},
    display_block::LiveDisplayWindowV1,
};
use canonical_core::projection::BoundedPayloadV1;
use canonical_core::source::CanonicalSessionKeyOpenV1;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub(crate) struct ReadDisplayWindow {
    wire: DisplayWindowWireV1<CanonicalSessionKeyOpenV1>,
    payloads: BTreeMap<String, BoundedPayloadV1>,
    omitted_state: u64,
    omitted_conversation: u64,
    partial_cards: BTreeSet<String>,
    partial: Value,
}

impl ReadDisplayWindow {
    pub(crate) fn window(&self) -> &LiveDisplayWindowV1<CanonicalSessionKeyOpenV1> {
        &self.wire.window
    }
    pub(crate) fn wire(&self) -> &DisplayWindowWireV1<CanonicalSessionKeyOpenV1> {
        &self.wire
    }
    pub(crate) fn owner_token(&self) -> &str {
        &self.wire.owner_token
    }
    pub(crate) fn payloads(&self) -> &BTreeMap<String, BoundedPayloadV1> {
        &self.payloads
    }
    pub(crate) fn local_conversation_omissions(&self) -> u64 { self.omitted_conversation }
    pub(crate) fn local_state_omissions(&self) -> u64 { self.omitted_state }
    pub(crate) fn partial_cards(&self) -> &BTreeSet<String> { &self.partial_cards }
    pub(crate) fn partial(&self) -> &Value { &self.partial }
}

impl From<AcceptedDisplayWindowV1<CanonicalSessionKeyOpenV1>> for ReadDisplayWindow {
    fn from(accepted: AcceptedDisplayWindowV1<CanonicalSessionKeyOpenV1>) -> Self {
        Self {
            wire: accepted.wire().clone(),
            payloads: accepted.payloads().clone(),
            omitted_state: 0,
            omitted_conversation: 0,
            partial_cards: BTreeSet::new(),
            partial: Value::Null,
        }
    }
}

fn spine<T: DeserializeOwned>(value: &Value) -> Vec<T> {
    let Some(rows) = value.as_array() else { return Vec::new(); };
    rows.iter().filter_map(|row|T::deserialize(row).ok()).collect()
}

fn field<T: DeserializeOwned>(value: &Value, name: &str, target: &mut T) {
    if let Some(value) = value.get(name) {
        if let Ok(read) = T::deserialize(value) {
            *target = read;
        }
    }
}

fn entries<T: DeserializeOwned>(value: &Value) -> Vec<T> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| T::deserialize(entry).ok())
        .collect()
}

fn read_state(value: &Value, target: &mut canonical_core::live_view::display_block::LiveProjectionStateV1) -> u64 {
    use canonical_core::projection::{StateFieldV1, StateLaneV1, StateOccurrenceV1};
    const HISTORY_PER_LANE: usize = 16;
    if value.is_null() { return 0; }
    let mut omitted=0u64;
    for (name, counter) in [("total_history_entries", &mut target.total_history_entries),
        ("retained_history_entries", &mut target.retained_history_entries)] {
        if let Some(value)=value.get(name).and_then(Value::as_u64) { *counter=value; }
        else { omitted=omitted.saturating_add(1); }
    }
    let Some(fields) = value.get("fields").and_then(Value::as_array) else { return omitted.saturating_add(1); };
    for raw_field in fields {
        let mut field_json=json!({"name":raw_field["name"],"status":raw_field["status"],"lanes":[]});
        if let Some(current)=raw_field.get("current").filter(|current| !current.is_null()) {
            if BoundedPayloadV1::deserialize(current).is_ok() {
                field_json["current"]=current.clone();
            } else { omitted=omitted.saturating_add(1); }
        }
        let Ok(mut state_field)=serde_json::from_value::<StateFieldV1>(field_json) else {
            omitted=omitted.saturating_add(1); continue;
        };
        if let Some(lanes)=raw_field.get("lanes").and_then(Value::as_array) {
            for raw_lane in lanes {
                let lane_json=json!({"resource_id":raw_lane["resource_id"],"current":raw_lane["current"],"history":[]});
                let Ok(mut lane)=serde_json::from_value::<StateLaneV1>(lane_json) else {
                    omitted=omitted.saturating_add(1); continue;
                };
                if let Some(history)=raw_lane.get("history").and_then(Value::as_array) {
                    let start=history.len().saturating_sub(HISTORY_PER_LANE);
                    for (history_index, raw_occurrence) in history.iter().enumerate() {
                        if history_index < start {
                            omitted=omitted.saturating_add(1); continue;
                        }
                        if let Ok(occurrence)=StateOccurrenceV1::deserialize(raw_occurrence) {
                            lane.history.push(occurrence);
                        } else { omitted=omitted.saturating_add(1); }
                    }
                } else { omitted=omitted.saturating_add(1); }
                state_field.lanes.push(lane);
            }
        } else { omitted=omitted.saturating_add(1); }
        target.fields.push(state_field);
    }
    omitted
}

fn inline(value: Value) -> Value {
    use sha2::{Digest, Sha256};
    let bytes = canonical_core::portable::canonical_json_bytes(&value).unwrap_or_default();
    json!({"schema":"monolex.bounded-payload.v1", "digest":format!("sha256:{:x}",Sha256::digest(&bytes)),
        "byte_len":bytes.len(), "payload":{"storage":"inline","value":value}})
}

fn payload(value: &Value) -> Option<Value> {
    if let Ok(read) = BoundedPayloadV1::deserialize(value) {
        return serde_json::to_value(read).ok();
    }
    if value.is_null() {
        return None;
    }
    if value.is_string() || value.is_array() {
        return Some(inline(value.clone()));
    }
    value
        .pointer("/payload/value")
        .or_else(|| value.get("text"))
        .map(|value| inline(value.clone()))
}

fn part(value: &Value) -> Option<Value> {
    if canonical_core::live_view::display_block::DisplayTurnBlockV1::deserialize(value).is_ok() {
        return Some(value.clone());
    }
    let kind = value["kind"].as_str()?;
    match kind {
        "text" | "thinking" => {
            let mut read = json!({"kind":kind,"value":payload(&value["value"])?});
            if kind == "text" {
                read["mode"] = json!("plain");
            }
            Some(read)
        }
        "tool_card_anchor" | "tool_evidence_reference" => Some(json!({"kind":"text","mode":"plain",
            "value":inline(json!("[Tool details unavailable: incomplete reference]"))})),
        _ => None,
    }
}

fn read_conversation(rows: &Value, index_offset: usize) -> (Vec<canonical_core::live_view::display_block::DisplayBlockV1>, u64) {
    let Some(rows) = rows.as_array() else { return (Vec::new(), 0) };
    let mut blocks = Vec::new();
    let mut omitted = rows.len().saturating_sub(2048) as u64;
    for (index, value) in rows.iter().take(2048).enumerate() {
        match block(value, index + index_offset) {
            Some((block, omitted_parts)) => {
                blocks.push(block);
                omitted = omitted.saturating_add(omitted_parts);
            }
            None => omitted = omitted.saturating_add(1),
        }
    }
    (blocks, omitted)
}

fn block(value: &Value, index: usize) -> Option<(canonical_core::live_view::display_block::DisplayBlockV1, u64)> {
    let mut omitted_parts = 0;
    let mut body = value.get("block").unwrap_or(value).clone();
    if matches!(body["kind"].as_str(),Some("tool_card_anchor" | "tool_evidence_marker"))
        && canonical_core::live_view::display_block::DisplayBlockKindV1::deserialize(&body).is_err() {
        body=json!({"kind":"event","name":"informational","payload":inline(json!({
            "content":"Tool details unavailable: incomplete reference"}))});
    }
    if body["kind"] == "turn" {
        let turn = &mut body["turn"];
        let raw_parts = turn["blocks"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let parts: Vec<_> = raw_parts.iter().filter_map(part).collect();
        omitted_parts = raw_parts.len().saturating_sub(parts.len()) as u64;
        let mut read = json!({"presentation":"visible","human_user":false,"blocks":parts});
        for name in [
            "role",
            "phase",
            "attribution",
            "model",
            "facts",
            "usage",
            "presentation",
            "human_user",
            "related_tool_card_ids",
        ] {
            if let Some(value) = turn.get(name) {
                read[name] = value.clone();
            }
        }
        for name in [
            "phase",
            "attribution",
            "model",
            "facts",
            "usage",
            "related_tool_card_ids",
        ] {
            let mut probe = read.clone();
            for optional in [
                "phase",
                "attribution",
                "model",
                "facts",
                "usage",
                "related_tool_card_ids",
            ] {
                if optional != name {
                    probe.as_object_mut()?.remove(optional);
                }
            }
            if serde_json::from_value::<canonical_core::live_view::display_block::DisplayTurnV1>(probe).is_err() {
                read.as_object_mut()?.remove(name);
            }
        }
        if canonical_core::projection::TurnPresentationV1::deserialize(&read["presentation"])
        .is_err()
        {
            read["presentation"] = json!("visible");
        }
        if !read["human_user"].is_boolean() {
            read["human_user"] = json!(false);
        }
        if canonical_core::types::Role::deserialize(&read["role"]).is_err() {
            let text = read["blocks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| part.pointer("/value/payload/value").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            body = json!({"kind":"event","name":"informational","payload":inline(json!({"content":text}))});
        } else {
            body["turn"] = read;
        }
    }
    let mut read = json!({"id":format!("view:{index}"),"source_item_id":format!("view:{index}"),
        "time":{"quality":"ordinal_only"},"branch":"live",
        "evidence":{"record_id":"","source":{"resource_id":"","resource_ordinal":index,
            "sub_ordinal":0,"position":{"kind":"logical","key":""}},
            "time":{"quality":"ordinal_only"},"links":{},"raw":{"sha256":"","byte_len":0,"encoding":"json"}},
        "block":body});
    for name in ["id", "source_item_id", "time", "branch", "evidence"] {
        let Some(value) = value.get(name) else {
            continue;
        };
        let previous = read[name].clone();
        read[name] = value.clone();
        if canonical_core::live_view::display_block::DisplayBlockV1::deserialize(&read).is_err() {
            read[name] = previous;
        }
    }
    serde_json::from_value(read).ok().map(|block| (block, omitted_parts))
}

fn tool(value: &Value, index: usize, anchors: &BTreeSet<u32>) -> Option<(canonical_core::projection::ToolCardV1, bool)> {
    if !value.is_object() {
        return None;
    }
    let mut card: canonical_core::projection::ToolCardV1 = serde_json::from_value(json!({
        "id":format!("view:tool:{index}"),"display_name":"Tool activity",
        "state":{"association":"ambiguous","phase":"unknown","anomalies":[]},
        "primary_render_location":{"item_id":""},"occurrences":[]
    }))
    .ok()?;
    field(value, "id", &mut card.id);
    field(value, "native_tool_id", &mut card.native_tool_id);
    field(value, "display_name", &mut card.display_name);
    field(
        value,
        "primary_render_location",
        &mut card.primary_render_location,
    );
    field(&value["state"], "association", &mut card.state.association);
    field(&value["state"], "phase", &mut card.state.phase);
    card.state.anomalies = entries(&value["state"]["anomalies"]);
    let Some(rows) = value["occurrences"].as_array() else { return Some((card, true)); };
    type Occurrence = canonical_core::projection::ToolOccurrenceV1;
    let mut chosen = BTreeMap::<usize,Occurrence>::new();
    let mut partial = false;
    let mut seen = BTreeSet::new();
    for (i,row) in rows.iter().enumerate() {
        match Occurrence::deserialize(row) {
            Ok(occurrence) => {
                if !seen.insert(occurrence.ordinal) { partial=true; }
                chosen.insert(i,occurrence);
            }
            Err(_) => partial=true,
        }
    }
    if !anchors.is_subset(&seen) { partial=true; }
    card.occurrences = chosen.into_values().collect();
    Some((card, partial))
}

fn tool_references(window: &LiveDisplayWindowV1<CanonicalSessionKeyOpenV1>) -> BTreeMap<String,BTreeSet<u32>> {
    use canonical_core::live_view::display_block::{DisplayBlockKindV1, DisplayTurnBlockV1};
    let mut references = BTreeMap::<String,BTreeSet<u32>>::new();
    for block in window.blocks.iter().chain(window.audit.iter().flat_map(|audit|audit.blocks.iter())) {
        match &block.block {
            DisplayBlockKindV1::ToolCardAnchor{tool_card_id,occurrence_ordinal}
            | DisplayBlockKindV1::ToolEvidenceMarker{tool_card_id,occurrence_ordinal} => {
                references.entry(tool_card_id.as_str().to_owned()).or_default().insert(*occurrence_ordinal);
            }
            DisplayBlockKindV1::Turn{turn} => for part in &turn.blocks {
                match part {
                    DisplayTurnBlockV1::ToolCardAnchor{tool_card_id,occurrence_ordinal}
                    | DisplayTurnBlockV1::ToolEvidenceReference{tool_card_id,occurrence_ordinal} => {
                        references.entry(tool_card_id.as_str().to_owned()).or_default().insert(*occurrence_ordinal);
                    }
                    _ => {}
                }
            },
            _ => {}
        }
    }
    references
}

fn partial_card_ids(partial: &Value, cards: &[canonical_core::projection::ToolCardV1], required: bool) -> BTreeSet<String> {
    let mut incomplete=BTreeSet::new();
    let mut seen=BTreeSet::new();
    let by_id:BTreeSet<_>=cards.iter().map(|card|card.id.as_str()).collect();
    for entry in partial["tool_cards"].as_array().into_iter().flatten() {
        let Some(id)=entry["tool_card_id"].as_str() else {continue};
        if !seen.insert(id) {incomplete.insert(id.to_owned());}
        if !by_id.contains(id) {incomplete.insert(id.to_owned());continue}
        if entry["occurrences_complete"].as_bool()!=Some(true) {incomplete.insert(id.to_owned());}
    }
    if required {
        for card in cards {if !seen.contains(card.id.as_str()) {incomplete.insert(card.id.as_str().to_owned());}}
    }
    incomplete
}

pub(crate) fn read_source_display(
    selector: Option<&str>,
    value: &Value,
) -> Result<ReadDisplayWindow, String> {
    let selected = crate::sidebar::SessionId::from_selector(
        selector.ok_or("the terminal names no session to show")?,
    )
    .ok_or("invalid terminal link selector")?;
    let raw = value.get("window").unwrap_or(value);
    let known_flavor = canonical_core::source::SourceFlavor::parse(&selected.flavor);
    let prefix = format!("{}:", selected.flavor);
    let selected_native: &str = if matches!(known_flavor,
        Some(canonical_core::source::SourceFlavor::CursorAgent | canonical_core::source::SourceFlavor::CursorIdeComposer)) {
        selected.native_id.strip_prefix(&prefix).filter(|native| !native.is_empty()).unwrap_or(&selected.native_id)
    } else { &selected.native_id };
    let native = canonical_core::source::split_locator_qualified_native_id(selected_native)
        .map_or(selected_native, |(native, _)| native);
    let flavor = known_flavor
        .map(|flavor| flavor.canonical_id().to_string())
        .unwrap_or_else(|| selected.flavor.clone());
    let mut key = json!({"schema":"monolex.canonical-session-key.v1","provider":selected.provider,
        "flavor":flavor,"native_id":native,"source_locator_fingerprint":""});
    if let Some(text) = raw["session"]["provider"].as_str() {
        key["provider"] = json!(text);
    }
    if let Some(text) = raw["session"]["flavor"].as_str() {
        key["flavor"] = json!(text);
    }
    if let Some(text) = raw["session"]["native_id"].as_str()
        .filter(|text| !text.is_empty() && text.len() <= 4096) {
        key["native_id"] = json!(text);
    }
    if let Some(text) = raw["session"]["source_locator_fingerprint"].as_str().filter(|text| !text.is_empty()) {
        key["source_locator_fingerprint"] = json!(text);
    }
    let key: CanonicalSessionKeyOpenV1 =
        serde_json::from_value(key).map_err(|error| error.to_string())?;
    if key.provider.as_str() != selected.provider
        || key.native_id != native
        || (key.flavor.as_str() != selected.flavor
            && canonical_core::source::SourceFlavor::from_canonical_id(&key.flavor)
                .is_none_or(|known| known.as_str() != selected.flavor))
    {
        return Err(
            "display provider/flavor/session differs from the terminal's linked session".into(),
        );
    }
    if let Some((_, qualifier)) =
        canonical_core::source::split_locator_qualified_native_id(selected_native)
    {
        let fingerprint = key.source_locator_fingerprint.as_str();
        if let Some(digest) = fingerprint.strip_prefix("sha256:")
            .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())) {
            if !digest.get(..qualifier.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(qualifier)) {
                return Err("display source differs from the selected source".into());
            }
        }
    }
    let mut window: LiveDisplayWindowV1<CanonicalSessionKeyOpenV1> = serde_json::from_value(json!({
        "schema":"monolex.live-display-window.v1","session":key,"generation":"","revision":"",
        "completeness":{"state":"pending","resource_count":0},"source_projection_schema":"",
        "source_projection_digest":"","source_envelope_digest":"",
        "range":{"start_index":0,"end_index":0,"total_blocks":0,"has_older":false,"has_newer":false,"start_boundary":"source_start"},
        "blocks":[],"tool_cards":[],"state":{"fields":[],"total_history_entries":0,"retained_history_entries":0},
        "topology":{"recorded_heads":[],"graph_complete":false,"branches":[],"diagnostics":[]},
        "residue":{"unknown":0,"opaque":0,"explicit_ignored":0,"parse_errors":0,"item_ids":[]},"records":[]
    })).map_err(|error|error.to_string())?;
    field(raw, "generation", &mut window.generation);
    field(raw, "revision", &mut window.revision);
    field(raw, "completeness", &mut window.completeness);
    field(
        raw,
        "source_projection_schema",
        &mut window.source_projection_schema,
    );
    field(
        raw,
        "source_projection_digest",
        &mut window.source_projection_digest,
    );
    field(
        raw,
        "source_envelope_digest",
        &mut window.source_envelope_digest,
    );
    field(raw, "range", &mut window.range);
    let omitted_state=read_state(&raw["state"], &mut window.state);
    field(raw, "topology", &mut window.topology);
    field(raw, "residue", &mut window.residue);
    let (blocks, mut omitted_conversation) = read_conversation(&raw["blocks"], 0);
    window.blocks = blocks;
    if raw["audit"].is_object() {
        let (blocks, omitted) = read_conversation(&raw["audit"]["blocks"], 2048);
        omitted_conversation = omitted_conversation.saturating_add(omitted);
        window.audit = serde_json::from_value(json!({
            "total":raw["audit"]["total"].as_u64().unwrap_or(blocks.len() as u64),"blocks":blocks
        }))
        .ok();
    }
    let references = tool_references(&window);
    let mut partial_cards = BTreeSet::new();
    let cards=raw["tool_cards"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut seen_references=BTreeSet::new();
    for value in cards {
        let Some(id)=value["id"].as_str().filter(|id|references.contains_key(*id)) else {continue};
        if !seen_references.insert(id) { partial_cards.insert(id.to_owned()); }
    }
    for (index,value) in cards.iter().enumerate() {
        let id = value["id"].as_str().unwrap_or("");
        let empty = BTreeSet::new();
        if let Some((card,partial)) = tool(value,index,references.get(id).unwrap_or(&empty)) {
            if partial || window.tool_cards.iter().any(|other| other.id == card.id) {
                partial_cards.insert(card.id.as_str().to_owned());
            }
            window.tool_cards.push(card);
        }
    }
    for id in references.keys() {
        if !window.tool_cards.iter().any(|card|card.id.as_str()==id) { partial_cards.insert(id.clone()); }
    }
    let partial=raw.get("partial").cloned().unwrap_or(Value::Null);
    let v2=value["schema"].as_str()==Some("monolex.display-window-wire.v2");
    partial_cards.extend(partial_card_ids(&partial,&window.tool_cards,v2));
    window.records=spine(&raw["records"]);
    let mut payloads=BTreeMap::new();
    for payload in display_payloads(&window) {
        if payload.digest.is_empty() || payload.handle().is_none() {continue;}
        payloads.insert(payload.digest.clone(),payload.clone());
    }
    Ok(ReadDisplayWindow {
        wire: DisplayWindowWireV1 {
            schema: value["schema"].as_str().unwrap_or("monolex.display-window-wire.v1").into(),
            owner_token: value["ownerToken"].as_str().unwrap_or_default().into(),
            window,
        },
        payloads,
        omitted_state,
        omitted_conversation,
        partial_cards,
        partial,
    })
}

