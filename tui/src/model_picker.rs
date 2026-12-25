use crate::{paint::Transcript, rpc::RuntimeClient, selector::Overlay};
use ox_protocol::ui::Intent;
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(crate) struct Pending {
    id: String,
    session: String,
    deadline: Instant,
    response: Option<Value>,
}

pub(crate) fn begin(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    let id = client.send(Intent::GetAvailableModels { refresh: true })?;
    transcript.model_picker = Some(Pending {
        id,
        session: transcript.session_id.clone(),
        deadline: Instant::now() + Duration::from_secs(25),
        response: None,
    });
    Ok(())
}

pub(crate) fn receive(transcript: &mut Transcript, response: &Value) -> bool {
    if response["command"] != "get_available_models" {
        return false;
    }
    if let Some(pending) = transcript.model_picker.as_mut() {
        if response["id"].as_str() == Some(&pending.id) && pending.response.is_none() {
            pending.response = Some(response.clone());
        }
    }
    true
}

pub(crate) fn poll(
    transcript: &mut Transcript,
    overlay: &mut Option<Overlay>,
    now: Instant,
) -> bool {
    let Some(pending) = transcript.model_picker.as_ref() else {
        return false;
    };
    if pending.session != transcript.session_id
        || !overlay
            .as_ref()
            .is_some_and(|overlay| overlay.kind == crate::selector::Kind::Model)
    {
        transcript.model_picker = None;
        return false;
    }
    if pending.response.is_none() && now < pending.deadline {
        return false;
    }
    let pending = transcript.model_picker.take().expect("pending picker");
    let Some(overlay) = overlay.as_mut() else {
        return false;
    };
    if now >= pending.deadline {
        overlay.model_status("Refresh timed out; showing cached models.");
        return true;
    }
    let response = pending.response.expect("completed picker");
    let data = &response["data"];
    if response["success"] != true {
        overlay.model_status("Could not refresh; showing cached models.");
        return true;
    }
    if data
        .get("sessionId")
        .is_some_and(|value| value.as_str() != Some(&pending.session))
    {
        overlay.model_status("Session changed; retained the current model list.");
        return true;
    }
    if data
        .get("catalogError")
        .is_some_and(|error| !error.is_null())
    {
        overlay.model_status("Invalid catalog; showing cached models.");
        return true;
    }
    transcript.apply_response(&response);
    if let Some(row) = transcript.typed_key.take() {
        let refused = data["catalogRefresh"]["providers"].as_array().into_iter().flatten()
            .any(|outcome| outcome["provider"] == row.id.as_str() && outcome["status"] == "failed"
                && outcome["error"].as_str().is_some_and(|error| error.contains("/login ")));
        if refused {
            let notice = format!("{} did not accept this key", row.name);
            transcript.show_status(&format!("{notice} · /login {0} replaces it · /logout {0} removes it", row.id));
            *overlay = Overlay::key(row, &notice);
            return true;
        }
    }
    let default = transcript.saved_defaults["defaultProvider"]
        .as_str()
        .zip(transcript.saved_defaults["defaultModel"].as_str())
        .map(|(provider, id)| (provider.to_owned(), id.to_owned()));
    let needs_choice = overlay.browser_needs_choice();
    overlay.replace_models(&transcript.current_model(), &transcript.models, default.as_ref());
    overlay.apply_model_facts(data, transcript.observed_context_tokens());
    if needs_choice { overlay.browser_select_top(); }
    let failed: Vec<String> = data["catalogRefresh"]["providers"].as_array().into_iter().flatten()
        .filter(|outcome| outcome["status"] == "failed")
        .filter_map(|outcome| {
            let (provider, error) = (outcome["provider"].as_str()?, outcome["error"].as_str()?);
            Some(if error.starts_with(provider) { error.to_owned() } else { format!("{provider}: {error}") })
        }).collect();
    let refreshed = if data["catalogRefresh"]["status"] == "failed" {
        format!("{} · Showing the last available models.",
            if failed.is_empty() { "Could not refresh".into() } else { failed.join(" · ") })
    } else if data["catalogRefresh"]["status"] == "ready" {
        String::new()
    } else {
        "Model list reloaded; this runtime does not report server refresh.".to_owned()
    };
    let status: Vec<&str> = data["catalogWarnings"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .chain([refreshed.as_str()]).filter(|value|!value.is_empty()).collect();
    overlay.model_status(&status.join(" · "));
    true
}

