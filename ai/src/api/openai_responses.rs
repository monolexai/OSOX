use crate::error::Error;
use crate::types::{
    Api, AssistantTurn, ChatMsg, InputContentBlock, LlmMsg, ProviderContent, ProviderOrigin,
    StreamEvent, ToolCall, ToolSpec,
};
use serde_json::{json, Value};
use crate::budget::BudgetRequest;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[path = "responses_fold.rs"]
mod responses_fold;
pub(crate) use responses_fold::{Fold, FoldOptions};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResponsesRequestOptions {
    pub max_output_tokens: Option<u64>,
}

pub(super) fn agent() -> Result<ureq::Agent, Error> {
    let tls = ureq::native_tls::TlsConnector::new().map_err(|e| Error::Io(e.to_string()))?;
    Ok(crate::request_settings::agent_builder()
        .tls_connector(Arc::new(tls))
        .redirects(0)
        .build())
}

fn require_content_type(
    response:ureq::Response,
    expected:&str,
)->Result<ureq::Response,Error> {
    let valid=response.header("content-type")
        .and_then(|value|value.split(';').next())
        .is_some_and(|value|value.trim().eq_ignore_ascii_case(expected));
    if !valid {
        return Err(Error::Model(format!("provider response is not {expected}").into()));
    }
    Ok(response)
}

pub(super) fn require_json_response(response:ureq::Response)->Result<ureq::Response,Error> {
    require_content_type(response,"application/json")
}

pub(super) fn require_sse_response(response:ureq::Response)->Result<ureq::Response,Error> {
    require_content_type(response,"text/event-stream")
}

pub fn responses_url(base: &str) -> String {
    format!("{}/responses", base.trim_end_matches('/'))
}

pub fn extract_output_text(v: &Value) -> Result<String, Error> {
    let mut text=String::new();
    visit_output_text(v,|part|{text.push_str(part);Ok(())})?;
    if text.is_empty() {return Err(Error::Model(crate::errors::from_value(v,"empty responses output")));}
    Ok(text)
}
fn visit_output_text(v:&Value,mut append:impl FnMut(&str)->Result<(),Error>)->Result<(),Error> {
    if let Some(s) = v["output_text"].as_str().filter(|s| !s.is_empty()) {
        return append(s);
    }
    if let Some(out) = v["output"].as_array() {
        for item in out {
            if let Some(content) = item["content"].as_array() {
                for part in content {
                    let t = part["text"]
                        .as_str()
                        .or_else(|| part["output_text"].as_str())
                        .or_else(|| part["refusal"].as_str())
                        .unwrap_or("");
                    if !t.is_empty() {
                        append(t)?;
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn complete(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    let input: Vec<Value> = messages
        .iter()
        .map(|m| {
            json!({
                "role": m.role,
                "content": m.text
            })
        })
        .collect();
    let resp = agent()?.post(&responses_url(base))
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("Content-Type", "application/json")
        .send_budgeted_json(json!({"model": model, "input": input, "stream": false}))?;
    let v: Value = crate::budget::read_json(require_json_response(resp)?)?;
    if response_status(&v)?=="length" {
        return Err(Error::Limited("Responses output token limit reached".into()));
    }
    extract_output_text(&v)
}

fn wire_input_blocks(blocks:Vec<InputContentBlock>)->Vec<Value> {
    blocks.into_iter()
        .map(|block| match block {
            InputContentBlock::Text(text) => json!({"type":"input_text","text":text}),
            InputContentBlock::Image(image) => json!({
                "type":"input_image",
                "detail":"auto",
                "image_url":format!("data:{};base64,{}", image.mime_type, image.data)
            }),
        })
        .collect()
}

fn tool_result_projection(message: &LlmMsg) -> (Value,Option<Value>) {
    if message.ordered_content.is_none() && message.images.is_empty() && !message.text.is_empty() {
        return (Value::String(message.text.as_str().to_owned()),None);
    }
    let blocks = message.input_content_blocks();
    let mut text=String::new();
    for block in &blocks {
        if let InputContentBlock::Text(part)=block {text.push_str(part.as_str());}
    }
    let output=if text.is_empty() {
        Value::String(
            if message.tool_result_is_error {
                "(tool failed without output)"
            } else {
                "(no tool output)"
            }
            .into()
        )
    } else {
        Value::String(text)
    };
    let has_images=blocks.iter().any(|block|matches!(block,InputContentBlock::Image(_)));
    let projection=if !has_images {None} else {
        let call_id=message.tool_call_id.as_deref().unwrap_or("unknown");
        let mut content=vec![json!({
            "type":"input_text",
            "text":format!("Images returned by tool result {call_id}:")
        })];
        for block in blocks {
            if let InputContentBlock::Image(image)=block {
                content.push(json!({
                    "type":"input_image",
                    "detail":"auto",
                    "image_url":format!("data:{};base64,{}",image.mime_type,image.data)
                }));
            }
        }
        Some(json!({"role":"user","content":content}))
    };
    (output,projection)
}

fn responses_call_id(id: &str) -> &str {
    id.split_once('|').map_or(id, |(call, _)| call)
}

fn normalized_assistant(message: &LlmMsg) -> Vec<Value> {
    let mut items = Vec::new();
    for call in &message.tool_calls {
        let id = responses_call_id(call.id.as_str());
        let name = call.name.as_str();
        items.push(json!({
            "type":"function_call",
            "call_id":id,
            "name":name,
            "arguments":call.arguments
        }));
    }
    if !message.text.is_empty() {
        items.push(json!({
            "type":"message",
            "role":"assistant",
            "status":"completed",
            "content":[{"type":"output_text","text":message.text,"annotations":[]}]
        }));
    }
    items
}

fn replay_same_origin(
    destination: &ProviderOrigin,
    items: &[Value],
) -> Result<Vec<Value>, Error> {
    let mut replay = Vec::with_capacity(items.len());
    let incomplete_turn=responses_fold::is_incomplete_output(items);
    for item in items {
        if incomplete_turn {
            let visible=match item["type"].as_str() {
                Some("reasoning")=>responses_fold::reasoning_text(item)?,
                Some("message")=>responses_fold::message_text(item)?,
                _=>continue,
            };
            if !visible.trim().is_empty() {
                replay.push(json!({"type":"message","role":"assistant","status":"completed",
                    "content":[{"type":"output_text","text":visible,"annotations":[]}]}));
            }
            continue;
        }
        replay.push(item.clone());
    }
    if destination.provider == "xai" {
        for item in &mut replay {
            if item["type"] == "function_call" && item["name"] == "OXTask" {
                item["name"] = json!("Task");
            }
        }
    }
    Ok(replay)
}

fn foreign_reasoning(message:&LlmMsg) -> Vec<Value> {
    if message.thinking.trim().is_empty() {
        return Vec::new();
    }
    vec![json!({
        "type":"message",
        "role":"assistant",
        "status":"completed",
        "content":[{"type":"output_text","text":message.thinking,"annotations":[]}]
    })]
}

pub(crate) fn responses_input(
    origin: &ProviderOrigin,
    messages: &[LlmMsg],
    updates: &[(usize, &str)],
) -> Result<(Option<String>, Vec<Value>), Error> {
    let codex = origin.api == Api::OpenaiCodexResponses;
    let mut has_developer = false;
    let mut sys: Vec<String> = Vec::new();
    let mut input = Vec::with_capacity(messages.len());
    let mut message_index=0;
    let mut changes = updates.iter().peekable();
    while message_index<messages.len() {
        if let Some((_, effort)) = changes.next_if(|(index, _)| *index == message_index) {
            input.push(json!({"type":"configuration_update","reasoning":{"effort":effort}}));
        }
        let message=&messages[message_index];
        match message.role.as_str() {
            role @ ("system" | "developer") if role == "system" || codex => {
                let blocks = message.input_content_blocks();
                let mut system_text=String::new();
                for block in blocks {
                    match block {
                        InputContentBlock::Text(text) => system_text.push_str(text.as_str()),
                        InputContentBlock::Image(_) => {}
                    }
                }
                if codex && role == "system" {
                    if !system_text.is_empty() {sys.push(system_text);}
                } else if role == "system" || !system_text.is_empty() {
                    has_developer |= role == "developer";
                    input.push(json!({"role":role,"content":[{"type":"input_text","text":system_text}]}));
                }
            }
            "user" => {
                let blocks=message.input_content_blocks();
                let mut item=json!({"role":"user","content":null});
                item["content"]=Value::Array(wire_input_blocks(blocks));
                input.push(item);
            }
            "tool"|"toolResult" => {
                let mut image_projections=Vec::new();
                while message_index<messages.len()
                    && matches!(messages[message_index].role.as_str(),"tool"|"toolResult") {
                    let result=&messages[message_index];
                    let original_id=result.tool_call_id.as_deref().unwrap_or_default();
                    let id=responses_call_id(original_id);
                    let (output,projection)=tool_result_projection(result);
                    let mut item=json!({"type":"function_call_output","call_id":id,"output":null});
                    item["output"]=output;
                    input.push(item);
                    if let Some(projection)=projection {image_projections.push(projection);}
                    message_index+=1;
                }
                input.extend(image_projections);
                continue;
            }
            "assistant" => {
                if let Some(content) = &message.provider_content {
                    if let Some((source, items)) = content.as_responses() {
                        if source.matches_exact(&origin.provider, &origin.model, origin.api) {
                            input.extend(replay_same_origin(origin, items)?);
                            message_index+=1;
                            continue;
                        }
                    }
                }
                input.extend(foreign_reasoning(message));
                input.extend(normalized_assistant(message));
            }
            _ => {}
        }
        message_index+=1;
    }
    if let Some((_, effort)) = changes.next() {
        input.push(json!({"type":"configuration_update","reasoning":{"effort":effort}}));
    }
    let instructions = if sys.is_empty() {
        (codex && !has_developer).then(|| "You are a helpful assistant.".to_owned())
    } else {
        Some(sys.join("\n\n"))
    };
    Ok((instructions, input))
}

fn responses_tools(tools: &[ToolSpec], api: Api) -> Value {
    Value::Array(tools.iter().map(|t| {
        let mut tool = json!({
            "type": "function",
            "name": t.name,
            "description": t.description,
            "parameters": t.parameters
        });
        if api == Api::OpenaiCodexResponses {
            let required = t.parameters["required"].as_array();
            if t.parameters["properties"].as_object().is_some_and(|properties|
                properties.keys().any(|key| !required.is_some_and(|items| items.iter().any(|item| item.as_str() == Some(key.as_str()))))
            ) {
                tool["strict"] = json!(false);
            }
        }
        tool
    }).collect())
}

pub(crate) fn turn_body_for_origin(
    origin: &ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    stream: bool,
) -> Result<Value, Error> {
    turn_body_for_origin_with_options(origin, messages, tools, thinking, stream,
        ResponsesRequestOptions::default(), &[])
}

pub(crate) fn turn_body_for_origin_with_options(
    origin: &ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    stream: bool,
    options: ResponsesRequestOptions,
    updates: &[(usize, &str)],
) -> Result<Value, Error> {
    let (instructions, input) = responses_input(origin, messages, updates)?;
    let mut body = json!({
        "model":origin.model,
        "input":[],
        "stream":stream,
        "store":false,
        "include":["reasoning.encrypted_content"]
    });
    body["input"] = Value::Array(input);
    if let Some(instructions) = instructions {
        body["instructions"] = Value::String(instructions);
    }
    if !tools.is_empty() {
        body["tools"] = responses_tools(tools, origin.api);
        if stream && origin.provider == "xai" {
            body["stream_tool_calls"] = json!(true);
        }
    }
    if origin.api == Api::OpenaiCodexResponses {
        crate::thinking::apply_codex(&mut body, thinking);
        body["text"] = json!({"verbosity":"low"});
    } else {
        crate::thinking::apply_responses(&mut body, thinking);
    }
    if let Some(limit) = options.max_output_tokens {
        body["max_output_tokens"] = json!(limit);
    }
    Ok(body)
}

fn extract_function_calls(v: &Value) -> Result<Vec<crate::types::ToolCall>, Error> {
    let mut out = Vec::new();
    let Some(items) = v["output"].as_array() else {
        if v.get("output").is_some() { return Err(Error::Model("invalid Responses output array".into())); }
        return Ok(out);
    };
    let mut seen = std::collections::BTreeSet::new();
    for item in items {
        if item["type"].as_str() != Some("function_call") {
            continue;
        }
        let id = item["call_id"].as_str().filter(|s| !s.is_empty());
        let name = item["name"].as_str().filter(|s| !s.is_empty());
        let arguments = item["arguments"].as_str().unwrap_or("");
        if id.is_none() || name.is_none() || !seen.insert(id.unwrap())
            || item["status"].as_str().is_some_and(|s|s!="completed")
            || !serde_json::from_str::<Value>(arguments).is_ok_and(|v|v.is_object()) {
            return Err(Error::Model("invalid or unfinished Responses function call".into()));
        }
        out.push(ToolCall { id:id.unwrap().into(), name:name.unwrap().into(), arguments:arguments.into() });
    }
    Ok(out)
}

pub(super) fn response_status(response: &Value) -> Result<&'static str, Error> {
    if response.get("error").is_some_and(|e| !e.is_null()) {
        return Err(Error::Model("Responses returned an error outcome".into()));
    }
    match response["status"].as_str() {
        Some("completed") => Ok("stop"),
        Some("incomplete") if response["incomplete_details"]["reason"]=="max_output_tokens" => Ok("length"),
        Some("incomplete") => Err(Error::Model("Responses returned a non-token incomplete outcome".into())),
        _ => Err(Error::Model("Responses did not return a completed or explicit limited outcome".into())),
    }
}

pub fn complete_turn(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    complete_turn_for(inferred_provider(base), base, bearer, model, messages, tools, thinking)
}

pub(crate) fn complete_turn_for(
    provider: &str,
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let origin = ProviderOrigin::new(provider, model, Api::OpenaiResponses);
    let request=agent()?.post(&responses_url(base)).set("Authorization", &format!("Bearer {bearer}"));
    complete_turn_request_for(request, origin, messages, tools, thinking)
}
pub(super) fn complete_turn_request(request:ureq::Request,model:&str,messages:&[LlmMsg],tools:&[ToolSpec],thinking:Option<&str>)->Result<AssistantTurn,Error> {
    let provider = inferred_provider(request.url());
    let origin = ProviderOrigin::new(provider, model, Api::OpenaiResponses);
    complete_turn_request_for(request, origin, messages, tools, thinking)
}

pub(super) fn complete_turn_request_for(
    request: ureq::Request,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let mut body = turn_body_for_origin(&origin, messages, tools, thinking, false)?;
    let names=super::response_tool_names::Names::encode(request.url(),&mut body)?;
    let resp = request
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    let v: Value = crate::budget::read_json(require_json_response(resp)?)?;
    let mut fold = Fold::new(Some(origin), FoldOptions {
        xai_task_alias:names.active(),
        ..FoldOptions::default()
    });
    let event_type = match v["status"].as_str() {
        Some("completed") => "response.completed",
        Some("incomplete") => "response.incomplete",
        _ => "response.failed",
    };
    fold.push(&json!({"type":event_type,"response":v}))?;
    let turn = fold.finish()?;
    let _ = names;
    Ok(turn)
}

pub fn stream(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let request=agent()?.post(&responses_url(base)).set("Authorization", &format!("Bearer {bearer}"));
    stream_request(request,model,messages,on)
}
pub(super) fn stream_request(request:ureq::Request,model:&str,messages:&[ChatMsg],mut on:impl FnMut(&StreamEvent))->Result<(),Error> {
    let origin=ProviderOrigin::new(inferred_provider(request.url()),model,Api::OpenaiResponses);
    let input: Vec<Value> = messages
        .iter()
        .map(|m| json!({"role": m.role, "content": m.text}))
        .collect();
    let mut body = json!({"model": model, "input": input, "stream": true});
    crate::thinking::apply_responses(&mut body, None);
    let resp = request
        .set("Content-Type", "application/json")
        .set("Accept","text/event-stream")
        .send_budgeted_json(body)?;
    let resp=require_sse_response(resp)?;
    fold_response_lines_for(
        crate::budget::provider_lines(resp.into_reader()),
        Some(origin),
        FoldOptions::default(),
        ||false,
        |event|on(event),
    ).map(|_|())
}

pub fn fold_responses_sse(
    lines: impl IntoIterator<Item = Result<String, Error>>,
    abort: impl Fn() -> bool,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {fold_response_lines(lines,abort,on)}

pub(crate) fn fold_response_lines<L:AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    abort: impl Fn() -> bool,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    fold_response_lines_for(
        lines,
        None,
        FoldOptions::default(),
        abort,
        on,
    )
}

pub(crate) fn fold_response_lines_for<L: AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    origin: Option<ProviderOrigin>,
    options: FoldOptions,
    abort: impl Fn() -> bool,
    mut on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    if abort() {
        return Err(Error::Deny("aborted".into()));
    }
    on(&StreamEvent::Start);
    if abort() {
        return Err(Error::Deny("aborted".into()));
    }
    let mut fold = Fold::new(origin, options);
    let mut terminal_seen = false;
    let mut done_sentinel_seen = false;
    let mut decoder = crate::sse::Decoder::new();
    for line in lines {
        if abort() {
            return Err(Error::Deny("aborted".into()));
        }
        let line = line?;
        let mut process = |data: &str| -> Result<(), Error> {
            if terminal_seen {
                return Ok(());
            }
            if done_sentinel_seen {
                return Err(Error::Model(
                    "Responses event arrived after [DONE] before a terminal response".into(),
                ));
            }
            if data == "[DONE]" {
                done_sentinel_seen = true;
                return Ok(());
            }
            let event = serde_json::from_str::<Value>(data)
                .map_err(|_| Error::Model("malformed Responses SSE data".into()))?;
            let is_terminal = matches!(
                event["type"].as_str(),
                Some("response.completed" | "response.incomplete")
            );
            for emitted in fold.push(&event)? {
                if abort() {
                    return Err(Error::Deny("aborted".into()));
                }
                on(&emitted);
                if abort() {
                    return Err(Error::Deny("aborted".into()));
                }
            }
            terminal_seen |= is_terminal;
            Ok(())
        };
        decoder.push(line.as_ref().as_bytes(), &mut process)?;
        decoder.push(b"\n", &mut process)?;
        if terminal_seen || done_sentinel_seen {
            break;
        }
    }
    decoder.finish()?;
    if abort() {
        return Err(Error::Deny("aborted".into()));
    }
    if !terminal_seen {
        return Err(Error::Model("Responses SSE ended before an explicit terminal marker".into()));
    }
    let turn = fold.finish()?;
    if abort() {
        return Err(Error::Deny("aborted".into()));
    }
    on(&StreamEvent::Done {
        reason: turn.stop_reason.clone(),
        text: turn.text.clone(),
        thinking: turn.thinking.clone(),
        usage: turn.usage,
    });
    Ok(turn)
}

pub fn stream_turn(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    stream_turn_for(
        inferred_provider(base),
        base,
        bearer,
        model,
        messages,
        tools,
        thinking,
        abort,
        on,
    )
}

pub(crate) fn stream_turn_for(
    provider: &str,
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    let origin = ProviderOrigin::new(provider, model, Api::OpenaiResponses);
    let request=agent()?.post(&responses_url(base)).set("Authorization", &format!("Bearer {bearer}"));
    stream_turn_request_for(request, origin, messages, tools, thinking, abort, on)
}
pub(super) fn stream_turn_request(request:ureq::Request,model:&str,messages:&[LlmMsg],tools:&[ToolSpec],thinking:Option<&str>,abort:Option<&AtomicBool>,mut on:impl FnMut(&StreamEvent))->Result<AssistantTurn,Error> {
    let origin = ProviderOrigin::new(inferred_provider(request.url()), model, Api::OpenaiResponses);
    stream_turn_request_for(request, origin, messages, tools, thinking, abort, on)
}

pub(super) fn stream_turn_request_for(
    request: ureq::Request,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    mut on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    let mut body = turn_body_for_origin(&origin, messages, tools, thinking, true)?;
    let names=super::response_tool_names::Names::encode(request.url(),&mut body)?;
    crate::check_abort(abort)?;
    let resp = request
        .set("Content-Type", "application/json")
        .set("Accept","text/event-stream")
        .send_budgeted_json(body)?;
    let resp=require_sse_response(resp)?;
    let abort_flag = abort;
    let mut mapping_error=None;
    let turn=fold_response_lines_for(
        crate::budget::provider_lines(resp.into_reader()),
        Some(origin),
        FoldOptions {
            xai_task_alias:names.active(),
            ..FoldOptions::default()
        },
        || {
            abort_flag
                .map(|f| f.load(Ordering::SeqCst))
                .unwrap_or(false)
        },
        |event| {
            if mapping_error.is_none() {match names.event(&event) {Ok(event)=>on(event.as_ref()),Err(error)=>mapping_error=Some(error)}}
        },
    )?;
    if let Some(error)=mapping_error {return Err(error);}
    Ok(turn)
}

fn inferred_provider(base_or_url: &str) -> &str {
    if base_or_url.starts_with("https://api.x.ai/") {
        "xai"
    } else if base_or_url.starts_with("https://chatgpt.com/") {
        "openai-codex"
    } else if base_or_url.starts_with("https://api.openai.com/") {
        "openai"
    } else {
        "openai-compatible"
    }
}

