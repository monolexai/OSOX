use crate::error::Error;
use crate::types::{Api, AssistantTurn, ProviderContent, ProviderOrigin, StreamEvent, ToolCall};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self,Write};
use std::sync::Arc;

const MAX_BYTES: usize = crate::RESPONSES_PROVIDER_CONTENT_MAX_BYTES;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FoldOptions {
    pub compact_codex_terminal: bool,
    pub xai_task_alias: bool,
}

struct ItemState {
    raw: Value,
    finished: bool,
    streamed_message_parts: BTreeMap<u64, crate::budget::Text>,
    streamed_reasoning_parts: BTreeMap<(ReasoningSection, u64), crate::budget::Text>,
    seen_message_parts:BTreeSet<u64>,
    seen_reasoning_parts:BTreeSet<(ReasoningSection,u64)>,
    sealed_message_parts:BTreeSet<u64>,
    sealed_reasoning_parts:BTreeSet<(ReasoningSection,u64)>,
    message_markers:BTreeSet<(u64,PartMarker)>,
    reasoning_markers:BTreeSet<(ReasoningSection,u64,PartMarker)>,
    argument_deltas: crate::budget::Text,
    argument_done:bool,
}

impl ItemState {
    fn new(raw: Value, provisional_arguments: bool) -> Result<Self, Error> {
        let mut argument_deltas = crate::budget::Text::growing();
        if raw["type"] == "function_call" && !provisional_arguments {
            if let Some(arguments) = raw["arguments"].as_str() {
                argument_deltas.push_str(arguments)?;
            }
        }
        Ok(Self {
            raw,
            finished: false,
            streamed_message_parts: BTreeMap::new(),
            streamed_reasoning_parts: BTreeMap::new(),
            seen_message_parts:BTreeSet::new(),
            seen_reasoning_parts:BTreeSet::new(),
            sealed_message_parts:BTreeSet::new(),
            sealed_reasoning_parts:BTreeSet::new(),
            message_markers:BTreeSet::new(),
            reasoning_markers:BTreeSet::new(),
            argument_deltas,
            argument_done:false,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ReasoningSection {
    Summary,
    Content,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord)]
enum PartMarker {Added,ContentDone,TextDone,RefusalDone,SummaryDone}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FinalContext {
    ItemEvent,
    CompletedResponse,
    IncompleteResponse,
}

pub(crate) struct Fold {
    origin: Option<ProviderOrigin>,
    admission_origin:ProviderOrigin,
    options: FoldOptions,
    items: BTreeMap<u64, ItemState>,
    response_id: Option<String>,
    terminal: Option<Value>,
    streamed_bytes: usize,
    retained_bytes:usize,
    retained_nodes:usize,
}

impl Fold {
    pub(crate) fn new(origin: Option<ProviderOrigin>, options: FoldOptions) -> Self {
        let admission_origin=origin.clone().unwrap_or_else(||
            ProviderOrigin::new("unscoped-responses","unscoped-model",Api::OpenaiResponses));
        let empty=ProviderContent::responses(admission_origin.clone(),Vec::new())
            .expect("constant empty Responses admission");
        let retained_bytes=encoded_len(&empty).expect("serializable empty Responses admission");
        Self {
            origin,
            admission_origin,
            options,
            items: BTreeMap::new(),
            response_id: None,
            terminal: None,
            streamed_bytes: 0,
            retained_bytes,
            retained_nodes:0,
        }
    }

    pub(crate) fn push(&mut self, event: &Value) -> Result<Vec<StreamEvent>, Error> {
        if self.terminal.is_some() {
            return Ok(Vec::new());
        }
        let kind = required_string(event, "type", "Responses event type")?;
        match kind {
            "response.created" | "response.in_progress" => {
                self.observe_response_identity(required_object(event, "response", "Responses response")?)?;
                Ok(Vec::new())
            }
            "response.output_item.added" => {
                let index = event_index(event)?;
                let item = required_object(event, "item", "Responses output item")?;
                if self.items.contains_key(&index) {
                    return Ok(Vec::new());
                }
                self.add(index, item, true)?;
                if item["type"] == "message" && self.codex_added_items() {
                    return self.seed_message_prefix(index, item);
                }
                Ok(if item["type"] == "function_call" {
                    vec![StreamEvent::ToolcallStart {
                        id: required_string(item, "call_id", "Responses call ID")?.into(),
                        name: required_string(
                            item,
                            "name",
                            "Responses function name",
                        )?
                        .into(),
                    }]
                } else {
                    Vec::new()
                })
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                self.reasoning_delta(event, kind)
            }
            "response.output_text.delta" | "response.refusal.delta" => {
                self.message_delta(event)
            }
            "response.function_call_arguments.delta" => self.argument_delta(event),
            "response.function_call_arguments.done" => self.argument_done(event),
            "response.output_item.done" => {
                let index = event_index(event)?;
                let item = required_object(event, "item", "Responses output item")?;
                self.finish_item(index, item, FinalContext::ItemEvent)
            }
            "response.completed" | "response.incomplete" => self.terminal(event, kind),
            "error" | "response.failed" | "response.cancelled" => {
                let detail = if kind == "error" {
                    event.get("error").unwrap_or(event)
                } else {
                    event
                        .get("response")
                        .and_then(|response| response.get("error"))
                        .unwrap_or(event)
                };
                Err(Error::Model(crate::errors::from_value(
                    detail,
                    "Responses provider reported failure",
                )))
            }
            "response.content_part.added"
            | "response.content_part.done"
            | "response.output_text.done"
            | "response.refusal.done" => {
                self.validate_message_marker(event,kind)?;
                Ok(Vec::new())
            }
            "response.reasoning_summary_part.added"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_summary_text.done"
            | "response.reasoning_text.done" => {
                self.validate_reasoning_marker(event, kind)?;
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    pub(crate) fn finish(self) -> Result<AssistantTurn, Error> {
        let Fold {
            origin,
            options,
            items,
            response_id,
            terminal,
            ..
        } = self;
        let mut response = terminal
            .ok_or_else(|| model("Responses stream ended before an explicit terminal marker"))?;
        let Value::Array(output) = response["output"].take() else {
            return Err(model("Responses terminal response has no output array"));
        };
        let final_context = if response["status"] == "incomplete" {
            FinalContext::IncompleteResponse
        } else {
            FinalContext::CompletedResponse
        };
        let normalized = normalize_output(
            &output,
            origin.as_ref(),
            options.xai_task_alias,
            final_context,
        )?;
        let NormalizedOutput {
            text,
            thinking,
            tool_calls,
        } = normalized;
        let raw_status = required_string(&response, "status", "Responses terminal status")?;
        let mut stop_reason = if raw_status == "incomplete" {
            "length"
        } else if tool_calls.is_empty() {
            "stop"
        } else {
            "toolUse"
        };
        if raw_status == "incomplete" {
            stop_reason = "length";
        }
        let usage = crate::usage::Usage::responses(&response["usage"])?;
        let provider_usage = crate::usage::provider_usage(&response["usage"]);
        let provider_content = if output.is_empty() || raw_status=="incomplete" {
            None
        } else if let Some(origin) = origin {
            Some(Arc::new(
                ProviderContent::responses(origin, output)
                    .map_err(|error| model(error.to_string()))?,
            ))
        } else {
            None
        };
        let text = admit_output_text(text)?;
        let thinking = admit_output_text(thinking)?;
        drop(items);
        Ok(AssistantTurn {
            cache_routing: None,
            provider_content,
            text,
            tool_calls: if raw_status == "incomplete" {
                Vec::new()
            } else {
                tool_calls
            },
            thinking,
            stop_reason: stop_reason.into(),
            usage,
            response_id,
            response_model: response["model"].as_str().map(str::to_owned),
            service_tier: crate::types::observed_service_tier(response.get("service_tier"))?,
            raw_stop_reason: Some(raw_status.into()),
            provider_usage,
        })
    }

    fn observe_response_identity(&mut self, response: &Value) -> Result<(), Error> {
        let id = required_string(response, "id", "Responses response ID")?;
        self.response_id = Some(id.into());
        Ok(())
    }

    fn add(&mut self, index: u64, item: &Value, added_event:bool) -> Result<(), Error> {
        let (next_bytes,next_nodes)=self.admission_after_new_item(item)?;
        validate_partial_item(item)?;
        let codex_added = added_event && self.codex_added_items();
        let state = ItemState::new(item.clone(), codex_added)?;
        self.items.insert(index, state);
        self.retained_bytes=next_bytes;
        self.retained_nodes=next_nodes;
        Ok(())
    }

    fn codex_added_items(&self) -> bool {
        self.origin.as_ref().map_or(self.options.compact_codex_terminal, |origin|
            origin.provider == "openai-codex" && origin.api == Api::OpenaiCodexResponses)
    }

    fn seed_message_prefix(&mut self, index: u64, item: &Value) -> Result<Vec<StreamEvent>, Error> {
        if item.get("content").is_none() { return Ok(Vec::new()); }
        let mut events = Vec::new();
        for (part, text) in message_parts(item)?.into_iter().enumerate() {
            self.account_delta(text.len())?;
            let state = self.items.get_mut(&index).expect("added item exists");
            let part = part as u64;
            if part > 0 { state.sealed_message_parts.insert(part - 1); }
            state.seen_message_parts.insert(part);
            let mut prefix = crate::budget::Text::growing();
            prefix.push_str(text)?;
            state.streamed_message_parts.insert(part, prefix);
            if !text.is_empty() { events.push(StreamEvent::TextDelta(text.into())); }
        }
        Ok(events)
    }

    fn admission_after_new_item(&self,item:&Value)->Result<(usize,usize),Error> {
        crate::validate_responses(&self.admission_origin,std::slice::from_ref(item))
            .map_err(|error|model(error.to_string()))?;
        let bytes=encoded_len(item)?;
        let nodes=json_nodes(item)?;
        let separator=usize::from(!self.items.is_empty());
        let next_bytes=self.retained_bytes.checked_add(separator).and_then(|value|value.checked_add(bytes))
            .filter(|value|*value<=MAX_BYTES)
            .ok_or_else(||model("Responses retained content limit exceeded"))?;
        let next_nodes=self.retained_nodes.checked_add(nodes)
            .filter(|value|*value<=crate::PROVIDER_CONTENT_MAX_JSON_NODES)
            .ok_or_else(||model("Responses retained node limit exceeded"))?;
        Ok((next_bytes,next_nodes))
    }

    fn admission_after_replacement(&self,index:u64,item:&Value)->Result<(usize,usize),Error> {
        crate::validate_responses(&self.admission_origin,std::slice::from_ref(item))
            .map_err(|error|model(error.to_string()))?;
        let previous=&self.items.get(&index)
            .ok_or_else(||model("Responses replacement item is missing"))?.raw;
        let previous_bytes=encoded_len(previous)?;
        let next_item_bytes=encoded_len(item)?;
        let previous_nodes=json_nodes(previous)?;
        let next_item_nodes=json_nodes(item)?;
        let next_bytes=self.retained_bytes.checked_sub(previous_bytes)
            .and_then(|value|value.checked_add(next_item_bytes))
            .filter(|value|*value<=MAX_BYTES)
            .ok_or_else(||model("Responses retained content limit exceeded"))?;
        let next_nodes=self.retained_nodes.checked_sub(previous_nodes)
            .and_then(|value|value.checked_add(next_item_nodes))
            .filter(|value|*value<=crate::PROVIDER_CONTENT_MAX_JSON_NODES)
            .ok_or_else(||model("Responses retained node limit exceeded"))?;
        Ok((next_bytes,next_nodes))
    }

    fn checked_item_mut(
        &mut self,
        event: &Value,
    ) -> Result<Option<(u64, &mut ItemState)>, Error> {
        let index = event_index(event)?;
        let state = self
            .items
            .get_mut(&index)
            .ok_or_else(|| model("Responses delta arrived before its output item"))?;
        if state.finished {
            return Ok(None);
        }
        Ok(Some((index, state)))
    }

    fn account_delta(&mut self, bytes: usize) -> Result<(), Error> {
        self.streamed_bytes = self
            .streamed_bytes
            .checked_add(bytes)
            .ok_or_else(|| model("Responses streamed content limit exceeded"))?;
        if self.streamed_bytes > MAX_BYTES {
            return Err(model("Responses streamed content limit exceeded"));
        }
        Ok(())
    }

    fn reasoning_delta(&mut self, event: &Value, kind: &str) -> Result<Vec<StreamEvent>, Error> {
        let section = if kind == "response.reasoning_summary_text.delta" {
            ReasoningSection::Summary
        } else {
            ReasoningSection::Content
        };
        let part_field = if section == ReasoningSection::Summary {
            "summary_index"
        } else {
            "content_index"
        };
        let part = bounded_part_index(event, part_field)?;
        let delta = required_string(event, "delta", "Responses reasoning delta")?;
        let Some((_, state)) = self.checked_item_mut(event)? else {
            return Ok(Vec::new());
        };
        if !state.seen_reasoning_parts.contains(&(section,part)) && part>0 {
            state.sealed_reasoning_parts.insert((section,part-1));
        }
        if state.sealed_reasoning_parts.contains(&(section,part)) {
            return Ok(Vec::new());
        }
        state.seen_reasoning_parts.insert((section,part));
        let first_delta_for_part = !state.streamed_reasoning_parts.contains_key(&(section, part));
        let separator = if first_delta_for_part && part>0 {
            "\n\n"
        } else {
            ""
        };
        let emitted = format!("{separator}{delta}");
        state
            .streamed_reasoning_parts
            .entry((section, part))
            .or_insert_with(crate::budget::Text::growing)
            .push_str(delta)?;
        self.account_delta(emitted.len())?;
        Ok(if emitted.is_empty() {
            Vec::new()
        } else {
            vec![StreamEvent::ThinkingDelta(emitted)]
        })
    }

    fn message_delta(&mut self, event: &Value) -> Result<Vec<StreamEvent>, Error> {
        let part = bounded_part_index(event, "content_index")?;
        let delta = required_string(event, "delta", "Responses text delta")?;
        self.account_delta(delta.len())?;
        let Some((_, state)) = self.checked_item_mut(event)? else {
            return Ok(Vec::new());
        };
        if !state.seen_message_parts.contains(&part) && part>0 {
            state.sealed_message_parts.insert(part-1);
        }
        if state.sealed_message_parts.contains(&part) {
            return Ok(Vec::new());
        }
        state.seen_message_parts.insert(part);
        state
            .streamed_message_parts
            .entry(part)
            .or_insert_with(crate::budget::Text::growing)
            .push_str(delta)?;
        Ok(if delta.is_empty() {
            Vec::new()
        } else {
            vec![StreamEvent::TextDelta(delta.into())]
        })
    }

    fn argument_delta(&mut self, event: &Value) -> Result<Vec<StreamEvent>, Error> {
        let delta = required_string(event, "delta", "Responses function arguments delta")?;
        self.account_delta(delta.len())?;
        let Some((_, state)) = self.checked_item_mut(event)? else {
            return Ok(Vec::new());
        };
        if state.argument_done {
            return Ok(Vec::new());
        }
        state.argument_deltas.push_str(delta)?;
        let id = required_string(&state.raw, "call_id", "Responses call ID")?;
        Ok(if delta.is_empty() {
            Vec::new()
        } else {
            vec![StreamEvent::ToolcallDelta {
                id: id.into(),
                delta: delta.into(),
            }]
        })
    }

    fn argument_done(&mut self, event: &Value) -> Result<Vec<StreamEvent>, Error> {
        let arguments = required_string(event, "arguments", "Responses function arguments")?;
        let Some((_, state)) = self.checked_item_mut(event)? else {
            return Ok(Vec::new());
        };
        if state.argument_done {
            return Ok(Vec::new());
        }
        state
            .argument_deltas
            .replace_with(|next| next.push_str(arguments))?;
        state.argument_done=true;
        Ok(Vec::new())
    }

    fn finish_item(
        &mut self,
        index: u64,
        item: &Value,
        context: FinalContext,
    ) -> Result<Vec<StreamEvent>, Error> {
        validate_final_item(item, context)?;
        let was_missing = !self.items.contains_key(&index);
        let replacement_admission=if was_missing {None}
            else {Some(self.admission_after_replacement(index,item)?)};
        if !self.items.contains_key(&index) {
            self.add(index, item, false)?;
        }
        let state = self.items.get_mut(&index).expect("added above");
        if state.finished {
            return Ok(Vec::new());
        }
        let mut events = Vec::new();
        if was_missing && item["type"] == "function_call" {
            events.push(StreamEvent::ToolcallStart {
                id: required_string(item, "call_id", "Responses call ID")?.into(),
                name: required_string(item, "name", "Responses function name")?.into(),
            });
        }
        match required_string(item, "type", "Responses output item type")? {
            "message" => {
                let parts=message_parts(item)?;
                for (index,final_text) in parts.into_iter().enumerate() {
                    let index=index as u64;
                    let streamed=state.streamed_message_parts.get(&index)
                        .map(crate::budget::Text::as_str).unwrap_or("");
                    if state.sealed_message_parts.contains(&index) && final_text!=streamed {
                        return Err(model("final Responses message changed a completed part"));
                    }
                    let tail=final_text.strip_prefix(streamed)
                        .ok_or_else(||model("final Responses message part does not extend streamed text"))?;
                    if !tail.is_empty() {
                        events.push(StreamEvent::TextDelta(admit_output_text(tail.into())?));
                    }
                }
            }
            "reasoning" => {
                let (section,parts)=selected_reasoning_parts(item)?;
                for (index,final_text) in parts.into_iter().enumerate() {
                    let index=index as u64;
                    let streamed_part=state.streamed_reasoning_parts.contains_key(&(section,index));
                    let streamed=state.streamed_reasoning_parts.get(&(section,index))
                        .map(crate::budget::Text::as_str).unwrap_or("");
                    if state.sealed_reasoning_parts.contains(&(section,index)) && final_text!=streamed {
                        return Err(model("final Responses reasoning changed a completed part"));
                    }
                    let tail=final_text.strip_prefix(streamed)
                        .ok_or_else(||model("final Responses reasoning part does not extend streamed text"))?;
                    if !tail.is_empty() {
                        let prefix=if index>0 && !streamed_part {"\n\n"} else {""};
                        events.push(StreamEvent::ThinkingDelta(admit_output_text(format!("{prefix}{tail}"))?));
                    }
                }
            }
            "function_call" => {
                let arguments = required_string(item, "arguments", "Responses function arguments")?;
                if state.argument_deltas.is_empty() {
                    state.argument_deltas.push_str(arguments)?;
                }
            }
            _ => {}
        }
        state.raw = item.clone();
        state.finished = true;
        if let Some((bytes,nodes))=replacement_admission {
            self.retained_bytes=bytes;
            self.retained_nodes=nodes;
        }
        Ok(events)
    }

    fn terminal(&mut self, event: &Value, kind: &str) -> Result<Vec<StreamEvent>, Error> {
        let response = required_object(event, "response", "Responses terminal response")?;
        self.observe_response_identity(response)?;
        if response.get("error").is_some_and(|error| !error.is_null()) {
            return Err(Error::Model(crate::errors::from_value(
                &response["error"],
                "Responses provider reported failure",
            )));
        }
        let raw_output = response["output"]
            .as_array()
            .ok_or_else(|| model("Responses terminal response has no output array"))?;
        crate::validate_responses(&self.admission_origin,raw_output)
            .map_err(|error|model(error.to_string()))?;
        let mut completed = response.clone();
        if kind == "response.completed"
            && self.options.compact_codex_terminal
            && raw_output.is_empty()
            && !self.items.is_empty()
            && self.items.values().all(|state| state.finished)
            && contiguous_indices(&self.items)
        {
            completed["output"] = Value::Array(
                self.items
                    .values()
                    .map(|state| state.raw.clone())
                    .collect(),
            );
            crate::validate_responses(&self.admission_origin,completed["output"].as_array().expect("reconstructed output"))
                .map_err(|error|model(error.to_string()))?;
        }
        let output = completed["output"]
            .as_array()
            .expect("array preserved or replaced above");
        let final_context = if kind == "response.incomplete" {
            FinalContext::IncompleteResponse
        } else {
            FinalContext::CompletedResponse
        };
        let mut events = Vec::new();
        for (index, item) in output.iter().enumerate() {
            let index = index as u64;
            if self.items.get(&index).is_some_and(|state| state.finished) {
                let state = self.items.get_mut(&index).expect("checked above");
                reconcile_terminal_item(&mut state.raw, item, final_context)?;
            } else {
                events.extend(self.finish_item(index, item, final_context)?);
            }
        }
        crate::usage::Usage::responses(&completed["usage"])?;
        let normalized = normalize_output(
            output,
            self.origin.as_ref(),
            self.options.xai_task_alias,
            final_context,
        )?;
        admit_output_text(normalized.text)?;
        admit_output_text(normalized.thinking)?;
        if kind=="response.completed" && !output.is_empty() {
            if let Some(origin) = self.origin.clone() {
                ProviderContent::responses(origin, output.clone())
                    .map_err(|error| model(error.to_string()))?;
            }
        }
        self.terminal = Some(completed);
        Ok(events)
    }

    fn validate_message_marker(&mut self, event: &Value, kind:&str) -> Result<(), Error> {
        let part = bounded_part_index(event, "content_index")?;
        let Some((_, state)) = self.checked_item_mut(event)? else {
            return Ok(());
        };
        if !state.seen_message_parts.contains(&part) && part>0 {
            state.sealed_message_parts.insert(part-1);
        }
        let marker=match kind {
            "response.content_part.added"=>PartMarker::Added,
            "response.content_part.done"=>PartMarker::ContentDone,
            "response.output_text.done"=>PartMarker::TextDone,
            "response.refusal.done"=>PartMarker::RefusalDone,
            _=>unreachable!("message marker dispatch"),
        };
        match marker {
            PartMarker::TextDone|PartMarker::RefusalDone=>{}
            PartMarker::ContentDone|PartMarker::Added=>{
                let value=required_object(event,"part","Responses content part marker")?;
                match required_string(value,"type","Responses content part type")? {
                    "output_text"|"refusal"=>{}
                    _=>return Ok(()),
                }
            }
            PartMarker::SummaryDone=>unreachable!("reasoning-only marker"),
        }
        if !state.message_markers.insert((part,marker)) {
            return Ok(());
        }
        if marker==PartMarker::Added && state.sealed_message_parts.contains(&part) {
            return Ok(());
        }
        state.seen_message_parts.insert(part);
        if marker!=PartMarker::Added {state.sealed_message_parts.insert(part);}
        Ok(())
    }

    fn validate_reasoning_marker(&mut self, event: &Value, kind: &str) -> Result<(), Error> {
        let section = if kind.contains("summary") {
            ReasoningSection::Summary
        } else {
            ReasoningSection::Content
        };
        let field = if section == ReasoningSection::Summary {
            "summary_index"
        } else {
            "content_index"
        };
        let part = bounded_part_index(event, field)?;
        let Some((_, state)) = self.checked_item_mut(event)? else {
            return Ok(());
        };
        if !state.seen_reasoning_parts.contains(&(section,part)) && part>0 {
            state.sealed_reasoning_parts.insert((section,part-1));
        }
        let marker=if kind.ends_with("part.added") {PartMarker::Added}
            else if kind.ends_with("part.done") {PartMarker::ContentDone}
            else {PartMarker::SummaryDone};
        if !state.reasoning_markers.insert((section,part,marker)) {
            return Ok(());
        }
        if marker==PartMarker::Added && state.sealed_reasoning_parts.contains(&(section,part)) {
            return Ok(());
        }
        state.seen_reasoning_parts.insert((section,part));
        if marker!=PartMarker::Added {state.sealed_reasoning_parts.insert((section,part));}
        Ok(())
    }
}

fn admit_output_text(value: String) -> Result<String, Error> {
    if value.is_empty() {
        return Ok(value);
    }
    let mut admitted = crate::budget::Text::new();
    admitted.push_str(&value)?;
    admitted.into_string()
}

#[derive(Debug)]
struct NormalizedOutput {
    text: String,
    thinking: String,
    tool_calls: Vec<ToolCall>,
}

fn normalize_output(
    output: &[Value],
    origin: Option<&ProviderOrigin>,
    xai_task_alias: bool,
    context: FinalContext,
) -> Result<NormalizedOutput, Error> {
    let mut text = String::new();
    let mut thinking_blocks = Vec::new();
    let mut tool_calls = Vec::new();
    for item in output {
        validate_final_item(item, context)?;
        match required_string(item, "type", "Responses output item type")? {
            "message" => text.push_str(&message_text(item)?),
            "reasoning" => {
                let value = reasoning_text(item)?;
                if !value.is_empty() {
                    thinking_blocks.push(value);
                }
            }
            "function_call" => {
                if context == FinalContext::IncompleteResponse {
                    continue;
                }
                let call_id = required_string(item, "call_id", "Responses call ID")?;
                let name = required_string(item, "name", "Responses function name")?;
                let name = canonical_tool_name(origin, name, xai_task_alias);
                tool_calls.push(ToolCall {
                    id: call_id.into(),
                    name,
                    arguments: required_string(
                        item,
                        "arguments",
                        "Responses function arguments",
                    )?
                    .into(),
                });
            }
            _ => {}
        }
    }
    Ok(NormalizedOutput {
        text,
        thinking: thinking_blocks.concat(),
        tool_calls,
    })
}

pub(crate) fn is_incomplete_output(output:&[Value])->bool {
    output.iter().any(|item|item["status"]=="incomplete")
}

fn canonical_tool_name(
    origin: Option<&ProviderOrigin>,
    name: &str,
    xai_task_alias: bool,
) -> String {
    if origin.is_some_and(|origin| origin.provider == "xai") {
        match (xai_task_alias, name) {
            (true, "OXTask") => "Task".into(),
            _ => name.into(),
        }
    } else {
        name.into()
    }
}

fn validate_partial_item(item: &Value) -> Result<(), Error> {
    let kind = required_string(item, "type", "Responses output item type")?;
    required_string(item, "id", "Responses output item ID")?;
    match kind {
        "message" => {
            if let Some(content) = item.get("content") {
                validate_message_content(content)?;
            }
        }
        "reasoning" => validate_reasoning_item(item)?,
        "function_call" => {
            required_string(item, "call_id", "Responses call ID")?;
            required_string(item, "name", "Responses function name")?;
            if let Some(arguments) = item.get("arguments") {
                if !arguments.is_string() {
                    return Err(model("invalid Responses function arguments"));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_final_item(item: &Value, context: FinalContext) -> Result<(), Error> {
    validate_partial_item(item)?;
    match required_string(item, "type", "Responses output item type")? {
        "message" => {
            validate_message_content(
                item.get("content")
                    .ok_or_else(|| model("Responses message content missing"))?,
            )?;
        }
        "reasoning" => validate_reasoning_item(item)?,
        "function_call" => {
            let arguments = required_string(item, "arguments", "Responses function arguments")?;
            let incomplete = item["status"] == "incomplete"
                && context != FinalContext::CompletedResponse;
            if !incomplete
                && !serde_json::from_str::<Value>(arguments).is_ok_and(|value| value.is_object())
            {
                return Err(model("Responses function arguments must be a JSON object"));
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_message_content(content: &Value) -> Result<(), Error> {
    let parts = content
        .as_array()
        .ok_or_else(|| model("invalid Responses message content"))?;
    for part in parts {
        match required_string(part, "type", "Responses message content type")? {
            "output_text" => {
                required_string(part, "text", "Responses output text")?;
            }
            "refusal" => {
                required_string(part, "refusal", "Responses refusal text")?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_reasoning_item(item: &Value) -> Result<(), Error> {
    for field in ["summary", "content"] {
        if let Some(value) = item.get(field) {
            if value.is_null() {
                continue;
            }
            let parts = value
                .as_array()
                .ok_or_else(|| model("invalid Responses reasoning content"))?;
            for part in parts {
                required_string(part, "text", "Responses reasoning text")?;
            }
        }
    }
    Ok(())
}

fn reconcile_terminal_item(
    previous: &mut Value,
    terminal: &Value,
    context: FinalContext,
) -> Result<(), Error> {
    validate_final_item(terminal, context)?;
    if previous == terminal {
        return Ok(());
    }
    if previous["type"] == "reasoning" {
        let mut permitted = previous.clone();
        let old = permitted.get("encrypted_content");
        let new = terminal.get("encrypted_content");
        if old.is_none_or(Value::is_null)
            && new
                .and_then(Value::as_str)
                .is_some_and(|value| !value.trim().is_empty())
        {
            permitted["encrypted_content"] = terminal["encrypted_content"].clone();
            if permitted == *terminal {
                *previous = terminal.clone();
                return Ok(());
            }
        }
    }
    Ok(())
}

pub(crate) fn message_text(item: &Value) -> Result<String, Error> {
    Ok(message_parts(item)?.into_iter().collect())
}

fn message_parts(item:&Value)->Result<Vec<&str>,Error> {
    let content = item["content"]
        .as_array()
        .ok_or_else(|| model("Responses message content missing"))?;
    let mut parts=Vec::with_capacity(content.len());
    for part in content {
        match required_string(part, "type", "Responses message content type")? {
            "output_text" => parts.push(required_string(part, "text", "Responses output text")?),
            "refusal" => parts.push(required_string(part, "refusal", "Responses refusal text")?),
            _ => parts.push(""),
        }
    }
    Ok(parts)
}

pub(crate) fn reasoning_text(item: &Value) -> Result<String, Error> {
    let (_,parts)=selected_reasoning_parts(item)?;
    Ok(parts.join("\n\n"))
}

fn selected_reasoning_parts(item:&Value)->Result<(ReasoningSection,Vec<&str>),Error> {
    for field in ["summary", "content"] {
        let Some(parts) = item.get(field).filter(|value| !value.is_null()) else {
            continue;
        };
        let parts = parts
            .as_array()
            .ok_or_else(|| model("invalid Responses reasoning content"))?;
        let mut values = Vec::new();
        for part in parts {
            values.push(required_string(part, "text", "Responses reasoning text")?);
        }
        let joined = values.join("\n\n");
        if !joined.is_empty() {
            return Ok((if field=="summary" {ReasoningSection::Summary} else {ReasoningSection::Content},values));
        }
    }
    Ok((ReasoningSection::Summary,Vec::new()))
}

fn contiguous_indices(items: &BTreeMap<u64, ItemState>) -> bool {
    items
        .keys()
        .copied()
        .eq((0..items.len()).map(|index| index as u64))
}

fn event_index(event: &Value) -> Result<u64, Error> {
    event["output_index"]
        .as_u64()
        .ok_or_else(|| model("invalid Responses output index"))
}

fn bounded_part_index(event: &Value, field: &str) -> Result<u64, Error> {
    event[field]
        .as_u64()
        .ok_or_else(|| model(format!("invalid Responses {field}")))
}

fn required_object<'a>(
    value: &'a Value,
    field: &str,
    label: &str,
) -> Result<&'a Value, Error> {
    value
        .get(field)
        .filter(|value| value.is_object())
        .ok_or_else(|| model(format!("{label} missing or invalid")))
}

fn required_string<'a>(value: &'a Value, field: &str, label: &str) -> Result<&'a str, Error> {
    value[field]
        .as_str()
        .ok_or_else(|| model(format!("{label} missing or invalid")))
}

fn model(message: impl Into<String>) -> Error {
    Error::Model(message.into().into())
}

fn encoded_len(value:&impl serde::Serialize)->Result<usize,Error> {
    struct Counter(usize);
    impl Write for Counter {
        fn write(&mut self,bytes:&[u8])->io::Result<usize> {
            self.0=self.0.checked_add(bytes.len())
                .ok_or_else(||io::Error::other("encoded length overflow"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self)->io::Result<()> {Ok(())}
    }
    let mut counter=Counter(0);
    serde_json::to_writer(&mut counter,value)
        .map_err(|_|model("Responses retained content serialization failed"))?;
    Ok(counter.0)
}

fn json_nodes(value:&Value)->Result<usize,Error> {
    let mut nodes=0usize;
    let mut stack=vec![value];
    while let Some(value)=stack.pop() {
        nodes=nodes.checked_add(1)
            .filter(|count|*count<=crate::PROVIDER_CONTENT_MAX_JSON_NODES)
            .ok_or_else(||model("Responses retained node limit exceeded"))?;
        match value {
            Value::Array(values)=>stack.extend(values),
            Value::Object(fields)=>stack.extend(fields.values()),
            _=>{}
        }
    }
    Ok(nodes)
}

