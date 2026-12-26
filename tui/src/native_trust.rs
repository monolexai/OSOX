use crate::{paint::Transcript, selector::{Item, Overlay}};
use ox_protocol::ui::{Capability, History, HostProfile};
use serde_json::Value;
use std::path::Path;

#[derive(Debug)]
pub struct Observation {
    session: String,
    cwd: String,
    trusted: bool,
    accepted_inputs: String,
}

pub fn required(profile: &HostProfile) -> bool {
    matches!(profile.history, History::Paged) && profile.has(Capability::Resources)
}

fn decode(transcript: &Transcript, data: &Value) -> Result<Observation, String> {
    let session=data["sessionId"].as_str().filter(|s| !s.is_empty())
        .ok_or("Native trust observation omitted session identity")?;
    if session!=transcript.session_id {
        return Err("Native trust observation belongs to a different session or generation".into());
    }
    let cwd=data["cwd"].as_str()
        .ok_or("Native trust observation omitted canonical CWD")?;
    let trusted=data["trusted"].as_bool().ok_or("Native trust observation omitted decision")?;
    let accepted_inputs=data["acceptedInputs"].as_str().ok_or("Native trust observation omitted accepted-input policy")?;
    Ok(Observation {session:session.into(),cwd:cwd.into(),trusted,accepted_inputs:accepted_inputs.into()})
}

pub fn observe_catalog(transcript: &mut Transcript, data: &Value) {
    if data["observationOnly"]==true {
        if let Ok(observation)=decode(transcript,data) { transcript.native_trust=Some(observation); }
    }
}

pub fn accept_mutation(transcript: &mut Transcript, data: &Value) -> Result<(), String> {
    let observation=decode(transcript,data)?;
    transcript.native_trust=Some(observation);
    Ok(())
}

fn current(transcript: &Transcript) -> Result<&Observation, String> {
    transcript.native_trust.as_ref().filter(|o| o.session==transcript.session_id)
        .ok_or_else(|| "Native project trust is not observed for this session; reload resources before changing trust".into())
}

pub fn overlay(transcript: &Transcript) -> Result<Overlay, String> {
    let observation=current(transcript)?;
    let cwd=Path::new(&observation.cwd);
    let mut items=vec![Item {value:"trust".into(),label:"Trust".into(),description:observation.cwd.clone(),..Default::default()}];
    if let Some(parent)=cwd.parent().filter(|parent| *parent!=cwd) {
        items.push(Item {value:"trust-parent".into(),label:format!("Trust parent folder ({})",parent.display()),description:parent.display().to_string(),..Default::default()});
    }
    items.push(Item {value:"untrust".into(),label:"Do not trust".into(),description:observation.cwd.clone(),..Default::default()});
    Ok(Overlay::trust_native(items,&observation.cwd,observation.trusted,&observation.accepted_inputs))
}

pub fn summary(transcript: &Transcript) -> Result<String, String> {
    let observation=current(transcript)?;
    Ok(format!("{}: {}; {}",observation.cwd,if observation.trusted {"trusted"}else{"untrusted"},observation.accepted_inputs))
}

