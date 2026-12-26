use super::*;
use crate::terminal_source::{ChatCommandFailure, LINK_FIRST_PROMPT};
use canonical_core::control::Catalog;

#[derive(Default)]
pub(super) struct State {
    pub(super) native: super::runtime_controls::State,
    pub(super) selector: Option<String>,
    pub(super) catalog: Option<Catalog>,
    asked: Option<Instant>,
    refresh: Option<Instant>,
    pub(super) next: u64,
    pending: Option<Pending>,
    pub(super) wanted: Option<String>,
    queued: std::collections::VecDeque<String>,
    picker: bool,
    pub(super) native_picker: bool,
}

struct Pending { id: u64, line: String, origin: Option<super::runtime_controls::Draft>, unknown: bool, at: Instant }
impl State {
    pub(super) fn selection(&self) -> Option<&canonical_core::control::Selection> {
        self.catalog.as_ref()?.selected.as_ref()
    }
    pub(super) fn awaiting(&self) -> bool {
        self.native.awaiting() || self.asked.is_some() || self.pending.as_ref().is_some_and(|pending| !pending.unknown)
    }
}

pub(super) fn local(name: &str) -> bool {
    matches!(name, "settings" | "help" | "hotkeys" | "changelog" | "roots" | "tasks"
        | "watch" | "new-root" | "menu" | "debug" | "quit" | "detail"
        | "runtime-plugins" | "runtimes" | "ai-backgrounds" | "copy" | "fold" | "turn" | "notes") || name == "sidebar"
        || super::setup_controller::command_role(name).is_some()
}

impl UiLoop {
    pub(super) fn command_items(&self) -> Vec<slash::SlashItem> {
        if let Some(items) = self.native_control_items() { return self.with_runtime_setup_commands(self.with_delivery_result(items)); }
        let Some(bound) = &self.bound else { return self.with_runtime_setup_commands(self.with_delivery_result(self.commands.clone())); };
        let mut items: Vec<_> = self.commands.iter().filter(|item| local(&item.value)).cloned().collect();
        if bound.commands.native.has_originals() {
            items.push(slash::SlashItem { value: "control-status".into(), label: "/control-status".into(),
                description: "Query retained original operations without retrying input".into() });
        }
        if !items.iter().any(|item| item.value == "help") {
            items.push(slash::SlashItem { value: "help".into(), label: "/help".into(), description: "Commands for this Chat".into() });
        }
        if !bound.stored {
            if let Some(catalog) = &bound.commands.catalog {
                items.extend(catalog.commands.iter().filter(|command| !local(&command.name)).map(|command|
                    slash::SlashItem { value: command.name.clone(), label: format!("/{} {}", command.name, command.hint).trim().into(),
                        description: command.description.clone() }));
            }
        }
        self.with_runtime_setup_commands(self.with_delivery_result(items))
    }

    pub(super) fn current_suggestions(&self) -> Option<slash::SlashPalette> {
        if self.native_controls_active() { return self.native_control_suggestions(); }
        let Some(bound) = &self.bound else {
            if let Some(palette)=self.reference_suggestions(){return Some(palette);}
            return slash::suggestions_in(&self.input.before_cursor(), &self.command_items(),
                &self.transcript.models, &self.transcript.thinking_levels, &self.completion_dir());
        };
        let catalog = bound.commands.catalog.as_ref();
        let models = catalog.map(|catalog| catalog.models.iter().map(|model|
            (model.provider.clone(), model.id.clone())).collect::<Vec<_>>()).unwrap_or_default();
        let thinking = catalog.and_then(Catalog::selected_model).map(|model|
            model.thinking.iter().map(|effort| effort.id.clone()).collect::<Vec<_>>()).unwrap_or_default();
        slash::suggestions_in(&self.input.before_cursor(), &self.command_items(), &models, &thinking, &self.completion_dir())
    }

    pub(super) fn completion_dir(&self) -> std::path::PathBuf {
        let usable = |dir: &str| {
            let path = std::path::Path::new(dir);
            (path.is_absolute() && path.is_dir()).then(|| path.to_path_buf())
        };
        usable(&self.transcript.cwd)
            .or_else(|| self.bound.as_ref().and_then(|bound| bound.path.as_deref()).and_then(usable))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")))
    }

    pub(super) fn request_bound_commands(&mut self) {
        let Some(bound) = self.bound.as_mut() else { return };
        let selector = bound.link.as_ref().and_then(|link| link.selector.clone())
            .or_else(|| bound.commands.selector.clone());
        if selector != bound.commands.selector {
            if bound.commands.picker { self.overlay = None; }
            let mut native = std::mem::take(&mut bound.commands.native);
            native.reset_observation();
            bound.commands = State { native, selector: selector.clone(), next: bound.commands.next,
                wanted: bound.commands.wanted.take(), queued: std::mem::take(&mut bound.commands.queued), ..Default::default() };
            self.palette = None;
        }
        if bound.stored || selector.is_none() || bound.link.as_ref().is_none_or(|link| !link.has_chat()) {
            bound.commands.catalog = None;
            if bound.commands.native.has_overlay() { self.overlay = None; }
            bound.commands.native.reset_observation();
            if bound.commands.picker { self.overlay = None; bound.commands.picker = false; }
            return;
        }
        if self.request_native_controls() && self.bound.as_ref().is_none_or(|bound| !bound.chat.native_command_fallback()) { return; }
        let bound = self.bound.as_mut().expect("bound Chat was checked");
        let now = Instant::now();
        if let Some(pending) = bound.commands.pending.as_mut().filter(|pending|
            !pending.unknown && now.saturating_duration_since(pending.at) >= Duration::from_secs(30)) {
            pending.unknown = true;
            self.transcript.show_error("Provider command timed out; Enter on the same command checks its original receipt");
            self.dirty = true;
        }
        if bound.commands.asked.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(30)) {
            bound.commands.asked = None;
            bound.commands.refresh = Some(now + Duration::from_secs(15));
        }
        if bound.commands.asked.is_some() || bound.commands.pending.is_some()
            || bound.commands.refresh.is_some_and(|at| now < at) { return; }
        match bound.chat.commands() {
            Ok(true) => bound.commands.asked = Some(now),
            Ok(false) => bound.commands.refresh = Some(now + Duration::from_secs(30)),
            Err(_) => bound.commands.refresh = Some(now + Duration::from_secs(15)),
        }
    }

    pub(super) fn on_bound_commands(&mut self, selector: &str, catalog: Result<Catalog, String>) {
        let Some(bound) = self.bound.as_mut() else { return };
        if bound.commands.selector.as_deref() != Some(selector)
            || bound.link.as_ref().and_then(|link| link.selector.as_deref()) != Some(selector) { return; }
        bound.commands.asked = None;
        bound.commands.refresh = Some(Instant::now() + Duration::from_secs(15));
        let wanted = bound.commands.wanted.take();
        match catalog {
            Ok(catalog) => bound.commands.catalog = Some(catalog),
            Err(reason) => {
                bound.commands.catalog = None;
                if wanted.is_some() { self.transcript.show_error(&reason); }
            },
        }
        if let Some(line) = wanted {
            if self.bound.as_ref().is_some_and(|bound| bound.commands.catalog.is_some()) { self.bound_command(&line, false); }
        }
        self.refresh_palette();
        self.dirty = true;
    }

    pub(super) fn bound_command(&mut self, line: &str, editor: bool) -> bool {
        if self.delivery_failure_command(line,editor){return true;}
        if self.runtime_setup_command(line, editor) { return true; }
        if self.preview_only() {
            self.transcript.show_status("Preview is read-only · return to TTY to type");
            self.dirty = true;
            return true;
        }
        if self.native_control_line(line, editor) { return true; }
        if self.bound.is_none() || !line.trim_start().starts_with('/') { return false; }
        let line = line.trim();
        let (name, argument) = line[1..].split_once(char::is_whitespace).unwrap_or((&line[1..], ""));
        let argument = argument.trim();
        if name == "copy" {
            let answer = self.conversation.as_ref().map(|chat| {
                let transcript=chat.transcript();
                transcript.last_error.clone().unwrap_or_else(||transcript.last_assistant_source.clone())
            }).unwrap_or_default();
            if answer.is_empty() { self.transcript.show_error("No agent messages to copy yet."); }
            else {
                match crate::commands::copy_selection_text(&mut self.transcript, &answer) {
                    Ok(()) => { if editor { self.input.clear(); } },
                    Err(reason) => self.transcript.show_error(&reason),
                }
            }
            self.palette = None; self.dirty = true; return true;
        }
        if name == "detail" {
            let history = self.conversation.as_ref().map(|chat| chat.transcript().response_history()).unwrap_or_default();
            if let Some(source) = history.last().cloned() {
                self.overlay = Some(Overlay::detail_history(source, history));
                if editor { self.input.clear(); }
            } else { self.transcript.show_error("No completed response or tool result to inspect"); }
            self.palette = None; self.dirty = true; return true;
        }
        if matches!(name, "help" | "menu") {
            let items = self.command_items().into_iter().map(|command| Item {
                value: format!("/{}", command.value), label: command.label,
                description: command.description, ..Default::default() }).collect();
            let title = format!("{} commands", crate::sidebar::RuntimeKey::of(&self.bound.as_ref().unwrap().session).provider);
            self.overlay = Some(if name == "help" { Overlay::help(&title, items) } else { Overlay::menu(&title, items) });
            if editor { self.input.clear(); }
            self.palette = None;
            self.dirty = true;
            return true;
        }
        if local(name) { return false; }
        let bound = self.bound.as_mut().unwrap();
        bound.commands.picker = false;
        if bound.stored {
            let session = bound.session.clone();
            self.resume_and_hold(session, line.to_owned());
            self.dirty = true; return true;
        }
        if bound.link.as_ref().is_some_and(|link| link.state == LINK_FIRST_PROMPT) {
            if bound.chat.model_picker().as_deref() == Some(line) { return self.native_terminal_command(line, editor); }
            self.transcript.show_status(&format!("{line}: send a first message to begin this conversation, or type it in the TTY"));
            self.dirty = true; return true;
        }
        if bound.link.as_ref().is_none_or(|link| !link.has_chat()) {
            let reason = bound.link.as_ref().and_then(|link| link.reason.clone())
                .unwrap_or_else(|| "this Chat is not connected to its conversation yet".into());
            self.transcript.show_status(&format!("{line}: {reason}"));
            self.dirty = true; return true;
        }
        if let Some(pending) = &bound.commands.pending {
            if pending.unknown && pending.line == line {
                match bound.chat.query_command(pending.id) {
                    Ok(()) => self.transcript.show_status("Checking the original command receipt…"),
                    Err(reason) => self.transcript.show_error(&reason),
                }
            } else {
                bound.commands.queued.push_back(line.into());
                if editor { self.input.clear(); }
                self.transcript.show_status(&format!("Command queued · {} waiting · it runs after the command before it",
                    bound.commands.queued.len()));
            }
            self.dirty = true; return true;
        }
        if bound.chat.native_command_fallback() || bound.chat.model_picker().as_deref() == Some(line) {
            return self.native_terminal_command(line, editor);
        }
        if bound.commands.catalog.is_none() {
            if bound.commands.asked.is_some() && matches!(name, "model" | "thinking") && argument.is_empty() {
                bound.commands.wanted = Some(line.into());
                self.transcript.show_status("Reading this provider's commands…");
                self.dirty = true; return true;
            }
            bound.commands.refresh = None;
        }
        if let Some(catalog) = bound.commands.catalog.as_ref().filter(|_| matches!(name, "model" | "thinking") && argument.is_empty()) {
            let items = if name == "model" {
                catalog.models.iter().map(|model| Item {
                    value: format!("/model {}/{}", model.provider, model.id),
                    label: format!("{}/{}", model.provider, model.id),
                    description: if catalog.selected.as_ref().is_some_and(|selected|
                        selected.provider == model.provider && selected.model == model.id) {
                        format!("Current · {}", model.name)
                    } else { model.name.clone() },
                    search: format!("{} {} {}", model.provider, model.id, model.name),
                    help: model.description.clone(), ..Default::default() }).collect()
            } else {
                catalog.selected_model().map(|model| model.thinking.iter().map(|effort| Item {
                    value: format!("/thinking {}", effort.id), label: effort.name.clone(),
                    description: effort.id.clone(), ..Default::default() }).collect()).unwrap_or_default()
            };
            self.overlay = Some(Overlay::menu(if name == "model" { "Provider models" } else { "Reasoning effort" }, items));
            bound.commands.picker = true;
            if !catalog.notices.is_empty() { self.transcript.show_warning(&catalog.notices.join(" · ")); }
            if editor { self.input.clear(); }
            self.palette = None; self.dirty = true; return true;
        }
        let Some(id) = bound.commands.next.checked_add(1) else {
            self.transcript.show_error("Command sequence exhausted; reopen this Chat"); self.dirty = true; return true;
        };
        match bound.chat.command(id, line.into()) {
            Ok(()) => {
                bound.commands.next = id;
                bound.commands.pending = Some(Pending { id, line: line.into(),
                    origin: editor.then(|| super::runtime_controls::Draft::of(&self.input).sent(&mut self.input, &mut self.history)),
                    unknown: false, at: Instant::now() });
                self.palette = None;
                self.transcript.show_status("Running provider command…");
            },
            Err(reason) => {
                self.transcript.show_error(&reason);
                self.transcript.show_status(&format!("{line}: {reason}"));
            },
        }
        self.dirty = true; true
    }

    pub(super) fn native_terminal_command(&mut self, line: &str, editor: bool) -> bool {
        let Some(bound) = self.bound.as_mut() else { return false };
        let Some(id) = bound.commands.next.checked_add(1) else { return true; };
        self.open_bound_tty();
        if self.native.is_none() { return true; }
        let bound = self.bound.as_mut().unwrap();
        bound.commands.selector = bound.link.as_ref().and_then(|link| link.selector.clone());
        match bound.chat.command(id, line.into()) {
            Ok(()) => {
                bound.handoff.command();
                bound.commands.native_picker = bound.chat.model_picker().as_deref() == Some(line);
                bound.commands.native.fallback();
                bound.commands.next = id;
                bound.commands.pending = Some(Pending { id, line: line.into(),
                    origin: editor.then(|| super::runtime_controls::Draft::of(&self.input).sent(&mut self.input, &mut self.history)),
                    unknown: false, at: Instant::now() });
                self.palette = None;
                self.transcript.show_status("Opening the command in its native terminal…");
            },
            Err(reason) => self.transcript.show_error(&reason),
        }
        self.dirty = true;
        true
    }

    pub(super) fn on_bound_command(&mut self, id: u64, selector: &str, result: Result<String, ChatCommandFailure>) {
        let Some(bound) = self.bound.as_mut() else { return };
        if bound.commands.selector.as_deref().unwrap_or_default() != selector
            || bound.link.as_ref().and_then(|link| link.selector.as_deref()).unwrap_or_default() != selector
            || !bound.commands.pending.as_ref().is_some_and(|pending| pending.id == id) { return; }
        let mut pending = bound.commands.pending.take().unwrap();
        match result {
            Ok(text) => {
                match pending.origin.take() {
                    Some(draft) => { draft.sent(&mut self.input, &mut self.history); },
                    None => self.history.push(&pending.line),
                }
                self.transcript.show_status(&text);
                bound.commands.refresh = None;
            },
            Err(ChatCommandFailure::Refused(reason)) => {
                if let Some(draft) = pending.origin.take() { draft.give_back(&mut self.input); }
                self.transcript.show_error(&reason);
            },
            Err(ChatCommandFailure::Unconfirmed(reason)) => {
                self.transcript.show_error(&format!("{reason}; Enter on the same command checks its original receipt"));
                pending.origin = pending.origin.take().map(|draft| draft.give_back(&mut self.input));
                pending.unknown = true;
                bound.commands.pending = Some(pending);
            },
        }
        if let Some(next) = self.bound.as_mut().filter(|bound| bound.commands.pending.is_none())
            .and_then(|bound| bound.commands.queued.pop_front()) {
            self.bound_command(&next, false);
        }
        self.dirty = true;
    }

    pub(super) fn bound_model_key(&mut self, key: KeyEvent) -> bool {
        if self.native_control_key(key) { return true; }
        if self.bound.is_none() || self.native.is_some() || self.palette.is_some() { return false; }
        if key.code == KeyCode::BackTab { return self.bound_command("/thinking", false); }
        if !key.modifiers.contains(lib_terminal_io::event::KeyModifiers::CONTROL) { return false; }
        if key.code == KeyCode::Char('l') {
            let line = self.bound.as_ref().and_then(|bound| bound.chat.model_picker()).unwrap_or_else(|| "/model".into());
            return self.bound_command(&line, false);
        }
        if key.code != KeyCode::Char('p') { return false; }
        let catalog = self.bound.as_ref().and_then(|bound| bound.commands.catalog.as_ref());
        let next = catalog.and_then(|catalog| {
            let models = catalog.models.iter().map(|model| (model.provider.clone(), model.id.clone())).collect::<Vec<_>>();
            let current = catalog.selected.as_ref().map(|selection| format!("{}/{}", selection.provider, selection.model)).unwrap_or_default();
            crate::commands::next_model(&models, &current, key.modifiers.contains(lib_terminal_io::event::KeyModifiers::SHIFT))
        });
        match next {
            Some((provider, model)) => self.bound_command(&format!("/model {provider}/{model}"), false),
            None => self.bound_command("/model", false),
        }
    }
}
