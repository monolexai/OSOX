use super::*;
use crate::terminal_source::ChatCommandFailure;
use crate::sdk_output::{ControlAssociation, ControlState, CanonicalSource};
use canonical_core::controls::{Catalog, Control, Input, Invocation, Receipt, Role, Status};
use canonical_core::session_control::{self as canonical, Availability, Snapshot};
use std::collections::{BTreeMap, BTreeSet};
#[path="native_settings.rs"]
mod native_settings;
#[path="prompt_settings.rs"]
mod prompt_settings;

const DISCOVERY_STANDS: Duration = Duration::from_secs(365 * 24 * 3600);
const OPEN: &str = "\u{1e}runtime-open:";
const INVOKE: &str = "\u{1e}runtime-invoke:";
const TEXT: &str = "\u{1e}runtime-text:";
const RELATED: &str = "\u{1e}runtime-related:";
const NOTICES: &str = "\u{1e}runtime-notices";
const OPERATION: &str = "\u{1e}runtime-operation:";
const ORIGINAL_RELATED: &str = "\u{1e}runtime-original-related:";
const SETTINGS_FIELD: &str = "\u{1e}runtime-settings-field:";
const SETTINGS_PICK: &str = "\u{1e}runtime-settings-pick:";
const SETTINGS_APPLY: &str = "\u{1e}runtime-settings-apply:";
const SEPARATOR: char = '\u{1f}';

#[derive(Default)]
pub(super) struct State {
    settings: Option<native_settings::Form>,
    staging_settings: bool,
    supported: Option<bool>,
    sdk: ControlState,
    catalog: Option<Catalog>,
    asked: Option<(u64, Instant)>,
    refresh: Option<Instant>,
    stale: bool,
    looked: bool,
    unavailable: Option<String>,
    wanted: Option<(String, Option<Draft>)>,
    pending: BTreeMap<u64, Pending>,
    modal: Option<(String, String)>,
    origin: Option<Draft>,
    last: Option<(String, Receipt)>,
    wanted_role: Option<Role>,
    canonical: Option<Snapshot>,
    unsupported_requests: Vec<String>,
    automatic: Option<(canonical::BindingRef, Option<String>)>,
    automatic_closed: bool,
    originals: BTreeMap<String, crate::terminal_source::RetainedControlOperation>,
    resolved: std::collections::VecDeque<String>,
    original_related: Option<(String, Vec<canonical::RelatedSession>)>,
    history: std::collections::VecDeque<String>,
}
#[derive(Clone)]
pub(super) struct Draft { revision: u64, text: String }

impl Draft {
    pub(super) fn of(input: &LineEditor) -> Self {
        Self { revision: input.content_revision, text: input.as_str().into() }
    }

    pub(super) fn sent(self, input: &mut LineEditor, history: &mut History) -> Self {
        if input.content_revision == self.revision && input.as_str() == self.text { input.clear(); }
        history.push(&self.text);
        Self { revision: input.content_revision, text: self.text }
    }

    pub(super) fn give_back(self, input: &mut LineEditor) -> Self {
        if input.is_empty() && input.content_revision == self.revision { input.set(self.text.clone()); }
        Self { revision: input.content_revision, text: self.text }
    }
}

struct Pending { id: u64, invocation: Invocation, title: String, chosen: Option<String>, role: Role,
    origin: Option<Draft>, at: Instant, unknown: bool,
    selection: crate::sidebar::SessionId, selector: String, binding: Option<canonical::BindingRef>,
    effects: Vec<(canonical::Scope, String)> }

impl Pending {
    fn conflicts(&self, selector: &str, binding: Option<&canonical::BindingRef>, control: &Control,
        effects: &[(canonical::Scope, String)]) -> bool {
        self.selector == selector && self.binding.as_ref() == binding
            && (self.invocation.control_id == control.id
                || (matches!(self.role, Role::Model | Role::Reasoning) && matches!(control.role, Role::Model | Role::Reasoning))
                || self.effects.iter().any(|effect| effects.contains(effect)))
    }
}
pub(super) struct ReviewedCancel {
    pub target: canonical::CancelTarget,
    pub options_revision: String,
}

fn attention<'a>(snapshot: &'a Snapshot, unsupported: &[String]) -> Option<&'a canonical::PendingRequest> {
    let pending = snapshot.parts.pending.value.as_ref()?;
    pending.iter().find(|request| !request.complete || request.affinity == canonical::ResponseAffinity::ExternalOnly
        || unsupported.contains(&request.instance_id))
        .or_else(|| pending.first())
}

impl State {
    pub(super) fn selection_association(&self)->Option<ControlAssociation> {self.sdk.current().cloned()}
    fn settle_discovery_view(&mut self) -> bool {
        let wanted = self.wanted.take().is_some();
        let role = self.wanted_role.take().is_some();
        wanted || role
    }
    pub(super) fn native_control_discovery_cancelled(&mut self) { self.settle_discovery_view(); }
    fn resolved(&mut self, operation_id: &str) {
        self.originals.remove(operation_id);
        if !self.resolved.iter().any(|id| id == operation_id) {
            if self.resolved.len() >= 256 { self.resolved.pop_front(); }
            self.resolved.push_back(operation_id.into());
        }
    }
    fn bound_history(&mut self) {
        self.history.retain(|id| self.originals.get(id).is_some_and(|original| original.request_resolution.is_some()));
        for id in self.originals.iter().filter(|(_, original)| original.request_resolution.is_some()).map(|(id, _)| id) {
            if !self.history.contains(id) { self.history.push_back(id.clone()); }
        }
        while self.history.len() > 64 {
            if let Some(id) = self.history.pop_front() { self.originals.remove(&id); }
        }
    }
    pub(super) fn reviewed_cancel(&self) -> Option<ReviewedCancel> {
        let snapshot = self.canonical.as_ref()?;
        let capability = snapshot.capability(canonical::ActionId::Cancel)?;
        let target = if capability.cancel_targets.contains(&canonical::CancelTargetKind::Turn) {
            canonical::CancelTarget::Turn { handle: snapshot.parts.activity.value.as_ref()
                .filter(|_| snapshot.parts.activity.ready()).and_then(|activity| activity.turn.clone())? }
        } else if capability.cancel_targets.contains(&canonical::CancelTargetKind::Session) {
            canonical::CancelTarget::Session { handle: snapshot.binding.native_session_id.clone()? }
        } else { return None; };
        Some(ReviewedCancel { target, options_revision: capability.descriptor_revision.clone() })
    }
    pub(super) fn has_originals(&self) -> bool { !self.originals.is_empty() }
    pub(super) fn read_again(&mut self) {
        if self.asked.is_none() { self.refresh = None; }
    }

    pub(super) fn reset_observation(&mut self) {
        if self.sdk.seen() {
            self.retire_sdk_observation();
            self.asked = None;
            return;
        }
        let originals = std::mem::take(&mut self.originals);
        let history = std::mem::take(&mut self.history);
        let resolved = std::mem::take(&mut self.resolved);
        let pending = std::mem::take(&mut self.pending);
        *self = Self { originals, history, resolved, pending, ..Self::default() };
    }
    pub(super) fn retire_sdk_observation(&mut self) -> bool {
        if !self.sdk.seen() { return false; }
        self.sdk.retire();
        let overlay = self.modal.take().is_some();
        self.catalog = None;
        self.canonical = None;
        self.settings = None;
        self.origin = None;
        self.wanted = None;
        self.wanted_role = None;
        self.refresh = None;
        self.unavailable = Some("SDK control binding is unavailable; refresh this session's controls".into());
        for pending in self.pending.values_mut() { pending.unknown = true; }
        overlay
    }
    pub(super) fn canonical(&self) -> bool { self.canonical.is_some() }
    pub(super) fn typed(&self) -> bool {
        self.canonical.as_ref().is_some_and(|snapshot| snapshot.binding.mode == canonical::BindingMode::PtyOnly)
    }
    pub(super) fn fallback(&mut self) {
        self.automatic_closed = false;
        self.automatic = self.canonical.as_ref().map(|snapshot| {
            let local = snapshot.parts.input.value.as_ref().is_some_and(|input|
                input.observation.state == canonical_core::terminal::InputState::Unrecognized
                    || matches!(input.observation.native_kind, Some(canonical_core::terminal::NativeKind::Authentication
                        | canonical_core::terminal::NativeKind::Update | canonical_core::terminal::NativeKind::Picker
                        | canonical_core::terminal::NativeKind::Draft)));
            (snapshot.binding.reference.clone(), (!local).then(|| attention(snapshot, &self.unsupported_requests))
                .flatten().map(|pending| pending.instance_id.clone()))
        });
    }
    pub(super) fn awaiting(&self) -> bool { self.asked.is_some() || self.pending.values().any(|pending| !pending.unknown) }
    pub(super) fn has_overlay(&self) -> bool { self.modal.is_some() }
    pub(super) fn model(&self) -> Option<&str> {
        let control = self.catalog.as_ref().filter(|_| self.unavailable.is_none())?.role(Role::Model)?;
        let Input::Choice { current: Some(current), options, .. } = &control.input else { return None; };
        Some(options.iter().find(|option| &option.value == current).map_or(current, |option| &option.title))
    }
    fn help(&self, control: &Control) -> String {
        let mut help = control.description.clone();
        if self.sdk.seen() && control.role == Role::Model {
            help.push_str("\nSession model setting. Assistant execution metadata is reported separately.");
        }
        if let Some(descriptor) = self.canonical.as_ref().and_then(|snapshot| snapshot.descriptor(&control.id)) {
            for effect in &descriptor.capability.effects {
                if !effect.description.is_empty() {
                    if !help.is_empty() { help.push('\n'); }
                    help.push_str(&effect.description);
                }
            }
            if descriptor.capability.availability != Availability::Supported {
                if !help.is_empty() { help.push('\n'); }
                help.push_str(&descriptor.capability.reason);
            }
        }
        help
    }
}

fn open_token(id: &str) -> String { format!("{OPEN}{}", serde_json::to_string(id).expect("string encoding")) }
fn invoke_token(invocation: &Invocation) -> String {
    format!("{INVOKE}{}", serde_json::to_string(invocation).expect("invocation encoding"))
}
fn info_overlay(title: &str, text: &str) -> Overlay {
    let source: std::sync::Arc<str> = format!("# {title}\n\n{text}").into();
    Overlay::detail_history(source.clone(), vec![source])
}
fn phase_label(phase: canonical::Phase) -> &'static str {
    match phase { canonical::Phase::Prepared => "Prepared", canonical::Phase::Dispatched => "Sent; awaiting result",
        canonical::Phase::Settled => "Result received", canonical::Phase::Indeterminate => "Outcome unconfirmed" }
}
fn evidence_label(evidence: canonical::Evidence) -> &'static str {
    match evidence { canonical::Evidence::None => "No native acknowledgement",
        canonical::Evidence::TransportWritten => "Sent; native acceptance unconfirmed",
        canonical::Evidence::NativeAccepted => "Accepted by native owner",
        canonical::Evidence::EffectConfirmed => "Native effect confirmed" }
}
fn discovery_error(reason: &str) -> &str {
    if reason.trim().is_empty() { "Runtime control discovery failed." } else { reason }
}
fn show_discovery_error(transcript: &mut crate::paint::Transcript, reason: &str) {
    let reason = discovery_error(reason);
    transcript.show_error(reason);
    transcript.show_status(reason);
}
fn show_control_error(transcript: &mut crate::paint::Transcript, reason: &str) {
    transcript.show_error(reason);
    transcript.show_status(reason.lines().next().unwrap_or(reason));
}
fn item(control: &Control, state: &State) -> Item {
    let current = match &control.input {
        Input::Choice { options, current: Some(current), .. } => options.iter()
            .find(|option| &option.value == current).map(|option| option.title.clone()).unwrap_or_else(|| current.clone()),
        Input::Group { controls } => format!("{} items", controls.len()),
        _ => String::new(),
    };
    Item { value: open_token(&control.id), label: control.title.clone(),
        description: control.disabled.clone().unwrap_or(current), help: state.help(control),
        search: format!("{} {} {}", control.title, control.description, control.aliases.join(" ")), ..Default::default() }
}

impl UiLoop {
    pub(super) fn native_control_overlay_closed(&mut self) {
        if let Some(bound) = self.bound.as_mut() {
            bound.commands.native.modal = None;
            bound.commands.native.origin = None;
        }
    }
    pub(super) fn on_control_operations(&mut self, selector: &str, operations: Vec<crate::terminal_source::RetainedControlOperation>) {
        let Some(bound) = self.bound.as_mut().filter(|bound|
            bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector)
                || bound.session.selector() == selector) else { return };
        if bound.commands.selector.is_none() { bound.commands.selector = Some(selector.into()); }
        let state = &mut bound.commands.native;
        if operations.iter().any(|operation| operation.detail.chars().any(|c| c.is_control() && c != '\n')) { return; }
        let incoming: BTreeMap<_, _> = operations.into_iter().filter(|operation| !state.resolved.contains(&operation.id))
            .map(|operation| (operation.id.clone(), operation)).collect();
        for (id, operation) in incoming {
            if state.originals.get(&id).is_some_and(|old| old.request_resolution.is_some() && operation.request_resolution.is_none()) { continue; }
            state.originals.insert(id, operation);
        }
        state.bound_history();
        self.refresh_palette(); self.dirty = true;
    }

    pub(super) fn on_control_operation(&mut self, selector: &str, id: &str,
        result: Result<canonical::OperationReceipt, ChatCommandFailure>) {
        let Some(bound) = self.bound.as_mut().filter(|bound|
            (bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector)
                || bound.session.selector() == selector)
            && (bound.commands.native.originals.contains_key(id) || bound.interactions.has_original(id))) else { return };
        match result {
            Ok(receipt) => {
                if let Some(resolution) = &receipt.request_resolution {
                    let state = &mut bound.commands.native;
                    let exact = state.automatic.as_ref().is_some_and(|(binding, instance)|
                        instance.as_deref() == Some(resolution.instance_id.as_str())
                            && (binding == &receipt.binding || state.canonical.as_ref().and_then(|snapshot| snapshot.known_request(&resolution.instance_id))
                                .and_then(|request| request.response_reservation.as_ref()).is_some_and(|reservation|
                                    reservation.operation_id == receipt.operation_id && reservation.binding == receipt.binding)));
                    if exact { state.automatic_closed = true; }
                    state.originals.entry(id.into()).or_insert_with(|| crate::terminal_source::RetainedControlOperation {
                        id: id.into(), phase: receipt.phase, detail: "Question closed; original winning response remains unknown".into(),
                        request_resolution: receipt.request_resolution.clone(),
                    });
                }
                bound.interactions.original_receipt(&receipt);
                let mut text = format!("{}\n\nOriginal operation: {}\nOriginal binding: {} @ {}\nView session: {selector}\n{}\n{}\nEffect: {:?}",
                    receipt.detail, receipt.operation_id, receipt.binding.id, receipt.binding.epoch.get(),
                    phase_label(receipt.phase), evidence_label(receipt.evidence), receipt.effect_status);
                if let Some(resolution) = &receipt.request_resolution {
                    text.push_str(&format!("\nNative question {}: closed\nWinning response: unknown", resolution.instance_id));
                }
                for effect in &receipt.effects { text.push_str(&format!("\n{}: {:?} · {}", effect.id, effect.status, effect.detail)); }
                if receipt.request_resolution.is_none() && receipt.phase == canonical::Phase::Settled
                    && (receipt.outcome == Some(canonical::Outcome::Refused)
                        || (receipt.outcome == Some(canonical::Outcome::Succeeded) && receipt.evidence >= canonical::Evidence::NativeAccepted)) {
                    bound.commands.native.resolved(id);
                }
                else if let Some(original) = bound.commands.native.originals.get_mut(id) {
                    original.phase = receipt.phase;
                    if receipt.request_resolution.is_some() { original.request_resolution.clone_from(&receipt.request_resolution); }
                    original.detail = if receipt.request_resolution.is_some() { "Question closed; the original winning response remains unknown".into() }
                        else { "The original native result remains unconfirmed".into() };
                }
                if receipt.phase == canonical::Phase::Settled && receipt.outcome == Some(canonical::Outcome::Succeeded)
                    && receipt.evidence >= canonical::Evidence::NativeAccepted && !receipt.related_sessions.is_empty() {
                    let related: Vec<_> = receipt.related_sessions.iter().filter(|related|
                        related.relation == canonical::SessionRelation::Fork
                            && canonical::selected_selector_matches_native(selector, &related.source_selector)
                            && crate::sidebar::SessionId::from_selector(&related.selector).is_some()).cloned().collect();
                    if related.is_empty() { self.overlay = Some(info_overlay("Original operation result", &text)); }
                    else {
                        let items = related.iter().map(|related| Item {
                            value: format!("{ORIGINAL_RELATED}{}", serde_json::to_string(&(id, &related.selector)).expect("related result encoding")),
                            label: "Open forked session".into(), description: related.selector.clone(), help: text.clone(), ..Default::default()
                        }).collect();
                        bound.commands.native.original_related = Some((id.into(), related));
                        self.overlay = Some(Overlay::value_menu("Original fork result", items));
                    }
                } else { self.overlay = Some(info_overlay("Original operation result", &text)); }
            },
            Err(failure) => {
                let message = match failure { ChatCommandFailure::Refused(reason) | ChatCommandFailure::Unconfirmed(reason) => reason };
                bound.interactions.original_failed(id, &message);
                show_control_error(&mut self.transcript,&format!("{message}; the original reference is kept, and no input was retried"));
            },
        }
        bound.commands.native.bound_history();
        self.dirty = true;
    }

    pub(super) fn on_control_operation_resolved(&mut self, selector: &str, operation_id: &str) {
        let Some(bound) = self.bound.as_mut() else { return };
        if !(bound.commands.native.originals.contains_key(operation_id)
            || bound.session.selector() == selector
            || bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector)) {
            return;
        }
        bound.commands.native.resolved(operation_id);
        self.dirty = true;
    }

    pub(super) fn on_cancellation(&mut self, selector: &str, operation_id: Option<&str>,
        result: Result<canonical::OperationReceipt, ChatCommandFailure>) {
        let Some(bound) = self.bound.as_mut().filter(|bound|
            bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector)) else { return };
        let (phase, message) = match result {
            Ok(receipt) if bound.commands.native.canonical.as_ref().is_some_and(|snapshot| snapshot.binding.reference != receipt.binding) => {
                let phase = receipt.phase;
                if phase == canonical::Phase::Settled && receipt.outcome == Some(canonical::Outcome::Succeeded)
                    && receipt.evidence >= canonical::Evidence::NativeAccepted {
                    bound.commands.native.resolved(&receipt.operation_id);
                    self.transcript.show_status("Original source cancellation result received");
                    self.dirty = true;
                    return;
                }
                (phase, format!("Original source cancellation · {}", receipt.detail))
            },
            Ok(receipt) => match (receipt.phase, receipt.outcome, receipt.evidence, receipt.effect_status) {
                (canonical::Phase::Settled, Some(canonical::Outcome::Succeeded), canonical::Evidence::EffectConfirmed,
                    canonical::EffectStatus::Confirmed) => {
                    bound.commands.native.resolved(&receipt.operation_id);
                    self.transcript.show_status("Stopped");
                    self.dirty = true;
                    return;
                },
                (canonical::Phase::Settled, Some(canonical::Outcome::Succeeded), evidence, _) if evidence >= canonical::Evidence::NativeAccepted => {
                    self.transcript.show_status("Cancellation accepted · waiting for native stop");
                    self.dirty = true;
                    return;
                },
                (canonical::Phase::Settled, Some(canonical::Outcome::Refused), _, _)
                | (canonical::Phase::Settled, Some(canonical::Outcome::Failed), _, canonical::EffectStatus::Rejected)
                    if receipt.effects.iter().all(|effect| effect.status == canonical::EffectStatus::Rejected) => {
                    bound.commands.native.resolved(&receipt.operation_id);
                    show_control_error(&mut self.transcript, &receipt.detail);
                    self.dirty = true;
                    return;
                },
                (phase, _, evidence, _) if evidence >= canonical::Evidence::TransportWritten =>
                    (phase, format!("Cancellation sent; stop unconfirmed · {}", receipt.detail)),
                (phase, _, _, _) => (phase, format!("Cancellation unconfirmed · {}", receipt.detail)),
            },
            Err(ChatCommandFailure::Refused(reason)) => {
                show_control_error(&mut self.transcript, &reason);
                self.dirty = true;
                return;
            },
            Err(ChatCommandFailure::Unconfirmed(reason)) =>
                (canonical::Phase::Indeterminate, format!("Cancellation unconfirmed · {reason}")),
        };
        if let Some(id) = operation_id {
            let originals = &mut bound.commands.native.originals;
            originals.insert(id.into(), crate::terminal_source::RetainedControlOperation {
                id: id.into(), phase, detail: message.clone(), request_resolution: None,
            });
            show_control_error(&mut self.transcript, &format!("{message}; /control-status queries the original result"));
        } else {
            show_control_error(&mut self.transcript, &message);
        }
        self.refresh_palette();
        self.dirty = true;
    }

    fn original_controls_panel(&mut self) {
        let Some(bound) = self.bound.as_ref() else { return };
        let items = bound.commands.native.originals.values().map(|operation| Item {
            value: format!("{OPERATION}{}", serde_json::to_string(&operation.id).expect("operation encoding")),
            label: operation.id.clone(), description: if operation.request_resolution.is_some() { "Question closed; winning response unknown · query original receipt".into() }
                else { format!("{} · query original receipt", phase_label(operation.phase)) },
            help: operation.detail.clone(), ..Default::default()
        }).collect();
        self.overlay = Some(Overlay::value_menu("Retained original operations", items));
        self.palette = None; self.dirty = true;
    }
    pub(super) fn on_session_control_coverage(&mut self, selector: &str, snapshot: Snapshot, unsupported_requests: Vec<String>) {
        if self.bound.as_ref().is_some_and(|bound| bound.commands.native.sdk.seen()) { return; }
        if !snapshot.binding.native_session_id.as_deref().is_some_and(|native| canonical::selected_selector_matches_native(
            selector, &format!("{}/{}:{native}", snapshot.binding.provider, snapshot.binding.flavor))) { return; }
        if !self.bound.as_ref().is_some_and(|bound| !bound.stored
            && bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector)) { return; }
        if snapshot.parts.catalog.value.as_ref().is_some_and(|catalog|
            !canonical::selected_selector_matches_native(selector, &catalog.selector)) { return; }
        self.apply_session_control_coverage(selector, snapshot, unsupported_requests, false);
    }

    fn apply_session_control_coverage(&mut self, selector: &str, snapshot: Snapshot,
        unsupported_requests: Vec<String>, sdk: bool) {
        let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored
            && bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector)) else { return; };
        let typed_here = bound.typed_here(snapshot.parts.input.value.as_ref().and_then(|input| input.observation.native_kind));
        let state = &mut bound.commands.native;
        let changed = state.canonical.as_ref().is_some_and(|old|
            old.binding.reference != snapshot.binding.reference
                || old.binding.connection_epoch != snapshot.binding.connection_epoch
                || old.parts.descriptors != snapshot.parts.descriptors
                || old.parts.catalog.value != snapshot.parts.catalog.value);
        if changed {
            let owned_overlay = state.modal.is_some();
            state.modal = None;
            state.origin = None;
            if owned_overlay { self.overlay = None; }
            if !sdk { if state.asked.is_none() { state.refresh = None; } else { state.stale = true; } }
        }
        state.canonical = Some(snapshot);
        state.unsupported_requests = unsupported_requests;
        if sdk {
            let snapshot = state.canonical.as_ref().expect("validated SDK coverage");
            state.catalog = snapshot.parts.catalog.ready().then(|| snapshot.parts.catalog.value.clone()).flatten();
            state.supported = Some(true);
            state.unavailable = state.catalog.is_none().then(||
                "This SDK runtime does not currently provide a control catalog".into());
            self.refresh_palette();
            self.dirty = true;
            return;
        }
        if state.automatic.is_none() && bound.handoff.automatic() && self.native.is_some()
            && !self.explicit_tty.contains(&bound.session.selector()) && self.auto_chat {
            state.automatic = state.canonical.as_ref().map(|snapshot| (snapshot.binding.reference.clone(), None));
            state.automatic_closed = false;
        }
        let snapshot = state.canonical.as_ref().expect("stored validated snapshot");
        bound.interactions.observe_binding(&snapshot.binding.reference);
        if let Some(pending) = snapshot.known_pending() {
            bound.interactions.canonical_pending(pending, snapshot.parts.pending.complete);
            for request in pending {
                    if let Some(reservation) = &request.response_reservation {
                        if state.resolved.contains(&reservation.operation_id) { continue; }
                        state.originals.entry(reservation.operation_id.clone()).or_insert_with(|| crate::terminal_source::RetainedControlOperation {
                            id: reservation.operation_id.clone(), phase: canonical::Phase::Indeterminate,
                            detail: "A response to this request already has a reserved original operation".into(),
                            request_resolution: None,
                        });
                    }
            }
        }
        if bound.link.as_ref().is_some_and(|link| link.state == crate::terminal_source::LINK_RECORDED_HISTORY) {
            state.automatic = None; state.automatic_closed = false;
            bound.handoff.manual();
            self.dirty = true;
            return;
        }
        let request_closed = state.automatic.as_ref().is_some_and(|(_, request)| match request {
            Some(instance) => state.automatic_closed || (snapshot.parts.pending.ready() && snapshot.parts.pending.value.as_ref()
                .is_some_and(|requests| requests.iter().all(|request| &request.instance_id != instance))),
            None => snapshot.parts.input.ready(),
        });
        let local = canonical::LocalViewState {
            current: if self.native.is_some() { canonical::View::Terminal } else { canonical::View::Chat },
            manual: self.explicit_tty.contains(&bound.session.selector()) || !self.auto_chat,
            automatic_binding: state.automatic.as_ref().map(|(binding, _)| binding.clone()),
            request_closed, draft: !self.input.is_empty() || typed_here,
            selection: self.select.bounds().is_some(),
            ime: false, explicit: false, grant: false,
        };
        let ui = canonical::UiCapabilities { shapes: vec![canonical::Shape::Approval, canonical::Shape::Questions],
            command_palette: true, unsupported_requests: state.unsupported_requests.clone() };
        let context = snapshot.presentation_context(&canonical::PresentationIntent::Observe, &ui, &local);
        let resolution = canonical::resolve_presentation(&context);
        if self.native.is_none() && context.frame == canonical::FrameState::Prompt {
            let _ = bound.handoff.observe(canonical_core::terminal::InputState::Prompt, false);
        }
        if self.native.is_some() && context.native && !typed_here {
            let _ = bound.handoff.observe(canonical_core::terminal::InputState::Native, true);
        }
        let next = match resolution.view {
            canonical::View::Terminal if self.native.is_none() => {
                let next = bound.handoff.observe(canonical_core::terminal::InputState::Native, false);
                if next.is_some() { state.fallback(); }
                next
            },
            canonical::View::Chat if self.native.is_some() && !local.manual => {
                let next = bound.handoff.observe(canonical_core::terminal::InputState::Prompt, true);
                if next.is_some() { state.automatic = None; state.automatic_closed = false; }
                next
            },
            _ => None,
        };
        match next {
            Some(canonical_core::terminal::Presentation::Terminal) => self.open_bound_tty(),
            Some(canonical_core::terminal::Presentation::Chat) => { self.close_native(); self.request_bound_window(); },
            _ => {},
        }
        if resolution.view == canonical::View::Unavailable {
            self.transcript.show_status("This request needs a native interface; this session has no connected terminal route");
        } else if resolution.view == canonical::View::External {
            self.transcript.show_status("Continue this request through its external authentication route");
        }
        self.dirty = true;
    }
    pub(super) fn on_sdk_session_control(&mut self, association: ControlAssociation,
        snapshot: Snapshot, unsupported_requests: Vec<String>) {
        if snapshot.parts.catalog.value.as_ref().is_some_and(|catalog| catalog.selector != association.native_selector) {
            return;
        }
        let Some(bound) = self.bound.as_mut().filter(|bound|
            bound.sdk_link_matches(&association.logical_selector)) else { return; };
        let Ok(replaced) = bound.commands.native.sdk.candidate(&association) else { return; };
        let close = replaced && bound.commands.native.retire_sdk_observation();
        bound.commands.native.sdk.install(association.clone());
        if bound.commands.selector.as_deref() != Some(association.logical_selector.as_str()) {
            bound.commands.catalog = None;
            bound.commands.selector = Some(association.logical_selector.clone());
        }
        if close { self.overlay = None; }
        self.apply_session_control_coverage(&association.logical_selector, snapshot, unsupported_requests, true);
    }

    pub(super) fn on_sdk_control_withdraw(&mut self, logical: &str, source: CanonicalSource) {
        let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored) else { return; };
        if !bound.commands.native.sdk.withdraw(logical, &source) { return; }
        let close = bound.commands.native.retire_sdk_observation();
        if close { self.overlay = None; }
        self.refresh_palette();
        self.dirty = true;
    }

    pub(super) fn native_controls_active(&self) -> bool {
        self.bound.as_ref().is_some_and(|bound| !bound.stored && (bound.commands.native.supported == Some(true) || bound.commands.native.sdk.seen()
            || bound.commands.native.canonical.as_ref().is_some_and(|snapshot| snapshot.parts.catalog.value.is_some())))
    }

    pub(super) fn request_native_controls(&mut self) -> bool {
        self.request_native_controls_at(Instant::now())
    }

    pub(super) fn request_native_controls_at(&mut self, now: Instant) -> bool {
        let Some(bound) = self.bound.as_mut() else { return false };
        let state = &mut bound.commands.native;
        let looked = state.modal.is_some();
        if looked && !state.looked && state.asked.is_none() { state.refresh = None; }
        state.looked = looked;
        if state.supported == Some(false) && !state.sdk.seen() { return false; }
        let mut timed_out = false;
        for pending in state.pending.values_mut().filter(|pending|
            !pending.unknown && now.saturating_duration_since(pending.at) >= Duration::from_secs(30)) {
            pending.unknown = true;
            timed_out = true;
        }
        if timed_out {
            show_control_error(&mut self.transcript,"Control outcome is unconfirmed; /control-status queries its original receipt");
            self.dirty = true;
        }
        if state.asked.is_some_and(|(_, at)| now.saturating_duration_since(at) >= Duration::from_secs(30)) {
            state.asked = None;
            state.unavailable = Some("Runtime control discovery timed out".into());
            state.refresh = Some(now + Duration::from_secs(5));
            if state.settle_discovery_view() {
                show_discovery_error(&mut self.transcript, "Runtime control discovery timed out");
                self.dirty = true;
            }
        }
        if state.asked.is_some() || state.refresh.is_some_and(|at| now < at) {
            return state.supported == Some(true) || state.sdk.seen();
        }
        let Some(id) = bound.commands.next.checked_add(1) else { return true };
        match bound.chat.controls(id) {
            Ok(true) => { bound.commands.next = id; state.supported = Some(true); state.asked = Some((id, now)); },
            Ok(false) => {
                state.supported = Some(false);
                if state.sdk.seen() {
                    state.catalog = None;
                    state.unavailable = Some("This SDK source does not currently offer canonical controls".into());
                }
                if state.settle_discovery_view() {
                    show_discovery_error(&mut self.transcript, "This runtime does not currently offer native controls");
                    self.dirty = true;
                }
                return state.sdk.seen();
            },
            Err(reason) => {
                let reason = discovery_error(&reason).to_owned();
                state.supported = Some(true); state.unavailable = Some(reason.clone());
                state.refresh = Some(now + Duration::from_secs(5));
                if state.settle_discovery_view() {
                    show_discovery_error(&mut self.transcript, &reason);
                    self.dirty = true;
                }
            },
        }
        true
    }

    pub(super) fn on_native_controls(&mut self, id: u64, selector: &str, result: Result<Option<Catalog>, String>) {
        if result.is_ok() && self.bound.as_ref().is_some_and(|bound| bound.commands.native.sdk.seen()) { return; }
        self.finish_native_controls(id, selector, selector, result);
    }

    pub(super) fn on_sdk_controls(&mut self, id: u64, association: ControlAssociation,
        result: Result<Option<Catalog>, String>) {
        if !self.bound.as_ref().is_some_and(|bound|
            bound.sdk_link_matches(&association.logical_selector)) { return; }
        self.finish_native_controls(id, &association.logical_selector, &association.native_selector, result);
    }

    fn finish_native_controls(&mut self, id: u64, selector: &str, native_selector: &str,
        result: Result<Option<Catalog>, String>) {
        let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored
            && bound.link.as_ref().is_some_and(|link| link.has_chat() && link.selector.as_deref() == Some(selector))
            && bound.commands.native.asked.is_some_and(|(asked, _)| asked == id)) else { return };
        let state = &mut bound.commands.native;
        state.asked = None;
        let result = result.and_then(|catalog| {
            if let Some(catalog) = &catalog {
                if catalog.selector != native_selector { return Err("Controls belong to another session".into()); }
            }
            Ok(catalog)
        });
        let stands = matches!(result, Ok(Some(_))) && state.canonical.is_some() && state.modal.is_none()
            && state.wanted.is_none() && state.wanted_role.is_none();
        state.refresh = if std::mem::take(&mut state.stale) { None }
            else { Some(Instant::now() + if stands { DISCOVERY_STANDS } else { Duration::from_secs(15) }) };
        let available = match result {
            Ok(Some(catalog)) => { state.catalog = Some(catalog); state.unavailable = None; true },
            Ok(None) => {
                state.supported = Some(state.sdk.seen()); state.catalog = None;
                if state.sdk.seen() {
                    state.unavailable = Some("This SDK runtime does not currently provide a control catalog".into());
                }
                if state.wanted.is_some() || state.wanted_role.is_some() {
                    show_discovery_error(&mut self.transcript, "This runtime does not currently offer native controls");
                }
                false
            },
            Err(reason) => {
                let reason = discovery_error(&reason).to_owned();
                if state.sdk.seen() { state.catalog = None; }
                state.unavailable = Some(reason.clone());
                if state.wanted.is_some() || state.wanted_role.is_some() { show_discovery_error(&mut self.transcript, &reason); }
                false },
        };
        let wanted = state.wanted.take();
        let wanted_role = state.wanted_role.take();
        self.refresh_palette();
        self.dirty = true;
        if available && (wanted.is_some() || wanted_role.is_some()) { self.transcript.show_status("Runtime controls ready"); }
        let open = available && self.overlay.is_none() && self.native.is_none();
        if let Some((name, origin)) = wanted.filter(|_| open) {
            if matches!(name.as_str(), "settings" | "controls") { self.open_native_panel(origin); }
            else {
                let control = self.bound.as_ref().and_then(|bound| bound.commands.native.catalog.as_ref())
                    .and_then(|catalog| catalog.named(&name)).cloned();
                if let Some(control) = control.filter(|control| !matches!(control.input, Input::Action)) {
                    self.open_native_control(&control.id, origin);
                }
            }
        }
        if let Some(role) = wanted_role.filter(|_| open) { self.open_native_role_with_refresh(role,false); }
        if !available && wanted_role == Some(Role::Model) && self.overlay.is_none() && self.native.is_none() {
            if let Some(line) = self.bound.as_ref().and_then(|bound| bound.chat.model_picker()) { self.native_terminal_command(&line, false); }
        }
        if available && self.overlay.is_none() && self.native.is_none() {
            if let Some(line) = self.bound.as_mut().and_then(|bound| bound.commands.wanted.take()) { self.bound_command(&line, false); }
        }
    }

    pub(super) fn native_control_items(&self) -> Option<Vec<slash::SlashItem>> {
        if !self.native_controls_active() { return None; }
        let state = &self.bound.as_ref()?.commands.native;
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(catalog) = &state.catalog {
            for role in [Role::Model, Role::Reasoning, Role::Permission, Role::Agent] {
                if let Some(control) = catalog.role(role) {
                    if let Some(alias) = control.aliases.first().filter(|alias| seen.insert((*alias).clone())) {
                        items.push(slash::SlashItem { value: alias.clone(), label: format!("/{alias}"), description: control.description.clone() });
                    }
                }
            }
            if seen.insert("settings".into()) { items.push(slash::SlashItem { value: "settings".into(), label: "/settings".into(),
                description: "Model, reasoning, permissions and other session controls".into() }); }
            let ordered = catalog.roots.iter().filter_map(|id| catalog.control(id)).chain(catalog.controls.iter());
            for control in ordered {
                for alias in control.aliases.iter().take(1) {
                    if seen.insert(alias.clone()) { items.push(slash::SlashItem { value: alias.clone(), label: format!("/{alias}"),
                        description: if control.description.is_empty() { control.title.clone() } else { control.description.clone() } }); }
                }
            }
            for control in &catalog.controls {
                for alias in control.aliases.iter().skip(1) {
                    if seen.insert(alias.clone()) { items.push(slash::SlashItem { value: alias.clone(), label: format!("/{alias}"), description: control.description.clone() }); }
                }
            }
        }
        if let Some(bound) = self.bound.as_ref().filter(|bound| bound.chat.native_command_fallback()) {
            if let Some(catalog) = &bound.commands.catalog {
                for command in &catalog.commands {
                    if seen.insert(command.name.clone()) {
                        items.push(slash::SlashItem { value: command.name.clone(), label: format!("/{}", command.name),
                            description: command.description.clone() });
                    }
                }
            }
        }
        for (name, description) in [("settings", "Model, reasoning, permissions and other session controls"),
            ("controls", "All controls offered by this runtime"), ("ui-settings", "Local appearance and UI settings"),
            ("control-status", "Query the original native control receipt"),
            ("command-result", "Inspect the last native control result")] {
            if seen.insert(name.into()) { items.push(slash::SlashItem { value: name.into(), label: format!("/{name}"), description: description.into() }); }
        }
        items.extend(self.commands.iter().filter(|command| super::provider_commands::local(&command.value)
            && seen.insert(command.value.clone())).cloned());
        Some(items)
    }

    pub(super) fn native_control_suggestions(&self) -> Option<slash::SlashPalette> {
        let input = self.input.before_cursor();
        let Some(rest) = input.strip_prefix('/') else {
            return slash::suggestions_in(&input, &[], &[], &[], &self.completion_dir());
        };
        if let Some((name, query)) = rest.split_once(' ') {
            if super::setup_controller::command_role(name).is_some() { return None; }
            let control = self.bound.as_ref()?.commands.native.catalog.as_ref()?.named(name)?;
            if let Input::Choice { options, .. } = &control.input {
                let items: Vec<_> = options.iter().map(|option| slash::SlashItem { value: option.value.clone(), label: option.title.clone(),
                    description: option.disabled.clone().unwrap_or_else(|| option.description.clone()) }).collect();
                return slash::SlashPalette::owner_choices(query, &items);
            }
            return None;
        }
        slash::suggestions_in(&input, &self.command_items(), &[], &[], &self.completion_dir())
    }

    fn open_native_panel(&mut self, origin: Option<Draft>) {
        let Some(bound) = self.bound.as_mut() else { return };
        let Some(catalog) = bound.commands.native.catalog.as_ref() else {
            bound.commands.native.wanted = Some(("settings".into(), origin));
            bound.commands.native.wanted_role = None;
            self.await_native_controls();
            return;
        };
        let mut items: Vec<_> = catalog.roots.iter().filter_map(|id| catalog.control(id))
            .map(|control| item(control, &bound.commands.native)).collect();
        if !bound.stored && bound.chat.supports_prompt_selection() {
            items.insert(0,Item{value:"/pick-message-model".into(),label:"Model for next message".into(),..Default::default()});
            if self.drafts.selection.is_some() {
                items.insert(1,Item{value:CLEAR_PROMPT_SELECTION.into(),label:"Use current model settings".into(),
                    description:"Clear the staged selection and keep the draft".into(),..Default::default()});
            }
        }
        if !self.terminals.offers().is_empty() {
            items.push(Item {value:"/change-harness".into(),label:"Change harness · New Chat".into(),
                description:"Choose the runtime for a new Chat in this workspace".into(),..Default::default()});
        }
        if !catalog.notices.is_empty() {
            items.push(Item { value: NOTICES.into(), label: "Runtime notices".into(),
                description: format!("{} discovery notices", catalog.notices.len()), ..Default::default() });
        }
        items.push(Item { value: "/ui-settings".into(), label: "Appearance and UI".into(), description: "Local settings".into(), ..Default::default() });
        let summary = bound.commands.native.canonical.as_ref().map_or_else(||"This session".into(),
            |snapshot|format!("{} / {}",snapshot.binding.provider,snapshot.binding.flavor));
        let view=crate::selector::browser_adapters::controls(summary,&items);
        self.overlay = Some(Overlay::value_menu("Session controls", items).with_browser(view));
        bound.commands.native.origin = origin.map(|draft| draft.sent(&mut self.input, &mut self.history));
        bound.commands.native.modal = Some((String::new(), String::new()));
        self.palette = None; self.dirty = true;
    }

    fn await_native_controls(&mut self) {
        let state = &mut self.bound.as_mut().expect("bound native controls").commands.native;
        if state.asked.is_none() { state.refresh = None; }
        if let Some(reason) = &state.unavailable { show_discovery_error(&mut self.transcript, reason); }
        else { self.transcript.show_status("Reading this runtime's controls…"); }
        self.palette = None;
        self.dirty = true;
        self.request_native_controls();
    }

    fn open_native_control(&mut self, id: &str, origin: Option<Draft>) {
        if let Some(bound) = self.bound.as_mut() { bound.commands.native.staging_settings = false; }
        let control = self.bound.as_ref().and_then(|bound| bound.commands.native.catalog.as_ref()).and_then(|catalog| catalog.control(id)).cloned();
        let Some(control) = control else { show_control_error(&mut self.transcript,"This runtime control changed; refresh and reopen it"); self.dirty = true; return; };
        let help = self.bound.as_ref().unwrap().commands.native.help(&control);
        let tuple=self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref()).is_some_and(|s|native_settings::advertised(s,id));
        if tuple {
            let state=&mut self.bound.as_mut().unwrap().commands.native;
            let result=native_settings::Form::open(state.canonical.as_ref().unwrap(),&control,state.settings.as_ref());
            match result {
                Ok(form)=>{state.settings=Some(form);state.origin=origin.map(|draft|draft.sent(&mut self.input,&mut self.history));state.modal=Some((control.id.clone(),control.revision.clone()));self.show_native_settings();},
                Err(reason)=>{show_control_error(&mut self.transcript,&reason);self.dirty=true;},
            }
            return;
        }
        let origin = match &control.input {
            Input::Action => origin,
            _ => origin.map(|draft| draft.sent(&mut self.input, &mut self.history)),
        };
        if let Some(bound) = self.bound.as_mut() {
            bound.commands.native.origin = origin.clone();
            bound.commands.native.modal = Some((control.id.clone(), control.revision.clone()));
        }
        match &control.input {
            Input::Info { text } => self.overlay = Some(info_overlay(&control.title, text)),
            Input::Group { controls } => {
                let catalog = self.bound.as_ref().unwrap().commands.native.catalog.as_ref().unwrap();
                self.overlay = Some(Overlay::value_menu(&control.title, controls.iter().filter_map(|id| catalog.control(id))
                    .map(|control| item(control, &self.bound.as_ref().unwrap().commands.native)).collect()));
            },
            Input::Choice { options, current, default } => {
                let items = options.iter().map(|option| Item {
                    value: invoke_token(&control.invocation(option.value.clone())), label: option.title.clone(),
                    description: option.disabled.as_ref().map(|reason| format!("Unavailable · {reason}")).unwrap_or_else(|| {
                        let state = if current.as_deref() == Some(&option.value) { "Current · " }
                            else if default.as_deref() == Some(&option.value) { "Default · " } else { "" };
                        format!("{state}{}", option.description)
                    }), help: help.clone(), search: format!("{} {} {}", option.title, option.value, option.description), ..Default::default()
                }).collect();
                let mut overlay = Overlay::value_menu(&control.title, items);
                if let Some(current) = current { overlay.select_value(&invoke_token(&control.invocation(current.clone()))); }
                self.overlay = Some(overlay);
            },
            Input::Text { hint, initial, allow_empty } => {
                let prefix = format!("{TEXT}{}{SEPARATOR}", serde_json::to_string(&control.invocation("")).expect("invocation encoding"));
                let mut overlay = Overlay::input(&control.title, &prefix, initial,
                    &format!("{hint} · {help} · Enter applies · Esc cancels")).native_input();
                if *allow_empty { overlay = overlay.allow_empty_input(); }
                self.overlay = Some(overlay);
            },
            Input::Action => { self.send_native_control(control.invocation(""), origin); return; },
        }
        self.palette = None; self.dirty = true;
    }

    fn show_native_settings(&mut self){
        let Some(state)=self.bound.as_ref().map(|b|&b.commands.native) else{return};
        let Some(form)=state.settings.as_ref() else{return};
        if !state.modal.as_ref().is_some_and(|(id,_)|id==form.id()){return;}
        let help=state.catalog.as_ref().and_then(|c|c.control(form.id())).map(|c|state.help(c)).unwrap_or_default();
        let mut items:Vec<_>=["Model","Effort","Speed"].into_iter().enumerate().map(|(axis,label)|Item{
            value:format!("{SETTINGS_FIELD}{axis}"),label:label.into(),description:form.current(axis),help:help.clone(),..Default::default()
        }).collect();
        if form.invocation().is_some(){items.push(Item{value:format!("{SETTINGS_APPLY}{}",form.token(3,None)),
            label:if state.staging_settings {"Use for next send"}else{"Apply settings"}.into(),
            description:if state.staging_settings {"Keep this choice with the Chat draft"}else{"Apply this exact native combination"}.into(),help,..Default::default()});}
        let overlay=Overlay::value_menu(if state.staging_settings {"Next message settings"}else{"Model settings"},items);
        self.overlay=Some(if state.staging_settings{overlay.scoped_to("prompt-settings")}else{overlay});self.palette=None;self.dirty=true;
    }

    fn native_settings_field(&mut self,axis:usize){
        if axis>2{return;}
        let Some(state)=self.bound.as_ref().map(|b|&b.commands.native) else{return};
        let Some(form)=state.settings.as_ref().filter(|form|state.modal.as_ref().is_some_and(|(id,_)|id==form.id())) else{return};
        let items=form.values(axis).into_iter().map(|value|Item{
            value:format!("{SETTINGS_PICK}{}",form.token(axis,value.clone())),label:value.unwrap_or_else(||"Not supported".into()),..Default::default()
        }).collect::<Vec<_>>();
        if items.is_empty(){self.transcript.show_status("Choose the preceding setting first");self.dirty=true;return;}
        let overlay=Overlay::value_menu(["Model","Effort","Speed"][axis],items);
        self.overlay=Some(if state.staging_settings{overlay.scoped_to("prompt-settings")}else{overlay});self.dirty=true;
    }

    pub(super) fn native_control_token(&mut self, token: &str) -> bool {
        if self.delivery_failure_action(token){return true;}
        if self.prompt_selection_token(token) { return true; }
        if let Some(payload)=token.strip_prefix(SETTINGS_APPLY){
            let result=serde_json::from_str::<native_settings::Action>(payload).map_err(|_|"Invalid settings application".to_owned()).and_then(|action|{
                let state=&self.bound.as_ref().ok_or("Native session unavailable")?.commands.native;
                if !state.settings.as_ref().is_some_and(|form|state.modal.as_ref().is_some_and(|(id,_)|id==form.id())){return Err("Settings form closed".into());}
                state.settings.as_ref().ok_or("Settings form closed")?.apply(action,state.canonical.as_ref().ok_or("Native observation unavailable")?)
            });
            match result{Ok(invocation)=>{
                if self.bound.as_ref().is_some_and(|b|b.commands.native.staging_settings) { self.stage_prompt_tuple(invocation); }
                else {let origin=self.bound.as_ref().and_then(|b|b.commands.native.origin.clone());self.send_native_control(invocation,origin);}
            },Err(reason)=>{show_control_error(&mut self.transcript,&reason);self.dirty=true;}}
            return true;
        }
        if let Some(axis)=token.strip_prefix(SETTINGS_FIELD){
            if let Ok(axis)=axis.parse::<usize>(){self.native_settings_field(axis);}
            return true;
        }
        if let Some(payload)=token.strip_prefix(SETTINGS_PICK){
            let result=serde_json::from_str::<native_settings::Action>(payload).map_err(|_|"Invalid native settings selection".to_owned()).and_then(|action|{
                let state=&mut self.bound.as_mut().ok_or("Native session unavailable")?.commands.native;
                if !state.settings.as_ref().is_some_and(|form|state.modal.as_ref().is_some_and(|(id,_)|id==form.id())){return Err("Settings form closed".into());}
                let snapshot=state.canonical.as_ref().ok_or("Native observation unavailable")?;
                state.settings.as_mut().ok_or("Settings form closed")?.choose(action,snapshot)
            });
            match result{Ok(())=>self.show_native_settings(),Err(reason)=>{show_control_error(&mut self.transcript,&reason);self.dirty=true;}}
            return true;
        }
        if token == NOTICES {
            if let Some(catalog) = self.bound.as_ref().and_then(|bound| bound.commands.native.catalog.as_ref()) {
                self.overlay = Some(info_overlay("Runtime notices", &catalog.notices.join("\n\n")));
            }
            self.dirty = true; return true;
        }
        if let Some(encoded) = token.strip_prefix(ORIGINAL_RELATED) {
            let choice = serde_json::from_str::<(String, String)>(encoded).ok();
            let session = self.bound.as_ref().and_then(|bound| {
                let (_, selector) = choice.as_ref()?;
                let (_, related) = bound.commands.native.original_related.as_ref()?;
                let current = bound.link.as_ref().and_then(|link| link.selector.as_deref());
                related.iter().find(|related| &related.selector == selector
                    && (current.is_some_and(|current| canonical::selected_selector_matches_native(current, &related.source_selector))
                        || canonical::selected_selector_matches_native(&bound.session.selector(), &related.source_selector)))
                    .and_then(|related| crate::sidebar::SessionId::from_selector(&related.selector))
            });
            if let Some(session) = session { self.overlay = None; self.begin_resume(session); }
            else { show_control_error(&mut self.transcript,"This fork result no longer belongs to the current session"); }
            self.dirty = true; return true;
        }
        if let Some(encoded) = token.strip_prefix(OPERATION) {
            let id = serde_json::from_str::<String>(encoded).ok();
            if let Some(bound) = self.bound.as_mut() {
                if let Some(id) = id {
                    match bound.chat.query_operation(id) {
                        Ok(()) => self.transcript.show_status("Querying the original operation; no input is being retried…"),
                        Err(reason) => show_control_error(&mut self.transcript,&reason),
                    }
                } else { show_control_error(&mut self.transcript,"This original operation reference is no longer available"); }
            }
            self.dirty = true; return true;
        }
        if let Some(encoded) = token.strip_prefix(RELATED) {
            let related = serde_json::from_str::<String>(encoded).ok();
            let allowed = self.bound.as_ref().filter(|bound| !bound.stored).and_then(|bound| {
                let state = &bound.commands.native;
                let (_, receipt) = state.last.as_ref()?;
                (bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(receipt.selector.as_str()))
                    .then_some(())
            }).is_some();
            if allowed {
                if let Some(session) = related.as_deref().and_then(crate::sidebar::SessionId::from_selector) {
                    self.overlay = None; self.begin_resume(session);
                } else { show_control_error(&mut self.transcript,"The returned native session identity is invalid"); }
            } else { show_control_error(&mut self.transcript,"This fork result no longer belongs to the current session"); }
            self.dirty = true; return true;
        }
        if let Some(id) = token.strip_prefix(OPEN) {
            let origin = self.bound.as_ref().and_then(|bound| bound.commands.native.origin.clone());
            match serde_json::from_str::<String>(id) {
                Ok(id) => self.open_native_control(&id, origin),
                Err(_) => show_control_error(&mut self.transcript,"Invalid control selection"),
            }
            return true;
        }
        let invocation = if let Some(payload) = token.strip_prefix(INVOKE) { serde_json::from_str::<Invocation>(payload).ok() }
            else if let Some(payload) = token.strip_prefix(TEXT) {
                payload.split_once(SEPARATOR).and_then(|(context, argument)| serde_json::from_str::<Invocation>(context).ok()
                    .map(|mut invocation| { invocation.argument = argument.into(); invocation }))
            } else { return false };
        let origin = self.bound.as_ref().and_then(|bound| bound.commands.native.origin.clone());
        if let Some(invocation) = invocation { self.send_native_control(invocation, origin); }
        else { show_control_error(&mut self.transcript,"Invalid native control input"); self.dirty = true; }
        true
    }

    pub(super) fn native_control_line(&mut self, line: &str, editor: bool) -> bool {
        let retained = self.bound.as_ref().is_some_and(|bound| bound.commands.native.has_originals());
        if self.bound.is_none() || !line.trim_start().starts_with('/') { return false; }
        let rest = line.trim_start().strip_prefix('/').unwrap();
        let (name, argument) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let origin = editor.then(|| Draft::of(&self.input));
        if !self.native_controls_active() && !matches!(name, "command-result" | "control-status") { return false; }
        if name.is_empty() && argument.is_empty() {
            if self.bound.as_ref().is_some_and(|bound| bound.chat.native_command_fallback()) { return false; }
            self.open_native_panel(origin);
            return true;
        }
        if name == "ui-settings" {
            self.overlay = Some(crate::commands::settings_overlay(&self.transcript, &self.profile));
            self.palette = None; self.dirty = true; return true;
        }
        if matches!(name, "command-result" | "control-status") {
            if retained { self.original_controls_panel(); return true; }
            if let Some(bound) = self.bound.as_mut() {
                let selector = bound.link.as_ref().and_then(|link| link.selector.as_deref());
                if let Some(pending) = bound.commands.native.pending.values().rev()
                    .find(|pending| Some(pending.selector.as_str()) == selector) {
                    match bound.chat.query_control(pending.id) {
                        Ok(()) => self.transcript.show_status("Checking the original native control receipt…"),
                        Err(reason) => show_control_error(&mut self.transcript,&reason),
                    }
                    self.palette = None; self.dirty = true; return true;
                }
            }
            if let Some((title, receipt)) = self.bound.as_ref().and_then(|bound| bound.commands.native.last.as_ref()) {
                self.overlay = Some(info_overlay(title, &receipt.text));
            } else { show_control_error(&mut self.transcript,"This Chat has no confirmed control result yet"); }
            self.palette = None; self.dirty = true; return true;
        }
        if !self.native_controls_active() { return false; }
        let control = self.bound.as_ref().and_then(|bound| bound.commands.native.catalog.as_ref()).and_then(|catalog| catalog.named(name)).cloned();
        if control.is_none() && matches!(name, "settings" | "controls") {
            self.open_native_panel(origin);
            return true;
        }
        if control.is_none() && super::provider_commands::local(name) { return false; }
        if control.is_none() && self.bound.as_ref().is_some_and(|bound| bound.chat.native_command_fallback()) {
            return false;
        }
        let Some(control) = control else {
            let terminal = self.bound.as_ref().and_then(|bound| bound.commands.native.canonical.as_ref())
                .is_some_and(|snapshot| snapshot.parts.routes.ready()
                    && snapshot.parts.routes.value.as_ref().is_some_and(|routes| routes.terminal));
            if terminal {
                if let Some(bound) = self.bound.as_mut() { bound.handoff.fallback(); bound.commands.native.fallback(); }
                self.open_bound_tty();
                self.transcript.show_status("Complete this command in its terminal; your Chat draft is kept");
                self.palette = None; self.dirty = true;
                return true;
            }
            let state = &mut self.bound.as_mut().unwrap().commands.native;
            if state.catalog.is_none() && argument.is_empty() && state.asked.is_some() {
                if let Some(origin) = origin {
                    state.wanted = Some((name.into(), Some(origin)));
                    state.wanted_role = None;
                }
                self.transcript.show_status("Reading this runtime's controls…");
            } else { show_control_error(&mut self.transcript,state.unavailable.as_deref().unwrap_or("This command is unavailable for this runtime. Use /settings or /help.")); }
            self.dirty = true; return true;
        };
        if argument.is_empty() { self.open_native_control(&control.id, origin); }
        else {
            let argument = if matches!(control.input, Input::Choice { .. }) { argument.trim() } else { argument };
            self.send_native_control(control.invocation(argument), origin);
        }
        true
    }

    fn send_native_control(&mut self, invocation: Invocation, origin: Option<Draft>) {
        let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored
            && bound.link.as_ref().is_some_and(|link| link.has_chat())) else {
            show_control_error(&mut self.transcript,"Reconnect this exact session before changing native controls"); self.dirty = true; return;
        };
        if let Some(proof) = bound.commands.native.sdk.current() {
            if !bound.sdk_link_matches(&proof.logical_selector) {
                let close = bound.commands.native.retire_sdk_observation();
                if close { self.overlay = None; }
                show_control_error(&mut self.transcript,"The selected SDK surface changed; reopen its controls");
                self.dirty = true; return;
            }
        }
        let selection = bound.session.clone();
        let state = &mut bound.commands.native;
        if state.sdk.seen() && state.sdk.current().is_none() {
            show_control_error(&mut self.transcript,"SDK control binding is unavailable; refresh before applying a setting");
            self.dirty = true; return;
        }
        let control = state.catalog.as_ref().ok_or_else(|| "The runtime control directory is not ready".to_owned())
            .and_then(|catalog| catalog.validate_invocation(&invocation)).cloned();
        let control = match control { Ok(control) => control, Err(reason) => {
            show_control_error(&mut self.transcript,&reason); state.refresh = None; self.dirty = true; return;
        }};
        let selector = bound.link.as_ref().and_then(|link| link.selector.clone()).unwrap_or_else(|| selection.selector());
        let binding = state.canonical.as_ref().map(|snapshot| snapshot.binding.reference.clone());
        let effects: Vec<_> = state.canonical.as_ref().and_then(|snapshot| snapshot.descriptor(&control.id))
            .map(|descriptor| descriptor.capability.effects.iter().map(|effect| (effect.scope, effect.id.clone())).collect())
            .unwrap_or_default();
        if let Some(pending) = state.pending.values().find(|pending|
            pending.conflicts(&selector, binding.as_ref(), &control, &effects)) {
            if pending.unknown && pending.invocation == invocation {
                match bound.chat.query_control(pending.id) {
                    Ok(()) => self.transcript.show_status("Checking the original control receipt…"),
                    Err(reason) => show_control_error(&mut self.transcript,&reason),
                }
            } else {
                self.transcript.show_status("This setting is still awaiting an original result. /control-status opens its receipt");
            }
            self.dirty = true;
            return;
        }
        let Some(id) = bound.commands.next.checked_add(1) else { show_control_error(&mut self.transcript,"Control sequence exhausted; reopen this Chat"); return; };
        let sdk = state.sdk.current().cloned();
        let dispatch = match &sdk {
            Some(association) => bound.chat.sdk_control(id, association.clone(), invocation.clone()),
            None => bound.chat.control(id, invocation.clone()),
        };
        let chosen = match &control.input {
            Input::Choice { options, .. } => options.iter().find(|option| option.value == invocation.argument)
                .map(|option| format!("{}: {}", control.title, option.title)),
            _ => None,
        };
        match dispatch {
            Ok(()) => {
                bound.commands.next = id;
                let origin = origin.map(|draft| draft.sent(&mut self.input, &mut self.history));
                self.transcript.show_status(&chosen.as_ref().map_or_else(|| "Applying native control…".into(), |chosen| format!("{chosen}…")));
                state.pending.insert(id, Pending { id, invocation, title: control.title, chosen, role: control.role,
                    origin, at: Instant::now(), unknown: false, selection, selector, binding, effects });
                state.modal = None; self.palette = None;
            },
            Err(reason) => show_control_error(&mut self.transcript,&reason),
        }
        self.dirty = true;
    }

    pub(super) fn on_native_control(&mut self, id: u64, selector: &str, result: Result<Receipt, ChatCommandFailure>) {
        self.finish_native_control(id, selector, None, result);
    }

    pub(super) fn on_sdk_control(&mut self, id: u64, association: ControlAssociation,
        result: Result<Receipt, ChatCommandFailure>) {
        self.finish_native_control(id, &association.logical_selector, Some(&association), result);
    }

    fn finish_native_control(&mut self, id: u64, selector: &str,
        association: Option<&ControlAssociation>, result: Result<Receipt, ChatCommandFailure>) {
        let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored
            && bound.commands.native.pending.get(&id).is_some_and(|pending|
                pending.selection == bound.session && pending.selector == selector)) else { return };
        let state = &mut bound.commands.native;
        let mut pending = state.pending.remove(&id).expect("checked original control");
        let current = bound.link.as_ref().and_then(|link| link.selector.as_deref()) == Some(selector);
        if !current {
            if matches!(&result, Err(ChatCommandFailure::Unconfirmed(_))) {
                pending.unknown = true;
                state.pending.insert(id, pending);
            }
            return;
        }
        match result {
            Ok(receipt) => {
                if receipt.status == Status::Success {
                    let original = association.is_some_and(|proof| state.sdk.current() != Some(proof));
                    self.transcript.show_status(&if original { format!("Original control result: {}", receipt.text) }
                        else { pending.chosen.clone().unwrap_or_else(|| if receipt.text.is_empty() { pending.title.clone() } else { receipt.text.clone() }) });
                } else {
                    if let Some(draft) = pending.origin.take() { draft.give_back(&mut self.input); }
                    show_control_error(&mut self.transcript,&receipt.text);
                }
                if receipt.status != Status::Success || matches!(pending.role, Role::Command | Role::Fork) {
                    let title = if receipt.status == Status::Success { pending.title.clone() } else { format!("{} · {:?}", pending.title, receipt.status) };
                    let text = receipt.related_selector.as_ref().map(|related| format!("{}\n\nRelated native session: {related}", receipt.text)).unwrap_or_else(|| receipt.text.clone());
                    self.overlay = Some(info_overlay(&title, &text));
                }
                if receipt.status == Status::Success && pending.role == Role::Fork {
                    if let Some(related) = &receipt.related_selector {
                        self.overlay = Some(Overlay::value_menu("Forked session", vec![Item {
                            value: format!("{RELATED}{}", serde_json::to_string(related).expect("selector encoding")),
                            label: "Open forked session".into(), description: related.clone(), help: receipt.text.clone(), ..Default::default()
                        }, Item { value: "/command-result".into(), label: "Inspect result".into(), ..Default::default() }]));
                    }
                }
                state.last = Some((pending.title, receipt));
                state.refresh = None; state.modal = None; state.origin = None;
            },
            Err(ChatCommandFailure::Refused(reason)) => {
                if let Some(draft) = pending.origin.take() { draft.give_back(&mut self.input); }
                show_control_error(&mut self.transcript,&reason); state.refresh = None;
            },
            Err(ChatCommandFailure::Unconfirmed(reason)) => {
                show_control_error(&mut self.transcript,&format!("{reason}; /control-status queries the original receipt"));
                pending.unknown = true; state.pending.insert(id, pending);
            },
        }
        self.dirty = true;
    }

    pub(super) fn native_control_action(&mut self, action: &KeyAction) -> bool {
        if self.native.is_none()&&self.bound.as_ref().is_some_and(|b|!b.stored&&b.chat.supports_prompt_selection()) {
            match action {
                KeyAction::PickModel(_)=>return self.open_prompt_role(Role::Model,true),
                KeyAction::PickThinking=>return self.open_prompt_role(Role::Reasoning,true),
                _=>{},
            }
        }
        if !self.native_controls_active() { return false; }
        match action {
            KeyAction::PickSettings | KeyAction::Menu => { self.open_native_panel(None); true },
            KeyAction::PickModel(_) => self.open_native_role(Role::Model),
            KeyAction::PickThinking => self.open_native_role(Role::Reasoning),
            _ => false,
        }
    }

    fn open_native_role(&mut self, role: Role) -> bool {
        self.open_native_role_with_refresh(role,true)
    }

    fn open_native_role_with_refresh(&mut self, role:Role, refresh:bool)->bool {
        if self.open_prompt_role(role,refresh) { return true; }
        let tuple=self.bound.as_ref().and_then(|bound|bound.commands.native.canonical.as_ref()).and_then(|snapshot|
            snapshot.parts.catalog.value.as_ref()?.controls.iter().find(|control|native_settings::advertised(snapshot,&control.id)).map(|c|c.id.clone()));
        if matches!(role,Role::Model|Role::Reasoning){if let Some(id)=tuple{self.open_native_control(&id,None);return true;}}
        let id = self.bound.as_ref().and_then(|bound| bound.commands.native.catalog.as_ref())
            .and_then(|catalog| catalog.role(role)).map(|control| control.id.clone());
        if let Some(id) = id { self.open_native_control(&id, None); }
        else {
            let state = &mut self.bound.as_mut().expect("active controls").commands.native;
            if state.catalog.is_none() {
                state.wanted = None;
                state.wanted_role = Some(role);
                self.await_native_controls();
            } else {
                match (role == Role::Model).then(|| self.bound.as_ref().and_then(|bound| bound.chat.model_picker())).flatten() {
                    Some(line) => { self.native_terminal_command(&line, false); },
                    None => show_control_error(&mut self.transcript,"This runtime does not currently offer that control"),
                }
            }
            self.dirty = true;
        }
        true
    }

    pub(super) fn native_control_key(&mut self, key: KeyEvent) -> bool {
        if key.code == KeyCode::Esc {
            if let Some(bound) = self.bound.as_mut() { bound.commands.native.native_control_discovery_cancelled(); }
        }
        if !self.native_controls_active() || self.native.is_some() || self.palette.is_some() { return false; }
        if key.code == KeyCode::BackTab { return self.open_native_role(Role::Reasoning); }
        if !key.modifiers.contains(lib_terminal_io::event::KeyModifiers::CONTROL) { return false; }
        if key.code == KeyCode::Char('l') { return self.open_native_role(Role::Model); }
        if key.code != KeyCode::Char('p') { return false; }
        if self.bound.as_ref().is_some_and(|b|b.chat.supports_prompt_selection()) {return self.cycle_prompt_model(key.modifiers.contains(lib_terminal_io::event::KeyModifiers::SHIFT));}
        if self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref()).is_some_and(|s|
            s.parts.descriptors.iter().any(|d|native_settings::advertised(s,&d.control_id))){return self.open_native_role(Role::Model);}
        let control = self.bound.as_ref().and_then(|bound| bound.commands.native.catalog.as_ref())
            .and_then(|catalog| catalog.role(Role::Model)).cloned();
        if let Some(control) = control {
            if let Input::Choice { options, current, .. } = &control.input {
                let options: Vec<_> = options.iter().filter(|option| option.disabled.is_none()).collect();
                if !options.is_empty() {
                    let current = current.as_ref().and_then(|current| options.iter().position(|option| &option.value == current));
                    let next = match current { Some(index) if key.modifiers.contains(lib_terminal_io::event::KeyModifiers::SHIFT) => (index + options.len() - 1) % options.len(),
                        Some(index) => (index + 1) % options.len(), None => 0 };
                    self.send_native_control(control.invocation(options[next].value.clone()), None); return true;
                }
            }
        }
        self.open_native_role(Role::Model)
    }
}


#[cfg(test)]
mod control_integrity_tests {
    use super::*;

    #[test]
    fn resolving_a_control_clears_its_original_without_clearing_others() {
        let mut state = State::default();
        for id in ["first", "second"] {
            state.originals.insert(id.into(), crate::terminal_source::RetainedControlOperation {
                id: id.into(), phase: canonical::Phase::Indeterminate,
                detail: "Original outcome pending".into(), request_resolution: None,
            });
        }
        state.resolved("first");
        assert!(!state.originals.contains_key("first"));
        assert!(state.resolved.iter().any(|id| id == "first"));
        assert!(state.originals.contains_key("second"));
    }
}
