use super::{cancellable_wait, client, drive_fold, response, send_event, wait_http, BodyReader, StopOnDrop};
use crate::api::openai_completions::{
    build_completions_body, fold_completions_reader, CompletionsCompat,
    CompletionsRequestOptions,
};
use crate::models::{ModelInfo, ThinkingLevel};
use crate::{AssistantTurn, Error, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Clone)]
pub struct Route {
    pub provider: String,
    pub api: crate::Api,
    pub model: String,
    pub catalog: Option<ModelInfo>,
    pub leaves_thinking: bool,
}

impl Route {
    pub fn catalog(model: ModelInfo) -> Self {
        Self { provider:model.provider.clone(), api:model.api, model:model.id.clone(), catalog:Some(model), leaves_thinking:false }
    }

    pub fn custom(provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self { provider:provider.into(), api:crate::Api::OpenaiCompletions, model:model.into(), catalog:None, leaves_thinking:false }
    }
}

pub async fn stream_turn(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    route: Route,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    reasoning_effort: Option<ThinkingLevel>,
    max_output_tokens: Option<u64>,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    stream_turn_with_session(base, auth, route, messages, tools, reasoning_effort,
        max_output_tokens, None, context, output).await
}

pub async fn stream_turn_with_session(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    route: Route,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    reasoning_effort: Option<ThinkingLevel>,
    max_output_tokens: Option<u64>,
    session_id: Option<&str>,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    context.check()?;
    if auth.provider_id != route.provider || auth.refresh_required || auth.ambient.is_some() {
        return Err(Error::Custody("Completions authentication does not match the provider route".into()));
    }
    let context = context.with_native_thread(session_id);
    let origin = ProviderOrigin::new(&route.provider, &route.model, route.api);
    let routing = context.cache_routing(&origin, base, auth);
    let default_compat = CompletionsCompat::custom(true);
    let mut catalog_compat = route.catalog.as_ref().map(CompletionsCompat::from_model);
    if let Some(compat) = &mut catalog_compat { compat.leaves_thinking = route.leaves_thinking; }
    let compat = catalog_compat.as_ref().unwrap_or(&default_compat);
    let options = CompletionsRequestOptions {
        provider: &route.provider,
        api: route.api,
        stream: true,
        max_output_tokens,
        reasoning_effort,
        thinking_budget: None,
        compat: &compat,
    };
    let mut body = {
        let _bindings = context.bind_parser_thread();
        if let Some(model) = route.catalog.as_ref().filter(|_| route.api == crate::Api::MistralConversations) {
            crate::api::mistral_conversations::build_turn_body(&origin, model, messages, tools,
                reasoning_effort, max_output_tokens, true)?
        } else {
            build_completions_body(&route.model, messages, tools, &options)?
        }
    };
    let ollama = route.api == crate::Api::OllamaChat;
    if ollama { body = crate::api::ollama::body(body, route.catalog.as_ref().map(|model| model.context_window)); }
    let cache_key = routing.as_ref().map(|r| r.cache_key.as_str()).or(session_id);
    let mut affinity = affinity_headers(&route.provider, cache_key)?;
    if route.provider == "xai" || (route.provider == "openrouter" && route.model.starts_with("x-ai/grok")) {
        if let Some(key) = cache_key {
            if let Ok(value) = reqwest::header::HeaderValue::from_str(key) { affinity.insert("x-grok-conv-id", value); }
        }
    }
    if route.provider == "openai" {
        if let Some(key) = cache_key { body["prompt_cache_key"] = serde_json::json!(key); }
    }
    let base = if route.api == crate::Api::MistralConversations {
        crate::api::mistral_conversations::chat_base(base)
    } else { base.to_owned() };
    let http = client(&context)?;
    if let Some(model) = route.catalog.as_ref().filter(|model| model.compat.as_ref().is_some_and(|compat| compat.loads_model == Some(true))) {
        load_model(&http, &context, &base, auth, model).await?;
    }
    let (url, answers) = if ollama { (crate::api::ollama::chat_url(&base), "application/x-ndjson") }
        else { (crate::api::openai_completions::chat_completions_url(&base), "text/event-stream") };
    let make_request = |body: &serde_json::Value| -> Result<reqwest::RequestBuilder, Error> {
        let mut request = http.post(&url).header("Accept", answers).header("Content-Type", "application/json")
            .headers(affinity.clone()).body(context.encode_messages(body,messages)?.into_http_body());
        for (name, value) in auth.headers_for_redirect_disabled_transport() { request = request.header(name, value); }
        Ok(request)
    };
    let selected = reasoning_effort.filter(|_| route.provider == "openrouter")
        .map(|level| if level == ThinkingLevel::Off { "none" } else { level.as_str() });
    let mut request_level_only = false;
    let response = match response(&context, make_request(&body)?, &route.provider, "provider request failed").await {
        Err(error) if route.provider == "openrouter" && matches!(error.http_status(), Some(400 | 422))
            && error.detail().is_some_and(|detail| {
                let detail = detail.to_ascii_lowercase();
                detail.contains("configuration_update") || detail.contains("per-message effort") || detail.contains("mid-conversation")
            }) && body["messages"].as_array().is_some_and(|msgs| msgs.iter().any(|m| m.get("configuration_update").is_some())) => {
            if let Some(msgs) = body["messages"].as_array_mut() { msgs.retain(|m| m.get("configuration_update").is_none()); }
            body.as_object_mut().unwrap().remove("reasoning");
            crate::api::openrouter::request_effort(&mut body, &route.model, selected, false);
            request_level_only = true;
            response(&context, make_request(&body)?, &route.provider, "provider request failed").await?
        }
        result => result?,
    };
    let effort = crate::runtime_turn::effort_receipt(&body, selected);
    drop(body);
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let kind = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if kind == "text/html" {
        return Err(Error::Model("provider response is not SSE".into()));
    }
    let whole = kind == "application/json" && !ollama;

    let (body_tx, body_rx) = tokio::sync::mpsc::channel(2);
    let fold_route = route.clone();
    let parser_stop = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(parser_stop.clone());
    let fold_stop = parser_stop.clone();
    let sink_closed = Arc::new(AtomicBool::new(false));
    let fold_sink_closed = sink_closed.clone();
    let body_error_read = Arc::new(AtomicBool::new(false));
    let fold_body_error_read = body_error_read.clone();
    let fold_context = context.clone();
    let fold = tokio::task::spawn_blocking(move || {
        let _parser = fold_context.bind_parser_thread();
        let origin = ProviderOrigin::new(
            &fold_route.provider,
            &fold_route.model,
            fold_route.api,
        );
        let reader = BodyReader::with_error_notice(body_rx, fold_body_error_read);
        let reader: Box<dyn std::io::Read> = if ollama { Box::new(crate::api::ollama::Events::new(reader)) }
            else if whole { Box::new(as_stream(reader)?) } else { Box::new(reader) };
        fold_completions_reader(
            reader,
            &origin,
            Some(&fold_stop),
            |event| send_event(&fold_context, &output, &fold_sink_closed, &fold_stop, event),
        ).map(|result| result.turn)
    });
    let mut turn = drive_fold(response, &context, body_tx, fold, &sink_closed, &body_error_read, "provider").await?;
    turn.cache_routing = routing.map(|route| route.receipt("sse", false));
    if request_level_only {
        if let Some(content) = &mut turn.provider_content { Arc::make_mut(content).record_request_level_effort(); }
    }
    crate::runtime_turn::record_responses_effort(&mut turn, effort);
    Ok(turn)
}

async fn load_model(http: &reqwest::Client, context: &crate::execution::ExecutionContext, base: &str,
    auth: &monolex_auth::RequestAuth, model: &ModelInfo) -> Result<(), Error> {
    let root = crate::api::ollama::root(base);
    let ask = |mut request: reqwest::RequestBuilder| async move {
        for (name, value) in auth.headers_for_redirect_disabled_transport() { request = request.header(name, value); }
        let answer = cancellable_wait(context, wait_http(request.send())).await.ok()?;
        answer.error_for_status().ok()?.text().await.ok()
    };
    let listed: serde_json::Value = ask(http.get(format!("{root}/api/v1/models"))).await
        .and_then(|listed| serde_json::from_str(&listed).ok()).unwrap_or_default();
    let waits = listed["models"].as_array().into_iter().flatten()
        .any(|known| known["key"] == model.id.as_str() && known["loaded_instances"].as_array().is_some_and(Vec::is_empty));
    if waits {
        let load = |body: serde_json::Value| ask(http.post(format!("{root}/api/v1/models/load"))
            .header("Content-Type", "application/json").body(body.to_string()));
        let (id, window) = (&model.id, model.context_window);
        if load(serde_json::json!({"model":id,"context_length":window,"ttl_seconds":3600})).await.is_none() {
            load(serde_json::json!({"model":id,"context_length":window})).await;
        }
    }
    context.check()
}

fn as_stream(mut reader: BodyReader) -> Result<std::io::Cursor<Vec<u8>>, Error> {
    let mut answer = Vec::new();
    std::io::Read::read_to_end(&mut reader, &mut answer)?;
    let answer: serde_json::Value = serde_json::from_slice(&answer).map_err(|_| Error::Model("provider response is not JSON".into()))?;
    Ok(std::io::Cursor::new(format!("data: {answer}\n\ndata: [DONE]\n\n").into_bytes()))
}

fn affinity_headers(provider: &str, session_id: Option<&str>) -> Result<reqwest::header::HeaderMap, Error> {
    let mut headers = reqwest::header::HeaderMap::new();
    let names: &[&'static str] = match provider {
        "openrouter" => &["x-session-id"],
        "baseten" => &["x-client-request-id", "x-session-affinity"],
        _ => return Ok(headers),
    };
    let Some(session_id) = session_id else { return Ok(headers); };
    let mut value = reqwest::header::HeaderValue::from_str(session_id)
        .map_err(|_| Error::Usage("invalid provider session affinity identity".into()))?;
    value.set_sensitive(true);
    for name in names { headers.insert(*name, value.clone()); }
    Ok(headers)
}

