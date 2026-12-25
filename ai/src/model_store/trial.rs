use crate::execution::{ExecutionContext, ExecutionPolicy};
use crate::runtime_turn::native_stream_turn;
use crate::{Error, LlmMsg, ToolSpec};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

pub fn attempt(provider: &str, model: &str) -> Value {
    let said = |role: &str, text: &str| LlmMsg { provider_content: None, role: role.into(), text: text.into(), thinking: Default::default(),
        tool_call_id: None, tool_calls: Vec::new(), images: Vec::new(), ordered_content: None, tool_result_is_error: false };
    let offer = !crate::providers::catalog::catalog_model(provider, model).ok().flatten().is_some_and(|entry| entry.tools == Some(false));
    let request = if offer { "Call the ready tool once." } else { "Reply with OK." };
    let messages = [said("system", "You are being checked. Do what is asked and nothing else."), said("user", request)];
    let tools = [ToolSpec { name: "ready".into(), description: "Says that you are ready.".into(),
        parameters: json!({"type":"object","properties":{},"additionalProperties":false}) }];
    let started = Instant::now();
    let answered = std::thread::scope(|scope| scope.spawn(|| {
        let context = ExecutionContext::new(ExecutionPolicy::default(), Arc::new(AtomicBool::new(false)));
        native_stream_turn(provider, model, &messages, if offer { &tools } else { &[] }, None, None, context, |_| {})
    }).join().unwrap_or_else(|_| Err(Error::Io("the trial stopped".into()))));
    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match answered {
        Ok(turn) => {
            let used = offer && turn.tool_calls.iter().any(|call| call.name == "ready"
                && serde_json::from_str::<Value>(&call.arguments).is_ok_and(|args| args.as_object().is_some_and(|map| map.is_empty())));
            if !used && !turn.tool_calls.is_empty() {
                json!({"status":"failed","elapsedMs":elapsed,"error":"Unexpected tool call","next":"Check the server tool parser or choose another model"})
            } else if !used && turn.text.trim().is_empty() {
                json!({"status":"failed","elapsedMs":elapsed,"error":"Empty answer","next":"Retry the trial or choose another model"})
            } else {
                json!({"status":"answered","elapsedMs":elapsed,"usedTool":used,"toolOffered":offer})
            }
        }
        Err(error) => {
            let detail = error.detail().unwrap_or_default();
            let next = match error.http_status() {
                Some(status) if status == 403 || crate::errors::refuses_key(status, detail) => format!("Sign in again with /login {provider}"),
                Some(400) if detail.contains(&format!("model '{model}' not found")) || detail.contains("model_not_found") =>
                    "Load this model on the server or choose a listed model".into(),
                Some(404 | 410) => "Choose another model listed on this server".into(),
                Some(402) => "Check account usage or choose another provider".into(),
                Some(400 | 429) if crate::errors::classify_kind(detail) == crate::errors::Kind::Limit =>
                    "Check account usage or choose another provider".into(),
                Some(429) => "Check provider limits and the reported retry delay".into(),
                Some(503) => "Check server readiness and retry this model".into(),
                _ if error.network_failure().is_some() => "Check the endpoint and retry this model".into(),
                _ => "Inspect the provider or choose another model".into(),
            };
            json!({"status":"failed","elapsedMs":elapsed,"error":error.to_string(),"next":next})
        }
    }
}
