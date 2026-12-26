mod reader;
pub mod anthropic;
pub mod completions;
pub mod responses;

pub use crate::execution::ExecutionPolicy;
pub(crate) use reader::BodyReader;

use crate::Error;
use futures_util::{stream::FusedStream, Stream, StreamExt};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct StopOnDrop(pub(crate) std::sync::Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) { self.0.store(true, Ordering::SeqCst); }
}

pub(crate) fn send_event(
    context: &crate::execution::ExecutionContext,
    output: &tokio::sync::mpsc::Sender<crate::StreamEvent>,
    sink_closed: &AtomicBool,
    parser_stop: &AtomicBool,
    event: &crate::StreamEvent,
) {
    let mut event = event.clone();
    loop {
        if parser_stop.load(Ordering::SeqCst) || context.check().is_err() { return; }
        match output.try_send(event) {
            Ok(()) => return,
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                sink_closed.store(true, Ordering::SeqCst);
                parser_stop.store(true, Ordering::SeqCst);
                return;
            },
            Err(tokio::sync::mpsc::error::TrySendError::Full(pending)) => event = pending,
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub(crate) async fn drive_fold(
    response: reqwest::Response,
    context: &crate::execution::ExecutionContext,
    body_tx: tokio::sync::mpsc::Sender<Result<Vec<u8>, std::io::Error>>,
    fold: tokio::task::JoinHandle<Result<crate::AssistantTurn, Error>>,
    sink_closed: &AtomicBool,
    body_error_read: &AtomicBool,
    label: &str,
) -> Result<crate::AssistantTurn, Error> {
    let pooled_http1 = context.http_client.is_some()
        && matches!(response.version(), reqwest::Version::HTTP_10 | reqwest::Version::HTTP_11);
    let mut bytes = response.bytes_stream().fuse();
    let result = fold_http_body(&mut bytes, context, body_tx, fold, sink_closed, body_error_read, label).await;
    if pooled_http1 && result.is_ok() && !bytes.is_terminated() {
        let idle = context.policy.idle_timeout;
        let cancel = context.cancellation();
        tokio::spawn(async move {
            while !cancel.load(Ordering::Acquire) {
                let next = match idle {
                    Some(timeout) => tokio::time::timeout(timeout, bytes.next()).await.unwrap_or(None),
                    None => bytes.next().await,
                };
                let Some(Ok(_)) = next else { break };
            }
        });
    }
    result
}

async fn fold_http_body<B: AsRef<[u8]>>(
    bytes: &mut (impl Stream<Item = Result<B, reqwest::Error>> + Unpin),
    context: &crate::execution::ExecutionContext,
    body_tx: tokio::sync::mpsc::Sender<Result<Vec<u8>, std::io::Error>>,
    mut fold: tokio::task::JoinHandle<Result<crate::AssistantTurn, Error>>,
    sink_closed: &AtomicBool,
    body_error_read: &AtomicBool,
    label: &str,
) -> Result<crate::AssistantTurn, Error> {
    let mut transport_error = None;
    'transport: loop {
        let read = async {
            match context.policy.idle_timeout {
                Some(timeout) => tokio::time::timeout(timeout, bytes.next()).await
                    .map_err(|_| Error::Limited(format!("{label} body interrupted (idle timeout)"))),
                None => Ok(bytes.next().await),
            }
        };
        tokio::pin!(read);
        let next = loop {
            if let Err(error) = context.check() { transport_error = Some(error); break 'transport; }
            if sink_closed.load(Ordering::SeqCst) { break 'transport; }
            tokio::select! {
                biased;
                result = &mut fold => return fold_result(result, context, sink_closed, None, label),
                next = &mut read => break next,
                _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
            }
        };
        let chunk = match next {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(error))) => {
                transport_error = Some(http_error(error, HttpBoundary::ResponseRead));
                break;
            },
            Ok(None) => break,
            Err(error) => { transport_error = Some(error); break; },
        };
        let chunk = chunk.as_ref();
        let send = body_tx.send(Ok(chunk.to_vec()));
        tokio::pin!(send);
        loop {
            if let Err(error) = context.check() { transport_error = Some(error); break 'transport; }
            if sink_closed.load(Ordering::SeqCst) { break 'transport; }
            tokio::select! {
                biased;
                result = &mut fold => return fold_result(result, context, sink_closed, None, label),
                sent = &mut send => {
                    if sent.is_err() { break 'transport; }
                    break;
                },
                _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
            }
        }
    }
    if transport_error.is_some() && context.check().is_ok() && !sink_closed.load(Ordering::SeqCst) {
        let send = body_tx.send(Err(std::io::Error::other("provider transport input failed")));
        tokio::pin!(send);
        loop {
            if context.check().is_err() || sink_closed.load(Ordering::SeqCst) { break; }
            tokio::select! {
                biased;
                result = &mut fold => return fold_result(result, context, sink_closed, None, label),
                _ = &mut send => break,
                _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
            }
        }
    }
    drop(body_tx);
    let result = fold.await;
    let consumed = body_error_read.load(Ordering::Acquire);
    fold_result(result, context, sink_closed, transport_error.filter(|_| consumed), label)
}

fn fold_result(
    result: Result<Result<crate::AssistantTurn, Error>, tokio::task::JoinError>,
    context: &crate::execution::ExecutionContext,
    sink_closed: &AtomicBool,
    consumed_transport_error: Option<Error>,
    label: &str,
) -> Result<crate::AssistantTurn, Error> {
    let result = result.map_err(|_| Error::Io(format!("{label} fold worker failed")))?;
    context.check()?;
    if sink_closed.load(Ordering::SeqCst) { return Err(Error::Io("provider consumer closed".into())); }
    if matches!(&result, Err(Error::Io(_))) {
        if let Some(error) = consumed_transport_error { return Err(error); }
    }
    result
}

pub(crate) fn client(context: &crate::execution::ExecutionContext) -> Result<reqwest::Client, Error> {
    if let Some(client) = &context.http_client { return Ok(client.clone()); }
    build_client(context)
}

pub(crate) fn build_client(context: &crate::execution::ExecutionContext) -> Result<reqwest::Client, Error> {
    let builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(context.policy.connect_timeout);
    let builder = if context.direct_http() { builder.no_proxy() } else { builder };
    let builder = if context.direct_peer.is_some() { builder.retry(reqwest::retry::never()) } else { builder };
    builder
        .build()
        .map_err(|error| Error::Io(format!("could not initialize async HTTP transport: {error}")))
}

pub(crate) async fn response(
    context: &crate::execution::ExecutionContext,
    request: reqwest::RequestBuilder,
    provider: &str,
    label: &str,
) -> Result<reqwest::Response, Error> {
    context.check()?;
    context.admit_http_request(label).await?;
    let request = match provider {
        "opencode" | "opencode-go" => request.header("x-opencode-session", context.thread().unwrap_or("ox")),
        _ => request,
    };
    let response = match provider {
        "moonshotai" => cancellable_wait(context, send_with_copy(context, request)).await?,
        _ => cancellable_wait(context, wait_http(request.send())).await?,
    };
    context.check()?;
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(status_error(context, response, provider).await)
    }
}

#[derive(Clone, Copy)]
enum HttpBoundary { Send, ResponseRead }

fn http_error(error: reqwest::Error, boundary: HttpBoundary) -> Error {
    use crate::NetworkFailureKind;
    let kind = if error.is_builder() {
        None
    } else if error.is_timeout() {
        Some(NetworkFailureKind::Timeout)
    } else if error.is_connect() {
        Some(NetworkFailureKind::Connect)
    } else if matches!(boundary, HttpBoundary::ResponseRead) && (error.is_body() || error.is_decode()) {
        Some(NetworkFailureKind::ResponseRead)
    } else { None };
    let place = error.url().and_then(|url| Some(match url.port() {
        Some(port) => format!("{}:{port}", url.host_str()?),
        None => url.host_str()?.to_owned(),
    }));
    match kind {
        Some(kind) => Error::Model(crate::ModelMessage::from_network_failure(kind, place.as_deref().unwrap_or("the provider"))),
        None => Error::Io("provider HTTP transport failed".into()),
    }
}

async fn wait_http<T>(future: impl std::future::Future<Output = Result<T, reqwest::Error>>) -> Result<T, Error> {
    future.await.map_err(|error| http_error(error, HttpBoundary::Send))
}

const MOONSHOT_COPY_AFTER: std::time::Duration = std::time::Duration::from_secs(8);

fn answered(result: &Result<reqwest::Response, Error>) -> bool {
    matches!(result, Ok(response) if response.status().is_success())
}

async fn send_with_copy(context: &crate::execution::ExecutionContext,
    request: reqwest::RequestBuilder) -> Result<reqwest::Response, Error> {
    let copy = request.try_clone();
    let first = wait_http(request.send());
    tokio::pin!(first);
    tokio::select! {
        result = &mut first => return result,
        _ = tokio::time::sleep(MOONSHOT_COPY_AFTER) => {},
    }
    let Some((client, copy)) = copy.and_then(|copy| Some((build_client(context).ok()?, copy.build().ok()?))) else {
        return first.await;
    };
    let second = wait_http(client.execute(copy));
    tokio::pin!(second);
    tokio::select! {
        result = &mut first => {
            if answered(&result) { return result; }
            let copied = second.await;
            if answered(&copied) { copied } else { result }
        },
        result = &mut second => {
            if answered(&result) { return result; }
            first.await
        },
    }
}

async fn cancellable_wait<T>(context: &crate::execution::ExecutionContext,
    future: impl std::future::Future<Output = Result<T, Error>>) -> Result<T, Error> {
    tokio::pin!(future);
    loop {
        context.check()?;
        tokio::select! {
            result = &mut future => { context.check()?; return result; },
            _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {},
        }
    }
}

async fn status_error(context: &crate::execution::ExecutionContext,
    mut response: reqwest::Response, provider: &str) -> Error {
    let status = response.status().as_u16();
    if provider == "xai" && status == 403 {
        let request_id = response.headers().get("x-request-id")
            .and_then(|header| header.to_str().ok()).and_then(provider_identifier);
        let body = read_error_body(context, &mut response, status).await.ok()
            .and_then(|body| serde_json::from_slice::<serde_json::Value>(&body).ok());
        let code = body.as_ref().and_then(|body| body.pointer("/error/code").or_else(|| body.get("code")))
            .and_then(|code| match code {
                serde_json::Value::String(value) => provider_identifier(value),
                serde_json::Value::Number(value) => Some(value.to_string()),
                _ => None,
            });
        return Error::Model(crate::ModelMessage::from_provider_rejection(status, code, request_id));
    }
    if !crate::errors::classifies_body(status) {
        let body = read_error_body(context, &mut response, status).await.unwrap_or_default();
        return Error::Model(crate::errors::from_status(status, &String::from_utf8_lossy(&body)));
    }
    let body = match read_error_body(context, &mut response, status).await {
        Ok(body) => body,
        Err(error) => return error,
    };
    match std::str::from_utf8(&body) {
        Ok(body) => Error::Model(crate::errors::from_status(status, body)),
        Err(_) => Error::Model(crate::errors::unreadable_body(status)),
    }
}

fn provider_identifier(value: &str) -> Option<String> {
    (!value.is_empty() && value.bytes().all(|byte| byte.is_ascii_graphic())).then(|| value.to_owned())
}

async fn read_error_body(
    context: &crate::execution::ExecutionContext,
    response: &mut reqwest::Response,
    status: u16,
) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    loop {
        let next = cancellable_wait(context,
            context.policy.wait(response.chunk(), "provider error body interrupted")).await;
        match next {
            Ok(Some(chunk)) => {
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error @ (Error::Deny(_) | Error::Limited(_))) => return Err(error),
            Err(_) => return Err(Error::Model(crate::errors::unreadable_body(status))),
        }
    }
    Ok(body)
}

