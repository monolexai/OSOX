use crate::error::Error;
use crate::types::{Api, AssistantTurn, ChatMsg, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use serde_json::{json, Value};
use crate::budget::BudgetRequest;
use std::sync::atomic::{AtomicBool, Ordering};

fn require_codex_sse_response(response:ureq::Response)->Result<ureq::Response,Error> {
    if accepts_sse_content_type(response.header("content-type")) { Ok(response) }
    else { Err(Error::Model("provider response is not text/event-stream".into())) }
}

pub(crate) fn accepts_sse_content_type(content_type: Option<&str>) -> bool {
    content_type.is_none_or(|value| value.trim().is_empty()
        || value.split(';').next().is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream")))
}

pub(crate) const RESPONSE_BETA: &str = "responses=experimental";

pub(crate) fn fold_options() -> super::openai_responses::FoldOptions {
    super::openai_responses::FoldOptions { compact_codex_terminal:true, xai_task_alias:false }
}

pub fn responses_url(base: &str) -> String {
    let n = base.trim_end_matches('/');
    if n.ends_with("/codex/responses") {
        n.to_string()
    } else if n.ends_with("/codex") {
        format!("{n}/responses")
    } else {
        format!("{n}/codex/responses")
    }
}

pub fn base_instruction_role(provider: &str, model: &str) -> &'static str {
    if provider != "openai-codex" {
        return "system";
    }
    let version = model
        .strip_prefix("gpt-")
        .and_then(|model| model.split('-').next())
        .unwrap_or_default();
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    if major
        .parse::<u32>()
        .ok()
        .zip(minor.parse::<u32>().ok())
        .is_some_and(|version| version >= (6, 2))
    {
        "developer"
    } else {
        "system"
    }
}

pub fn complete(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    let mut final_output = None;
    stream(base, bearer, model, messages, |ev| {
        if let StreamEvent::Done {reason,text,..} = ev {
            final_output = Some((reason.clone(),text.clone()));
        }
    })?;
    match final_output {
        Some((reason,_)) if reason=="length" => Err(Error::Limited("Codex output token limit reached".into())),
        Some((reason,text)) if reason=="stop" && !text.is_empty() => Ok(text),
        _ => Err(Error::Model("Codex did not return a complete text response".into())),
    }
}

pub fn stream(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    mut on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let body = request_body(model, messages, None);
    let resp = request(base,bearer)?.send_budgeted_json(body)?;
    let resp=require_codex_sse_response(resp)?;
    fold_codex(crate::budget::provider_lines(resp.into_reader()), &mut on).map(|_| ())
}

fn fold_codex<L:AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    super::openai_responses::fold_response_lines_for(
        lines,
        None,
        fold_options(),
        || false,
        on,
    )
}

fn request_body(model: &str, messages: &[ChatMsg], thinking: Option<&str>) -> Value {
    let mut system_messages = Vec::new();
    let mut input = Vec::new();
    for m in messages {
        if m.role == "system" {
            system_messages.push(m.text.as_str());
            continue;
        }
        input.push(json!({
            "type": "message",
            "role": if m.role == "assistant" { "assistant" } else { "user" },
            "content": [{
                "type": if m.role == "assistant" { "output_text" } else { "input_text" },
                "text": m.text
            }]
        }));
    }
    let mut body = json!({
        "model": model,
        "store": false,
        "stream": true,
        "instructions": if system_messages.is_empty() {"You are a helpful assistant.".to_string()} else {system_messages.join("\n\n")},
        "input": [],
        "text": { "verbosity": "low" },
        "include": ["reasoning.encrypted_content"]
    });
    body["input"] = Value::Array(input);
    crate::thinking::apply_codex(&mut body, thinking);
    body
}

pub fn complete_turn(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    stream_turn(base,bearer,model,messages,tools,thinking,None,|_|{})
}

pub(crate) fn complete_turn_with_auth(
    auth: &monolex_auth::RequestAuth,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    stream_turn_with_auth(auth,model,messages,tools,thinking,None,|_|{})
}

fn request(base:&str,bearer:&str)->Result<ureq::Request,Error> {
    if bearer.trim().is_empty() {
        return Err(Error::Custody(
            "not logged in (openai-codex); run login openai-codex".into(),
        ));
    }
    let url = responses_url(if base.is_empty() {
        "https://chatgpt.com/backend-api"
    } else {
        base
    });
    Ok(super::openai_responses::agent()?.post(&url)
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("OpenAI-Beta", RESPONSE_BETA)
        .set("accept", "text/event-stream")
        .set("content-type", "application/json")
        .set("originator", "ox"))
}

pub(crate) fn validate_request_auth(auth:&monolex_auth::RequestAuth)->Result<(),Error> {
    if auth.provider_id!="openai-codex"
        || auth.scheme!=monolex_auth::AuthScheme::Bearer
        || auth.refresh_required
        || auth.ambient.is_some()
    {
        return Err(Error::Custody("invalid OpenAI Codex request auth".into()));
    }
    let mut authorization=false;let mut account=false;let mut originator=false;
    for (name,_) in auth.exposed_headers() {
        authorization|=name.eq_ignore_ascii_case("authorization");
        account|=name.eq_ignore_ascii_case("chatgpt-account-id");
        originator|=name.eq_ignore_ascii_case("originator");
    }
    if !authorization || !account || !originator {
        return Err(Error::Custody("incomplete OpenAI Codex request auth headers".into()));
    }
    Ok(())
}

fn request_from_material(auth:&monolex_auth::RequestAuth)->Result<ureq::Request,Error> {
    validate_request_auth(auth)?;
    let base=auth.base_url.as_ref().ok_or_else(||Error::Custody("OpenAI Codex request auth has no base URL".into()))?;
    let mut request=super::openai_responses::agent()?.post(&responses_url(base.as_str()))
        .set("OpenAI-Beta",RESPONSE_BETA)
        .set("accept","text/event-stream")
        .set("content-type","application/json");
    for (name,value) in auth.exposed_headers() { request=request.set(name,value); }
    Ok(request)
}

pub(crate) fn turn_body(model:&str,messages:&[LlmMsg],tools:&[ToolSpec],thinking:Option<&str>)->Result<Value,Error> {
    let origin=ProviderOrigin::new("openai-codex",model,Api::OpenaiCodexResponses);
    turn_body_with_updates(&origin, messages, tools, thinking, &[])
}

pub(crate) fn turn_body_with_updates(origin:&ProviderOrigin, messages:&[LlmMsg], tools:&[ToolSpec],
    thinking:Option<&str>, updates:&[(usize, &str)]) -> Result<Value,Error> {
    super::openai_responses::turn_body_for_origin_with_options(
        origin,messages,tools,thinking,true,Default::default(),updates)
}

pub fn stream_turn(base:&str,bearer:&str,model:&str,messages:&[LlmMsg],tools:&[ToolSpec],thinking:Option<&str>,abort:Option<&AtomicBool>,on:impl FnMut(&StreamEvent))->Result<AssistantTurn,Error> {
    crate::check_abort(abort)?;
    let request=request(base,bearer)?;
    let origin=ProviderOrigin::new("openai-codex",model,Api::OpenaiCodexResponses);
    execute(request,turn_body(model,messages,tools,thinking)?,origin,abort,on)
}

pub(crate) fn stream_turn_with_auth(
    auth:&monolex_auth::RequestAuth,
    model:&str,
    messages:&[LlmMsg],
    tools:&[ToolSpec],
    thinking:Option<&str>,
    abort:Option<&AtomicBool>,
    on:impl FnMut(&StreamEvent),
)->Result<AssistantTurn,Error> {
    crate::check_abort(abort)?;
    let origin=ProviderOrigin::new(&auth.provider_id,model,Api::OpenaiCodexResponses);
    execute(request_from_material(auth)?,turn_body(model,messages,tools,thinking)?,origin,abort,on)
}

fn execute(request:ureq::Request,body:Value,origin:ProviderOrigin,abort:Option<&AtomicBool>,on:impl FnMut(&StreamEvent))->Result<AssistantTurn,Error> {
    crate::check_abort(abort)?;
    let resp=request.send_budgeted_json(body)?;
    let resp=require_codex_sse_response(resp)?;
    super::openai_responses::fold_response_lines_for(
        crate::budget::provider_lines(resp.into_reader()),
        Some(origin),
        fold_options(),
        ||abort.is_some_and(|flag|flag.load(Ordering::SeqCst)),
        on,
    )
}

