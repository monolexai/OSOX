use crate::{AssistantTurn, Error, LlmMsg, StreamEvent, ToolSpec};
use std::{sync::{Arc, atomic::{AtomicBool, Ordering}}, time::Duration};

pub(crate) fn stream_turn(provider: &str, model: &str, messages: &[LlmMsg], tools: &[ToolSpec],
    thinking: Option<&str>, abort: Option<&AtomicBool>, on_event: impl FnMut(&StreamEvent)) -> Result<AssistantTurn, Error> {
    crate::request_settings::current().validate_for(provider,model)?;
    crate::check_abort(abort)?;
    let auth = crate::sync_auth::request(provider)?;
    let api = crate::resolve_api(provider,model)?;
    let origin = crate::ProviderOrigin::new(provider,model,api);
    let base = if provider == "openai-codex" {
        crate::api::openai_codex_responses::validate_request_auth(&auth)?;
        let base = auth.base_url.as_ref().ok_or_else(||Error::Custody("Codex authentication has no endpoint".into()))?.as_str();
        let base = base.trim_end_matches('/');
        if base.ends_with("/codex") {base.to_owned()} else {format!("{base}/codex")}
    } else {
        crate::builtin_models().get_provider(provider).and_then(|p|p.base_url)
            .ok_or_else(||Error::Usage("provider has no endpoint".into()))?.to_owned()
    };
    execute(&base,auth,origin,messages,tools,thinking,abort,on_event)
}
pub(crate) fn execute(base: &str, auth: monolex_auth::RequestAuth, origin: crate::ProviderOrigin,
    messages: &[LlmMsg], tools: &[ToolSpec], thinking: Option<&str>, abort: Option<&AtomicBool>,
    mut on_event: impl FnMut(&StreamEvent)) -> Result<AssistantTurn, Error> {
    let settings = crate::request_settings::current();
    let policy = crate::execution::ExecutionPolicy {
        idle_timeout: match settings.http_idle_timeout_ms {Some(0)=>None,Some(ms)=>Some(Duration::from_millis(ms)),None=>Some(Duration::from_secs(60))},
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let context = crate::execution::ExecutionContext::new(policy,cancel.clone()).with_native_sync();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()
        .map_err(|e|Error::Io(format!("provider runtime: {e}")))?;
    runtime.block_on(async {
        let (output, mut events) = tokio::sync::mpsc::channel(16);
        let turn: std::pin::Pin<Box<dyn std::future::Future<Output=Result<AssistantTurn,Error>> + '_>> =
            if settings.transport == "websocket" {
                Box::pin(super::websocket::stream_turn(base,auth.clone(),origin,messages,tools,thinking,context,output))
            } else if origin.api == crate::Api::AnthropicMessages {
                Box::pin(async {
                    let options = crate::anthropic_request_options(&origin.provider,&origin.model,thinking)?;
                    super::asynchronous::anthropic::stream_turn(base,&auth,messages,tools,&options,context,output).await
                })
            } else if origin.api == crate::Api::OpenaiCompletions {
                let catalog = crate::providers::catalog::catalog_model(&origin.provider,&origin.model)?;
                let route = catalog.map(super::asynchronous::completions::Route::catalog)
                    .unwrap_or_else(||super::asynchronous::completions::Route::custom(&origin.provider,&origin.model));
                let effort = thinking.filter(|value|*value!="off")
                    .map(crate::models::ThinkingLevel::parse).transpose().map_err(Error::Usage)?;
                Box::pin(super::asynchronous::completions::stream_turn(base,&auth,route,messages,tools,effort,None,context,output))
            } else {
                Box::pin(super::asynchronous::responses::stream_turn(base,&auth,origin,messages,tools,thinking,context,output))
            };
        tokio::pin!(turn);
        let mut poll = tokio::time::interval(Duration::from_millis(10));
        loop {
            tokio::select! {
                result = &mut turn => {
                    while let Ok(event) = events.try_recv() {on_event(&event);}
                    crate::check_abort(abort)?;
                    crate::sync_auth::check_cancelled()?;
                    return result;
                }
                Some(event) = events.recv() => on_event(&event),
                _ = poll.tick() => {
                    crate::sync_auth::check_cancelled()?;
                    if abort.is_some_and(|flag|flag.load(Ordering::SeqCst)) {
                        cancel.store(true,Ordering::SeqCst);
                        return Err(Error::Deny("aborted".into()));
                    }
                }
            }
        }
    })
}

