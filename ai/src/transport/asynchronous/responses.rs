use super::{client, drive_fold, response, send_event, BodyReader, StopOnDrop};
use crate::api::openai_responses::{
    fold_response_lines_for, FoldOptions, ResponsesRequestOptions,
};
use crate::api::openai_codex_responses as codex;
use crate::{Api, AssistantTurn, Error, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub async fn stream_turn(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    stream_turn_with_options(base, auth, origin, messages, tools, thinking,
        ResponsesRequestOptions::default(), context, output).await
}

pub async fn stream_turn_with_options(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    options: ResponsesRequestOptions,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    stream_turn_with_catalog_options(base, auth, origin, messages, tools, thinking,
        options, None, context, output).await
}

pub async fn stream_turn_with_catalog_options(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    options: ResponsesRequestOptions,
    catalog: Option<&crate::models::ModelInfo>,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    stream_turn_with_catalog_and_codex_levels(base, auth, origin, messages, tools, thinking,
        options, catalog, None, context, output).await
}

pub async fn stream_turn_with_catalog_and_codex_levels(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    options: ResponsesRequestOptions,
    catalog: Option<&crate::models::ModelInfo>,
    codex_thinking_levels: Option<&[String]>,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    let cancel = context.cancellation();
    context.check()?;
    if auth.provider_id != origin.provider || auth.refresh_required || auth.ambient.is_some() {
        return Err(Error::Custody("Responses authentication does not match the provider route".into()));
    }
    let is_codex = origin.api == Api::OpenaiCodexResponses;
    let routing = context.cache_routing(&origin, base, auth);
    let is_azure = origin.api == Api::AzureOpenaiResponses;
    if is_azure {
        use monolex_auth::{AuthHeader, AuthScheme, CredentialKind};
        if auth.kind != CredentialKind::ApiKey || auth.scheme != AuthScheme::Header(AuthHeader::ApiKey)
            || auth.headers.len() != 1 || auth.headers.get(&AuthHeader::ApiKey).is_none_or(|key| key.is_empty()) {
            return Err(Error::Custody("Azure Responses requires its exact api-key authentication route".into()));
        }
    }
    let (body, length, effort) = {
        let _bindings = context.bind_parser_thread();
        if is_codex { codex::validate_request_auth(auth)?; }
        let range=context.response_history.as_ref().filter(|_| !is_codex && context.codex_effort.is_none());
        let dynamic=range.map_or(messages,|r|&messages[..r.start]);
        let mut body = crate::runtime_turn::responses_body(&origin, dynamic, tools, thinking, true,
            options, catalog, codex_thinking_levels, context.codex_effort.as_deref())?;
        if let Some(route) = &routing {
            body["prompt_cache_key"] = serde_json::json!(route.cache_key);
        }
        let effort = crate::runtime_turn::effort_receipt(&body, context.codex_effort.as_deref());
        let (encoded,length)=match range {
            Some(r)=>r.encode(&context,&origin,messages,&mut body)?,
            None=>{
                let bytes=context.encode_messages(&body,messages)?.into_bytes();
                let len=bytes.len();
                (bytes.into(),len)
            }
        };
        (encoded,length, effort)
    };
    let url = if is_azure {
        let endpoint = if base.is_empty() {
            std::env::var("AZURE_OPENAI_ENDPOINT")
                .map_err(|_| Error::Custody("AZURE_OPENAI_ENDPOINT unset".into()))?
        } else { base.to_owned() };
        let version = std::env::var("AZURE_OPENAI_API_VERSION")
            .unwrap_or_else(|_| "2025-04-01-preview".into());
        azure_response_url(&endpoint, &version)?.to_string()
    } else if is_codex { codex::responses_url(base) }
        else { format!("{}/responses", base.trim_end_matches('/')) };
    let mut request = client(&context)?
        .post(url)
        .header("Accept", "text/event-stream")
        .header("Content-Type", "application/json")
        .header("Content-Length",length)
        .body(body);
    if is_codex { request=request.header("OpenAI-Beta", codex::RESPONSE_BETA); }
    if let Some(route) = routing.as_ref().filter(|_| is_codex) {
        request = request.header("session-id", &route.cache_key)
            .header("thread-id", &route.thread_id)
            .header("x-client-request-id", &route.thread_id);
    }
    for (name,value) in auth.headers_for_redirect_disabled_transport() { request=request.header(name,value); }
    let response = response(&context, request, &origin.provider, "Responses request failed").await?;
    let content_type = response.headers().get(reqwest::header::CONTENT_TYPE);
    let valid_content_type = content_type.map(|value| value.to_str()).transpose()
        .is_ok_and(|value| if is_codex { codex::accepts_sse_content_type(value) }
            else { value.is_some_and(|value| value.split(';').next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))) });
    if !valid_content_type {
        return Err(Error::Model(format!("Responses provider response is not SSE (HTTP {}, content-type={})",
            response.status().as_u16(), mime_category(content_type)).into()));
    }

    let (body_tx, body_rx) = tokio::sync::mpsc::channel(2);
    let fold_cancel = cancel.clone();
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
        fold_response_lines_for(
            crate::budget::provider_lines(BodyReader::with_error_notice(body_rx, fold_body_error_read)),
            Some(origin),
            if is_codex { codex::fold_options() } else { FoldOptions::default() },
            || fold_cancel.load(std::sync::atomic::Ordering::SeqCst)
                || fold_stop.load(std::sync::atomic::Ordering::SeqCst)
                || fold_sink_closed.load(std::sync::atomic::Ordering::SeqCst),
            |event| send_event(&fold_context, &output, &fold_sink_closed, &fold_stop, event),
        )
    });
    let mut turn = drive_fold(response, &context, body_tx, fold, &sink_closed, &body_error_read, "Responses").await?;
    turn.cache_routing = routing.map(|route| route.receipt("sse", false));
    crate::runtime_turn::record_responses_effort(&mut turn, effort);
    Ok(turn)
}

fn azure_response_url(endpoint: &str, version: &str) -> Result<reqwest::Url, Error> {
    if endpoint.is_empty() { return Err(Error::Custody("AZURE_OPENAI_ENDPOINT empty".into())); }
    let base = reqwest::Url::parse(endpoint)
        .map_err(|_| Error::Custody("invalid Azure Responses endpoint".into()))?;
    if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none()
        || !base.username().is_empty() || base.password().is_some()
        || base.query().is_some() || base.fragment().is_some() {
        return Err(Error::Custody("invalid Azure Responses endpoint".into()));
    }
    let mut url = reqwest::Url::parse(&format!("{}/openai/v1/responses", endpoint.trim_end_matches('/')))
        .map_err(|_| Error::Custody("invalid Azure Responses endpoint".into()))?;
    url.query_pairs_mut().append_pair("api-version", version);
    Ok(url)
}

fn mime_category(value: Option<&reqwest::header::HeaderValue>) -> &'static str {
    let Some(value) = value else { return "missing"; };
    let Ok(value) = value.to_str() else { return "invalid"; };
    if value.trim().is_empty() { return "empty"; }
    let mime = value.split(';').next().unwrap_or("").trim();
    if mime.eq_ignore_ascii_case("text/event-stream") { "sse" }
    else if mime.eq_ignore_ascii_case("application/json") { "json" }
    else if mime.eq_ignore_ascii_case("text/html") { "html" }
    else { "other" }
}

