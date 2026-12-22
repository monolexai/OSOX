use super::*;
use crate::management::{Action, ActionKind, Attention, Outcome};
use crate::management::form::{Draft, Event as FormEvent};
use canonical_core::session_control as canonical;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct State {
    connected: bool,
    pending: Vec<Attention>,
    open: bool,
    editor: Option<Editor>,
    retained: Vec<Editor>,
    canonical_live: Option<BTreeSet<String>>,
    coverage_complete: Option<bool>,
    closed_requests: BTreeSet<String>,
    binding: Option<canonical::BindingRef>,
    reservations: BTreeMap<String, canonical::ResponseReservation>,
}
struct Editor { action: Action, draft: Draft, awaiting: bool, uncertain: bool, notice: String,
    opened_at: std::time::Instant,
    reservation: Option<canonical::ResponseReservation>, binding: Option<canonical::BindingRef> }

fn reservation_notice(reservation: &canonical::ResponseReservation) -> String {
    format!("Response {} is already reserved; answers are read-only · r queries the original result", reservation.operation_id)
}

impl State {
    pub(super) fn waiting(&self) -> bool { self.pending.iter().any(|attention| !self.closed_requests.contains(&attention.request_id)) }
    pub(super) fn awaiting(&self) -> bool { self.editor.iter().chain(self.retained.iter()).any(|editor| editor.awaiting) }
    pub(super) fn open(&self) -> bool { self.open && self.editor.is_some() }
    fn current(&self) -> bool {
        self.connected && self.editor.as_ref().is_some_and(|editor|
            editor.reservation.is_none() && editor.action.attention.as_ref().is_some_and(|attention|
                self.pending.contains(attention) && !self.closed_requests.contains(&attention.request_id)
                    && attention.response_form.as_ref().is_none_or(|form|
                        form.deadline_ms().is_none_or(|deadline|deadline>chrono::Utc::now().timestamp_millis().max(0) as u64))
                    && !self.reservations.contains_key(&attention.request_id)
                    && self.canonical_live.as_ref().is_none_or(|live| live.contains(&attention.request_id))))
    }
    pub(super) fn observe_binding(&mut self, binding: &canonical::BindingRef) {
        if self.binding.as_ref().is_some_and(|old| old != binding) {
            self.canonical_live = Some(BTreeSet::new());
            self.coverage_complete = Some(false);
        }
        self.binding = Some(binding.clone());
    }
    pub(super) fn canonical_pending(&mut self, pending: &[canonical::PendingRequest], complete: bool) {
        self.coverage_complete = Some(complete);
        self.canonical_live = Some(pending.iter().filter(|request| request.complete).map(|request| request.instance_id.clone()).collect());
        let reservations = pending.iter().filter(|request| !self.closed_requests.contains(&request.instance_id)).filter_map(|request| request.response_reservation.clone()
            .map(|reservation| (request.instance_id.clone(), reservation)));
        if complete { self.reservations = reservations.collect(); }
        else { self.reservations.extend(reservations); }
        if let Some(editor) = self.editor.as_mut() {
            if let Some(reservation) = editor.action.attention.as_ref().and_then(|attention| self.reservations.get(&attention.request_id)) {
                editor.reservation = Some(reservation.clone());
                editor.uncertain = true;
                editor.notice = reservation_notice(reservation);
                editor.draft.invalidate_view();
            }
        }
    }
    pub(super) fn has_original(&self, id: &str) -> bool {
        self.reservations.values().any(|reservation| reservation.operation_id == id)
            || self.editor.iter().chain(self.retained.iter()).any(|editor|
                editor.reservation.as_ref().is_some_and(|reservation| reservation.operation_id == id)
                    || ((editor.awaiting || editor.uncertain) && editor.action.request_id == id))
    }
    pub(super) fn original_failed(&mut self, id: &str, reason: &str) {
        for editor in self.editor.iter_mut().chain(self.retained.iter_mut()) {
            if editor.reservation.as_ref().is_some_and(|reservation| reservation.operation_id == id) {
                editor.awaiting = false;
                editor.uncertain = true;
                editor.notice = format!("{reason}; the original response remains reserved · r queries its result");
            }
        }
    }
    pub(super) fn original_receipt(&mut self, receipt: &canonical::OperationReceipt) {
        if let Some(resolution) = &receipt.request_resolution {
            let known = self.pending.iter().any(|attention| attention.request_id == resolution.instance_id)
                || self.canonical_live.as_ref().is_some_and(|live| live.contains(&resolution.instance_id))
                || self.editor.iter().chain(self.retained.iter()).any(|editor|
                    editor.action.attention.as_ref().is_some_and(|attention| attention.request_id == resolution.instance_id));
            let exact = self.binding.as_ref() == Some(&receipt.binding)
                || self.reservations.get(&resolution.instance_id).is_some_and(|reservation|
                    reservation.operation_id == receipt.operation_id && reservation.binding == receipt.binding)
                || self.editor.iter().chain(self.retained.iter()).any(|editor|
                    editor.action.attention.as_ref().is_some_and(|attention| attention.request_id == resolution.instance_id)
                        && (editor.reservation.as_ref().is_some_and(|reservation|
                            reservation.operation_id == receipt.operation_id && reservation.binding == receipt.binding)
                            || (editor.action.request_id == receipt.operation_id && editor.binding.as_ref() == Some(&receipt.binding))));
            if known && exact {
                self.closed_requests.insert(resolution.instance_id.clone());
                self.reservations.remove(&resolution.instance_id);
                if let Some(editor) = self.editor.as_mut().filter(|editor| editor.action.attention.as_ref()
                    .is_some_and(|attention| attention.request_id == resolution.instance_id)) {
                    editor.awaiting = false;
                    editor.notice = "Question closed; the winning response remains unknown. /control-status queries the original result".into();
                    self.open = false;
                }
            }
        }
        let action = self.editor.iter().chain(self.retained.iter()).find(|editor|
            editor.reservation.as_ref().is_some_and(|reservation|
                reservation.operation_id == receipt.operation_id && reservation.binding == receipt.binding)
                || (editor.action.request_id == receipt.operation_id && editor.binding.as_ref() == Some(&receipt.binding)))
            .map(|editor| editor.action.clone());
        let Some(action) = action else { return };
        let closed = receipt.request_resolution.as_ref().is_some_and(|resolution|
            action.attention.as_ref().is_some_and(|attention| attention.request_id == resolution.instance_id));
        if closed {
            if let Some(attention) = &action.attention { self.reservations.remove(&attention.request_id); }
        }
        let outcome = if receipt.phase == canonical::Phase::Settled && receipt.outcome == Some(canonical::Outcome::Refused) {
            if let Some(attention) = &action.attention {
                if self.reservations.get(&attention.request_id).is_some_and(|reservation| reservation.operation_id == receipt.operation_id) {
                    self.reservations.remove(&attention.request_id);
                }
            }
            for editor in self.editor.iter_mut().chain(self.retained.iter_mut()) {
                if editor.reservation.as_ref().is_some_and(|reservation|
                    reservation.operation_id == receipt.operation_id && reservation.binding == receipt.binding) { editor.reservation = None; }
            }
            Outcome::Rejected
        } else if receipt.phase == canonical::Phase::Settled && receipt.outcome == Some(canonical::Outcome::Succeeded)
            && receipt.evidence >= canonical::Evidence::NativeAccepted { Outcome::Accepted }
        else { Outcome::Unknown };
        let message = if closed {
                format!("Question closed; the winning response is unconfirmed. {}", receipt.detail)
            } else { receipt.detail.clone() };
        self.receipt(&action.request_id, crate::management::Receipt { target: action.target, action: ActionKind::Respond,
            outcome, message, owner_receipt: Some(receipt.operation_id.clone()) });
    }
    pub(super) fn update(&mut self, connected: bool, pending: Vec<Attention>) {
        self.connected = connected;
        self.pending = pending;
        self.closed_requests.retain(|id| self.pending.iter().any(|attention| &attention.request_id == id)
            || self.editor.iter().chain(self.retained.iter()).any(|editor|
                editor.action.attention.as_ref().is_some_and(|attention| &attention.request_id == id)));
        if !self.current() {
            if let Some(editor) = &mut self.editor {
                editor.draft.invalidate_view();
                editor.notice = if editor.action.attention.as_ref().is_some_and(|attention| self.closed_requests.contains(&attention.request_id)) {
                    "Question closed; the winning response remains unconfirmed. Original result remains queryable".into()
                }
                    else if let Some(reservation) = &editor.reservation { reservation_notice(reservation) }
                    else if connected && self.coverage_complete == Some(false) {
                        "Partial interaction observation; this request's freshness is unconfirmed. Answers retained".into()
                    }
                    else if connected { "This request changed or was settled; Esc returns to Chat".into() }
                    else { "Reconnecting; answers retained, sending is unavailable".into() };
            }
        }
    }
    fn begin(&mut self) -> Result<(), String> {
        if !self.connected { return Err("The interaction owner is reconnecting".into()); }
        let attention = self.pending.iter().find(|attention|
            !self.closed_requests.contains(&attention.request_id)
                && self.canonical_live.as_ref().is_none_or(|live| live.contains(&attention.request_id))).cloned();
        if attention.is_none() && self.coverage_complete == Some(false) && self.editor.as_ref().is_some_and(|editor|
            editor.action.attention.as_ref().is_some_and(|attention| !self.closed_requests.contains(&attention.request_id))) {
            self.open = true;
            return Ok(());
        }
        let attention = attention.ok_or_else(|| if self.coverage_complete == Some(false) {
            "No complete request is available in this partial observation yet".to_owned()
        } else { "This Chat has no pending interaction".to_owned() })?;
        let reservation = self.reservations.get(&attention.request_id).cloned();
        if self.editor.as_ref().is_some_and(|editor| editor.binding == self.binding && editor.action.attention.as_ref() == Some(&attention)) {
            self.open = true;
            return Ok(());
        }
        if self.editor.iter().chain(self.retained.iter()).any(|editor| editor.awaiting
            && editor.action.attention.as_ref().is_some_and(|old| old.request_id == attention.request_id)) {
            return Err("The original response receipt for this request is still pending".into());
        }
        self.retained.retain(|editor|(editor.uncertain||editor.awaiting)
            && editor.action.attention.as_ref().is_none_or(|attention| !self.closed_requests.contains(&attention.request_id)));
        let form = attention.response_form.clone().ok_or("The request has no supported response form")?;
        let id = format!("response-{}", uuid::Uuid::new_v4().simple());
        let mut draft = Draft::new(form.clone(), id.clone(), &attention.request_id)?;
        if let Some(previous)=self.editor.take() {
            let same=previous.action.attention.as_ref().is_some_and(|old|
                old.target.provider==attention.target.provider&&old.target.flavor==attention.target.flavor
                &&old.target.session_id==attention.target.session_id&&old.request_id==attention.request_id
                &&old.response_form.as_ref()==Some(&form));
            if same&&!previous.uncertain&&!previous.awaiting {
                draft=previous.draft;
                draft.rebind_unsent(id.clone())?;
            }else if (previous.uncertain||previous.awaiting) && previous.action.attention.as_ref().is_none_or(|attention| !self.closed_requests.contains(&attention.request_id)) {
                self.retained.push(previous);
            }
        }
        let action = Action { request_id:id,target:attention.target.clone(),action:ActionKind::Respond,
            expected_generation:Some(attention.connection_id.clone()),expected_turn_id:attention.turn_id.clone(),
            target_operation_id:None,continuation:None,attention:Some(attention),text:None,role:None };
        let notice=reservation.as_ref().map(reservation_notice).unwrap_or_else(|| self.retained.last()
            .map(|editor|format!("Previous response {} is unconfirmed · F6 queries its receipt",editor.action.request_id)).unwrap_or_default());
        self.editor = Some(Editor {action,draft,awaiting:false,uncertain:reservation.is_some(),notice,reservation,
            binding:self.binding.clone(),opened_at:std::time::Instant::now()});
        self.open = true;
        Ok(())
    }
    pub(super) fn receipt(&mut self, operation: &str, receipt: crate::management::Receipt) {
        if let Some(previous)=self.retained.iter_mut().find(|editor|editor.action.request_id==operation
            &&editor.action.target==receipt.target&&receipt.action==ActionKind::Respond) {
            if receipt.outcome == Outcome::Rejected && previous.reservation.as_ref().is_some_and(|reservation| reservation.operation_id == operation) {
                previous.reservation = None;
                self.reservations.retain(|_, reservation| reservation.operation_id != operation);
            }
            previous.awaiting=false;
            previous.uncertain=receipt.outcome==Outcome::Unknown;
            previous.notice=receipt.message;
            if let Some(editor)=self.editor.as_mut(){editor.notice=format!("Previous response {operation}: {}",previous.notice);}
            return;
        }
        let Some(editor) = self.editor.as_mut().filter(|editor| editor.action.request_id == operation
            && editor.action.target == receipt.target && receipt.action == ActionKind::Respond) else { return; };
        editor.awaiting = false;
        editor.notice = receipt.message;
        match receipt.outcome {
            Outcome::Accepted | Outcome::Completed => { self.open = false; self.editor = None; },
            Outcome::Rejected => {
                if editor.reservation.as_ref().is_some_and(|reservation| reservation.operation_id == operation) {
                    editor.reservation = None;
                    self.reservations.retain(|_, reservation| reservation.operation_id != operation);
                }
                if editor.action.attention.as_ref().is_some_and(|attention| self.closed_requests.contains(&attention.request_id)) {
                    editor.uncertain = false;
                    return;
                }
                let id = format!("response-{}", uuid::Uuid::new_v4().simple());
                editor.action.request_id = id.clone();
                editor.action.text = None;
                editor.uncertain=false;
                editor.draft.refused(id);
            },
            Outcome::Unknown => {
                editor.uncertain = true;
                if editor.action.attention.as_ref().is_some_and(|attention| self.closed_requests.contains(&attention.request_id)) {
                    editor.notice = format!("Question closed; winning response unknown. {}", editor.notice);
                }
                editor.notice.push_str(" · r queries the original receipt; Esc closes");
            },
        }
    }
}

impl UiLoop {
    pub(super) fn bound_interaction_open(&self) -> bool {
        self.bound.as_ref().is_some_and(|bound| bound.interactions.open())
    }
    pub(super) fn open_bound_interaction(&mut self) {
        let result = self.bound.as_mut().ok_or("No Chat is bound".to_string())
            .and_then(|bound| bound.interactions.begin());
        if let Err(reason) = result { self.transcript.show_warning(&reason); }
        self.dirty = true;
    }
    pub(super) fn bound_interaction_event(&mut self, event: Event) -> Result<Option<i32>, String> {
        let Some(bound) = self.bound.as_mut() else { return Ok(None); };
        if matches!(&event,Event::Key(key) if key.code==KeyCode::F(6)&&key.kind!=KeyEventKind::Release) {
            if let Some(previous)=bound.interactions.retained.iter_mut().rev().find(|editor|editor.uncertain&&!editor.awaiting) {
                let result = if let Some(reservation) = &previous.reservation { bound.chat.query_operation(reservation.operation_id.clone()) }
                    else { bound.chat.query_response(previous.action.clone()) };
                match result {
                    Ok(())=>previous.awaiting=true,
                    Err(reason)=>previous.notice=reason,
                }
            }
            self.dirty=true;return Ok(None);
        }
        let current = bound.interactions.current();
        let Some(editor) = bound.interactions.editor.as_mut() else { return Ok(None); };
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
        match event {
            Event::Resize(..) => editor.draft.invalidate_view(),
            Event::Paste(text) if !editor.awaiting && current => {
                if let Err(reason) = editor.draft.paste(&text) { editor.notice = reason; }
            },
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if key.code!=KeyCode::Esc && editor.action.attention.as_ref().is_some_and(|attention|attention.kind=="approval")
                    && editor.opened_at.elapsed()<std::time::Duration::from_millis(300) {
                    editor.notice="Approval input is arming; choose an option, then review with F2".into();
                    self.dirty=true;return Ok(None);
                }
                if key.code == KeyCode::Esc && (editor.awaiting || editor.uncertain || !current) {
                    bound.interactions.open = false;
                } else if editor.uncertain && key.code == KeyCode::Char('r') {
                    let result = if let Some(reservation) = &editor.reservation { bound.chat.query_operation(reservation.operation_id.clone()) }
                        else { bound.chat.query_response(editor.action.clone()) };
                    match result {
                        Ok(()) => editor.awaiting = true,
                        Err(reason) => editor.notice = reason,
                    }
                } else if !editor.awaiting && current && !editor.uncertain {
                    match editor.draft.key(key, now) {
                        Ok(FormEvent::Close) => bound.interactions.open = false,
                        Ok(FormEvent::Submit) => match editor.draft.payload(now) {
                            Ok(payload) => {
                                editor.action.text = Some(payload);
                                match bound.chat.respond(editor.action.clone()) {
                                    Ok(()) => { editor.draft.mark_submitted(); editor.awaiting = true;
                                        editor.notice = "Waiting for the original response receipt".into(); },
                                    Err(reason) => editor.notice = reason,
                                }
                            },
                            Err(reason) => editor.notice = reason,
                        },
                        Ok(FormEvent::Stay) => {},
                        Err(reason) => editor.notice = reason,
                    }
                }
            },
            _ => {},
        }
        self.dirty = true;
        Ok(None)
    }
    pub(super) fn bound_interaction_rows(&mut self, chrome: &compose::FooterChrome) -> Option<Vec<String>> {
        let width = self.view.main_width();
        let work = compose::work_rectangle(&self.transcript,"",0,None,None,
            crate::settings::autocomplete_max_visible(),width,usize::from(self.view.rows),chrome);
        let state = &mut self.bound.as_mut()?.interactions;
        if !state.open { return None; }
        let editor = state.editor.as_mut()?;
        let notice = if state.coverage_complete == Some(false) {
            format!("{} · Partial observation; other requests may still be pending", editor.notice)
        } else { editor.notice.clone() };
        Some(editor.draft.rows(&editor.action,&notice,width,
            usize::from(self.view.rows).saturating_sub(work.view.height)))
    }
}

