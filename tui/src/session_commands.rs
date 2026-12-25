use crate::{paint::Transcript, rpc::RuntimeClient, rpc_events::wait_response};
use ox_protocol::ui::Intent;
use serde_json::{json, Value};

pub fn native_picker(profile: &ox_protocol::ui::HostProfile) -> bool {
    use ox_protocol::ui::{Capability, History};
    profile.has(Capability::Sessions)
        && profile.has(Capability::SessionPickerV1)
        && matches!(profile.history, History::Paged)
}

pub fn native_archive(profile: &ox_protocol::ui::HostProfile) -> bool {
    profile.has(ox_protocol::ui::Capability::SessionArchiveV1)
        && matches!(profile.history, ox_protocol::ui::History::Paged)
}

pub fn rename_native_selected(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    value: &str,
) -> Result<String, String> {
    let (session, name) = value.split_once('\t').ok_or("Invalid session rename selection")?;
    let id = client.send(Intent::SetSessionName { name: name.into(), session_path: Some(session.into()) })?;
    let response = wait_response(client, transcript, &id)?;
    native_rename_response(&response, name)
}

fn native_rename_response(response: &Value, name: &str) -> Result<String, String> {
    if response["success"] != true {
        return Err(response["error"].as_str().unwrap_or("Session rename failed").into());
    }
    let data = &response["data"];
    Ok(data["name"].as_str().map(str::to_owned).unwrap_or_else(|| ox_protocol::session_name::normalize(name)))
}

fn native_archive_mutation_response(response: &Value) -> Result<String, String> {
    if response["success"] != true {
        return Err(response["error"].as_str().unwrap_or("Session archive failed").into());
    }
    let data = &response["data"];
    Ok(data["message"].as_str().unwrap_or_default().to_owned())
}

pub fn import_native(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    input_path: &str,
) -> Result<Option<ox_protocol::ui::SessionReconnect>, String> {
    let id = client.send(Intent::ImportJsonl { input_path: input_path.into(), cwd: None })?;
    let response = wait_response(client, transcript, &id)?;
    reconnect_response(&response)
}

pub fn export_native(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    output_path: &str,
) -> Result<(), String> {
    let id = client.send(Intent::ExportJsonl { output_path: output_path.into() })?;
    let response = wait_response(client, transcript, &id)?;
    let data = archive_response(&response)?;
    transcript.record([format!("Session archive exported to: {}", data.path)]);
    Ok(())
}

fn archive_response(response: &Value) -> Result<ox_protocol::ui::SessionArchiveData, String> {
    if response["success"] != true {
        return Err(response["error"].as_str().unwrap_or("Session archive export failed").into());
    }
    let data: ox_protocol::ui::SessionArchiveData = serde_json::from_value(response["data"].clone())
        .map_err(|error| format!("Invalid session archive receipt: {error}"))?;
    Ok(data)
}

pub fn reconnect_response(
    response: &Value,
) -> Result<Option<ox_protocol::ui::SessionReconnect>, String> {
    if response["success"] != true {
        return Err(response["error"].as_str().unwrap_or("Session transition failed").into());
    }
    let data: ox_protocol::ui::SessionTransitionData =
        serde_json::from_value(response["data"].clone())
            .map_err(|error| format!("Invalid session transition: {error}"))?;
    if data.cancelled {
        return Ok(None);
    }
    Ok(data.reconnect)
}

pub fn native_resume_overlay(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
) -> Result<crate::selector::Overlay, String> {
    let mut listing = NativeListing::default();
    loop {
        let id = client.send(Intent::GetSessions { after: listing.after.clone(), limit: Some(100) })?;
        let response = wait_response(client, transcript, &id)?;
        if response["success"] != true {
            return Err(response["error"].as_str().unwrap_or("Session listing failed").into());
        }
        let page = serde_json::from_value(response["data"].clone())
            .map_err(|error| format!("Invalid session listing: {error}"))?;
        if !listing.extend(page)? { break; }
    }
    let all = crate::sessions::native_resume_items(listing.rows);
    let current = all.iter().filter(|item| item.copy == transcript.cwd).cloned().collect();
    Ok(crate::selector::Overlay::native_resume(current, all))
}

#[derive(Default)]
struct NativeListing {
    rows: Vec<ox_protocol::ui::SessionListEntry>,
    cursors: std::collections::BTreeSet<String>,
    after: Option<String>,
}
impl NativeListing {
    fn extend(&mut self, page: ox_protocol::ui::SessionListData) -> Result<bool, String> {
        if let Some(cursor) = &page.next_after {
            if !self.cursors.insert(cursor.clone()) {
                return Err("Session listing repeated its continuation cursor".into());
            }
        }
        self.rows.extend(page.sessions);
        self.after = page.next_after;
        Ok(self.after.is_some())
    }
}

pub fn label_entry(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    entry_id: &str,
    label: &str,
) -> Result<(), String> {
    let id = client.send(Intent::SetEntryLabel {
        entry_id: entry_id.to_owned(),
        label: label.to_owned(),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if response["success"] != true {
        return Err(response["error"]
            .as_str()
            .unwrap_or("entry label failed")
            .into());
    }
    Ok(())
}

pub fn delete_selected(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    path: &str,
) -> Result<String, String> {
    let native = matches!(client.profile().history, ox_protocol::ui::History::Paged);
    let id = client.send(Intent::DeleteSession {
        session_path: path.to_owned(),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if native { return native_archive_mutation_response(&response); }
    if response["success"] != true {
        return Err(response["error"]
            .as_str()
            .unwrap_or("session deletion failed")
            .into());
    }
    Ok(response
        .pointer("/data/message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned())
}

pub fn set_or_show_name(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    arg: &str,
) -> Result<(), String> {
    if arg.is_empty() {
        if transcript.session_name.is_empty() {
            transcript.show_warning("Usage: /name <name>");
        } else {
            transcript.record([format!("Session name: {}", transcript.session_name)]);
        }
        return Ok(());
    }
    let normalized = ox_protocol::session_name::normalize(arg);
    if normalized != arg {
        transcript.show_warning(&format!(
            "Session name was normalized from {} to {}",
            json!(arg),
            json!(normalized)
        ));
    }
    rename(client, transcript, None, &normalized)
}

pub fn rename_selected(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    value: &str,
) -> Result<(), String> {
    let (path, name) = value
        .split_once('\t')
        .ok_or("invalid session rename selection")?;
    if name.trim().is_empty() {
        return Ok(());
    }
    rename(client, transcript, Some(path), name)
}

fn rename(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    path: Option<&str>,
    name: &str,
) -> Result<(), String> {
    let id = client.send(Intent::SetSessionName {
        name: name.to_owned(),
        session_path: path.map(str::to_owned),
    })?;
    let response = wait_response(client, transcript, &id)?;
    if response["success"] != true {
        transcript.apply_response(&response);
        return Ok(());
    }
    let name = response
        .pointer("/data/name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| ox_protocol::session_name::normalize(name));
    if path.is_none()
        || response
            .pointer("/data/currentSession")
            .and_then(Value::as_bool)
            == Some(true)
    {
        transcript.session_name = name.clone();
    }
    transcript.show_status(&format!("Session name set: {name}"));
    Ok(())
}

