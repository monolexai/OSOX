use super::*;
use super::super::work_model_design::{PendingWrite, Session};
use crate::work_model_source::{Outcome, Update};

#[derive(Clone)]
pub(super) struct ModalOwner {
    work: String,
    binding: crate::work_model_source::Binding,
    body: monolex_model_core::Rect,
}

impl UiLoop {
    pub(super) fn live_work_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent, held_only: bool) -> bool {
        use lib_terminal_io::event::{MouseButton, MouseEventKind};
        let relative = self.model_relative_mouse(mouse);
        let Some(m) = self.work_model_design.as_ref().filter(|m|m.session.enabled && m.session.live.is_some() && !m.session.layout_mode) else { return false; };
        if m.session.gesture.is_some() { return false; }
        let held = matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_));
        let owner = if held {
            m.pointer_owner.clone()
        } else if held_only { None }
        else {
            m.session.last.as_ref().and_then(|canvas| match canvas.hit(relative.column, relative.row) {
                super::super::work_model_design::paint::Hit::Body(id, body) => m.session.works.get(&id)
                    .and_then(|work| work.native.binding.clone().map(|binding|ModalOwner { work: id, binding, body })),
                _ => None,
            })
        };
        let Some(mut owner) = owner else { return false; };
        let mut m = self.work_model_design.take().expect("checked model");
        let current = m.session.last.as_ref().and_then(|c|c.frame.placements().get(&owner.work)).map(|p|p.body);
        let valid = current.is_some_and(|b|b.cols > 0 && b.rows > 0) && m.session.works.get(&owner.work)
            .is_some_and(|w|w.native.binding.as_ref() == Some(&owner.binding));
        if !valid {
            m.pointer_owner = None; m.session.note("Pointer refused by its original Work; nothing retargeted");
            self.work_model_design = Some(m); self.dirty = true; return true;
        }
        owner.body = current.expect("checked body");
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Err(reason) = m.session.focus(&owner.work) { m.session.note(reason); }
        }
        if matches!(mouse.kind, MouseEventKind::Down(_)) { m.pointer_owner = Some(owner.clone()); }
        let mut local = relative;
        local.column = relative.column.saturating_sub(owner.body.x).min(owner.body.cols - 1);
        local.row = relative.row.saturating_sub(owner.body.y).min(owner.body.rows - 1);
        let result = m.session.works.get_mut(&owner.work).expect("checked Work").with_body(self, Some(owner.body), false, |ui| ui.mouse(local));
        if let Err(reason) = result { m.session.note(reason); }
        if self.overlay.is_some() { m.modal_owner = Some(owner.clone()); }
        if matches!(mouse.kind, MouseEventKind::Up(_)) { m.pointer_owner = None; }
        self.work_model_design = Some(m); self.dirty = true; true
    }
    pub(super) fn open_work_native_menu(&mut self, id: &str) -> Result<(), String> {
        let session = &self.work_model_design.as_ref().ok_or("No Work display")?.session;
        if session.live.is_none() { return Err("The design fixture has no native actions".into()); }
        let work = session.works.get(id).ok_or("Original Work is unavailable")?;
        let binding = work.native.binding.clone().ok_or("Original Work source has not opened")?;
        let body = session.last.as_ref().and_then(|c| c.frame.placements().get(id)).map(|p|p.body)
            .ok_or("Show this Work before opening its native actions")?;
        let owner = ModalOwner { work: id.into(), binding, body };
        let mut m = self.work_model_design.take().expect("checked model");
        let outer = self.view;
        m.session.works.get_mut(id).expect("checked Work").with_body(self, Some(body), false, |ui| {
            ui.view = outer; ui.open_terminal_menu(None);
        });
        m.modal_owner = self.overlay.is_some().then_some(owner);
        self.work_model_design = Some(m); self.dirty = true; Ok(())
    }

    fn work_modal(&mut self, action: impl FnOnce(&mut UiLoop) -> Result<Option<i32>, String>) -> Option<Result<Option<i32>, String>> {
        let owner = self.work_model_design.as_ref()?.modal_owner.clone()?;
        let mut m = self.work_model_design.take().expect("checked model");
        let valid = m.session.works.get(&owner.work).is_some_and(|w| w.native.binding.as_ref() == Some(&owner.binding));
        if !valid {
            self.overlay = None; self.menu_object = None; m.modal_owner = None;
            m.session.note("The original menu target changed; reopen actions for that Work. Nothing was sent");
            self.work_model_design = Some(m); self.dirty = true;
            return Some(Ok(None));
        }
        let outer = self.view;
        let body = m.session.last.as_ref().and_then(|c|c.frame.placements().get(&owner.work)).map(|p|p.body)
            .unwrap_or(monolex_model_core::Rect { rows: 0, cols: 0, ..owner.body });
        let work = m.session.works.get_mut(&owner.work).expect("checked Work");
        let result = work.with_body(self, Some(body), false, |ui| { ui.view = outer; action(ui) });
        if self.overlay.is_none() { m.modal_owner = None; }
        if let Some(reason) = work.native.transcript.work_notice() { m.session.notice = reason.to_owned(); }
        self.work_model_design = Some(m); self.dirty = true; Some(result)
    }
    pub(super) fn work_modal_key(&mut self, key: KeyEvent) -> Option<Result<Option<i32>, String>> {
        self.work_modal(|ui| ui.overlay_key(key))
    }
    pub(super) fn work_modal_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent) -> Option<Result<Option<i32>, String>> {
        self.work_modal(|ui| ui.overlay_mouse(mouse))
    }
    pub(super) fn live_work_key(&mut self, key: KeyEvent) -> Option<Result<Option<i32>, String>> {
        use lib_terminal_io::event::KeyEventKind;
        let session = &self.work_model_design.as_ref()?.session;
        if !session.enabled || session.live.is_none() || session.layout_mode || key.kind == KeyEventKind::Release { return None; }
        let key_id = format!("{:?}", key.code);
        let captured = (key.kind==KeyEventKind::Repeat).then(||session.held_keys.get(&key_id).cloned()).flatten()
            .or_else(|| session.input_work.as_ref().or_else(|| session.navigation.as_ref()
                .filter(|id| session.works.get(*id).is_some_and(|w| w.native.tty.copy_active())))
                .and_then(|id| session.works.get(id).map(|w| (id.clone(), w.generation))))?;
        if !session.state.tabs.contains_key(&captured.0) {
            let m = self.work_model_design.as_mut().expect("checked model");
            m.session.held_keys.remove(&key_id); m.session.note("Original Work left this view; input was not retargeted");
            self.dirty = true; return Some(Ok(None));
        }
        let kind = session.kind(&captured.0);
        let direct_ox = kind == monolex_model_core::TabKind::Conversation
            && session.works.get(&captured.0).is_some_and(|w| w.native.client.as_ref().is_some_and(|c| !c.is_unattached()));
        let submit = kind == monolex_model_core::TabKind::Conversation && key.code == KeyCode::Enter && key.modifiers.is_empty();
        if kind != monolex_model_core::TabKind::Terminal && !submit && !direct_ox { return None; }
        let mut m = self.work_model_design.take().expect("checked model");
        let body = m.session.last.as_ref().and_then(|c| c.frame.placements().get(&captured.0)).map(|p| p.body);
        let ready = m.session.works.get(&captured.0).is_some_and(|w| w.generation == captured.1)
            && (m.session.input_ready(&captured.0) || m.session.works[&captured.0].native.tty.copy_active());
        if !ready || body.is_none_or(|b| b.cols == 0 || b.rows == 0) {
            m.session.note("Input refused: the original Work has no readable visible body; nothing sent or replayed");
            self.work_model_design = Some(m); self.dirty = true;
            return Some(Ok(None));
        }
        let work = m.session.works.get_mut(&captured.0).expect("checked Work");
        let result = work.with_body(self, body, false, |ui| {
            ui.work_input_sent = false;
            if direct_ox {
                let exit = ui.editor_key(key)?;
                return Ok::<_, String>((false, exit));
            }
            if submit {
                if !ui.client.is_unattached() {
                    let device = ui.device.info();
                    let action = submit_line(
                        &mut ui.input,
                        &mut ui.client,
                        &mut ui.transcript,
                        &mut ui.scroll,
                        &mut ui.history,
                        &mut ui.catalog,
                        &mut ui.commands,
                        &ui.profile,
                        device,
                        ui.view,
                    )?;
                    ui.apply_action(action)?;
                    ui.work_input_sent = true;
                } else if ui.bound.as_ref().is_some_and(|b| b.stored) {
                    ui.transcript.show_warning("Stored Chat is read-only in this structure view. Return to the source view to Resume; the draft stays here.");
                } else { ui.submit_bound(ui.input.submission_text()); }
            } else if !ui.tty_copy_key(key)? {
                ui.native_key(key);
            }
            Ok::<_, String>((ui.work_input_sent, None))
        });
        if direct_ox && self.overlay.is_some() {
            if let (Some(binding), Some(body)) = (work.native.binding.clone(), body) {
                m.modal_owner = Some(ModalOwner { work: captured.0.clone(), binding, body });
            }
        }
        if matches!(result, Ok((true, _))) { m.session.held_keys.insert(key_id,captured); }
        if let Some(reason) = work.native.transcript.work_notice() { m.session.notice = reason.to_owned(); }
        self.work_model_design = Some(m); self.dirty = true;
        Some(result.map(|(_, exit)| exit))
    }

    pub(super) fn live_work_chord(&mut self, chord: &super::super::leader::Chord) -> bool {
        use super::super::leader::Chord;
        if !matches!(chord, Chord::CopyMode | Chord::EditHistory | Chord::Native | Chord::Literal | Chord::SplitRight | Chord::SplitDown) { return false; }
        let Some(session) = self.work_model_design.as_ref().map(|m| &m.session)
            .filter(|s| s.live.is_some() && s.enabled) else { return false; };
        let target = session.input_work.as_ref().or(session.navigation.as_ref()).and_then(|id| {
            let body = session.last.as_ref()?.frame.placements().get(id)?.body;
            (body.cols > 0 && body.rows > 0).then(|| (id.clone(), body))
        });
        let Some((id, body)) = target else {
            if matches!(chord, Chord::SplitRight | Chord::SplitDown) {
                self.work_model_notice("Open a terminal before splitting it".into());
            }
            return true;
        };
        let mut m = self.work_model_design.take().expect("checked model");
        if let Some(work) = m.session.works.get_mut(&id) {
            let previous_kind = work.native.kind(m.session.state.tabs[&id].kind);
            work.with_body(self, Some(body), false, |ui| match chord {
                Chord::CopyMode => ui.open_copy_mode(),
                Chord::EditHistory => ui.edit_history(),
                Chord::SplitRight => ui.split_terminal(crate::terminal_source::SplitAxis::Horizontal),
                Chord::SplitDown => ui.split_terminal(crate::terminal_source::SplitAxis::Vertical),
                Chord::Native if ui.bound.as_ref().is_some_and(|b| b.stored) => {
                    ui.transcript.show_warning("Return to the source view to Resume this stored Chat; its draft remains here");
                },
                Chord::Native => { if let Err(reason) = ui.press_view_button() { ui.transcript.show_warning(&reason); } },
                Chord::Literal => { ui.native_typed(vec![ui.leader.byte()]); }
                _ => (),
            });
            if matches!(chord, Chord::Native) {
                let mode = if work.native.native.is_some() { monolex_model_core::TabKind::Terminal }
                    else if work.native.bound.is_some() || work.native.client.as_ref().is_some_and(|c| !c.is_unattached()) {
                        monolex_model_core::TabKind::Conversation
                    } else { previous_kind };
                work.native.mode = Some(mode);
                if mode != previous_kind {
                    if let Some(live) = m.session.live.as_mut() {
                        live.work_modes.insert(id.clone(), mode);
                        live.display_changed(m.session.state.surface.clone(), m.session.enabled);
                    }
                }
            }
            if let Some(reason) = work.native.transcript.work_notice() { m.session.notice = reason.to_owned(); }
        }
        self.work_model_design = Some(m); self.dirty = true; true
    }
    pub(super) fn work_model_live_active(&self) -> bool {
        self.work_model_design.as_ref().is_some_and(|m| m.session.live.is_some() && m.session.enabled)
    }
    pub(super) fn work_model_owes_response(&self) -> bool {
        self.work_model_design.as_ref().filter(|m| m.session.enabled && m.session.live.is_some())
            .is_some_and(|m| m.session.works.values().any(|work| work.native.owes_response()))
    }
    pub(super) fn start_work_model_source(&mut self) {
        if let (Some(provider), Some(wake)) = (self.work_model_source.as_mut(), self.loop_wake.as_ref()) {
            provider.set_wake(wake.clone());
        }
        if let Some(provider) = self.work_model_source.as_mut() {
            if let Err(reason) = provider.refresh() { self.transcript.show_warning(&reason); }
        }
    }

    pub(super) fn poll_work_model_source(&mut self) {
        for _ in 0..32 {
            let Some(update) = self.work_model_source.as_mut().and_then(|p| p.poll()) else { break; };
            let held = self.work_model_held();
            let result = match update {
                Update::Snapshot(snapshot) => {
                    let observed = if let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.live.is_some()) {
                        m.session.observe(snapshot)
                    } else if self.work_model_design.is_none() {
                        Session::from_snapshot(snapshot).map(|session| self.mount_work_model(session))
                    } else {
                        Err("Native source observation cannot replace the isolated design fixture".into())
                    };
                    self.work_model_classic();
                    self.work_model_follow_workspace();
                    observed
                }
                Update::Originals(originals) => {
                    if let Some(live)=self.work_model_design.as_mut().and_then(|m|m.session.live.as_mut()) {
                        live.uncertain.retain(|id,_|!id.starts_with("retained:"));live.uncertain.extend(originals);Ok(())
                    } else {Ok(())}
                },
                Update::Changed { request, outcome } => self.work_model_design.as_mut()
                    .ok_or_else(|| "Original operation answered while its display is unavailable".to_owned())
                    .and_then(|m| m.session.completed(&request, outcome)),
                Update::Opened { request, binding, result } => self.accept_work_ports(request, binding, result),
                Update::Notice(reason) => { self.work_model_notice(reason); Ok(()) }
            };
            if let Err(reason) = result { self.work_model_notice(reason); }
            self.work_model_follow_departure(held);
            self.dirty = true;
        }
        let writes = self.work_model_design.as_mut().and_then(|m| m.session.live.as_mut())
            .map(|live| live.take_writes()).unwrap_or_default();
        let (refresh, reads) = self.work_model_design.as_mut().and_then(|m| m.session.live.as_mut())
            .map(|live| (std::mem::take(&mut live.refresh_requested), std::mem::take(&mut live.operation_reads))).unwrap_or_default();
        if refresh {
            let result = self.work_model_source.as_mut().ok_or("Original Work source is unavailable").and_then(|p| p.refresh().map_err(|_| "Original source refresh could not be queued"));
            if let Err(reason) = result { self.work_model_notice(reason.into()); }
        }
        for (request, original) in reads {
            if let Some(provider) = self.work_model_source.as_mut() {
                if let Err(reason) = provider.observe_operation(request, original) { self.work_model_notice(reason); }
            }
        }
        for write in writes {
            let (id, result) = match (self.work_model_source.as_mut(), write) {
                (Some(provider), PendingWrite::Graph(request)) => (request.id.clone(), provider.change(request)),
                (Some(provider), PendingWrite::Surface(request)) => (request.id.clone(), provider.surface(request)),
                (None, _) => break,
            };
            if let Err(reason) = result {
                if let Some(m) = self.work_model_design.as_mut() {
                    let _ = m.session.completed(&id, Outcome::Refused { reason });
                }
                self.dirty = true;
            }
        }
        self.park_original_native_for_work();
        self.work_model_settle_choice();
        self.poll_work_contexts();
    }

    fn poll_work_contexts(&mut self) {
        let Some(mut mounted) = self.work_model_design.take() else { return; };
        if mounted.session.live.is_none() {
            self.work_model_design = Some(mounted); return;
        }
        let enabled=mounted.session.enabled;
        let placements = mounted.session.last.as_ref().filter(|_|enabled).map(|c| c.frame.placements().clone()).unwrap_or_default();
        let focused = mounted.session.input_work.clone();
        let ids: Vec<_> = mounted.session.works.keys().cloned().collect();
        for id in ids {
            let visible = placements.get(&id).map(|p| p.body).filter(|b| b.cols > 0 && b.rows > 0);
            let live = mounted.session.live.as_mut().expect("checked live context");
            let work = mounted.session.works.get_mut(&id).expect("reconciled Work");
            let selected=mounted.session.state.tabs.get(&id);
            if !enabled||selected.is_none(){
                if !enabled && self.workspace_local_roots() && self.parked_work_socket.is_some()
                    && work.native.client.as_ref().and_then(|client| client.socket_path()) == self.parked_work_socket.as_deref() {
                    self.parked_roots.extend(work.give_root());
                }
                if !work.native.can_replace(){if let Some(body)=work.native.body{
                    let kind=work.native.mode.unwrap_or(monolex_model_core::TabKind::Terminal);
                    work.poll_original(self,kind,body,false,false);
                }}
                if work.native.can_replace(){work.native.retire_view();}
                continue;
            }
            if !work.native.opened {
                work.native.mode = live.work_modes.get(&id).copied().or(work.native.mode);
            }
            if let Some(binding) = live.bindings.get(&id).cloned() {
                if visible.is_some() && work.native.binding.as_ref() != Some(&binding) && work.native.can_replace() && !live.opening.contains_key(&id)
                    && Instant::now() >= work.native.retry_at {
                    work.native.retry_at = Instant::now() + Duration::from_secs(1);
                    let request = uuid::Uuid::new_v4().simple().to_string();
                    live.opening.insert(id.clone(), (request.clone(), binding.clone()));
                    let result = self.work_model_source.as_mut().ok_or_else(|| "Original Work source is unavailable".to_owned())
                        .and_then(|provider| provider.open(request, binding.clone()));
                    if let Err(reason) = result {
                        live.opening.remove(&id);
                        work.availability = super::super::work_model_design::Availability::Unreachable { reason };
                    }
                }
                if work.native.binding.as_ref().is_some_and(|old| old != &binding) {
                    if let Some(body) = work.native.body {
                        work.poll_original(self, mounted.session.state.tabs[&id].kind, body, false, false);
                    }
                    work.availability = super::super::work_model_design::Availability::Unreachable {
                        reason: "Original target incarnation changed; waiting for the exact new read".into() };
                    if mounted.session.input_work.as_ref() == Some(&id) {
                        mounted.session.input_work = None;
                        mounted.session.awaiting_input = Some(id.clone());
                    }
                    continue;
                }
            }
            if let Some(body) = visible.or(work.native.body) {
                let kind = mounted.session.state.tabs[&id].kind;
                let owns_menu = mounted.modal_owner.as_ref().is_some_and(|m| m.work == id && work.native.binding.as_ref() == Some(&m.binding));
                work.poll_original(self, kind, body, visible.is_some() && focused.as_ref() == Some(&id), owns_menu);
            }
            if !work.availability.takes_keys() && mounted.session.input_work.as_ref() == Some(&id) {
                mounted.session.input_work = None;
                if !matches!(work.availability, super::super::work_model_design::Availability::Ended { .. }) {
                    mounted.session.awaiting_input = Some(id.clone());
                }
            }
            if mounted.session.awaiting_input.as_ref() == Some(&id) {
                if visible.is_some() && work.availability.takes_keys() {
                    mounted.session.awaiting_input = None;
                    if mounted.session.input_work.is_none() && mounted.session.navigation.as_ref() == Some(&id) {
                        work.native.focus(true);
                        mounted.session.input_work = Some(id.clone());
                        let title = mounted.session.work_label(&id);
                        mounted.session.notice = format!("{title} · keys go to this session");
                        mounted.session.epoch = mounted.session.epoch.saturating_add(1);
                    }
                } else if matches!(work.availability, super::super::work_model_design::Availability::Ended { .. }) {
                    mounted.session.awaiting_input = None;
                }
            }
        }
        if !enabled { mounted.session.awaiting_input = None; }
        mounted.session.works.retain(|id,work|mounted.session.state.tabs.contains_key(id)||!work.editor.is_empty()||!work.native.can_replace());
        self.work_model_design = Some(mounted);
    }

    pub(super) fn work_model_notice(&mut self, reason: String) {
        if let Some(m) = self.work_model_design.as_mut() { m.session.note(reason); }
        else { self.transcript.show_warning(&reason); }
        self.dirty = true;
    }

    fn accept_work_ports(&mut self, request: String, binding: crate::work_model_source::Binding,
        result: Result<crate::work_model_source::Ports, String>) -> Result<(), String> {
        let Some(m) = self.work_model_design.as_mut() else { return Err("Work display no longer retains this read request".into()); };
        let live = m.session.live.as_mut().ok_or("The inert fixture accepts no native ports")?;
        if live.opening.get(&binding.work) != Some(&(request, binding.clone())) {
            return Err("Read preparation belongs to another original Work request".into());
        }
        live.opening.remove(&binding.work);
        if live.bindings.get(&binding.work) != Some(&binding) {
            return Err("Original Work binding changed while the read was prepared".into());
        }
        let work = m.session.works.get_mut(&binding.work).ok_or("Original Work is no longer selected")?;
        match result {
            Ok(ports) => {
                if !work.native.can_replace() { return Err("Original operation is still pending; its owner is retained for readback".into()); }
                if work.native.binding.as_ref().is_some_and(|original| original != &binding) {
                    work.generation = work.generation.checked_add(1).ok_or("Work input generation exhausted")?;
                    work.requested = None; work.confirmed = None;
                }
                work.native.install_ports(binding, ports, self.loop_wake.clone())
            },
            Err(reason) => { work.availability = super::super::work_model_design::Availability::Unreachable { reason }; Ok(()) }
        }
    }
}
