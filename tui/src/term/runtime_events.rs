use crate::{
    commands::flush_compaction_queue, host_surfaces::Surfaces, paint::Transcript,
    rpc::RuntimeClient,
};
use ox_protocol::ui::{Intent, Signal};
use serde_json::Value;

pub(super) fn drain_rpc_with_setup(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    scroll: &mut usize,
    dirty: &mut bool,
    prev_frame: &mut Vec<String>,
    mut surfaces: Surfaces<'_>,
    mut paged: Option<&mut crate::history::PagedCursor>,
    mut setup: Option<&mut crate::native_runtime_setup::NativeOxSetup>,
) -> Result<(), String> {
    for _ in 0..128 {
        let event = match client.try_event() {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(error) => {
                transcript.flush_deltas();
                return Err(error);
            }
        };
        if setup
            .as_deref_mut()
            .is_some_and(|setup| setup.on_event(&event, client))
        {
            *dirty = true;
            continue;
        }
        let signal = Signal::from_value(event);
        if let Signal::Response(response) = &signal {
            if crate::model_picker::receive(transcript, &response.raw) {
                *dirty = true;
                continue;
            }
        }
        let compaction_end = if let Signal::CompactionEnd(event) = &signal {
            Some((
                event.get("willRetry").and_then(Value::as_bool) == Some(true),
                event["willContinue"] != false,
            ))
        } else {
            None
        };
        let settled = matches!(signal, Signal::AgentSettled);
        let (streaming, is_delta) = apply_rpc(transcript, signal, prev_frame);
        if let Some((will_retry, will_continue)) = compaction_end {
            if !transcript.streaming || will_continue {
                flush_compaction_queue(client, transcript, will_retry)?;
            }
        } else if settled {
            if transcript.refresh_model_after_turn && client.send(Intent::GetState).is_ok() {
                transcript.refresh_model_after_turn = false;
            }
            flush_compaction_queue(client, transcript, false)?;
            if let Some(cursor) = paged.as_deref_mut() {
                transcript.history_refresh_pending = false;
                crate::history::pull(client, transcript, cursor)?;
            }
        }
        if streaming {
            *scroll = 0;
        }
        if !is_delta {
            *dirty = true;
        }
    }
    if std::mem::take(&mut transcript.history_refresh_pending) {
        if let Some(cursor) = paged.as_deref_mut() {
            crate::history::pull(client, transcript, cursor)?;
            *dirty = true;
            prev_frame.clear();
        }
    }
    let parked = transcript.take_host_surfaces();
    if !parked.is_empty() {
        for signal in &parked {
            surfaces.apply(signal, transcript);
        }
        *dirty = true;
    }
    Ok(())
}

pub(super) fn drain_rpc_background(
    client: &mut RuntimeClient,
    transcript: &mut Transcript,
    scroll: &mut usize,
    mut paged: Option<&mut crate::history::PagedCursor>,
) -> Result<bool, String> {
    let mut moved = false;
    let mut ignored = Vec::new();
    for _ in 0..128 {
        let event = match client.try_event() {
            Ok(Some(event)) => event,
            Ok(None) => break,
            Err(error) => {
                transcript.flush_deltas();
                return Err(error);
            }
        };
        moved = true;
        let signal = Signal::from_value(event);
        let compaction_end = if let Signal::CompactionEnd(event) = &signal {
            Some((
                event.get("willRetry").and_then(Value::as_bool) == Some(true),
                event["willContinue"] != false,
            ))
        } else {
            None
        };
        let settled = matches!(signal, Signal::AgentSettled);
        let (streaming, _) = apply_rpc(transcript, signal, &mut ignored);
        if let Some((will_retry, will_continue)) = compaction_end {
            if !transcript.streaming || will_continue {
                flush_compaction_queue(client, transcript, will_retry)?;
            }
        } else if settled {
            if transcript.refresh_model_after_turn && client.send(Intent::GetState).is_ok() {
                transcript.refresh_model_after_turn = false;
            }
            flush_compaction_queue(client, transcript, false)?;
            if let Some(cursor) = paged.as_deref_mut() {
                transcript.history_refresh_pending = false;
                crate::history::pull(client, transcript, cursor)?;
            }
        }
        if streaming {
            *scroll = 0;
        }
    }
    if std::mem::take(&mut transcript.history_refresh_pending) {
        if let Some(cursor) = paged.as_deref_mut() {
            crate::history::pull(client, transcript, cursor)?;
            moved = true;
        }
    }
    if transcript.has_pending_stream() {
        transcript.flush_deltas();
        moved = true;
    }
    Ok(moved)
}

pub(super) fn apply_rpc(
    transcript: &mut Transcript,
    signal: impl Into<Signal>,
    prev_frame: &mut Vec<String>,
) -> (bool, bool) {
    match signal.into() {
        Signal::Response(response) => {
            if response.command == "btw" && transcript.side_response_id.as_deref() == Some(response.id.as_str()) {
                transcript.side_response_id=None;
                transcript.side_response=Some(response.raw);
                return (false,false);
            }
            if response.command == "plan" && transcript.plan_response_id.as_deref() == Some(response.id.as_str()) {
                transcript.plan_response_id=None;
                transcript.plan_response=Some(response.raw);
                return (false,false);
            }
            if response.command == "agent"
                && transcript.role_response_id.as_deref() == Some(response.id.as_str())
            {
                transcript.flush_deltas();
                transcript.role_response_id = None;
                transcript.role_response = Some(response.raw);
                return (false, false);
            }
            if response.command == "agent" {
                if transcript.management_responses.len() == 32 {
                    transcript.management_responses.pop_front();
                }
                transcript
                    .management_responses
                    .push_back(response.raw.clone());
            }
            transcript.flush_deltas();
            if response.raw.get("success").and_then(Value::as_bool) == Some(false) {
                transcript.apply_response(&response.raw);
                prev_frame.clear();
            } else if matches!(
                response.command.as_str(),
                "get_state"
                    | "steer"
                    | "follow_up"
                    | "submit_queued"
                    | "get_skills"
                    | "get_templates"
                    | "bash"
                    | "abort_bash"
                    | "navigate_tree"
                    | "handoff"
            ) {
                transcript.apply_response(&response.raw);
            }
            (false, false)
        }
        signal => {
            let is_streaming = matches!(
                signal,
                Signal::MessageStart(_)
                    | Signal::MessageUpdate(_)
                    | Signal::MessageEnd(_)
                    | Signal::AgentStart
                    | Signal::TurnStart
            );
            let is_delta = transcript.apply_stream(signal);
            (is_streaming, is_delta)
        }
    }
}

#[must_use]
pub(super) fn abort_rpc_for(transcript: &Transcript) -> Option<&'static str> {
    if transcript.is_compacting() {
        Some("abort_compaction")
    } else if transcript.is_retrying() {
        Some("abort_retry")
    } else if transcript.streaming {
        Some("abort")
    } else if transcript.bash_running {
        Some("abort_bash")
    } else {
        None
    }
}
