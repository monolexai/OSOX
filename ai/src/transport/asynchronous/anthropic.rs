use super::{client, drive_fold, response, send_event, BodyReader, StopOnDrop};
use crate::api::anthropic_messages::{
    build_request, fold_turn_stream, AnthropicRequestOptions,
};
use crate::{AssistantTurn, Error, LlmMsg, StreamEvent, ToolSpec};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub async fn stream_turn(
    base: &str,
    auth: &monolex_auth::RequestAuth,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &AnthropicRequestOptions,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    let endpoint = crate::api::anthropic_messages::messages_url(base);
    stream_turn_at_endpoint(&endpoint, auth, messages, tools, options, context, output).await
}

pub async fn stream_turn_at_endpoint(
    endpoint: &str,
    auth: &monolex_auth::RequestAuth,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    options: &AnthropicRequestOptions,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    context.check()?;
    if auth.provider_id != options.origin.provider || auth.refresh_required || auth.ambient.is_some() {
        return Err(Error::Custody("Anthropic authentication does not match the provider route".into()));
    }
    let body = {
        let _bindings = context.bind_parser_thread();
        let body = build_request(messages, tools, options, true)?;
        context.encode_owned(&body)?.into_http_body()
    };
    let mut request = client(&context)?
        .post(endpoint)
        .header("anthropic-version", "2023-06-01")
        .header("Accept", "text/event-stream")
        .header("Content-Type", "application/json")
        .body(body);
    for (name,value) in auth.headers_for_redirect_disabled_transport() { request=request.header(name,value); }
    if let Some(key) = crate::api::anthropic_messages::key_header(auth) { request = request.header("x-api-key", key); }
    let response = response(&context, request, &options.origin.provider, "Anthropic request failed").await?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
    {
        return Err(Error::Model("Anthropic response is not SSE".into()));
    }

    let (body_tx, body_rx) = tokio::sync::mpsc::channel(2);
    let fold_options = options.clone();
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
        fold_turn_stream(
            crate::budget::provider_lines(BodyReader::with_error_notice(body_rx, fold_body_error_read)),
            &fold_options,
            |event| send_event(&fold_context, &output, &fold_sink_closed, &fold_stop, event),
        )
    });
    drive_fold(response, &context, body_tx, fold, &sink_closed, &body_error_read, "Anthropic").await
}
