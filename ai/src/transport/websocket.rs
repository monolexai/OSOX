use crate::api::openai_responses::{
    Fold, FoldOptions, ResponsesRequestOptions,
};
use crate::{AssistantTurn, Error, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use futures_util::{FutureExt, SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest, http, protocol::WebSocketConfig, Message,
};

pub async fn stream_turn(
    base: &str,
    auth: monolex_auth::RequestAuth,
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
    auth: monolex_auth::RequestAuth,
    origin: ProviderOrigin,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    options: ResponsesRequestOptions,
    context: crate::execution::ExecutionContext,
    output: tokio::sync::mpsc::Sender<StreamEvent>,
) -> Result<AssistantTurn, Error> {
    stream_turn_with_catalog_and_codex_levels(base, auth, origin, messages, tools, thinking,
        options, None, None, context, output).await
}

pub async fn stream_turn_with_catalog_and_codex_levels(
    base: &str,
    auth: monolex_auth::RequestAuth,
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
    context.check()?;
    if auth.provider_id != origin.provider || auth.refresh_required || auth.ambient.is_some() {
        return Err(Error::Custody("WebSocket authentication does not match the provider route".into()));
    }
    let routing = context.cache_routing(&origin, base, &auth);
    let codex_routing = routing.as_ref().filter(|_| origin.api == crate::Api::OpenaiCodexResponses);
    let mut body = {
        let _bindings = context.bind_parser_thread();
        let mut body = crate::runtime_turn::responses_body(&origin, messages, tools, thinking, false,
            options, catalog, codex_thinking_levels, context.codex_effort.as_deref())?;
        if let Some(route) = &routing {
            body["prompt_cache_key"] = serde_json::json!(route.cache_key);
        }
        body["type"] = serde_json::json!("response.create");
        body
    };
    let url = if origin.api == crate::Api::OpenaiCodexResponses {
        crate::api::openai_codex_responses::responses_url(base)
    } else {
        format!("{}/responses", base.trim_end_matches('/'))
    };
    let mut endpoint = reqwest::Url::parse(&url)
        .map_err(|_| Error::Usage("invalid Responses WebSocket endpoint".into()))?;
    let scheme = match endpoint.scheme() {
        "https" => "wss",
        "http" if endpoint.host_str().is_some_and(|host| {
            host == "localhost"
                || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
        }) => "ws",
        _ => return Err(Error::Usage("Responses WebSocket requires HTTPS or loopback HTTP".into())),
    };
    endpoint.set_scheme(scheme)
        .map_err(|_| Error::Usage("invalid Responses WebSocket endpoint".into()))?;
    let mut request = endpoint.as_str().into_client_request()
        .map_err(|_| Error::Usage("invalid Responses WebSocket request".into()))?;
    for (name, value) in auth.headers_for_redirect_disabled_transport() {
        let name = http::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| Error::Custody("invalid WebSocket authentication header".into()))?;
        let mut value = http::HeaderValue::from_str(value)
            .map_err(|_| Error::Custody("invalid WebSocket authentication header".into()))?;
        value.set_sensitive(true);
        request.headers_mut().insert(name, value);
    }
    request.headers_mut().insert(
        "openai-beta",
        http::HeaderValue::from_static("responses_websockets=2026-02-06"),
    );
    let request_id = codex_routing.map(|route| route.thread_id.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let request_header = http::HeaderValue::from_str(&request_id)
        .map_err(|_| Error::Io("invalid request identity".into()))?;
    request.headers_mut().insert("x-client-request-id", request_header.clone());
    if let Some(route) = codex_routing {
        request.headers_mut().insert("thread-id", request_header);
        request.headers_mut().insert("session-id", http::HeaderValue::from_str(&route.cache_key)
            .map_err(|_| Error::Io("invalid session identity".into()))?);
    } else {
        request.headers_mut().insert("session-id", request_header);
    }

    let key = super::websocket_cache::Key::new(endpoint.as_str(), &origin, codex_routing);
    let sequence = super::websocket_cache::sequence();
    let mut cached = key.as_ref().and_then(super::websocket_cache::take);
    if let Some((socket, _)) = cached.as_mut() {
        match socket.next().now_or_never() {
            None => {}
            Some(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {
                if socket.flush().await.is_err() { cached = None; }
            }
            Some(_) => cached = None,
        }
    }
    let fallback = || super::asynchronous::responses::stream_turn_with_catalog_and_codex_levels(
        base,&auth,origin.clone(),messages,tools,thinking,options,catalog,codex_thinking_levels,context.clone(),output.clone());
    let limits = WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    let (mut socket, cursor) = if let Some(cached) = cached {
        cached
    } else {
        context.admit_auth_dispatch("websocket_handshake").await?;
        let timeout = context.policy.connect_timeout;
        let handshake = async move {
            let connect = tokio_tungstenite::connect_async_with_config(request, Some(limits), false);
            match tokio::time::timeout(timeout,connect).await {
                Ok(Ok((socket,_))) => Ok(socket),
                Ok(Err(error)) => {
                    let can_fallback = match &error {
                        tokio_tungstenite::tungstenite::Error::Http(response) =>
                            matches!(response.status().as_u16(),400|404|405|426|501),
                        _ => true,
                    };
                    Err((Error::Io(format!("WebSocket handshake failed: {error}")),can_fallback))
                }
                Err(_) => Err((Error::Limited("WebSocket connect timeout".into()),true)),
            }
        };
        let result = if let Some(io) = key.as_ref().and_then(|_|super::websocket_cache::runtime()) {
            io.spawn(handshake).await.map_err(|e| Error::Io(format!("WebSocket connection task: {e}")))?
        } else { handshake.await };
        match result {
            Ok(socket) => (socket,None),
            Err((_,true)) if routing.is_some() => return fallback().await,
            Err((error,_)) => return Err(error),
        }
    };
    context.check()?;

    let sent = key.as_ref().and_then(|_| super::websocket_cache::Sent::prepare(&mut body,cursor.as_ref()));
    let incremental = sent.as_ref().is_some_and(|(_,delta)| *delta);
    let effort = crate::runtime_turn::effort_receipt(&body, context.codex_effort.as_deref());
    let encoded = context.encode_owned(&body)?.into_bytes();
    drop(body);
    context.admit_auth_dispatch("websocket_response_create").await?;
    socket.send(Message::Text(tokio_tungstenite::tungstenite::Utf8Bytes::try_from(encoded)
        .map_err(|_| Error::Io("WebSocket request encoding failed".into()))?)).await
        .map_err(|error| Error::Io(format!("WebSocket send failed: {error}")))?;

    let mut fold = Fold::new(Some(origin.clone()), FoldOptions {
        compact_codex_terminal: auth.provider_id == "openai-codex",
        xai_task_alias: auth.provider_id == "xai",
    });
    let mut produced = false;
    loop {
        context.check()?;
        let next = match context.policy.idle_timeout {
            Some(timeout) => tokio::time::timeout(timeout, socket.next()).await
                .map_err(|_| Error::Limited("WebSocket idle timeout".into()))?,
            None => socket.next().await,
        };
        let message = next.ok_or_else(|| Error::Model("WebSocket ended before terminal response".into()))?
            .map_err(|error| Error::Io(format!("WebSocket receive failed: {error}")))?;
        let text = match message {
            Message::Text(text) => text,
            Message::Ping(_) | Message::Pong(_) => {
                socket.flush().await
                    .map_err(|error| Error::Io(format!("WebSocket flush failed: {error}")))?;
                continue;
            }
            Message::Close(_) => return Err(Error::Model("WebSocket closed before terminal response".into())),
            _ => return Err(Error::Model("unexpected binary WebSocket response".into())),
        };
        let event: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| Error::Model("invalid Responses WebSocket event".into()))?;
        if incremental && !produced && super::websocket_cache::rejected_cursor(&event) {
            return fallback().await;
        }
        let terminal = matches!(event["type"].as_str(), Some("response.completed" | "response.incomplete"));
        for event in fold.push(&event)? {
            produced |= matches!(&event,StreamEvent::TextDelta(_) | StreamEvent::ThinkingDelta(_) |
                StreamEvent::ToolcallStart {..} | StreamEvent::ToolcallDelta {..});
            output.send(event).await.map_err(|_| Error::Io("provider consumer closed".into()))?;
        }
        if terminal {
            let mut turn = fold.finish()?;
            turn.cache_routing = routing.as_ref().map(|route| route.receipt("websocket",incremental));
            crate::runtime_turn::record_responses_effort(&mut turn, effort);
            output.send(StreamEvent::Done {
                reason: turn.stop_reason.clone(), text: turn.text.clone(),
                thinking: turn.thinking.clone(), usage: turn.usage,
            }).await.map_err(|_| Error::Io("provider consumer closed".into()))?;
            if let (Some(key),Some((sent,_))) = (key,sent) {
                super::websocket_cache::keep(key,socket,sent.finish(&origin,&turn),sequence,context.policy.idle_timeout);
            }
            return Ok(turn);
        }
    }
}

