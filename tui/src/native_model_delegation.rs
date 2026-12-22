use crate::{paint::Transcript, rpc::RuntimeClient, rpc_events::wait_response};
use ox_protocol::ui::Intent;
use serde_json::Value;

const UNCONFIRMED: &str = "Model-control grant is unconfirmed; no request was retried";

#[derive(Clone)]
struct Target { session: String, generation: u64 }

impl Target {
    fn capture(transcript: &Transcript) -> Self {
        Self { session: transcript.session_id.clone(), generation: transcript.session_generation }
    }
}

pub(crate) fn grant_current(client: &mut RuntimeClient, transcript: &mut Transcript) -> Result<(), String> {
    let target = Target::capture(transcript);
    grant_with(&target, |intent| {
        let id = client.send(intent).map_err(|_| UNCONFIRMED.to_owned())?;
        let response = wait_response(client, transcript, &id).map_err(|_| UNCONFIRMED.to_owned())?;
        Ok(response)
    })
}

fn grant_with(target: &Target, mut request: impl FnMut(Intent) -> Result<Value, String>) -> Result<(), String> {
    let receipt = request(Intent::DelegateModelControls {
        session_id: target.session.clone(), session_generation: target.generation,
    })?;
    if receipt["success"] != true {
        return Err(UNCONFIRMED.into());
    }
    Ok(())
}

