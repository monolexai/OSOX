use super::*;
use super::super::work_model_design::Work;

pub(in crate::term) struct NativeContext {
    pub(super) client: Option<RuntimeClient>,
    profile: Option<ox_protocol::ui::HostProfile>,
    ox_opening: Option<Selection>,
    catalog: plugins::Catalog,
    commands: Vec<slash::SlashItem>,
    paged: Option<crate::history::PagedCursor>,
    runtime_bin: PathBuf,
    pub(super) mode: Option<monolex_model_core::TabKind>,
    pub(super) binding: Option<crate::work_model_source::Binding>,
    pub(super) opened: bool,
    pub(super) retry_at: Instant,
    pub(super) ended: bool,
    pub(super) input_sent: bool,
    pub(super) rendered: Vec<String>,
    pub(in crate::term) footer: Vec<String>,
    pub(in crate::term) context_gauge: Option<crate::work::zone::ContextGauge>,
    pub(super) soft_wraps: Vec<bool>,
    prefix_cells: Vec<usize>,
    source_suffixes: Vec<String>,
    tabs: Vec<Vec<crate::ui::layout::TabCell>>,
    source_maps: Vec<Option<crate::ui::mapped_text::RowMap>>,
    response_sources: Vec<Option<std::sync::Arc<str>>>,
    deferred_history: Option<Result<crate::native_surface::HistoryText, String>>,
    pub(super) resize_revision: Option<u64>,
    pub(super) body: Option<monolex_model_core::Rect>,
    pub(super) native: Option<Box<dyn crate::terminal_source::TerminalSurface>>,
    pub(super) frame: Option<crate::native_surface::SurfaceFrame>,
    pub(super) tty: native_controller::Tty,
    pub(super) bound: Option<bound_controller::Bound>,
    pub(super) display: Option<crate::display::DisplaySession>,
    pub(super) conversation: Option<display_controller::Conversation>,
    pub(super) transcript: Transcript,
    pub(super) history: History,
    pub(super) drafts: Drafts,
    pub(super) select: MouseSelect,
    pub(super) select_clear_at: Option<Instant>,
    pub(super) display_next: Instant,
    pub(super) resuming: Option<crate::sidebar::SessionId>,
    pub(super) pending_bind: Option<crate::terminal_source::OpenRequest>,
    pub(super) bind_generation: u64,
    pub(super) initial_view_asked: bool,
    pub(super) explicit_tty: std::collections::BTreeSet<String>,
    pub(super) terminals: Box<dyn crate::terminal_source::TerminalSource>,
    pub(super) source: Box<dyn crate::sidebar::SidebarSource>,
    saves: canonical_save::Saves,
    right_clicks: std::collections::HashSet<Option<crate::sidebar::SessionId>>,
    source_actions: std::collections::VecDeque<Asked>,
    memo_drafts: std::collections::BTreeMap<MemoKey, String>,
    section_memo_edit: Option<crate::sidebar::SectionMemo>,
}

impl Default for NativeContext {
    fn default() -> Self {
        Self {
            client: None, profile: None, ox_opening: None,
            catalog: plugins::Catalog::default(), commands: Vec::new(), paged: None, runtime_bin: PathBuf::new(),
            mode: None,
            binding: None, opened: false, retry_at: Instant::now(), ended: false, input_sent: false,
            rendered: Vec::new(), footer: Vec::new(), context_gauge: None, soft_wraps: Vec::new(), deferred_history: None, resize_revision: None, body: None,
            prefix_cells: Vec::new(), source_suffixes: Vec::new(), tabs: Vec::new(), source_maps: Vec::new(), response_sources: Vec::new(),
            native: None, frame: None, tty: Default::default(), bound: None,
            display: None, conversation: None, transcript: Default::default(),
            history: Default::default(), drafts: Default::default(),
            select: Default::default(), select_clear_at: None,
            display_next: Instant::now(), resuming: None, pending_bind: None, bind_generation: 0,
            initial_view_asked: false, explicit_tty: Default::default(),
            terminals: Box::new(crate::terminal_source::NoTerminals),
            source: Box::new(crate::sidebar::source::NoSource),
            saves: Default::default(), right_clicks: Default::default(), source_actions: Default::default(),
            memo_drafts: Default::default(), section_memo_edit: None,
        }
    }
}
impl Drop for NativeContext {
    fn drop(&mut self) {
        self.ox_opening = None;
        self.client = None;
        if let Some(native) = self.native.as_mut() { native.detach(); }
        if let Some(bound) = self.bound.as_mut() { bound.chat.close(); }
    }
}

impl NativeContext {
    pub(super) fn retire_view(&mut self) {
        if !self.can_replace() { return; }
        self.ox_opening = None;
        self.client = None;
        self.profile = None;
        self.paged = None;
        if let Some(mut native)=self.native.take(){native.detach();}
        if let Some(mut bound)=self.bound.take(){bound.chat.close();}
        self.context_gauge = None;
        self.opened=false;
        self.retry_at=Instant::now();
    }
    pub(super) fn install_ports(&mut self, binding: crate::work_model_source::Binding,
        mut ports: crate::work_model_source::Ports, wake: Option<crate::terminal_source::Wake>) -> Result<(), String> {
        if self.binding.as_ref() == Some(&binding) && self.opened { return Ok(()); }
        if !self.can_replace() { return Err("Original Work still owns a pending operation; its result is being read before replacing this observer".into()); }
        let changed = self.binding.as_ref().is_some_and(|old| old != &binding);
        if let Some(wake) = wake { ports.terminals.set_wake(wake); }
        self.ox_opening = None;
        self.client = None;
        self.profile = None;
        self.paged = None;
        if let Some(mut surface) = self.native.take() { surface.detach(); }
        if let Some(mut bound) = self.bound.take() { bound.chat.close(); }
        self.context_gauge = None;
        self.binding = Some(binding);
        self.source = ports.source; self.terminals = ports.terminals;
        self.opened = false; self.ended = false; self.retry_at = Instant::now();
        self.resize_revision = None;
        if changed {
            self.frame = None; self.display = None; self.conversation = None;
            self.tty = Default::default(); self.select.clear(); self.select_clear_at = None;
            self.deferred_history = None;
        }
        Ok(())
    }
    pub(in crate::term) fn can_replace(&self) -> bool {
        self.ox_opening.is_none()
            && self.client.as_ref().is_none_or(|c| c.is_unattached() || !self.transcript.streaming)
            && self.bound.as_ref().is_none_or(|b| !b.pending_effect())
            && !self.saves.owes_a_reply()
            && self.source_actions.is_empty()
    }
    pub(super) fn owes_response(&self) -> bool {
        self.ox_opening.is_some()
            || (self.client.as_ref().is_some_and(|client| !client.is_unattached()) && self.transcript.streaming)
            || self.native.as_ref().is_some_and(|native| !native.wakes())
            || self.bound.as_ref().is_some_and(|bound| bound.owes_a_reply())
            || self.saves.owes_a_reply() || !self.source_actions.is_empty()
    }
    pub(in crate::term) fn frame(&self) -> Option<&crate::native_surface::SurfaceFrame> { self.frame.as_ref() }
    pub(in crate::term) fn size_note(&self) -> Option<String> {
        let columns = self.tty.observed_frame(self.frame.as_ref()).map(|frame| frame.cols);
        self.tty.size_note(columns, self.body.map(|body| body.cols))
    }
    pub(in crate::term) fn bound(&self) -> bool { self.binding.is_some() }
    pub(in crate::term) fn work_view(&self, input: &crate::work::Input<'_>, width: usize, budget: usize) -> crate::work::View {
        self.transcript.work_view(input, width, budget)
    }
    pub(in crate::term) fn notice(&mut self, reason: &str) { self.transcript.show_status(reason); }
    pub(in crate::term) fn modes(&self) -> Option<(lib_tui_render::TerminalMode, u8)> {
        self.frame.as_ref().map(|frame| (frame.modes, frame.keyboard_flags))
    }
    pub(in crate::term) fn kind(&self, fallback: monolex_model_core::TabKind) -> monolex_model_core::TabKind {
        if let Some(mode) = self.mode { return mode; }
        if self.client.as_ref().is_some_and(|c| !c.is_unattached()) || self.ox_opening.is_some() {
            return monolex_model_core::TabKind::Conversation;
        }
        if self.native.is_some() { monolex_model_core::TabKind::Terminal }
        else if self.frame.is_some() && (self.ended || self.tty.unreadable().is_some()) { fallback }
        else if self.bound.as_ref().is_some_and(|b| b.stored) || self.conversation.is_some() || self.display.is_some() {
            monolex_model_core::TabKind::Conversation
        } else { fallback }
    }
    pub(in crate::term) fn focus(&self, gained: bool) {
        if !self.ended && self.tty.unreadable().is_none() && self.frame.as_ref().is_some_and(|f| f.modes.focus_events()) {
            if let Some(native) = self.native.as_ref() {
                let _ = native.protocol_input(if gained { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
            }
        }
    }
    pub(in crate::term) fn input(&mut self, bytes: Vec<u8>, typed: bool) -> Result<(), String> {
        if self.ended { return Err("The original terminal ended; input was not sent".into()); }
        if let Some(reason) = self.tty.input_refusal() { return Err(reason); }
        let native = self.native.as_ref().ok_or("Original terminal is not readable")?;
        if typed {
            if let Some(bound) = self.bound.as_ref() { self.explicit_tty.insert(bound.session.selector()); }
            native.scroll_to_live();
        }
        native.input(bytes)
    }
    pub(in crate::term) fn resize(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        if cols == 0 || rows == 0 || self.ended { return Ok(()); }
        let revision = self.native.as_ref().ok_or("Original terminal is not readable")?.resize(cols, rows)?;
        self.resize_revision = Some(revision);
        Ok(())
    }
    pub(in crate::term) fn recover_read(&mut self) -> Result<(), String> {
        let is_ox = self.client.as_ref().is_some_and(|c| !c.is_unattached())
            || self.binding.as_ref().is_some_and(|b| matches!(
                (b.session.provider.as_str(), b.session.flavor.as_str()),
                ("ox", "ox-cli") | ("oxv1", "oxv1-cli")
            ));
        if is_ox {
            self.ended = false;
            self.client = None;
            self.opened = false;
            self.retry_at = Instant::now();
            return Ok(());
        }
        if self.ended { return Err("Original departure is retained; read recovery cannot Resume or create a replacement".into()); }
        if let Some(native) = self.native.as_ref() { native.recover_display() }
        else { self.retry_at = Instant::now(); self.opened = false; Ok(()) }
    }
}

impl Work {
    fn exchange(&mut self, ui: &mut UiLoop) {
        use std::mem::swap;
        let client = self.native.client.get_or_insert_with(|| RuntimeClient::unattached(String::new()));
        let profile = self.native.profile.get_or_insert_with(|| client.profile().clone());
        swap(client, &mut ui.client);
        swap(profile, &mut ui.profile);
        swap(&mut self.native.catalog, &mut ui.catalog);
        swap(&mut self.native.commands, &mut ui.commands);
        swap(&mut self.native.paged, &mut ui.paged);
        swap(&mut self.native.runtime_bin, &mut ui.runtime_bin);
        swap(&mut self.editor, &mut ui.input);
        swap(&mut self.scroll, &mut ui.scroll);
        swap(&mut self.native.native, &mut ui.native);
        swap(&mut self.native.frame, &mut ui.native_frame);
        self.native.tty.exchange_target(&mut ui.tty);
        swap(&mut self.native.bound, &mut ui.bound);
        swap(&mut self.native.display, &mut ui.display);
        swap(&mut self.native.conversation, &mut ui.conversation);
        swap(&mut self.native.transcript, &mut ui.transcript);
        swap(&mut self.native.history, &mut ui.history);
        swap(&mut self.native.drafts, &mut ui.drafts);
        swap(&mut self.native.select, &mut ui.select);
        swap(&mut self.native.select_clear_at, &mut ui.select_clear_at);
        swap(&mut self.native.display_next, &mut ui.display_next);
        swap(&mut self.native.resuming, &mut ui.resuming);
        swap(&mut self.native.pending_bind, &mut ui.pending_bind);
        swap(&mut self.native.bind_generation, &mut ui.bind_generation);
        swap(&mut self.native.initial_view_asked, &mut ui.initial_view_asked);
        swap(&mut self.native.ended, &mut ui.work_ended);
        swap(&mut self.native.input_sent, &mut ui.work_input_sent);
        swap(&mut self.native.rendered, &mut ui.prev_frame);
        swap(&mut self.native.soft_wraps, &mut ui.prev_soft_wraps);
        swap(&mut self.native.prefix_cells, &mut ui.prev_prefix_cells);
        swap(&mut self.native.source_suffixes, &mut ui.prev_source_suffixes);
        swap(&mut self.native.tabs, &mut ui.prev_tabs);
        swap(&mut self.native.source_maps, &mut ui.prev_source_maps);
        swap(&mut self.native.response_sources, &mut ui.prev_response_sources);
        swap(&mut self.native.deferred_history, &mut ui.work_deferred_history);
        swap(&mut self.native.explicit_tty, &mut ui.explicit_tty);
        swap(&mut self.native.terminals, &mut ui.terminals);
        swap(&mut self.native.source, &mut ui.source);
        swap(&mut self.native.saves, &mut ui.saves);
        swap(&mut self.native.right_clicks, &mut ui.right_clicks);
        swap(&mut self.native.source_actions, &mut ui.source_actions);
        swap(&mut self.native.memo_drafts, &mut ui.memo_drafts);
        swap(&mut self.native.section_memo_edit, &mut ui.section_memo_edit);
    }

    pub(super) fn with_body<T>(&mut self, ui: &mut UiLoop, body: Option<monolex_model_core::Rect>,
        background: bool, f: impl FnOnce(&mut UiLoop) -> T) -> T {
        self.native.transcript.take_look(&ui.transcript);
        self.exchange(ui);
        let previous = (ui.work_body, ui.work_background, ui.view, ui.prev_body, ui.content_geometry.take());
        ui.work_body = body; ui.work_background = background;
        if let Some(body) = body { ui.view = super::super::Viewport::embedded(body.cols, body.rows); ui.prev_body = usize::from(body.rows); }
        struct Active<'a> {
            work: &'a mut Work, ui: &'a mut UiLoop,
            previous: (Option<monolex_model_core::Rect>, bool, super::super::Viewport, usize, Option<compose::ContentGeometry>),
        }
        impl Drop for Active<'_> {
            fn drop(&mut self) {
                self.work.exchange(self.ui);
                self.ui.work_body = self.previous.0; self.ui.work_background = self.previous.1;
                self.ui.view = self.previous.2; self.ui.prev_body = self.previous.3;
                self.ui.content_geometry = self.previous.4.take();
            }
        }
        let active = Active { work: self, ui, previous };
        f(active.ui)
    }

    fn take_root(&mut self, root: ParkedRoot) {
        self.native.client = Some(root.client);
        self.native.profile = Some(root.profile);
        self.native.transcript = root.transcript;
        self.native.catalog = root.catalog;
        self.native.commands = root.commands;
        self.native.history = root.history;
        self.native.paged = root.paged;
        self.native.runtime_bin = root.runtime_bin;
        self.scroll = root.scroll;
        self.native.opened = true;
    }

    pub(super) fn give_root(&mut self) -> Option<ParkedRoot> {
        let session = self.native.binding.as_ref()?.session.clone();
        let client = self.native.client.take()?;
        let profile = self.native.profile.take()?;
        self.native.opened = false;
        Some(ParkedRoot {
            session,
            socket: client.socket_path().map(PathBuf::from),
            client,
            profile,
            transcript: std::mem::take(&mut self.native.transcript),
            catalog: std::mem::take(&mut self.native.catalog),
            commands: std::mem::take(&mut self.native.commands),
            history: std::mem::take(&mut self.native.history),
            paged: self.native.paged.take(),
            runtime_bin: self.native.runtime_bin.clone(),
            scroll: self.scroll,
        })
    }

    pub(super) fn poll_original(&mut self, ui: &mut UiLoop, kind: monolex_model_core::TabKind,
        body: monolex_model_core::Rect, foreground: bool, owns_menu: bool) {
        use super::super::work_model_design::Availability;
        if body.cols == 0 || body.rows == 0 { return; }
        self.native.body = Some(body);
        let Some(binding) = self.native.binding.clone() else { return; };
        let direct_ox = matches!(
            (binding.session.provider.as_str(), binding.session.flavor.as_str()),
            ("ox", "ox-cli") | ("oxv1", "oxv1-cli")
        ) && !self.native.terminals.owns(&binding.session);
        if direct_ox {
            self.native.mode = Some(monolex_model_core::TabKind::Conversation);
            if let Some(opening) = self.native.ox_opening.as_ref() {
                if let Some(result) = opening.poll() {
                    let mut result = result.and_then(|recorded| recorded.materialize());
                    if let Ok(prepared) = &mut result {
                        prepared.client.finish_preparation();
                    }
                    self.native.ox_opening = None;
                    match result {
                        Ok(prepared) => {
                            self.native.client = Some(prepared.client);
                            self.native.profile = Some(prepared.profile);
                            self.native.transcript = prepared.transcript;
                            self.native.catalog = prepared.catalog;
                            self.native.commands = prepared.commands;
                            self.native.history = prepared.history;
                            self.native.paged = prepared.paged;
                            self.native.runtime_bin = prepared.runtime_bin;
                            self.native.opened = true;
                        }
                        Err(reason) => {
                            self.availability = Availability::Unreachable { reason };
                            return;
                        }
                    }
                } else {
                    self.availability = Availability::Opening;
                    return;
                }
            } else if let Some(root) = (!self.native.opened).then(|| ui.hand_root_to_work(&binding.session)).flatten() {
                self.take_root(root);
            } else if !self.native.opened && Instant::now() >= self.native.retry_at && !self.native.ended {
                self.native.retry_at = Instant::now() + Duration::from_secs(1);
                let remote = if ui.workspace_local_roots() { None } else { ui.terminals.open_ox_remote(&binding.session) };
                let target = remote.map_or_else(|| SelectionTarget::Continue {
                    bin: crate::live::own_bin(&ui.runtime_bin),
                    session: binding.session.native_id.clone(),
                    row: Some(binding.session.clone()),
                }, |transport| SelectionTarget::Remote { transport, session: binding.session.clone(), source: None });
                self.native.ox_opening = Some(Selection::begin(
                    target,
                    ui.runtime_bin.clone(),
                    ui.cleanup.clone(),
                    false,
                ));
                self.availability = Availability::Opening;
                return;
            }
            if !self.native.opened {
                if !matches!(self.availability, Availability::Unreachable { .. }) {
                    self.availability = Availability::Opening;
                }
                return;
            }
            let (rows, disconnected, footer, context_gauge) = self.with_body(ui, Some(body), !foreground, |ui| {
                let other_overlay = (!owns_menu).then(|| (ui.overlay.take(), ui.palette.take()));
                let mut disconnected = None;
                if let Ok(Some(_)) = ui.client.try_wait() {
                    disconnected = Some("OX root connection closed; reconnecting".into());
                } else {
                    for _ in 0..64 {
                        let Some(line) = ui.client.try_stderr() else { break; };
                        ui.transcript.paint_runtime_stderr(&line);
                    }
                    match super::runtime_events::drain_rpc_background(
                        &mut ui.client,
                        &mut ui.transcript,
                        &mut ui.scroll,
                        ui.paged.as_mut(),
                    ) {
                        Ok(moved) => ui.dirty |= moved,
                        Err(reason) => {
                            ui.transcript.show_status(&reason);
                            disconnected = Some(reason);
                        }
                    }
                }
                let now = Instant::now();
                if work_frame_due(ui.transcript.work_cadence_frame(), ui.last_work_anim, now) {
                    ui.last_work_anim = now;
                    ui.dirty = true;
                }
                if let Some((overlay, palette)) = other_overlay { ui.overlay = overlay; ui.palette = palette; }
                let content = compose::ContentView::Conversation(&ui.transcript, ui.transcript.stream_generation);
                let (_, rows) = compose::content_window(content, usize::from(body.rows), usize::from(body.cols), &mut ui.scroll);
                ui.prev_frame = rows.clone();
                ui.prev_soft_wraps.clear();
                let mut chrome = ui.footer_chrome();
                chrome.hint = None;
                let (footer, context_gauge) = compose::work_footer(
                    &ui.transcript, usize::from(body.cols), crate::settings::runtime_row(), &chrome, compose::FooterParts::WorkPane,
                );
                (rows, disconnected, footer.rows, context_gauge)
            });
            self.native.footer = footer;
            self.native.context_gauge = context_gauge;
            self.rows = rows;
            if let Some(reason) = disconnected {
                self.native.client = None;
                self.native.opened = false;
                self.native.ended = false;
                self.native.retry_at = Instant::now() + Duration::from_secs(1);
                self.availability = Availability::Unreachable { reason };
            } else {
                self.availability = Availability::Ready;
            }
            return;
        }
        let kind = self.native.mode.unwrap_or(kind);
        self.native.mode = Some(kind);
        if !self.native.opened && Instant::now() >= self.native.retry_at && !self.native.ended {
            self.native.retry_at = Instant::now() + Duration::from_secs(1);
            let opened = self.with_body(ui, Some(body), !foreground, |ui| {
                if ui.bound.is_none() {
                    let chat = if binding.stored {
                        ui.terminals.stored_chat_with_source(&binding.session,
                            binding.stored_source.as_ref().map(|s| s.0.as_str()), binding.stored_source.as_ref().map(|s| s.1.as_str()))
                    } else { ui.terminals.chat(&binding.session) };
                    match chat {
                        Ok(chat) => {
                            let mut bound = bound_controller::Bound::new(binding.session.clone(), chat, binding.stored, None);
                            if let Some((token, identity)) = &binding.stored_source { bound.source_token = Some(token.clone()); bound.source_identity = Some(identity.clone()); }
                            ui.bound = Some(bound);
                        }
                        Err(reason) if kind != monolex_model_core::TabKind::Terminal => return Err(reason),
                        Err(reason) => { ui.bound = Some(bound_controller::Bound::without_chat(binding.session.clone(), &reason)); },
                    }
                }
                if kind == monolex_model_core::TabKind::Terminal && !binding.stored && ui.native.is_none() {
                    ui.native = Some(ui.terminals.open(&binding.session, body.cols, body.rows)?);
                    ui.tty.observe(body.rows, ui.native_frame.is_some());
                } else if ui.bound.is_some() { ui.request_bound_window(); }
                Ok::<_, String>(())
            });
            match opened {
                Ok(()) => self.native.opened = true,
                Err(reason) => { self.availability = Availability::Unreachable { reason }; return; }
            }
        }
        let (rows, availability, footer, context_gauge) = self.with_body(ui, Some(body), !foreground, |ui| {
            let other_overlay = (!owns_menu).then(|| (ui.overlay.take(), ui.palette.take()));
            ui.fit_work_box(body.rows);
            ui.poll_native(); ui.poll_display(); ui.refresh_conversation();
            ui.poll_cwd(); ui.poll_saves();
            if let Err(reason) = ui.poll_source_action() { ui.transcript.show_status(&reason); }
            if let Some((overlay, palette)) = other_overlay { ui.overlay = overlay; ui.palette = palette; }
            let native = native_controller::native_view(ui.native_frame.as_ref(), &ui.tty);
            let waiting = ui.waiting_rows();
            let content = content_of(native.as_deref(), ui.native.is_some(), ui.conversation.as_ref(), waiting.as_deref());
            let rows = content.map(|content| compose::content_window(content, usize::from(body.rows), usize::from(body.cols), &mut ui.scroll).1);
            let terminal = kind == monolex_model_core::TabKind::Terminal;
            let unread = |unread: &native_controller::Unread| {
                use native_controller::Unread;
                Some(match unread {
                    Unread::Unreachable(reason) => Availability::Unreachable { reason: reason.clone() },
                    Unread::Stale(reason) => Availability::Stale { reason: reason.clone() },
                    Unread::Empty(_) => Availability::Empty { reason: unread.reason().to_owned() },
                    Unread::Opening => Availability::Opening,
                    Unread::Closing(_) => Availability::Closing { reason: unread.reason().to_owned() },
                    Unread::Ended(_) => return None,
                })
            };
            let availability = if ui.work_ended && (terminal || ui.conversation.is_none()) {
                Availability::Ended { departure: "original terminal source reported departure".into() }
            } else if let Some(availability) = ui.tty.unread().and_then(unread) {
                availability
            } else if terminal && ui.native.is_none() {
                if ui.native_frame.is_some() {
                    Availability::Stale { reason: "Waiting for the original terminal read".into() }
                } else { Availability::Opening }
            } else if rows.is_none() {
                Availability::Unreachable { reason: "Waiting for the original read".into() }
            } else if let Some(reason) = ui.tty.paused() {
                Availability::Partial { reason: reason.to_owned() }
            } else { Availability::Ready };
            if let Some(rows) = rows.as_ref() {
                ui.prev_frame = rows.clone();
                ui.prev_soft_wraps = ui.native_frame.as_ref().map(|f| f.soft_wraps.clone()).unwrap_or_default();
            }
            let path = ui.bound.as_ref().filter(|bound| bound.path.is_none())
                .and_then(|bound| ui.sidebar.as_ref()?.tree().session(&bound.session))
                .map(|row| row.path.clone()).filter(|path| !path.is_empty());
            if let (Some(path), Some(bound)) = (path, ui.bound.as_mut()) { bound.path = Some(path); }
            let mut chrome = ui.footer_chrome();
            chrome.hint = None;
            let parts = if kind == monolex_model_core::TabKind::Conversation {
                compose::FooterParts::WorkPane
            } else {
                compose::FooterParts::FooterOnly
            };
            let (footer, context_gauge) = compose::work_footer(
                &ui.transcript, usize::from(body.cols), crate::settings::runtime_row(), &chrome, parts,
            );
            (rows, availability, footer.rows, context_gauge)
        });
        self.native.footer = footer;
        self.native.context_gauge = context_gauge;
        if let Some(rows) = rows { self.rows = rows; }
        self.availability = availability;
        if let (Some(requested), Some(revision), Some(frame)) = (self.requested, self.native.resize_revision, self.native.tty.observed_frame(self.native.frame.as_ref())) {
            if frame.resize_revision >= revision && (frame.cols, frame.height) == requested { self.confirmed = Some(requested); }
        }
        if self.native.native.is_none() && !self.native.ended && self.native.kind(kind) == monolex_model_core::TabKind::Terminal {
            self.native.opened = false;
        }
    }
}

