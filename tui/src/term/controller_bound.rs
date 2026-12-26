use super::*;
use crate::sidebar::model::TERMINAL_PROVIDER;
use crate::sidebar::SessionId;
use crate::terminal_source::{ChatSurface, ChatUpdate, PromptFile, TerminalLink, Way, LINK_FIRST_PROMPT, LINK_TERMINAL_ONLY};
use super::prompt_echo::{Delivery, PromptEchoes};

pub(super) const OPENING: &str = "The terminal is opening · Esc cancels";

pub(super) const ENDED_WORDS: &str = "The terminal exited · there is no TTY to go to";

pub(super) const RESUMING: &str = "Resuming in a terminal · it opens when it is ready";
pub(super) const RESUME_DESTINATIONS: &str = "resume-destination";
pub(super) const RESUME_PLACEMENT: &str = "resume-placement";
pub(super) const RELEASE_TERMINAL: &str = "release-terminal";
const RESUMING_PROMPT: &str = "Resuming session to send your message… · Esc cancels";

pub(super) const PROMPT_SENT: &str = "Prompt sent";

pub(super) const SENT_WHILE: &str = "sent while";

pub(super) const STORED_CHAT: &str = "Chat · send a message to resume · [ Resume ] opens the terminal";

const LOOKING_FOR_MESSAGE: &str = "Looking for the message…";
const MESSAGE_GONE: &str = "That message is no longer in the conversation";
const MESSAGE_FURTHER_BACK: &str = "That message is further back than can be read here";

pub(super) const CLOSE_TERMINALS: &str = "terminal-close:";

pub(super) const CONTINUED: &str = "The resume ended by itself; the conversation continues in its fork";
pub(super) const MADE_MEANWHILE: &str = "A terminal made meanwhile runs; ⏎ on its sidebar row opens it";

pub(super) const MADE_NOT_SHOWN: &str = "The terminal was made and runs, but is not shown; ⏎ on its sidebar row opens it";

pub(super) const CHAT_WINDOW_BLOCKS: u16 = 512;
pub(super) const CHAT_WINDOW_OPEN_BLOCKS: u16 = 64;
pub(super) const CHAT_AUDIT_BLOCKS: u16 = 512;
pub(super) const CHAT_WINDOW_FLOOR: u16 = 16;
const DISPLAY_RESPONSE_LIMIT: &str = "display_response_limit";

const CHAT_READ_WAIT: Duration = Duration::from_secs(15);

const CHAT_UPDATES_PER_TURN: usize = 64;

const NO_TURNS_YET: &str = "no turns yet";
const CONNECTS_ON_SEND: &str = "Connects when you send a message";

const CHAT_INIT_UNAVAILABLE: &str = "chat-init-unavailable";

struct UnavailableChat {
    reason: String,
}

impl UnavailableChat {
    fn new(error: &str) -> Self {
        let detail: String = reason_words(error).chars().filter(|ch| !ch.is_control()).take(512).collect();
        Self { reason: if detail.is_empty() { "Chat is unavailable".into() } else { format!("Chat is unavailable: {detail}") } }
    }

    fn link(&self) -> TerminalLink {
        TerminalLink { state: CHAT_INIT_UNAVAILABLE.into(), reason: Some(self.reason.clone()), ..TerminalLink::default() }
    }
}

impl ChatSurface for UnavailableChat {
    fn poll(&mut self) -> Option<ChatUpdate> { None }
    fn window(&mut self, _: u16, _: u16) -> Result<(), String> { Err(self.reason.clone()) }
    fn payload(&mut self, _: String, _: String, _: u64, _: u64) -> Result<(), String> { Err(self.reason.clone()) }
    fn submit(&mut self, _: String) -> Result<(), String> { Err(self.reason.clone()) }
    fn close(&mut self) {}
}

pub(super) const HOST_UNSURE: &str = "the terminal's session could not be confirmed just now; try again";

pub(super) fn refused_words(reason: &str, leader: &str) -> String {
    let words = reason_words(reason);
    if words.contains("[ TTY ]") { format!("Not sent: {words}") }
    else { format!("Not sent: {words} · [ TTY ] or {leader} {leader} for the terminal") }
}

pub(super) fn reason_words(reason: &str) -> String {
    let reason = reason.trim();
    let code = reason.split_once(':').map_or(reason, |(code, _)| code).trim();
    let is_code = code.contains('_')
        && code
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
    if !is_code {
        return reason.to_owned();
    }
    if ["busy", "transient", "changed_during_read", "timeout", "timed_out"]
        .iter()
        .any(|unsure| code.contains(unsure))
    {
        return HOST_UNSURE.to_owned();
    }
    "the host could not answer".to_owned()
}

const LOADING_SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn loading_spinner(step: usize) -> &'static str {
    if crate::glyphs::ascii() { crate::glyphs::ascii_spinner(step) }
    else { LOADING_SPINNER[step % LOADING_SPINNER.len()] }
}

fn loading_step(started: Instant) -> usize {
    let interval = crate::settings::spinner_interval().as_millis().max(1);
    (started.elapsed().as_millis() / interval) as usize
}

#[derive(Clone)]
pub(super) struct CachedWindow {
    selector: Option<String>,
    alias: Option<(String, String)>,
    value: serde_json::Value,
}

pub(super) fn pending_chat_rows(
    provider: &str,
    native_id: &str,
    awaiting: bool,
    loading_stage: Option<&str>,
    read_note: Option<&str>,
    started: Instant,
) -> Vec<String> {
    use crate::palette::{styled, Style};
    let short: String = native_id.chars().take(8).collect();
    let spinner = loading_spinner(loading_step(started));
    let secs = started.elapsed().as_secs();
    let base = if let Some(note) = read_note {
        note
    } else if let Some(stage) = loading_stage {
        stage
    } else if awaiting {
        "Connecting to session…"
    } else {
        "Loading conversation…"
    };
    let status = if secs >= 2 {
        format!(
            "  {} {} {}",
            styled(spinner, Style::Accent),
            styled(base, Style::Dim),
            styled(&format!("({secs}s)"), Style::Dim),
        )
    } else {
        format!("  {} {}", styled(spinner, Style::Accent), styled(base, Style::Dim))
    };
    let rows = vec![
        String::new(),
        format!(
            "  {}  {}",
            styled(&provider.to_uppercase(), Style::Accent),
            styled(&short, Style::Dim)
        ),
        status,
    ];
    rows.iter().map(|row| crate::paint::safe_row(row)).collect()
}

pub(super) fn unreadable_rows(provider: &str, native_id: &str, words: &str) -> Vec<String> {
    use crate::palette::{styled, Style};
    let short: String = native_id.chars().take(8).collect();
    let rows = vec![
        String::new(),
        format!(
            "  {}  {}",
            styled(&provider.to_uppercase(), Style::Accent),
            styled(&short, Style::Dim)
        ),
        format!("  {words}"),
        format!("  {}", styled("Nothing typed is sent · ⏎ on a sidebar row opens another session", Style::Dim)),
    ];
    rows.iter().map(|row| crate::paint::safe_row(row)).collect()
}

pub(super) struct Bound {
    pub(super) session: SessionId,
    pub(super) chat: Box<dyn ChatSurface>,
    pub(super) interactions: super::interaction_controller::State,
    pub(super) commands: super::provider_commands::State,
    pub(super) handoff: canonical_core::terminal::Handoff,
    last_reading: Option<(canonical_core::terminal::InputState, Option<canonical_core::terminal::NativeKind>)>,
    surface_later: Option<(String, canonical_core::terminal::Observation)>,
    pub(super) stored: bool,
    pub(super) source_token: Option<String>,
    pub(super) source_identity: Option<String>,
    pub(super) link: Option<TerminalLink>,
    preview: crate::terminal_preview::State,
    sdk_output: crate::sdk_output::State,
    sdk_canonical: crate::sdk_output::CanonicalState,
    sdk_display_alias: Option<(String, String)>,
    preview_view: bool,
    window: Option<Instant>,
    opened_at: Instant,
    loading_stage: Option<String>,
    loading_tick: usize,
    read_wait_noticed: bool,
    read_note: Option<String>,
    omissions_said: Option<String>,
    window_mark: Option<serde_json::Value>,
    window_blocks: u16,
    window_ceiling: u16,
    window_has_older: bool,
    window_refused: bool,
    page_asked: bool,
    page_again: Option<Instant>,
    reach: Option<Reach>,
    payload: Option<(Instant, String)>,
    pub(super) submitted: Option<SubmittedPrompt>,
    resume_prompt: Option<ResumePrompt>,
    queued: std::collections::VecDeque<QueuedPrompt>,
    pub(super) echoes: PromptEchoes,
    pub(super) path: Option<String>,
    status: Option<crate::statusline::Snapshot>,
    status_at: Option<Instant>,
    status_enabled: bool,
    pub(super) live: Option<serde_json::Value>,
    live_ended: Option<Instant>,
    live_next: Option<serde_json::Value>,
    window_asked: Option<Instant>,
}

struct Reach {
    message: String,
    asked: bool,
}

pub(super) struct SubmittedPrompt {
    draft_source:SessionKey,
    draft: LineEditor,
    echo: u64,
    selector: Option<String>,
    first_prompt: bool,
    cleared_revision: u64,
    view_revision: u64,
    selection:Option<(crate::prompt_selection::Selection,u64)>,
}

pub(super) struct ResumePrompt {
    session: SessionId,
    text: String,
    revision: u64,
}

struct QueuedPrompt {
    echo: u64,
    text: String,
    draft: LineEditor,
    files: Vec<PromptFile>,
    selection: Option<(crate::prompt_selection::Selection, u64)>,
}

impl Bound {
    pub(super) fn prompt_targets(&self) -> Vec<String> {
        let choice = |settings: &Option<(crate::prompt_selection::Selection,u64)>|
            settings.as_ref().map_or_else(||"Runtime settings".into(), |(selection,_)|selection.label());
        let mut rows=Vec::new();
        if let Some(item)=&self.submitted { rows.push(format!("Submitted  {}",choice(&item.selection))); }
        for (i,item) in self.queued.iter().enumerate() {
            rows.push(format!("Waiting {}  {}",i+1,choice(&item.selection)));
        }
        rows
    }

    pub(super) fn confirming_selected_model(&self) -> bool {
        self.handoff.automatic() && self.submitted.as_ref().is_some_and(|sent| sent.selection.is_some())
    }

    pub(super) fn typed_here(&self, kind: Option<canonical_core::terminal::NativeKind>) -> bool {
        kind == Some(canonical_core::terminal::NativeKind::Draft)
            && (self.submitted.is_some() || self.commands.native_picker && self.handoff.automatic())
    }

    pub(super) fn new(session: SessionId, chat: Box<dyn ChatSurface>, stored: bool, path: Option<String>) -> Self {
        Self {
            session,
            chat,
            interactions: Default::default(),
            commands: Default::default(),
            handoff: Default::default(),
            last_reading: None,
            surface_later: None,
            stored,
            source_token: None,
            source_identity: None,
            link: None,
            preview: Default::default(),
            sdk_output: Default::default(),
            sdk_canonical: Default::default(),
            sdk_display_alias: None,
            preview_view: false,
            window: None,
            opened_at: Instant::now(),
            loading_stage: None,
            loading_tick: 0,
            read_wait_noticed: false,
            read_note: None,
            omissions_said: None,
            window_mark: None,
            window_blocks: CHAT_WINDOW_OPEN_BLOCKS,
            window_ceiling: CHAT_WINDOW_BLOCKS,
            window_has_older: false,
            window_refused: false,
            page_asked: false,
            page_again: None,
            reach: None,
            payload: None,
            submitted: None,
            resume_prompt: None,
            queued: Default::default(),
            echoes: PromptEchoes::default(),
            path,
            status: None,
            status_at: None,
            status_enabled: false,
            live: None,
            live_ended: None,
            live_next: None,
            window_asked: None,
        }
    }

    pub(super) fn sdk_selection_matches(&self, logical: &str) -> bool {
        !self.stored && (self.session.selector() == logical
            || self.session.provider == "terminal" && self.session.flavor == "monolex-headless"
                && self.chat.sdk_surface(logical).as_ref() == Some(&self.session))
    }

    pub(super) fn sdk_link_matches(&self, logical: &str) -> bool {
        self.sdk_selection_matches(logical) && self.link.as_ref().is_some_and(|link|
            link.has_chat() && !link.ended() && link.selector.as_deref() == Some(logical))
    }

    pub(super) fn owes_a_reply(&self) -> bool {
        self.window.is_some() || self.payload.is_some() || self.submitted.is_some() || self.resume_prompt.is_some()
            || !self.queued.is_empty()
            || self.interactions.awaiting()
            || self.commands.awaiting()
            || self.live.as_ref().is_some_and(|live| live["state"] == "streaming")
            || self.live_next.is_some()
            || (!self.stored && self.link.is_none())
    }
    #[cfg(feature = "work-model")]
    pub(super) fn pending_effect(&self) -> bool {
        self.submitted.is_some() || self.resume_prompt.is_some() || !self.queued.is_empty()
            || self.interactions.awaiting() || self.commands.awaiting()
    }

    fn parks(&self) -> bool {
        self.submitted.is_some() || !self.queued.is_empty()
    }

    fn selection_declined(&mut self, id: u64) -> Option<(crate::prompt_selection::Selection, u64)> {
        let declined = self.submitted.as_ref().filter(|sent| sent.echo == id)?.selection.clone()?;
        for waiting in &mut self.queued {
            waiting.selection.take_if(|(selection, _)| *selection == declined.0);
        }
        Some(declined)
    }

    fn send_queued(&mut self, draft_source: SessionKey, cleared_revision: u64, view_revision: u64) -> Option<Result<(), (u64, String)>> {
        let queued = self.queued.pop_front()?;
        self.echoes.remove(queued.echo);
        let sent = queued.files.iter().rev().fold(queued.text.clone(), |mut sent, file| {
            sent.replace_range(file.start..file.end, "");
            sent
        });
        let echo = self.echoes.push(&queued.text, &sent);
        let submitted = if let Some((selection, _)) = queued.selection.clone() {
            self.chat.submit_selected_prompt(echo, queued.text.clone(), queued.files, selection, self.commands.native.selection_association())
        } else if queued.files.is_empty() {
            self.chat.submit_prompt(echo, queued.text.clone())
        } else {
            self.chat.submit_prompt_with_files(echo, queued.text.clone(), queued.files)
        };
        if let Err(error) = submitted {
            self.echoes.remove(echo);
            return Some(Err((echo, error)));
        }
        let first_prompt = self.link.as_ref().is_some_and(|link| link.state == LINK_FIRST_PROMPT);
        let selector = if first_prompt { None } else {
            self.link.as_ref().and_then(|link| link.selector.clone())
                .or_else(|| (!crate::sidebar::model::is_terminal(&self.session.provider)).then(|| self.session.selector()))
        };
        self.submitted = Some(SubmittedPrompt { draft_source, draft: queued.draft, echo, selector, first_prompt,
            cleared_revision, view_revision, selection: queued.selection });
        Some(Ok(()))
    }

    #[cfg(feature = "work-model")]
    pub(super) fn without_chat(session: SessionId, reason: &str) -> Self {
        let chat = UnavailableChat::new(reason);
        let link = chat.link();
        let mut bound = Self::new(session, Box::new(chat), false, None);
        bound.link = Some(link); bound
    }

    pub(super) fn looking_for_message(&self) -> bool {
        self.reach.is_some()
    }

    fn status_session(&self, link: Option<&TerminalLink>) -> Option<SessionId> {
        if let Some(link) = link.filter(|link| link.has_chat()) {
            link.selector.as_deref().and_then(SessionId::from_selector)
        } else {
            (self.session.provider == TERMINAL_PROVIDER).then(|| self.session.clone())
        }
    }
}

pub(super) fn opens_in_tty(session: &SessionId, explicit: bool) -> bool {
    explicit || crate::sidebar::model::is_terminal(&session.provider)
}

pub(super) fn bound_button(tty: bool, opening: bool, link: Option<&TerminalLink>) -> compose::ViewButton {
    if tty && opening && !link.is_some_and(TerminalLink::opens_chat) {
        compose::ViewButton {
            label: compose::BUTTON_BUSY,
            enabled: false,
        }
    } else if tty && link.is_some_and(|link| link.state == LINK_TERMINAL_ONLY && !link.has_readable_chat()) {
        compose::ViewButton {
            label: compose::BUTTON_TTY_ONLY,
            enabled: false,
        }
    } else if tty {
        compose::ViewButton {
            label: compose::BUTTON_CHAT,
            enabled: link.is_some_and(|link| link.opens_chat() || link.state == CHAT_INIT_UNAVAILABLE),
        }
    } else {
        compose::ViewButton {
            label: compose::BUTTON_TTY,
            enabled: !link.is_some_and(TerminalLink::ended),
        }
    }
}

pub(super) fn stored_button(resuming: bool) -> compose::ViewButton {
    if resuming {
        compose::ViewButton {
            label: compose::BUTTON_BUSY,
            enabled: false,
        }
    } else {
        compose::ViewButton {
            label: compose::BUTTON_RESUME,
            enabled: true,
        }
    }
}

pub(super) fn shows(display: &crate::display::DisplaySession, selector: &str) -> bool {
    let key = display.expected();
    SessionId::from_selector(selector) == Some(SessionId::new(key.provider.as_str(), key.flavor.as_str(), &key.native_id))
}

impl UiLoop {
    pub(super) fn bind(&mut self, session: SessionId) {
        self.dirty = true;
        if self
            .bound
            .as_ref()
            .is_some_and(|bound| bound.session == session && !bound.stored)
        {
            let window = self.window_context();
            if let Some(panel) = self.sidebar.as_mut().filter(|_| window) {
                panel.reveal_session(&session, &mut self.sides);
            }
            self.send_window_edits();
            self.sides.focus(None);
            if self.tty.ended() {
                self.close_native();
            }
            if self.native.is_none() && self.display.is_none() && !self.preview_only() {
                let explicit = self.explicit_tty.contains(&session.selector());
                if opens_in_tty(&session, explicit) {
                    self.open_bound_tty();
                }
            }
            return;
        }
        if !self.bind_admitted() {
            return;
        }
        self.cancel_prepared_bind();
        let Some(generation) = self.bind_generation.checked_add(1) else {
            self.transcript.show_warning("Open request limit reached; reopen this viewer");
            return;
        };
        self.bind_generation = generation;
        let request = crate::terminal_source::OpenRequest { generation, session: session.clone() };
        match self.terminals.prepare_open(&request) {
            Ok(Some(crate::terminal_source::PreparedOpen::Bound)) => self.bind_now(session),
            Ok(Some(crate::terminal_source::PreparedOpen::Stored)) => self.bind_stored(session),
            Ok(None) => {
                self.pending_bind = Some(request);
                self.transcript.show_status("Opening selected session… · Esc cancels");
            }
            Err(error) => self.transcript.show_warning(&error),
        }
    }

    pub(super) fn cancel_prepared_bind(&mut self) {
        if self.pending_bind.take().is_some() {
            self.terminals.cancel_prepare_open();
            self.release_held("Opening cancelled");
            self.dirty = true;
        }
    }

    pub(super) fn poll_prepared_bind(&mut self) {
        if self.pending_bind.is_none() { return; }
        if !self.ready.is_empty() || !self.pending.is_empty() || self.terminal_input.pending() { return; }
        let Some((request, result)) = self.terminals.poll_prepared_open() else { return; };
        if self.pending_bind.as_ref() != Some(&request) { return; }
        let session = request.session;
        self.pending_bind = None;
        self.release_held("Opening finished");
        self.dirty = true;
        match result {
            Ok(crate::terminal_source::PreparedOpen::Bound) if self.bind_admitted() => self.bind_now(session),
            Ok(crate::terminal_source::PreparedOpen::Stored) => self.bind_stored(session),
            Ok(_) => {},
            Err(error) => self.transcript.show_warning(&error),
        }
    }

    fn bind_now(&mut self, session: SessionId) {
        self.dirty = true;
        if !self.workspace_local_roots()
            && matches!(session.provider.as_str(), "ox" | "oxv1")
            && !self.terminals.owns(&session)
        {
            if let Some(transport) = self.terminals.open_ox_remote(&session) {
                self.begin_selection(SelectionTarget::Remote { transport, session, source: None });
                return;
            }
        }
        if let Some(index) = self.parked_chats.iter().position(|(_, parked)| parked.session == session) {
            let (key, parked) = self.parked_chats.remove(index);
            if self.restore_parked(key, parked) {
                self.initial_view_asked = true;
                if !self.restore_cached_window(&session) {
                    self.transcript.show_status("Chat · loading its window");
                }
                self.request_bound_window();
            }
            return;
        }
        #[cfg(feature = "work-model")]
        let paused_for_work = self.work_body.is_none() && self.work_model_live_active();
        #[cfg(not(feature = "work-model"))]
        let paused_for_work = false;
        #[cfg(feature = "work-model")]
        if paused_for_work { self.work_model_choose(session.clone()); }
        let has_native = self.terminals.can_observe_native(&session);
        let mut fallback_tty: Option<Box<dyn crate::terminal_source::TerminalSurface>> = None;
        let (chat, unavailable): (Box<dyn ChatSurface>, Option<TerminalLink>) = match self.terminals.chat(&session) {
            Ok(chat) => (chat, None),
            Err(error) if has_native => {
                let chat = UnavailableChat::new(&error);
                if !paused_for_work {
                    let (cols, rows) = self.native_size();
                    match self.terminals.open(&session, cols, rows) {
                        Ok(surface) => fallback_tty = Some(surface),
                        Err(error) => {
                            self.transcript.show_status(&format!("{}: {} · No terminal to open: {}", session.selector(), chat.reason, reason_words(&error)));
                            return;
                        }
                    }
                }
                let link = chat.link();
                (Box::new(chat), Some(link))
            }
            Err(error) => {
                self.transcript
                    .show_status(&format!("{}: {error}", session.selector()));
                return;
            }
        };
        let tty = has_native && (unavailable.is_some() || opens_in_tty(&session, self.explicit_tty.contains(&session.selector())));
        if !self.install_bound(session, chat, false, None) {
            if let Some(mut surface) = fallback_tty { surface.detach(); }
            return;
        }
        if let Some(link) = unavailable.clone() {
            self.bound.as_mut().expect("the binding was installed").link = Some(link);
        }
        self.initial_view_asked = true;
        if tty {
            if let Some(surface) = fallback_tty { self.install_native(surface); }
            else { self.open_bound_tty(); }
            if self.native.is_some() {
                if let Some(reason) = unavailable.and_then(|link| link.reason) {
                    self.transcript.show_status(&reason);
                }
            }
        } else {
            let cached = self.restore_cached_window(&self.bound.as_ref().expect("the binding was installed").session.clone());
            if !cached {
                self.transcript.show_status(if has_native {
                    "Chat · loading its window · [ TTY ] for the terminal"
                } else { "Chat · loading its window" });
            }
            self.request_bound_window();
        }
    }

    pub(super) fn bind_stored(&mut self, session: SessionId) {
        self.bind_stored_with_source(session, None);
    }

    pub(super) fn bind_stored_with_source(&mut self, session: SessionId, source: Option<(String, String)>) {
        self.dirty = true;
        if !self.workspace_local_roots()
            && matches!(session.provider.as_str(), "ox" | "oxv1")
            && !self.terminals.owns(&session)
        {
            if let Some(transport) = self.terminals.open_ox_remote(&session) {
                self.begin_selection(SelectionTarget::Remote { transport, session, source });
                return;
            }
        }
        self.read_stored(session, source);
    }

    pub(super) fn read_stored(&mut self, session: SessionId, source: Option<(String, String)>) {
        if self.bound.as_ref().is_some_and(|bound| bound.session == session && bound.stored
            && bound.source_token.as_deref() == source.as_ref().map(|source| source.0.as_str())
            && bound.source_identity.as_deref() == source.as_ref().map(|source| source.1.as_str())) {
            let window = self.window_context();
            if let Some(panel) = self.sidebar.as_mut().filter(|_| window) {
                panel.reveal_session(&session, &mut self.sides);
            }
            self.send_window_edits();
            self.sides.focus(None);
            return;
        }
        if !self.bind_admitted() {
            return;
        }
        let chat = match self.terminals.stored_chat_with_source(&session,
            source.as_ref().map(|source| source.0.as_str()), source.as_ref().map(|source| source.1.as_str())) {
            Ok(chat) => chat,
            Err(error) => {
                self.transcript
                    .show_status(&format!("{}: {error}", session.selector()));
                return;
            }
        };
        if !self.install_bound(session, chat, true, source) {
            return;
        }
        self.initial_view_asked = true;
        let legacy_draft = self.bound.as_ref().is_some_and(|bound| {
            if bound.source_identity.is_none() { return false; }
            let key = self.workspace_draft_key(SessionKey::bound(bound.session.clone()));
            self.drafts.contains(&key)
        });
        self.transcript.show_status(if legacy_draft {
            "Chat · read-only · an earlier draft is saved under an unverified session and has not been moved"
        } else { STORED_CHAT });
        if let Some(bound_session) = self.bound.as_ref().map(|bound| bound.session.clone()) {
            self.restore_cached_window(&bound_session);
        }
        self.request_bound_window();
    }

    fn install_bound(&mut self, session: SessionId, mut chat: Box<dyn ChatSurface>, stored: bool, source: Option<(String, String)>) -> bool {
        let path = self.sidebar_path(&session);
        if !self.park_current_root() || !self.unbind() {
            chat.close();
            return false;
        }
        self.close_native();
        self.reset_display();
        self.clear_content_view();
        let window = self.window_context();
        if let Some(panel) = self.sidebar.as_mut().filter(|_| window) {
            panel.set_bound(Some(&session), &mut self.sides);
        }
        self.send_window_edits();
        self.bound = Some(Bound::new(session, chat, stored, path));
        if let (Some(bound), Some((token, identity))) = (self.bound.as_mut(), source) {
            bound.source_token = Some(token); bound.source_identity = Some(identity);
        }
        self.frontend.adopted();
        self.drafts.restore(&self.draft_key(), &mut self.input);
        self.history.reset_browse();
        self.refresh_palette();
        self.sides.focus(None);
        self.refocus_sidebar = false;
        true
    }

    fn restore_parked(&mut self, key: SessionKey, bound: Bound) -> bool {
        let session = bound.session.clone();
        if !self.park_current_root() || !self.unbind() {
            self.parked_chats.push((key, bound));
            return false;
        }
        self.close_native();
        self.reset_display();
        self.clear_content_view();
        let window = self.window_context();
        if let Some(panel) = self.sidebar.as_mut().filter(|_| window) {
            panel.set_bound(Some(&session), &mut self.sides);
        }
        self.send_window_edits();
        self.bound = Some(bound);
        self.frontend.adopted();
        let draft_key = self.draft_key();
        self.drafts.restore(&draft_key, &mut self.input);
        self.history.reset_browse();
        self.refresh_palette();
        self.sides.focus(None);
        self.refocus_sidebar = false;
        true
    }

    pub(super) fn poll_parked(&mut self) {
        let current = self.draft_key();
        let mut index = 0;
        while index < self.parked_chats.len() {
            let (key, parked) = &mut self.parked_chats[index];
            for _ in 0..CHAT_UPDATES_PER_TURN {
                let Some(update) = parked.chat.poll() else { break; };
                match update {
                    ChatUpdate::Link(link) => parked.link = Some(link),
                    ChatUpdate::SelectionDeclined { id } => if let Some((selection, revision)) = parked.selection_declined(id) {
                        self.drafts.selection_applied(revision, &selection);
                    },
                    ChatUpdate::Submitted(result) => if let Some(sent) = parked.submitted.take() {
                        match result {
                            Err(error) if !error.starts_with(SENT_WHILE) => {
                                self.drafts.remember_failure(&current, super::delivery_failure::Failure::new(sent.draft_source.clone(),
                                    sent.selector.clone(), sent.echo,
                                    if sent.selection.is_some() { "Selected-model message" } else { "Message send" }, false, &error));
                                parked.echoes.settle(sent.echo, Delivery::Failed);
                            }
                            result => {
                                self.drafts.delivery_succeeded(&sent.draft_source, sent.selector.as_deref(), sent.echo);
                                if let (Ok(()), Some((selection, revision))) = (&result, &sent.selection) {
                                    self.drafts.selection_applied(*revision, selection);
                                }
                                parked.echoes.succeeded(sent.echo);
                            }
                        }
                    },
                    ChatUpdate::NoTerminal { reason, .. } => if let Some(sent) = parked.submitted.take() {
                        self.drafts.remember_failure(&current, super::delivery_failure::Failure::new(sent.draft_source.clone(),
                            sent.selector.clone(), sent.echo, "Message send", false, &reason));
                        parked.echoes.settle(sent.echo, Delivery::Failed);
                    },
                    ChatUpdate::SubmissionUnconfirmed(reason) => if let Some(sent) = parked.submitted.take() {
                        let mut failure = super::delivery_failure::Failure::new(sent.draft_source.clone(), sent.selector.clone(),
                            sent.echo, if sent.selection.is_some() { "Selected-model message" } else { "Message send" }, true, &reason);
                        failure.first_prompt = sent.first_prompt;
                        self.drafts.remember_failure(&current, failure);
                        parked.echoes.settle(sent.echo, Delivery::Unconfirmed);
                    },
                    ChatUpdate::SubmissionRefused { id, reason } => {
                        self.drafts.delivery_refused(id, &reason);
                        parked.echoes.refuse_unconfirmed(id);
                    },
                    ChatUpdate::PromptObserved { id, .. } => {
                        parked.echoes.remove(id);
                        if let Some(sent) = parked.submitted.take_if(|sent| sent.echo == id) {
                            self.drafts.delivery_succeeded(&sent.draft_source, sent.selector.as_deref(), sent.echo);
                        }
                        self.drafts.delivery_observed(id);
                    },
                    _ => {}
                }
            }
            if parked.submitted.is_none() && !parked.stored
                && parked.link.as_ref().is_some_and(|link| link.has_chat() || link.state == LINK_FIRST_PROMPT) {
                let selector = parked.link.as_ref().and_then(|link| link.selector.clone());
                if let Some(Err((echo, error))) = parked.send_queued(key.clone(), 0, 0) {
                    self.drafts.remember_failure(&current, super::delivery_failure::Failure::new(key.clone(), selector, echo,
                        "Source request", false, &error));
                }
            }
            if parked.parks() {
                index += 1;
            } else {
                let (_, mut done) = self.parked_chats.remove(index);
                done.chat.close();
            }
        }
    }

    pub(super) fn bound_row(&self) -> Option<SessionId> {
        let bound = self.bound.as_ref()?;
        let named = bound
            .link
            .as_ref()
            .and_then(|link| link.selector.as_deref())
            .and_then(SessionId::from_selector)
            .filter(|named| {
                crate::sidebar::model::is_terminal(&bound.session.provider)
                    || named.provider == bound.session.provider
            });
        Some(named.unwrap_or_else(|| bound.session.clone()))
    }

    fn sidebar_path(&self, session: &SessionId) -> Option<String> {
        self.sidebar
            .as_ref()
            .and_then(|panel| panel.offline_session(session))
            .filter(|row| !row.path.is_empty())
            .map(|row| row.path.clone())
    }

    pub(super) fn refresh_bound_path(&mut self) {
        let path = self
            .bound
            .as_ref()
            .and_then(|bound| self.sidebar_path(&bound.session));
        if let (Some(path), Some(bound)) = (path, self.bound.as_mut()) {
            if bound.path.as_deref() == Some(&path) { return; }
            bound.path = Some(path);
            if let Some(status) = bound.status.as_mut() {
                status.cwd.clone_from(&bound.path);
                status.branch = None;
            }
            let session = bound.status_enabled.then(|| bound.status_session(bound.link.as_ref())).flatten();
            let _ = bound.chat.watch_status(session, bound.path.clone());
            self.dirty = true;
        }
    }

    pub(super) fn bound_placeholder(&self) -> Option<String> {
        let bound = self.bound.as_ref()?;
        if self.preview_only() { return Some("Preview · read-only · return to TTY to type".into()); }
        if bound.link.as_ref().is_some_and(|link| link.state == crate::terminal_source::LINK_RECORDED_HISTORY) {
            return Some(format!("Recorded session · {} · TTY selection unverified", bound.session.selector()));
        }
        if bound.interactions.waiting() { return Some("Needs you · /respond opens the request".into()); }
        if bound.stored {
            if !self.resumes_in_a_terminal(&bound.session) {
                return Some(format!("{} · read-only", self.runtime_label(&bound.session)));
            }
            return Some(crate::help::STORED_PLACEHOLDER.to_owned());
        }
        if bound.link.as_ref().is_some_and(TerminalLink::ended) {
            return Some(crate::help::ENDED_PLACEHOLDER.to_owned());
        }
        let placeholder = self.sidebar.as_ref().map_or_else(|| self.runtime_label(&bound.session),
            |panel| panel.session_label(&bound.session));
        if bound.link.as_ref().is_some_and(|link| link.state == "awaiting" && link.reason.as_deref() == Some(CONNECTS_ON_SEND)) {
            return Some(format!("{placeholder} · {CONNECTS_ON_SEND}"));
        }
        Some(placeholder)
    }

    pub(super) fn bound_loading_frame(&self) -> Option<Duration> {
        if self.native.is_some() || self.display.is_some() {
            return None;
        }
        let bound = self.bound.as_ref()?;
        if bound.preview_view || bound.sdk_output.available() {
            return None;
        }
        let active = match &bound.link {
            Some(link) => link.state != LINK_FIRST_PROMPT && (link.has_readable_chat() || link.state == "awaiting"),
            None => true,
        };
        active.then(crate::settings::spinner_interval)
    }

    fn restore_cached_window(&mut self, session: &SessionId) -> bool {
        let Some(cached) = self.cached_windows.get(&session.selector()).cloned() else {
            return false;
        };
        if self.commit_bound_window(cached.selector.as_deref(), &cached.value).is_ok() {
            if let Some(bound) = self.bound.as_mut() {
                bound.sdk_display_alias = cached.alias;
            }
            self.note_window_range(&cached.value);
            true
        } else {
            false
        }
    }

    pub(super) fn waiting_rows(&self) -> Option<Vec<String>> {
        if self.native.is_some() {
            let words = self.native_frame.is_none().then(|| self.tty.unread_words()).flatten()?;
            let bound = self.bound.as_ref()?;
            return Some(unreadable_rows(&bound.session.provider, &bound.session.native_id, &words));
        }
        if self.display.is_some() {
            return None;
        }
        if self.preview_only() {
            return self.bound.as_ref()?.preview.rows(self.view.main_width(), !self.transcript.hide_thinking)
                .or_else(|| Some(vec!["Preview unavailable · return to TTY".into()]));
        }
        let bound = self.bound.as_ref()?;
        if let Some(rows) = bound.sdk_output.rows(self.view.main_width()) { return Some(rows); }
        let (provider, native_id, awaiting) = match &bound.link {
            Some(link) if link.state == LINK_FIRST_PROMPT => return Some(vec![
                "Send a first message to begin this conversation.".into(),
            ]),
            Some(link) if link.has_readable_chat() => (
                link.provider.clone()?,
                link.native_id
                    .clone()
                    .or_else(|| {
                        link.selector
                            .as_deref()
                            .and_then(SessionId::from_selector)
                            .map(|named| named.native_id)
                    })
                    .unwrap_or_default(),
                link.state == "awaiting",
            ),
            Some(_) => return None,
            None if !crate::sidebar::model::is_terminal(&bound.session.provider) => {
                (bound.session.provider.clone(), bound.session.native_id.clone(), true)
            }
            None => ("Chat".to_owned(), bound.session.native_id.clone(), true),
        };
        Some(pending_chat_rows(
            &provider,
            &native_id,
            awaiting,
            bound.loading_stage.as_deref(),
            bound.read_note.as_deref(),
            bound.opened_at,
        ))
    }

    pub(super) fn bind_admitted(&mut self) -> bool {
        if self.client.owns_fresh_stdio() {
            self.transcript.show_warning("This keyed fresh view owns its stdio publisher; changing sessions is unavailable. Quit closes this view.");
            self.dirty = true;
            return false;
        }
        let reason = if self.selection.is_some() {
            Some("Selection already opening; Esc cancels")
        } else if self.hold_active {
            Some("Buffered input held; Ctrl+U explicitly discards it")
        } else {
            None
        };
        match reason {
            Some(reason) => {
                self.transcript.show_status(reason);
                self.dirty = true;
                false
            }
            None => true,
        }
    }

    pub(super) fn owned_terminals<'a>(&self, sessions: impl IntoIterator<Item = &'a SessionId>) -> Vec<SessionId> {
        let mut owned: Vec<SessionId> = Vec::new();
        for session in sessions {
            if self.terminals.manages(session) && !owned.contains(session) {
                owned.push(session.clone());
            }
        }
        owned
    }

    fn on_screen(&self, session: &SessionId) -> bool {
        self.bound.as_ref().is_some_and(|bound| &bound.session == session)
            || self.bound_row().as_ref() == Some(session)
    }

    pub(super) fn ask_to_close_terminals(&mut self, sessions: &[SessionId], title: &str, message: &str) {
        let requests: Vec<_> = sessions.iter().map(|session| CloseRequest {
            session: session.clone(), effect: self.terminals.close_effect(session),
        }).collect();
        let Ok(named) = serde_json::to_string(&requests) else {
            return;
        };
        self.overlay = Some(Overlay::yes_no_status(
            title,
            message,
            &format!("{CLOSE_TERMINALS}{named}"),
            "Nothing closed",
        ));
        self.sides.focus(None);
        self.refocus_sidebar = true;
        self.dirty = true;
    }

    pub(super) fn close_terminals(&mut self, sessions: &[SessionId]) {
        let neighbour = sessions
            .iter()
            .any(|session| self.on_screen(session))
            .then(|| {
                let terminals = &self.terminals;
                self.sidebar
                    .as_ref()
                    .and_then(|panel| panel.shown_before(sessions, &|session| terminals.owns(session)))
            })
            .flatten();
        let mut closing = Vec::new();
        let mut refused = None;
        let mut gave_back = false;
        for session in sessions {
            if self.on_screen(session) && !self.bind_admitted() {
                continue;
            }
            let effect = self.terminals.close_effect(session);
            match self.terminals.close(session) {
                Ok(()) => {
                    self.cached_windows.remove(&session.selector());
                    closing.push((session, effect));
                    self.closing_effects.entry(session.clone()).or_insert(effect);
                    if self.on_screen(session) && (effect != CloseEffect::Terminate || !self.terminals.keeps_closing_view()) && self.unbind() {
                        gave_back = true;
                    }
                }
                Err(error) => refused = refused.or(Some((error, effect))),
            }
        }
        if let Some(neighbour) = neighbour.filter(|_| gave_back) {
            self.bind(neighbour);
        }
        match (refused, closing.as_slice()) {
            (Some((error, effect)), _) => self.transcript.show_status(&format!("{}: {error}", effect.label())),
            (None, [(session, effect)]) => {
                let title = self
                    .sidebar
                    .as_ref()
                    .and_then(|panel| panel.session_title(session))
                    .unwrap_or_else(|| session.native_id.clone());
                let message = match effect {
                    CloseEffect::Terminate => format!("Closing the terminal running {title}…"),
                    CloseEffect::Detach => format!("Closing the conversation view of {title}…"),
                    CloseEffect::StopSession => format!("Closing the session for {title}…"),
                };
                self.transcript.show_status(&message);
            }
            (None, []) => {}
            (None, many) => {
                let detached = many.iter().filter(|(_, effect)| *effect == CloseEffect::Detach).count();
                let stopping = many.iter().filter(|(_, effect)| *effect == CloseEffect::StopSession).count();
                let noun = close_group_noun(many.len(), detached, stopping);
                self.transcript.show_status(&format!("Closing {} {noun}…", many.len()));
            },
        }
        self.read_sidebar();
        self.dirty = true;
    }

    pub(super) fn poll_closed(&mut self) {
        while let Some((session, result)) = self.terminals.poll_closed() {
            let effect = self.closing_effects.remove(&session).unwrap_or_default();
            if result.is_ok() && effect == CloseEffect::Terminate && self.terminals.keeps_closing_view() { self.leave_closed_view(&session); }
            match result {
                Ok(()) => self.transcript.show_status(match effect {
                    CloseEffect::Terminate => "Terminal closed",
                    CloseEffect::Detach => "Conversation view closed; its work is preserved",
                    CloseEffect::StopSession => "Session closed; conversation history is kept",
                }),
                Err(reason) => self.transcript.show_status(&format!("Close did not finish. {}", reason_words(&reason))),
            }
            self.dirty = true;
        }
        if self.overlay.is_none() && self.selection.is_none() {
            if let Some(offer) = self.terminals.poll_release_offer() {
                let items = vec![
                    Item { value: format!("keep:{}", offer.name), label: "Keep closing".into(),
                        description: "The close stays pending until the terminal can be reached.".into(), ..Default::default() },
                    Item { value: format!("release:{}", offer.name), label: "Let go".into(),
                        description: "Remove this terminal from the tab. Its program may still be running.".into(), ..Default::default() },
                ];
                self.overlay = Some(Overlay::value_menu(&format!("{} could not be reached. Let go?", offer.label), items)
                    .scoped_to(RELEASE_TERMINAL));
                self.dirty = true;
            }
        }
        if let Some((closed, notice)) = self.terminals.poll_terminal_notice() {
            if let Some(session) = closed { self.leave_closed_view(&session); }
            self.transcript.show_status(&notice);
            self.read_sidebar();
            self.dirty = true;
        }
    }

    fn leave_closed_view(&mut self, session: &SessionId) {
        if !self.on_screen(session) { return; }
        let next = self.sidebar.as_ref().and_then(|panel| panel.shown_before(std::slice::from_ref(session),
            &|id| self.terminals.owns(id)));
        if self.unbind() {
            if let Some(next) = next { self.bind(next); }
            else if let Some(panel) = &self.sidebar { self.sides.focus(Some(panel.slice())); }
        }
    }

    pub(super) fn unbind(&mut self) -> bool {
        self.cancel_prepared_bind();
        if self.bound.is_none() {
            self.resume_review = None;
            self.review_prompt = None;
            return true;
        }
        self.drafts.save(self.draft_key(), &self.input);
        self.finish_unbind();
        self.resume_review = None;
        self.review_prompt = None;
        true
    }

    pub(super) fn finish_unbind(&mut self) {
        let key = self.draft_key();
        let Some(mut bound) = self.bound.take() else { return; };
        self.input.clear();
        self.close_native();
        if bound.parks() {
            bound.resume_prompt = None;
            self.parked_chats.push((key, bound));
        } else {
            bound.chat.close();
        }
        self.reset_display();
        self.clear_content_view();
        let window = self.window_context();
        if let Some(panel) = self.sidebar.as_mut().filter(|_| window) {
            panel.set_bound(None, &mut self.sides);
        }
        self.dirty = true;
    }

    pub(super) fn window_context(&self) -> bool {
        #[cfg(feature = "work-model")]
        let window = self.work_body.is_none();
        #[cfg(not(feature = "work-model"))]
        let window = true;
        window
    }

    fn clear_content_view(&mut self) {
        self.content_geometry = None;
        self.scroll = 0;
        self.select.clear();
    }

    pub(super) fn open_bound_tty(&mut self) {
        #[cfg(feature = "work-model")]
        if self.work_body.is_none() && self.work_model_live_active() {
            self.park_original_native_for_work();
            return;
        }
        let Some(session) = self
            .bound
            .as_ref()
            .filter(|bound| !bound.stored)
            .map(|bound| bound.session.clone())
        else {
            return;
        };
        if !self.terminals.can_observe_native(&session) {
            self.transcript.show_status("This conversation has no terminal view.");
            return;
        }
        if self.native.is_some() {
            return;
        }
        let (cols, rows) = self.native_size();
        match self.terminals.open(&session, cols, rows) {
            Ok(surface) => {
                self.install_native(surface);
                if let Some(bound) = self.bound.as_mut() { bound.preview_view = false; }
            },
            Err(error) => self
                .transcript
                .show_status(&format!("No terminal to open: {error}")),
        }
        self.dirty = true;
    }

    pub(super) fn press_bound_button(&mut self) {
        let preview = self.preview_available();
        let Some(bound) = self.bound.as_ref() else {
            return;
        };
        if bound.stored {
            let session = bound.session.clone();
            self.begin_resume(session);
            return;
        }
        if !self.terminals.can_observe_native(&bound.session) {
            self.transcript.show_status("This conversation has no terminal view.");
            return;
        }
        let key = bound.session.selector();
        if self.native.is_some() && self.native_frame.is_none() && !bound.link.as_ref().is_some_and(TerminalLink::opens_chat) {
            let said = self.tty.unread_words().unwrap_or_else(|| OPENING.to_owned());
            self.transcript.show_status(&said);
            return;
        }
        if self.native.is_some() && bound.link.as_ref().is_some_and(|link| link.state == CHAT_INIT_UNAVAILABLE) {
            let session = bound.session.clone();
            match self.terminals.chat(&session) {
                Ok(chat) => {
                    let bound = self.bound.as_mut().expect("the selected binding remains present");
                    bound.chat.close();
                    bound.chat = chat;
                    bound.link = None;
                    self.explicit_tty.remove(&session.selector());
                    self.close_native();
                    self.transcript.show_status("Chat · retrying its reader");
                    self.request_bound_window();
                }
                Err(error) => {
                    let chat = UnavailableChat::new(&error);
                    let link = chat.link();
                    self.transcript.show_status(&chat.reason);
                    let bound = self.bound.as_mut().expect("the selected binding remains present");
                    bound.chat.close();
                    bound.chat = Box::new(chat);
                    bound.link = Some(link);
                }
            }
            self.dirty = true;
            return;
        }
        if self.native.is_some() {
            if !preview && self.display.is_none() && !bound.link.as_ref().is_some_and(TerminalLink::opens_chat) {
                let reason = bound
                    .link
                    .as_ref()
                    .and_then(|link| link.reason.as_deref())
                    .map_or_else(|| NO_CHAT.to_owned(), reason_words);
                self.transcript.show_status(&reason);
                return;
            }
            self.explicit_tty.remove(&key);
            self.view_revision += 1;
            if let Some(bound) = self.bound.as_mut() { bound.handoff.manual(); }
            self.close_native();
            self.sides.focus(None);
            self.clear_content_view();
            if preview {
                self.bound.as_mut().unwrap().preview_view = true;
                self.release_held("Preview opened");
                self.palette = None;
                self.transcript.show_status("Preview · read-only · partial");
            } else {
                if self.display.is_none() {
                    if let Some(session) = self.bound.as_ref().map(|bound| bound.session.clone()) {
                        self.restore_cached_window(&session);
                    }
                }
                self.request_bound_window();
            }
            return;
        }
        if let Some(link) = bound.link.as_ref().filter(|link| link.ended()) {
            let reason = link.reason.as_deref().map_or_else(|| ENDED_WORDS.to_owned(), reason_words);
            self.transcript.show_status(&reason);
            return;
        }
        self.explicit_tty.insert(key);
        self.view_revision += 1;
        self.clear_content_view();
        if let Some(bound) = self.bound.as_mut() { bound.handoff.manual(); }
        self.open_bound_tty();
    }

    pub(super) fn reach_in(&mut self, session: &SessionId, message: &str) {
        let Some(bound) = self.bound.as_mut().filter(|bound| bound.stored && bound.session == *session) else { return };
        bound.reach = Some(Reach { message: message.to_owned(), asked: false });
        self.scroll = 0;
        self.dirty = true;
    }

    fn reach_message(&mut self) {
        let Some(geometry) = self.content_geometry.as_ref() else { return };
        let Some(bound) = self.bound.as_mut() else { return };
        let Some(reach) = bound.reach.as_mut() else { return };
        let place = self.display.as_ref().zip(self.conversation.as_ref()).and_then(|(display, conversation)| {
            let scene = conversation.transcript();
            let line = display.blocks_back_from(&reach.message).into_iter().find_map(|block| scene.origin_line(block))?;
            Some(scene.row_total(geometry.width).saturating_sub(geometry.capacity).saturating_sub(scene.rows_before(line, geometry.width)))
        });
        if self.scroll != 0 {
            bound.reach = None;
            return;
        }
        if let Some(place) = place {
            bound.reach = None;
            self.scroll = place;
            self.transcript.show_status(STORED_CHAT);
            self.dirty = true;
            return;
        }
        if bound.window.is_some() || bound.page_asked {
            return;
        }
        let asked = if reach.asked { Err(MESSAGE_GONE.to_owned()) } else { bound.chat.page(Way::At(reach.message.clone())) };
        match asked {
            Ok(true) => {
                reach.asked = true;
                bound.page_asked = true;
                self.transcript.show_status(LOOKING_FOR_MESSAGE);
            }
            Ok(false) if bound.window_has_older && bound.window_blocks < bound.window_ceiling => {
                bound.window_blocks = bound.window_ceiling;
                self.request_bound_window();
            }
            asked => {
                bound.reach = None;
                self.transcript.show_status(&asked.err().unwrap_or_else(|| MESSAGE_FURTHER_BACK.to_owned()));
            }
        }
        self.dirty = true;
    }

    pub(super) fn say_still_looking(&mut self) {
        if self.bound.as_ref().and_then(|bound| bound.reach.as_ref()).is_some_and(|reach| reach.asked) {
            self.transcript.show_status(LOOKING_FOR_MESSAGE);
        }
    }

    pub(super) fn deepen_bound_window(&mut self) {
        if self.native.is_some() || self.display.is_none() {
            return;
        }
        if self.bound.as_ref().is_some_and(|bound| bound.reach.is_some()) {
            self.reach_message();
            return;
        }
        let Some(geometry) = self.content_geometry.as_ref() else { return };
        let near_top = match geometry.line_sources.as_ref() {
            Some(sources) => match (sources.first().copied().flatten(), self.conversation.as_ref()) {
                (Some(first_line), Some(chat)) => {
                    let transcript = chat.transcript();
                    let shown = sources.iter().take_while(|source| **source == Some(first_line)).count();
                    let mut rows = transcript.lines().get(first_line)
                        .map_or(0, |_| transcript.layout_line_shared(first_line, geometry.width).len().saturating_sub(shown));
                    rows < geometry.capacity && (0..first_line.min(transcript.lines().len())).all(|line| {
                        rows += transcript.layout_line_shared(line, geometry.width).len();
                        rows < geometry.capacity
                    })
                }
                _ => false,
            },
            None => geometry.start < geometry.capacity,
        };
        let near_end = self.scroll < geometry.capacity;
        let (paged, before, after) = self.display.as_ref()
            .map_or((false, false, false), |display| (display.has_pages(), display.more_before(), display.more_after()));
        let Some(bound) = self.bound.as_mut() else { return };
        let before = near_top && if paged { before } else { bound.window_has_older };
        let after = near_end && after;
        if !before && !after || bound.window.is_some() || bound.payload.is_some()
            || bound.window_refused || bound.page_asked || bound.page_again.is_some_and(|again| Instant::now() < again) {
            return;
        }
        let deeper = bound.window_blocks.saturating_mul(2).min(bound.window_ceiling);
        if !paged && deeper > bound.window_blocks {
            bound.window_blocks = deeper;
            self.request_bound_window();
            return;
        }
        match bound.chat.page(if after { Way::After } else if paged { Way::Before } else { Way::End }) {
            Ok(asked) => bound.page_asked = asked,
            Err(error) => self.transcript.show_status(&format!("This part of the conversation was not asked for: {error}")),
        }
    }

    fn note_window_range(&mut self, value: &serde_json::Value) {
        if let Some(bound) = self.bound.as_mut() {
            bound.window_has_older = value.pointer("/window/range/has_older").and_then(serde_json::Value::as_bool).unwrap_or(false);
        }
    }

    pub(super) fn request_bound_window(&mut self) {
        let Some(bound) = self.bound.as_mut() else {
            return;
        };
        if bound.window.is_some() || bound.payload.is_some() || bound.window_refused
            || bound.link.as_ref().is_some_and(|link| link.state == LINK_FIRST_PROMPT) {
            return;
        }
        match bound.chat.window(bound.window_blocks, bound.window_blocks.min(CHAT_AUDIT_BLOCKS)) {
            Ok(()) => {
                bound.window = Some(Instant::now());
                bound.read_wait_noticed = false;
                bound.window_asked = bound.window;
            }
            Err(error) => {
                self.transcript
                    .show_status(&format!("Chat window not asked for: {error}"));
                self.display_next = Instant::now() + Duration::from_secs(2);
            }
        }
        self.dirty = true;
    }

    pub(super) fn poll_bound_chat(&mut self) {
        let enabled = status_line_enabled();
        if let Some(bound) = self.bound.as_mut().filter(|bound| bound.status_enabled != enabled) {
            bound.status_enabled = enabled;
            let session = enabled.then(|| bound.status_session(bound.link.as_ref())).flatten();
            let _ = bound.chat.watch_status(session, bound.path.clone());
            if !enabled { bound.status = None; bound.status_at = None; }
            self.dirty = true;
        }
        for _ in 0..CHAT_UPDATES_PER_TURN {
            let Some(update) = self.bound.as_mut().and_then(|bound| bound.chat.poll()) else {
                break;
            };
            self.dirty = true;
            match update {
                ChatUpdate::Link(link) => self.on_bound_link(link),
                ChatUpdate::Loading(stage) => {
                    if let Some(bound) = self.bound.as_mut() {
                        bound.loading_stage = Some(stage);
                    }
                    if self.display.is_none() && self.native.is_none() {
                        self.dirty = true;
                    }
                }
                ChatUpdate::Status(status) => self.on_bound_status(status),
                ChatUpdate::InputSurface { selector, observation } => self.on_bound_input_surface(&selector, observation),
                ChatUpdate::TerminalRequired { selector, reason, terminal } => {
                    if self.bound.as_ref().and_then(|bound| bound.link.as_ref()).and_then(|link| link.selector.as_deref()) == Some(&selector) {
                        let recorded = self.bound.as_ref().and_then(|bound| bound.link.as_ref())
                            .is_some_and(|link| link.state == crate::terminal_source::LINK_RECORDED_HISTORY);
                        let unchanged = self.bound.as_ref().and_then(|bound| bound.submitted.as_ref())
                            .is_some_and(|sent| sent.cleared_revision == self.input.content_revision && sent.view_revision == self.view_revision);
                        if terminal && !recorded && unchanged && !self.typing() {
                            if let Some(bound) = self.bound.as_mut() { bound.handoff.fallback(); bound.commands.native.fallback(); }
                            self.open_bound_tty();
                        }
                        self.transcript.show_status(&reason);
                    }
                },
                ChatUpdate::Window(value) => {
                    if let Some(bound) = self.bound.as_mut() {
                        bound.window = None;
                    }
                    self.accept_bound_window(&value);
                }
                ChatUpdate::SdkCanonicalWindow { association, window } => {
                    if let Some(bound) = self.bound.as_mut() { bound.window = None; }
                    self.accept_sdk_canonical_window(association, &window);
                }
                ChatUpdate::SdkCanonicalWithdraw { logical_selector, source } => {
                    let withdrawn = self.bound.as_mut().is_some_and(|bound| !bound.stored
                        && bound.sdk_canonical.withdraw(&logical_selector, &source));
                    if withdrawn {
                        self.dirty = true;
                    }
                }
                ChatUpdate::Payload(value) => {
                    let asked = self.bound.as_mut().and_then(|bound| bound.payload.take());
                    self.accept_bound_payload(value, asked.map(|(_, digest)| digest));
                }
                ChatUpdate::Page(result) => self.accept_bound_page(result),
                ChatUpdate::SelectionDeclined { id } => {
                    if let Some((selection, revision)) = self.bound.as_mut().and_then(|bound| bound.selection_declined(id)) {
                        self.drafts.selection_applied(revision, &selection);
                        self.dirty = true;
                    }
                },
                ChatUpdate::Submitted(result) => self.on_bound_submitted(result),
                ChatUpdate::NoTerminal { selector, reason } => self.on_bound_no_terminal(&selector, reason),
                ChatUpdate::Interrupted(result) => match result {
                    Ok(()) => self.transcript.show_status("Cancellation accepted · waiting for native status"),
                    Err(reason) => self.transcript.show_error(&reason),
                },
                ChatUpdate::Cancellation { selector, operation_id, result } =>
                    self.on_cancellation(&selector, operation_id.as_deref(), result),
                ChatUpdate::Interactions { connected, pending } => {
                    if let Some(bound) = self.bound.as_mut() {
                        let selector = bound.link.as_ref().and_then(|link| link.selector.as_deref());
                        let pending = pending.into_iter().filter(|attention| {
                            selector.is_some_and(|selected| canonical_core::session_control::selected_selector_matches_native(selected,
                                &format!("{}/{}:{}",attention.target.provider,attention.target.flavor,attention.target.session_id)))
                        }).collect();
                        bound.interactions.update(connected, pending);
                    }
                    self.dirty = true;
                },
                ChatUpdate::InteractionReceipt { operation_id, receipt } => {
                    if let Some(bound) = self.bound.as_mut() { bound.interactions.receipt(&operation_id, receipt); }
                    self.dirty = true;
                },
                ChatUpdate::Commands { selector, catalog } => self.on_bound_commands(&selector, catalog),
                ChatUpdate::Command { id, selector, result } => self.on_bound_command(id, &selector, result),
                ChatUpdate::Controls { id, selector, catalog } => self.on_native_controls(id, &selector, catalog),
                ChatUpdate::Control { id, selector, result } => self.on_native_control(id, &selector, result),
                ChatUpdate::SessionControl { selector, snapshot, unsupported_requests } =>
                    self.on_session_control_coverage(&selector, snapshot, unsupported_requests),
                ChatUpdate::SdkSessionControl { association, snapshot, unsupported_requests } =>
                    self.on_sdk_session_control(association, snapshot, unsupported_requests),
                ChatUpdate::SdkControls { id, association, catalog } => self.on_sdk_controls(id, association, catalog),
                ChatUpdate::SdkControl { id, association, result } => self.on_sdk_control(id, association, result),
                ChatUpdate::SdkControlWithdraw { logical_selector, source } =>
                    self.on_sdk_control_withdraw(&logical_selector, source),
                ChatUpdate::ControlOperations { selector, operations } => self.on_control_operations(&selector, operations),
                ChatUpdate::ControlOperationResolved { selector, operation_id } =>
                    self.on_control_operation_resolved(&selector, &operation_id),
                ChatUpdate::Operation { selector, operation_id, result } => self.on_control_operation(&selector, &operation_id, result),
                ChatUpdate::SubmissionUnconfirmed(reason) => self.on_bound_submission_unconfirmed(&reason),
                ChatUpdate::SubmissionRefused { id, reason } => self.on_bound_submission_refused(id, &reason),
                ChatUpdate::PromptResult { id, result } => self.on_bound_prompt_result(id,result),
                ChatUpdate::PromptObserved { id, selector, block_id } => self.on_bound_prompt_observed(id, &selector, &block_id),
                ChatUpdate::Live(live) => self.on_bound_live(live),
                ChatUpdate::TerminalPreview(preview) => self.on_terminal_preview(preview),
                ChatUpdate::SdkOutput(preview) => self.on_sdk_output(preview),
                ChatUpdate::Failed(error) => {
                    let awaiting = self
                        .bound
                        .as_ref()
                        .and_then(|bound| bound.link.as_ref())
                        .is_some_and(|link| link.state == "awaiting");
                    let payload = self.bound.as_mut().and_then(|bound| {
                        bound.window = None;
                        bound.payload.take()
                    });
                    if let (Some((_, digest)), Some(display)) = (payload.clone(), self.display.as_mut()) {
                        display.refuse_payload(&digest, reason_words(&error));
                    }
                    if payload.is_none() && error.contains(DISPLAY_RESPONSE_LIMIT) {
                        if let Some(bound) = self.bound.as_mut() {
                            if bound.window_blocks > CHAT_WINDOW_FLOOR {
                                bound.window_blocks = (bound.window_blocks / 2).max(CHAT_WINDOW_FLOOR);
                                bound.window_ceiling = bound.window_blocks;
                                let blocks = bound.window_blocks;
                                self.transcript.show_status(&format!("Chat window reduced to {blocks} blocks"));
                                self.request_bound_window();
                            } else {
                                bound.window_refused = true;
                                self.transcript.show_status(&format!(
                                    "Chat window refused by its host at {CHAT_WINDOW_FLOOR} blocks: {}",
                                    reason_words(&error)
                                ));
                            }
                        }
                        continue;
                    }
                    self.display_next = Instant::now() + Duration::from_secs(2);
                    if !(awaiting && error.starts_with(NO_TURNS_YET)) {
                        self.transcript
                            .show_status(&format!("Chat read failed: {}", reason_words(&error)));
                        if let Some(bound) = self.bound.as_mut() {
                            bound.read_note = Some(format!("Could not read this session yet ({}). Asking again.", reason_words(&error)));
                            self.dirty = true;
                        }
                    } else if let Some(bound) = self.bound.as_mut() {
                        bound.read_note = None;
                    }
                }
            }
        }
        self.poll_resume_prompt();
        self.send_queued_prompt();
        self.request_bound_commands();
        let Some(bound) = self.bound.as_mut() else {
            return;
        };
        let now = Instant::now();
        if bound.status_at.is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(30)) {
            bound.status_at = None;
            if let Some(status) = bound.status.as_mut().filter(|status| status.reports()) {
                status.availability = crate::statusline::Availability::Unavailable;
                self.dirty = true;
            }
        }
        if !bound.read_wait_noticed && (bound.window
            .is_some_and(|asked| now.saturating_duration_since(asked) >= CHAT_READ_WAIT)
            || bound.payload.as_ref()
                .is_some_and(|(asked, _)| now.saturating_duration_since(*asked) >= CHAT_READ_WAIT)) {
            bound.read_wait_noticed = true;
            bound.read_note.get_or_insert_with(|| "Still reading this session.".to_owned());
            self.transcript.show_status("Chat read is still waiting; accepted view retained");
            self.dirty = true;
        }
        if self.display.is_none() && self.native.is_none() {
            let step = loading_step(bound.opened_at);
            if bound.loading_tick != step {
                bound.loading_tick = step;
                self.dirty = true;
            }
        }
        let Some(bound) = self.bound.as_ref() else {
            return;
        };
        let idle = bound.window.is_none() && bound.payload.is_none();
        let has_chat = bound.link.as_ref().is_some_and(TerminalLink::has_readable_chat);
        if idle && has_chat && now >= self.display_next {
            self.request_bound_window();
        } else if idle {
            self.request_bound_payload();
        }
    }

    fn request_bound_payload(&mut self) {
        self.refresh_conversation();
        let Some(request) = self.conversation.as_ref().and_then(|conversation| conversation.wanted()).cloned() else {
            return;
        };
        let Some(bound) = self.bound.as_mut() else {
            return;
        };
        let digest = request.digest.clone();
        if bound.window.is_some() || bound.payload.is_some() { return; }
        match bound.chat.payload(
            request.owner_token,
            request.digest,
            request.offset,
            u64::from(request.limit),
        ) {
            Ok(()) => {
                bound.payload = Some((Instant::now(), digest));
                bound.read_wait_noticed = false;
            },
            Err(error) => {
                if let Some(display) = self.display.as_mut() {
                    display.refuse_payload(&digest, reason_words(&error));
                }
            }
        }
        self.dirty = true;
    }

    pub(super) fn bound_status(&self) -> Option<crate::statusline::Snapshot> {
        let bound = self.bound.as_ref()?;
        let session = bound.link.as_ref().and_then(|link| link.selector.as_deref())
            .and_then(SessionId::from_selector).unwrap_or_else(|| bound.session.clone());
        let mut snapshot = bound.status.clone().unwrap_or_else(|| crate::statusline::Snapshot {
            session,
            availability: if bound.link.as_ref().is_some_and(|link| matches!(link.state.as_str(), "unavailable" | CHAT_INIT_UNAVAILABLE)) {
                crate::statusline::Availability::Unavailable
            } else { crate::statusline::Availability::Available },
            ..Default::default()
        });
        if snapshot.cwd.is_none() { snapshot.cwd.clone_from(&bound.path); }
        if let Some(model) = bound.commands.native.model() {
            snapshot.model.get_or_insert_with(|| model.to_owned());
        } else if let Some(selected) = bound.commands.selection() {
            snapshot.model = Some(selected.model.clone());
            snapshot.effort.clone_from(&selected.thinking);
        }
        Some(snapshot)
    }

    fn on_bound_status(&mut self, snapshot: crate::statusline::Snapshot) {
        let Some(bound) = self.bound.as_mut() else { return };
        if !bound.status_enabled || bound.status_session(bound.link.as_ref()).as_ref() != Some(&snapshot.session) {
            return;
        }
        bound.status_at = Some(Instant::now());
        if bound.status.as_ref() != Some(&snapshot) {
            bound.status = Some(snapshot);
            self.dirty = true;
        }
    }

    fn on_bound_link(&mut self, next: TerminalLink) {
        let Some(bound) = self.bound.as_mut() else {
            return;
        };
        if next.state!="linked"||bound.link.as_ref().and_then(|link|link.selector.as_ref())!=next.selector.as_ref() {
            bound.interactions.update(false,Vec::new());
        }
        let moved = next.selector.as_deref().is_some_and(|named| {
            bound
                .link
                .as_ref()
                .and_then(|before| before.selector.as_deref())
                .is_some_and(|before| before != named)
                || self
                    .display
                    .as_ref()
                    .is_some_and(|display| !shows(display, named)
                        && !bound.sdk_display_alias.as_ref().is_some_and(|(logical,canonical)|
                            logical == named && shows(display, canonical)))
        });
        let explicit = self.explicit_tty.contains(&bound.session.selector()) || !self.auto_chat || bound.handoff.automatic();
        let linked = next.opens_chat();
        let auto_opens = next.has_readable_chat() || (next.state == LINK_FIRST_PROMPT && next.provider.is_some());
        let has_chat = linked;
        let ended = next.ended();
        let leaving_preview = bound.preview_view && (has_chat || ended || next.state == "exited");
        let close_sdk_controls = if moved || !has_chat || ended || next.state == "exited" {
            bound.commands.native.retire_sdk_observation()
        } else { false };
        if moved || !has_chat || ended || next.state == "exited" {
            bound.sdk_output.retire();
            bound.sdk_canonical.retire();
        }
        if has_chat || ended || next.state == "exited" {
            bound.preview.clear();
            bound.preview_view = false;
        }
        let who = next.provider.clone();
        let reason = next.reason.clone();
        let stored = bound.stored;
        if bound.status_session(bound.link.as_ref()) != bound.status_session(Some(&next)) {
            bound.status = None;
            bound.status_at = None;
        }
        bound.status_enabled = crate::settings::status_line() != crate::statusline::Mode::Off;
        let status_session = bound.status_enabled.then(|| bound.status_session(Some(&next))).flatten();
        if bound.chat.watch_status(status_session.clone(), bound.path.clone()).is_err() {
            bound.status = status_session.map(|session| crate::statusline::Snapshot {
                session, availability: crate::statusline::Availability::Unavailable,
                ..Default::default()
            });
        }
        bound.link = Some(next);
        let window = self.window_context();
        if let (Some(row), Some(panel)) = (self.bound_row().filter(|_| window), self.sidebar.as_mut()) {
            panel.rename_bound(&row, &mut self.sides);
        }
        self.send_window_edits();
        if moved {
            if let Some(bound) = self.bound.as_mut() {
                bound.sdk_display_alias = None;
                bound.handoff = Default::default();
                bound.echoes = PromptEchoes::default();
                bound.live = None;
                bound.live_ended = None;
                bound.live_next = None;
            }
        }
        if moved {
            if let Some(bound) = self.bound.as_mut() {
                bound.window = None;
                bound.payload = None;
                bound.opened_at = Instant::now();
                bound.loading_stage = None;
                bound.loading_tick = 0;
            }
        }
        if moved { self.reset_display(); }
        if close_sdk_controls { self.overlay = None; self.palette = None; }
        if leaving_preview { self.clear_content_view(); }
        if self.preview_available() && (self.preview_only() || !explicit) && !self.resume_prompt_pending() {
            if !self.preview_only() { self.clear_content_view(); }
            self.close_native();
            self.bound.as_mut().unwrap().preview_view = true;
            self.release_held("Preview opened");
            self.palette = None;
        }
        if auto_opens && self.native.is_some() && !explicit {
            self.close_native();
            let who = who.unwrap_or_else(|| "the runtime".to_owned());
            let leader = self.leader.label();
            let has_native = self.bound.as_ref().is_some_and(|bound| self.terminals.can_observe_native(&bound.session));
            self.transcript.show_status(&if has_native {
                format!("{who} · Chat · [ TTY ] or {leader} {leader} for the terminal")
            } else { format!("{who} · Chat") });
            if self.display.is_none() {
                if let Some(session) = self.bound.as_ref().map(|bound| bound.session.clone()) {
                    self.restore_cached_window(&session);
                }
            }
            self.request_bound_window();
        } else if !has_chat && self.native.is_none() && !self.preview_only() {
            if !stored && !ended && self.display.is_none() && !self.resume_prompt_pending() {
                self.open_bound_tty();
            }
            if let Some(reason) = &reason {
                self.transcript.show_status(&reason_words(reason));
            }
        } else if has_chat && self.display.is_none() {
            self.display_next = Instant::now();
        }
        self.dirty = true;
    }

    pub(super) fn preview_available(&self) -> bool {
        self.display.is_none() && self.bound.as_ref().is_some_and(|bound| !bound.stored
            && self.terminals.has_native(&bound.session)
            && bound.preview.available() && bound.link.as_ref().is_some_and(|link|
                !link.opens_chat() && !link.ended() && link.state != "exited"))
    }

    pub(super) fn preview_only(&self) -> bool {
        self.native.is_none() && self.bound.as_ref().is_some_and(|bound| bound.preview_view)
    }

    fn on_sdk_output(&mut self, preview: crate::sdk_output::Preview) {
        let show_preview=self.display.is_none();
        let retain_with_v2=self.display.as_ref().is_some_and(crate::display::DisplaySession::has_v2_window);
        let Some(bound) = self.bound.as_mut() else { return; };
        let eligible = !bound.stored && (show_preview || retain_with_v2)
            && bound.link.as_ref().is_some_and(|link| link.has_chat() && !link.ended()
                && link.selector.as_deref() == Some(preview.selector.as_str()));
        if !eligible { return; }
        if bound.sdk_output.update(preview) {
            if show_preview {
                self.select.clear();
                self.clear_content_view();
                self.dirty = true;
            }
        }
    }

    pub(super) fn sdk_output_available(&self) -> bool {
        self.native.is_none() && self.display.is_none()
            && self.bound.as_ref().is_some_and(|bound| bound.sdk_output.available())
    }

    fn on_terminal_preview(&mut self, value: Option<serde_json::Value>) {
        let Some(bound) = self.bound.as_mut() else { return; };
        if bound.stored || self.display.is_some()
            || bound.link.as_ref().is_some_and(|link| link.opens_chat() || link.ended() || link.state == "exited") {
            bound.preview.clear();
            return;
        }
        let before = bound.preview.epoch().map(str::to_owned);
        let layout = bound.preview.layout_key();
        if !bound.preview.update(value) { return; }
        let reset = before.as_deref() != bound.preview.epoch() || layout != bound.preview.layout_key()
            || !bound.preview.available();
        let was_preview = bound.preview_view;
        let explicit = self.explicit_tty.contains(&bound.session.selector());
        let can_show = self.preview_available();
        let will_show = can_show && (was_preview || self.auto_chat && !explicit) && !self.resume_prompt_pending();
        if was_preview || will_show {
            self.select.clear();
            if reset { self.clear_content_view(); }
        }
        if will_show {
            self.close_native();
            self.bound.as_mut().unwrap().preview_view = true;
            self.release_held("Preview opened");
            self.palette = None;
        } else if !can_show && was_preview {
            let focus = self.sides.focused();
            self.open_bound_tty();
            self.sides.focus(focus);
            if self.native.is_some() { self.bound.as_mut().unwrap().preview_view = false; }
        }
        self.dirty = true;
    }

    fn on_bound_live(&mut self, next: Option<serde_json::Value>) {
        let Some(bound) = self.bound.as_mut() else {
            return;
        };
        let named = bound.link.as_ref().and_then(|link| link.selector.as_deref()).and_then(SessionId::from_selector);
        let next = next.filter(|live| named.as_ref().is_some_and(|id| {
            live.pointer("/session/provider").and_then(serde_json::Value::as_str) == Some(id.provider.as_str())
                && live.pointer("/session/native_id").and_then(serde_json::Value::as_str) == Some(id.native_id.as_str())
        }));
        match next {
            Some(live) if bound.live.as_ref().is_some_and(|shown| shown["turn"] != live["turn"]) => {
                if bound.live_ended.is_none() {
                    bound.live_ended = Some(Instant::now());
                    self.display_next = Instant::now();
                }
                bound.live_next = Some(live);
            }
            Some(live) => {
                let ended = live["state"] == "ended";
                if !ended {
                    bound.live_ended = None;
                } else if !(bound.live.is_some() && bound.live_ended.is_some()) {
                    bound.live_ended = Some(Instant::now());
                    self.display_next = Instant::now();
                }
                bound.live = Some(live);
            }
            None => {
                bound.live_next = None;
                if bound.live.is_some() && bound.live_ended.is_none() {
                    bound.live_ended = Some(Instant::now());
                    self.display_next = Instant::now();
                }
            }
        }
        self.dirty = true;
    }

    fn accept_bound_window(&mut self, value: &serde_json::Value) {
        let selector = self
            .bound
            .as_ref()
            .and_then(|bound| {
                let link = bound.link.as_ref()?;
                link.selector.clone().or_else(|| {
                    let provider = link.provider.as_deref()?;
                    let flavor = value.pointer("/window/session/flavor").and_then(serde_json::Value::as_str)
                        .or_else(|| (bound.session.provider == provider).then_some(bound.session.flavor.as_str()))?;
                    Some(format!("{provider}/{flavor}:{}",link.native_id.as_deref()?))
                })
            }).or_else(|| self.bound.as_ref().filter(|bound|!crate::sidebar::model::is_terminal(&bound.session.provider))
                .map(|bound|bound.session.selector()));
        if self.sdk_output_available() && selector.as_deref().is_some_and(|selector|
            !crate::sdk_output::canonical_available(selector,value)) {
            self.settle_bound_candidate(value, false);
            return;
        }
        let refreshing = self.display.is_some();
        match self.commit_bound_window(selector.as_deref(), value) {
            Ok(()) => {
                if let Some(bound) = self.bound.as_ref() {
                    self.cached_windows.insert(
                        bound.session.selector(),
                        CachedWindow {
                            selector: selector.clone(),
                            alias: bound.sdk_display_alias.clone(),
                            value: value.clone(),
                        },
                    );
                }
                self.note_window_range(value);
                self.settle_bound_candidate(value, true);
                self.bound_window_accepted(value["schema"].as_str()==Some("monolex.display-window-wire.v2"));
                self.show_supporting_omissions(value);
            },
            Err(error) => {
                self.settle_bound_candidate(value, false);
                self.transcript.show_status(&if refreshing {
                    format!("Chat refresh refused; accepted view retained: {error}")
                } else {
                    format!("Chat window refused: {error}")
                });
                self.display_next = Instant::now() + Duration::from_secs(2);
            }
        }
        self.dirty = true;
    }

    fn accept_sdk_canonical_window(&mut self, association: crate::sdk_output::Association,
        value: &serde_json::Value) {
        let admission = self.bound.as_ref().ok_or("no selected SDK source".to_owned()).and_then(|bound| {
            if !bound.sdk_link_matches(&association.logical_selector) {
                return Err("SDK canonical association differs from selected logical input".into());
            }
            bound.sdk_canonical.candidate(&association)
        });
        let result = admission.and_then(|replace|
            self.commit_bound_window_as(Some(&association.canonical_selector), value, replace));
        match result {
            Ok(()) => {
                let bound=self.bound.as_mut().unwrap();
                bound.sdk_display_alias=Some((association.logical_selector.clone(),association.canonical_selector.clone()));
                let key = bound.session.selector();
                let alias = bound.sdk_display_alias.clone();
                let canonical = association.canonical_selector.clone();
                bound.sdk_canonical.install(association);
                self.cached_windows.insert(
                    key,
                    CachedWindow {
                        selector: Some(canonical),
                        alias,
                        value: value.clone(),
                    },
                );
                self.note_window_range(value);
                self.settle_bound_candidate(value, true);
                self.bound_window_accepted(value["schema"].as_str()==Some("monolex.display-window-wire.v2"));
                self.show_supporting_omissions(value);
            }
            Err(error) => {
                self.settle_bound_candidate(value, false);
                self.transcript.show_status(&format!("SDK canonical window refused: {error}"));
                self.display_next = Instant::now() + Duration::from_secs(2);
            }
        }
        self.dirty = true;
    }

    fn settle_bound_candidate(&mut self, value: &serde_json::Value, accepted: bool) {
        if let Some(token) = value.get("ownerToken").and_then(serde_json::Value::as_str).filter(|token| !token.is_empty()) {
            if let Some(bound) = self.bound.as_mut() { bound.chat.window_settled(token, accepted); }
        }
    }

    fn show_supporting_omissions(&mut self, value: &serde_json::Value) {
        let counts = value.pointer("/window/supporting_omissions");
        let turn_parts=counts.and_then(|counts|counts.get("turnParts")).and_then(serde_json::Value::as_u64).unwrap_or(0)
            .saturating_add(self.display.as_ref().map_or(0,crate::display::DisplaySession::local_conversation_omissions));
        let state_parts = ["stateFields", "stateLanes", "stateHistory"].iter()
            .filter_map(|name| counts.and_then(|counts| counts.get(*name)).and_then(serde_json::Value::as_u64))
            .fold(0u64, u64::saturating_add)
            .saturating_add(self.display.as_ref().map_or(0,crate::display::DisplaySession::local_state_omissions));
        let mut notices=Vec::new();
        if turn_parts>0 {notices.push(format!("conversation parts not shown: {turn_parts}"));}
        if state_parts>0 {notices.push(format!("status details not shown: {state_parts}"));}
        let said=(!notices.is_empty()).then(||notices.join("; "));
        if said.is_some()&&self.bound.as_ref().is_some_and(|bound|bound.omissions_said!=said)
            &&self.transcript.status_said_at().is_some() {return;}
        if let Some(bound)=self.bound.as_mut() {
            if bound.omissions_said==said {return;}
            bound.omissions_said.clone_from(&said);
        }
        if let Some(said)=said {self.transcript.show_status(&said);}
    }

    fn bound_window_accepted(&mut self, preserve_sdk: bool) {
        if let Some(bound) = self.bound.as_mut() {
            if bound.preview_view { self.scroll = 0; self.select.clear(); }
            bound.preview.clear();
            bound.preview_view = false;
            if !preserve_sdk { bound.sdk_output.clear(); }
        }
        if let (Some(bound), Some(window)) = (self.bound.as_mut(),
            self.display.as_ref().and_then(crate::display::DisplaySession::accepted_window)) {
            bound.echoes.observe(window);
        }
        let again = self.settle_bound_live();
        self.display_next = Instant::now() + if again { Duration::ZERO } else { Duration::from_secs(1) };
    }

    fn settle_bound_live(&mut self) -> bool {
        let Some(bound) = self.bound.as_ref() else { return false; };
        let Some(ended) = bound.live_ended else { return false; };
        if !bound.window_asked.is_some_and(|asked| asked >= ended) { return true; }
        self.refresh_conversation();
        let pending = self.bound.as_ref().and_then(|bound| bound.live.as_ref())
            .zip(self.display.as_ref()).zip(self.conversation.as_ref())
            .is_some_and(|((live, display), conversation)| conversation.waiting_for_live_tool(display, live));
        if pending { return false; }
        let bound = self.bound.as_mut().expect("the bound session was retained");
        bound.live = bound.live_next.take();
        bound.live_ended = None;
        if bound.live.as_ref().is_some_and(|live| live["state"] == "ended") {
            bound.live_ended = Some(Instant::now());
            return true;
        }
        false
    }

    fn commit_bound_window(
        &mut self,
        selector: Option<&str>,
        value: &serde_json::Value,
    ) -> Result<(), String> {
        self.commit_bound_window_as(selector, value, false)
    }

    fn commit_bound_window_as(&mut self, selector: Option<&str>, value: &serde_json::Value,
        replace: bool) -> Result<(), String> {
        let accepted = crate::display::accept_source_display(selector, value)?;
        let mark = serde_json::json!([value.pointer("/window/generation"), value.pointer("/window/revision")]);
        if self.bound.as_ref().is_some_and(|bound| bound.window_mark.as_ref() != Some(&mark)) {
            let unknown = self.prompt_model_unknown();
            if let Some(bound) = self.bound.as_mut() {
                bound.window_mark = Some(mark);
                if unknown { bound.commands.native.read_again(); }
            }
        }
        if let Some(display) = self.display.as_mut().filter(|_| !replace) {
            if let Err(error) = display.commit(accepted) {
                return Err(error.to_string());
            }
            return Ok(());
        }
        let key = accepted.window().session.clone();
        let mut display = crate::display::DisplaySession::new(key.clone(), crate::display::DisplayLimits::default());
        display.commit(accepted).map_err(|e| e.to_string())?;
        self.display = Some(display);
        if let Some(conversation) = self.conversation.as_mut() { conversation.display_replaced(); }
        if let Some(bound) = self.bound.as_mut() { bound.read_note = None; bound.loading_stage = None; bound.omissions_said = None; }
        Ok(())
    }

    fn accept_bound_page(&mut self, result: Result<serde_json::Value, String>) {
        self.dirty = true;
        let value = match result {
            Ok(value) => value,
            Err(error) => {
                if let Some(bound) = self.bound.as_mut() {
                    bound.page_asked = false;
                    bound.page_again = Some(Instant::now() + Duration::from_secs(2));
                    bound.reach = None;
                }
                self.transcript.show_status(&format!("This part of the conversation was not read: {}", reason_words(&error)));
                return;
            }
        };
        let Some(page) = value.get("page") else { return };
        if let Some(bound) = self.bound.as_mut() {
            bound.page_asked = false;
        }
        let Some(display) = self.display.as_mut() else { return };
        let expected = display.expected();
        let selector = format!("{}/{}:{}", expected.provider.as_str(), expected.flavor.as_str(), expected.native_id);
        let added = crate::display::accept_source_display(Some(&selector), page)
            .and_then(|page| display.add_page(page, &value).map_err(|error| error.to_string()));
        match added {
            Ok(()) => if let Some(conversation) = self.conversation.as_mut() { conversation.display_replaced(); },
            Err(error) => self.transcript.show_status(&format!("This part of the conversation was refused: {error}")),
        }
    }

    fn accept_bound_payload(&mut self, value: serde_json::Value, asked: Option<String>) {
        use crate::display::PayloadChunkError;
        let Some(display) = self.display.as_mut() else {
            return;
        };
        let refusal = match serde_json::from_value(value) {
            Ok(chunk) => match display.accept_payload_chunk(chunk) {
                Ok(_) | Err(PayloadChunkError::StaleOwner | PayloadChunkError::AlreadyComplete | PayloadChunkError::OffsetMismatch) => None,
                Err(error) => Some(error.to_string()),
            },
            Err(error) => Some(error.to_string()),
        };
        if let (Some(reason), Some(digest)) = (refusal, asked) {
            display.refuse_payload(&digest, reason);
        }
        if self.settle_bound_live() {
            self.display_next = Instant::now();
        }
        self.dirty = true;
    }

    fn on_bound_submitted(&mut self, result: Result<(), String>) {
        let Some(sent) = self
            .bound
            .as_mut()
            .and_then(|bound| bound.submitted.take()) else{return;};
        match &result {
            Err(error) if !error.starts_with(SENT_WHILE)=>self.remember_delivery_failure(
                super::delivery_failure::Failure::new(sent.draft_source.clone(),sent.selector.clone(),sent.echo,
                    if sent.selection.is_some(){"Selected-model message"}else{"Message send"},false,error)),
            _=>self.drafts.delivery_succeeded(&sent.draft_source,sent.selector.as_deref(),sent.echo),
        }
        if {
            sent.selector.as_deref().is_some_and(|before| {
                self.bound.as_ref().and_then(|bound| bound.link.as_ref())
                    .and_then(|link| link.selector.as_deref()).is_some_and(|now| now != before)
            })
        } {
            self.transcript.show_status("Previous conversation delivery update · message text kept in input history");
            self.dirty = true;
            return;
        }
        if result.is_ok() && sent.selection.is_some() && self.native.is_some()
            && self.bound.as_ref().is_some_and(|bound| bound.handoff.automatic()
                && !self.explicit_tty.contains(&bound.session.selector())) {
            if let Some(bound) = self.bound.as_mut() { bound.handoff.manual(); }
            self.close_native();
            self.request_bound_window();
        }
        match result {
            Ok(()) => {
                if let Some((selection,revision))=&sent.selection{self.drafts.selection_applied(*revision,selection);}
                self.bound.as_mut().unwrap().echoes.succeeded(sent.echo);
                let who = self.bound_agent();
                self.transcript.show_status(&format!("{PROMPT_SENT} to {who} · waiting for turn status"));
            }
            Err(error) if error.starts_with(SENT_WHILE) => {
                self.bound.as_mut().unwrap().echoes.succeeded(sent.echo);
                self.transcript.show_status(&error);
            }
            Err(error) => {
                let bound = self.bound.as_mut().unwrap();
                if self.input.is_empty() {
                    self.input.restore_draft(sent.draft);
                    bound.echoes.remove(sent.echo);
                } else {
                    bound.echoes.settle(sent.echo, Delivery::Failed);
                }
                self.transcript.show_status(&refused_words(&error, self.leader.label()));
            }
        }
        self.dirty = true;
    }

    fn on_bound_no_terminal(&mut self, selector: &str, reason: String) {
        let Some(session) = SessionId::from_selector(selector) else {
            self.on_bound_submitted(Err(reason));
            return;
        };
        let Some(sent) = self.bound.as_mut().and_then(|bound| bound.submitted.take()) else { return; };
        if let Some(bound) = self.bound.as_mut() { bound.echoes.remove(sent.echo); }
        let send = self.input.is_empty();
        if send { self.input.restore_draft(sent.draft); }
        if matches!((session.provider.as_str(), session.flavor.as_str()), ("ox", "ox-cli") | ("oxv1", "oxv1-cli")) {
            self.continue_root(session, send);
        } else if send {
            let text = self.input.submission_text().trim().to_owned();
            self.resume_and_hold(session, text);
        } else {
            self.begin_resume(session);
        }
        self.dirty = true;
    }

    fn on_bound_prompt_observed(&mut self, id: u64, selector: &str, block_id: &str) {
        let Some(bound) = self.bound.as_mut() else { return; };
        if bound.link.as_ref().and_then(|link| link.selector.as_deref()) != Some(selector) { return; }
        let Some(window) = self.display.as_ref().and_then(crate::display::DisplaySession::accepted_window) else { return; };
        let observed = window.blocks.iter().any(|block| block.id.as_str() == block_id && matches!(&block.block,
            canonical_core::live_view::display_block::DisplayBlockKindV1::Turn { turn }
                if turn.role == canonical_core::types::Role::User && turn.human_user
                    && turn.presentation == canonical_core::projection::TurnPresentationV1::Visible));
        if !observed { return; }
        let removed = bound.echoes.remove(id);
        let dropped = bound.echoes.drop_undelivered(id.saturating_sub(1));
        let settled = bound.submitted.take_if(|sent| sent.echo == id);
        if (removed || settled.is_some()) && bound.submitted.is_none() { self.transcript.show_status("Prompt received"); }
        if let Some(sent) = &settled {
            self.drafts.delivery_succeeded(&sent.draft_source, sent.selector.as_deref(), sent.echo);
            if let Some((selection, revision)) = &sent.selection {
                self.drafts.selection_applied(*revision, selection);
            }
        }
        self.clear_confirmed_restored_prompt(id);
        let confirmed = self.drafts.delivery_observed(id);
        self.dirty |= removed || dropped || confirmed || settled.is_some();
    }

    fn on_bound_submission_unconfirmed(&mut self, reason: &str) {
        let Some(sent) = self.bound.as_mut().and_then(|bound| bound.submitted.take()) else {
            return;
        };
        let mut failure=super::delivery_failure::Failure::new(sent.draft_source.clone(),sent.selector.clone(),
            sent.echo,if sent.selection.is_some(){"Selected-model message"}else{"Message send"},true,reason);
        failure.first_prompt = sent.first_prompt;
        if self.draft_key()==sent.draft_source && self.input.is_empty()
            && self.input.content_revision==sent.cleared_revision && self.view_revision==sent.view_revision {
            self.input.restore_draft(sent.draft);
            failure.restored_revision=Some(self.input.content_revision);
        }
        self.remember_delivery_failure(failure);
        if let Some(bound) = self.bound.as_mut() {
            if sent.selector.as_deref().is_none_or(|before| bound.link.as_ref()
                .and_then(|link| link.selector.as_deref()).is_none_or(|now| now == before)) {
                bound.echoes.settle(sent.echo, Delivery::Unconfirmed);
            }
        }
        self.transcript.show_status("Delivery unconfirmed · /command-result checks the original · draft kept");
        self.dirty = true;
    }

    fn on_bound_submission_refused(&mut self, id: u64, reason: &str) {
        let changed = self.drafts.delivery_refused(id, reason);
        let echo = self.bound.as_mut().is_some_and(|bound| bound.echoes.refuse_unconfirmed(id));
        if changed && self.bound.as_ref().is_some_and(|bound| bound.submitted.is_none()) {
            if let Some(failure) = self.delivery_failure().filter(|failure| failure.submission == id) {
                let notice = refused_words(&failure.reason, self.leader.label());
                self.transcript.show_status(&notice);
            }
        }
        self.dirty |= changed || echo;
    }

    fn clear_confirmed_restored_prompt(&mut self,id:u64) {
        if self.delivery_failure().is_some_and(|failure| failure.uncertain && failure.submission==id
            && failure.restored_revision==Some(self.input.content_revision)) {
            self.input.clear();
        }
    }

    fn on_bound_prompt_result(&mut self,id:u64,result:Result<(),crate::terminal_source::ChatCommandFailure>) {
        use crate::terminal_source::ChatCommandFailure;
        let Some(mut failure)=self.delivery_failure().filter(|failure|failure.uncertain&&failure.submission==id).cloned() else{return;};
        match result {
            Ok(())=>{
                self.clear_confirmed_restored_prompt(id);
                self.drafts.dismiss_failure(&failure.source,failure.selector.as_deref(),id);
                if let Some(bound)=self.bound.as_mut(){bound.echoes.succeeded(id);}
                self.transcript.show_status("Original message accepted");
            },
            Err(ChatCommandFailure::Refused(reason))=>{
                failure.uncertain=false;
                failure.reason=super::delivery_failure::Failure::new(failure.source.clone(),failure.selector.clone(),id,
                    failure.context,false,&reason).reason;
                self.remember_delivery_failure(failure);
                if let Some(bound)=self.bound.as_mut(){bound.echoes.settle(id,Delivery::Failed);}
                self.transcript.show_status("Original message was refused · draft kept");
            },
            Err(ChatCommandFailure::Unconfirmed(reason))=>{
                failure.reason=super::delivery_failure::Failure::new(failure.source.clone(),failure.selector.clone(),id,
                    failure.context,true,&reason).reason;
                self.remember_delivery_failure(failure);
                self.transcript.show_status("Original delivery remains unconfirmed · draft kept");
            },
        }
        self.dirty=true;
    }

    fn typing(&self) -> bool {
        self.typed_at.is_some_and(|at| at.elapsed() < super::TYPING_RESTS)
    }

    pub(super) fn poll_surface_later(&mut self) {
        if self.typing() || self.native.is_some() || !self.input.is_empty() { return; }
        if let Some((selector, observation)) = self.bound.as_mut().and_then(|bound| bound.surface_later.take()) {
            self.on_bound_input_surface(&selector, observation);
        }
    }

    fn on_bound_input_surface(&mut self, selector: &str, observation: canonical_core::terminal::Observation) {
        use canonical_core::terminal::Presentation;
        let typing = self.typing();
        let Some(bound) = self.bound.as_mut() else { return };
        if bound.stored || bound.link.as_ref().and_then(|link| link.selector.as_deref()) != Some(selector) { return; }
        if bound.link.as_ref().is_some_and(|link| link.state == crate::terminal_source::LINK_RECORDED_HISTORY) { return; }
        bound.surface_later = None;
        let certain = observation.state == canonical_core::terminal::InputState::Native
            && matches!(observation.native_kind, Some(canonical_core::terminal::NativeKind::Approval
                | canonical_core::terminal::NativeKind::Question | canonical_core::terminal::NativeKind::Authentication
                | canonical_core::terminal::NativeKind::Update));
        let returning = observation.state == canonical_core::terminal::InputState::Prompt && bound.handoff.automatic();
        if bound.commands.native.canonical() && !certain && !returning { return; }
        if bound.typed_here(observation.native_kind) { return; }
        let reading = (observation.state, observation.native_kind);
        let repeated = bound.last_reading == Some(reading);
        bound.last_reading = Some(reading);
        if self.native.is_none() && (certain && typing || !self.input.is_empty())
            && matches!(observation.state, canonical_core::terminal::InputState::Native | canonical_core::terminal::InputState::Unrecognized) {
            let kept = if self.input.is_empty() { "" } else { " · draft kept" };
            self.transcript.show_status(&format!("{} · [ TTY ]{kept}", observation.reason));
            if certain { bound.surface_later = Some((selector.to_owned(), observation)); }
            return;
        }
        if self.native.is_none() && !(certain && repeated)
            && matches!(observation.state, canonical_core::terminal::InputState::Native | canonical_core::terminal::InputState::Unrecognized) {
            self.dirty = true;
            return;
        }
        let transition = bound.handoff.observe(observation.state, self.native.is_some());
        match transition {
            Some(Presentation::Terminal) => {
                if bound.commands.native.canonical() { bound.commands.native.fallback(); }
                self.open_bound_tty();
                self.transcript.show_status(&observation.reason);
            },
            Some(Presentation::Chat) if !self.explicit_tty.contains(&bound.session.selector()) => {
                self.close_native();
                self.request_bound_window();
            },
            _ => {},
        }
        self.dirty = true;
    }

    fn bound_agent(&self) -> String {
        self.bound
            .as_ref()
            .and_then(|bound| {
                bound.link.as_ref().and_then(|link| link.provider.clone()).or_else(|| {
                    (!crate::sidebar::model::is_terminal(&bound.session.provider)).then(|| bound.session.provider.clone())
                })
            })
            .unwrap_or_else(|| "the terminal".to_owned())
    }

    pub(super) fn bound_prompt(&self) -> Option<String> {
        if self.bound.is_none() || self.native.is_some() || self.preview_only() {
            return None;
        }
        let text = self.input.submission_text().trim().to_owned();
        (!text.is_empty() && !text.starts_with('/')).then_some(text)
    }

    pub(super) fn submit_bound(&mut self, text: String) {
        if self.preview_only() {
            self.transcript.show_status("Preview is read-only · return to TTY to type");
            self.dirty = true;
            return;
        }
        if let Some(original)=self.delivery_failure().filter(|failure|failure.uncertain
            && failure.restored_revision==Some(self.input.content_revision)).map(|failure|failure.submission) {
            self.check_prompt_result(original);
            return;
        }
        let files: Vec<PromptFile> = match crate::attachment_token::references(&text) {
            Ok(files) => files.into_iter().map(|file| PromptFile { start: file.start, end: file.end, path: file.path }).collect(),
            Err(error) => {
                self.transcript.show_status(&format!("Prompt not sent: {error}; the draft is kept"));
                self.dirty = true;
                return;
            }
        };
        if self.resume_prompt_pending() {
            let revision = self.input.content_revision;
            if let Some(prompt) = self.bound.as_mut().and_then(|bound| bound.resume_prompt.as_mut()) {
                prompt.text = text;
                prompt.revision = revision;
            }
            self.transcript.show_status(RESUMING_PROMPT);
            self.dirty = true;
            return;
        }
        if let Some(session) = self.bound.as_ref().filter(|bound| bound.stored).map(|bound| bound.session.clone()) {
            self.resume_and_hold(session, text);
            return;
        }
        let draft_source=self.draft_key();
        let failure_selector=self.bound.as_ref().and_then(|bound|bound.link.as_ref()).and_then(|link|link.selector.clone());
        let Some(bound) = self.bound.as_mut() else {
            return;
        };
        if bound.submitted.is_some() {
            let draft = self.input.clone();
            let echo = bound.echoes.push(&text, &text);
            bound.echoes.settle(echo, Delivery::Queued);
            let selection = self.drafts.selection.clone().map(|selection| (selection, self.drafts.selection_revision));
            bound.queued.push_back(QueuedPrompt { echo, text: text.clone(), draft: draft.clone(), files, selection });
            let waiting = bound.queued.len();
            self.history.push_owned(&text, &draft);
            self.input.clear();
            self.history.reset_browse();
            self.transcript.show_status(&format!("Queued · {waiting} waiting · it is sent after the prompt before it"));
        } else {
            let sent = files.iter().rev().fold(text.clone(), |mut sent, file| {
                sent.replace_range(file.start..file.end, "");
                sent
            });
            let echo = bound.echoes.push(&text, &sent);
            let has_files = !files.is_empty();
            let selected = self.drafts.selection.clone();
            let captured_selection=selected.as_ref().map(|s|(s.clone(),self.drafts.selection_revision));
            let submitted = if let Some(selection) = selected {
                bound.chat.submit_selected_prompt(echo, text.clone(), files, selection, bound.commands.native.selection_association())
            } else if files.is_empty() {
                bound.chat.submit_prompt(echo, text.clone())
            } else {
                bound.chat.submit_prompt_with_files(echo, text.clone(), files)
            };
            match submitted {
                Ok(()) => {
                    let first_prompt = bound.link.as_ref().is_some_and(|link| link.state == LINK_FIRST_PROMPT);
                    let selector = if first_prompt { None } else {
                        bound.link.as_ref().and_then(|link| link.selector.clone())
                            .or_else(|| (!crate::sidebar::model::is_terminal(&bound.session.provider)).then(|| bound.session.selector()))
                    };
                    let draft = self.input.clone();
                    self.history.push_owned(&text,&draft);
                    self.input.clear();
                    bound.submitted = Some(SubmittedPrompt { draft_source, draft, echo, selector, first_prompt, cleared_revision: self.input.content_revision,
                        view_revision: self.view_revision, selection:captured_selection });
                    self.palette = None;
                    self.history.reset_browse();
                    self.scroll = 0;
                    self.display_next = Instant::now();
                    self.transcript
                        .show_status(if self.drafts.selection.is_some() { "Applying the selected model, then sending…" }
                            else if has_files { "Staging native attachments and sending the prompt…" }
                            else { "Sending the prompt…" });
                }
                Err(error) => {
                    bound.echoes.remove(echo);
                    self.remember_delivery_failure(super::delivery_failure::Failure::new(draft_source,failure_selector,echo,
                        "Source request",false,&error));
                    self.transcript.show_status(&refused_words(&error, self.leader.label()));
                }
            }
        }
        self.dirty = true;
    }

    fn send_queued_prompt(&mut self) {
        let ready = self.bound.as_ref().is_some_and(|bound| bound.submitted.is_none() && bound.resume_prompt.is_none()
            && !bound.stored && !bound.queued.is_empty()
            && bound.link.as_ref().is_some_and(|link| link.has_chat() || link.state == LINK_FIRST_PROMPT));
        if !ready { return; }
        let draft_source = self.draft_key();
        let failure_selector = self.bound.as_ref().and_then(|bound| bound.link.as_ref()).and_then(|link| link.selector.clone());
        let (cleared_revision, view_revision) = (self.input.content_revision, self.view_revision);
        let Some(bound) = self.bound.as_mut() else { return; };
        match bound.send_queued(draft_source.clone(), cleared_revision, view_revision) {
            Some(Ok(())) => self.transcript.show_status("Sending the queued prompt…"),
            Some(Err((echo, error))) => {
                self.remember_delivery_failure(super::delivery_failure::Failure::new(draft_source, failure_selector, echo,
                    "Source request", false, &error));
                self.transcript.show_status(&refused_words(&error, self.leader.label()));
            }
            None => {}
        }
        self.dirty = true;
    }

    pub(super) fn resume_and_hold(&mut self, session: SessionId, text: String) {
        self.begin_resume(session.clone());
        if self.resuming.as_ref() == Some(&session) {
            self.bound.as_mut().unwrap().resume_prompt = Some(ResumePrompt {
                session,
                text,
                revision: self.input.content_revision,
            });
            self.transcript.show_status(RESUMING_PROMPT);
        } else if self.resume_review.as_ref() == Some(&session)
            || self.overlay.as_ref().is_some_and(|overlay| overlay.in_scope(RESUME_DESTINATIONS)) {
            self.review_prompt = Some(ResumePrompt { session, text, revision: self.input.content_revision });
        }
    }

    pub(super) fn resume_prompt_pending(&self) -> bool {
        self.bound.as_ref().is_some_and(|bound| bound.resume_prompt.is_some())
    }

    fn poll_resume_prompt(&mut self) {
        if self.resuming.is_some() || self.resume_review.is_some() { return; }
        let Some(bound) = self.bound.as_ref() else { return; };
        let Some(prompt) = bound.resume_prompt.as_ref() else { return; };
        let refusal = if self.input.content_revision != prompt.revision {
            Some("Message changed while resuming; press Enter to send")
        } else if !bound.stored && bound.link.as_ref().and_then(|link| link.selector.as_deref())
            .is_some_and(|selector| selector != prompt.session.selector()) {
            Some("The resumed session changed; the draft is kept")
        } else { None };
        if let Some(reason) = refusal {
            self.end_terminal_transition();
            self.release_held(reason);
            self.dirty = true;
            return;
        }
        if bound.stored || !bound.link.as_ref().is_some_and(|link| {
            link.has_chat() && link.selector.as_deref() == Some(prompt.session.selector().as_str())
        }) {
            return;
        }
        let prompt = self.bound.as_mut().unwrap().resume_prompt.take().unwrap();
        self.release_held("Session resumed");
        if prompt.text.trim_start().starts_with('/') { self.bound_command(&prompt.text, false); }
        else { self.submit_bound(prompt.text); }
    }

    pub(super) fn begin_app(&mut self, id: &str) {
        self.dirty = true;
        let again = id.to_owned();
        if !self.bind_admitted() || !self.making_admitted(move |ui| ui.begin_app(&again)) { return; }
        let Some(app) = self.terminals.apps().into_iter().find(|app| app.id == id) else {
            self.transcript.show_status("App list changed; select the App again");
            return;
        };
        let (cols, rows) = self.native_size();
        match self.terminals.begin_app(id, cols, rows) {
            Ok(()) => {
                self.creating = true;
                self.making.push_back(Instant::now());
                self.transcript.show_status(&format!("Opening {}…", app.label));
            }
            Err(error) => self.transcript.show_status(&format!("{}: {error}", app.label)),
        }
    }

    pub(super) fn begin_app_close(&mut self, id: &str) {
        self.dirty = true;
        let Some(app) = self.terminals.apps().into_iter().find(|app| app.id == id) else {
            self.transcript.show_status("App list changed; select the App again");
            return;
        };
        match self.terminals.begin_app_close(id) {
            Ok(()) => self.transcript.show_status(&format!("Closing {}…", app.label)),
            Err(error) => self.transcript.show_status(&format!("{}: {error}", app.label)),
        }
    }

    pub(super) fn begin_create(&mut self, offer: &str) {
        self.dirty = true;
        let again = offer.to_owned();
        if !self.bind_admitted() || !self.making_admitted(move |ui| ui.begin_create(&again)) {
            return;
        }
        if let Some(runtime) = self.offer_step(offer) {
            self.open_runtimes(Some(runtime));
            return;
        }
        if self.terminals.offer_requires_choices(offer) {
            if !self.begin_offer_step(offer) {
                self.transcript.show_status("This configuration offer has no available choices; refresh its source");
            }
            return;
        }
        if self.begin_new_session_options(offer) { return; }
        if self.begin_start_prompt_step(offer) { return; }
        let label = self
            .terminals
            .offers()
            .into_iter()
            .find(|offered| offered.name == offer)
            .map_or_else(|| offer.to_owned(), |offered| offered.label);
        self.create_offer(offer, &label);
    }

    pub(super) fn offer_step(&self, offer: &str) -> Option<String> {
        self.terminals.runtime_manage()?.rows.into_iter()
            .find(|row| row.step && row.offers.iter().any(|name| name == offer)).map(|row| row.key)
    }

    pub(super) fn create_offer(&mut self, offer: &str, label: &str) {
        if let Some(bin) = self.local_ox_root_bin(offer) {
            self.start_root(bin);
            return;
        }
        if self.review_create(offer, None) { return; }
        let (cols, rows) = self.native_size();
        match self.terminals.begin_create(offer, cols, rows) {
            Ok(()) => {
                self.creating = true;
                self.making.push_back(Instant::now());
                self.transcript.show_status(&format!("Starting {label}…"));
            }
            Err(error) => self.transcript.show_warning(&format!("{label}: {error}")),
        }
    }

    pub(super) fn making_admitted(&mut self, again: impl FnOnce(&mut UiLoop) + 'static) -> bool {
        if self.making.is_empty() {
            return true;
        }
        self.held_makes.push_back(Box::new(again));
        self.transcript.show_status("Held · it starts when the terminal being made opens");
        self.dirty = true;
        false
    }

    pub(super) fn poll_held_makes(&mut self) {
        if !self.making.is_empty() || self.creating || self.resuming.is_some() || self.selection.is_some() { return; }
        if let Some(next) = self.held_makes.pop_front() {
            next(self);
        }
    }

    pub(super) fn run_command(&mut self, index: usize) {
        self.dirty = true;
        let Some(command) = self.leader.command(index).cloned() else {
            return;
        };
        let label = command.label().to_owned();
        match command.kind {
            crate::keymap::CommandKind::Shell => {
                let (env, cwd) = self.command_env();
                let ended = self.commands_ending.clone();
                match super::custom_command::spawn(&command.run, cwd.as_deref(), &env, label.clone(), ended, self.loop_wake.clone()) {
                    Ok(()) => self.transcript.show_status(&format!("{label} · started in the background")),
                    Err(error) => self.command_failed(&label, &error),
                }
            }
            crate::keymap::CommandKind::Pane => {
                if !self.bind_admitted() || !self.making_admitted(move |ui| ui.run_command(index)) {
                    return;
                }
                let (cols, rows) = self.native_size();
                self.place_new();
                match self.terminals.begin_command(&command.run, cols, rows) {
                    Ok(()) => {
                        self.creating = true;
                        self.making.push_back(Instant::now());
                        self.transcript.show_status(&format!(
                            "Starting {label} in a new terminal · keys typed now are held, not sent"
                        ));
                    }
                    Err(error) => self.command_failed(&label, &error),
                }
            }
        }
    }

    pub(super) fn poll_commands(&mut self) {
        while let Ok((label, result)) = self.commands_ended.try_recv() {
            if let Err(error) = result {
                self.command_failed(&label, &error);
            }
        }
    }

    fn command_failed(&mut self, label: &str, error: &str) {
        let said = crate::palette::styled(&format!("Custom command failed: {label}: {error}"), crate::palette::Style::Stopped);
        self.transcript.show_status(&said);
        self.dirty = true;
    }

    fn command_env(&self) -> (Vec<(String, String)>, Option<std::path::PathBuf>) {
        let mut env = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            env.push(("OX_BIN_PATH".to_owned(), exe.display().to_string()));
        }
        let session = self
            .bound_row()
            .or_else(|| self.sidebar.as_ref().and_then(crate::sidebar::panel::SidebarPanel::on_screen));
        if let Some(session) = session {
            env.push(("OX_ACTIVE_SESSION".to_owned(), session.selector()));
        }
        let cwd = self
            .bound
            .as_ref()
            .and_then(|bound| bound.path.clone())
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from);
        if let Some(cwd) = &cwd {
            env.push(("OX_ACTIVE_CWD".to_owned(), cwd.display().to_string()));
        }
        (env, cwd)
    }

    pub(super) fn new_management_task(&mut self, context: crate::terminal_source::CreateContext) {
        self.dirty = true;
        let again = context.clone();
        if !self.making_admitted(move |ui| ui.new_management_task(again)) || !self.bind_admitted() {
            return;
        }
        if !self.terminals.can_create_in(&context) {
            self.transcript.show_warning("New terminal here is unavailable from this terminal source");
            return;
        }
        self.place_new();
        self.terminals.read_offers();
        let offers = self.terminals.offers_in(&context);
        if offers.len() != 1 {
            self.choose_context_create(offers, context);
            return;
        }
        let offer = offers[0].name.clone();
        if self.review_create_captured(offers[0].clone(), Some(context.clone())) { return; }
        let (cols, rows) = self.native_size();
        match self.terminals.begin_create_in(&offer, &context, cols, rows) {
            Ok(()) => {
                self.creating = true;
                self.making.push_back(Instant::now());
                self.transcript.show_status(&format!(
                    "Starting {offer} in {} · keys typed now are held, not sent", context.cwd.display()
                ));
            }
            Err(error) => self.transcript.show_warning(&format!("New terminal here: {error}")),
        }
    }

    pub(super) fn poll_continued(&mut self) {
        if self.selection.is_some() || self.transcript.streaming {
            return;
        }
        let Some((from, to)) = self.terminals.poll_continued() else { return };
        self.dirty = true;
        if self.bound.as_ref().is_some_and(|bound| bound.session == from) {
            self.bind_now(to.clone());
            self.transcript.show_status(&format!("{CONTINUED} · {}", to.selector()));
        } else {
            self.transcript.show_status(&format!("{CONTINUED}; ⏎ on its sidebar row opens it · {}", to.selector()));
            self.read_sidebar();
        }
    }

    pub(super) fn poll_created(&mut self) {
        self.poll_closed();
        if self.resume_review.is_some() && self.overlay.is_none() && self.selection.is_none() {
            if let Some(crate::terminal_source::ResumePlacement { token, mut title, choices }) = self.terminals.poll_resume_review() {
                let changed = std::mem::take(&mut self.changed_review);
                if choices.is_empty() && !changed {
                    self.confirm_resume_placement(&token, "");
                } else {
                    let value = |name: &str| serde_json::to_string(&(&token, name)).expect("Resume choice encoding");
                    let mut items: Vec<_> = choices.into_iter().map(|choice| Item {
                        value: value(&choice.name), label: choice.label, description: choice.detail.unwrap_or_default(),
                        ..Default::default()
                    }).collect();
                    if changed {
                        title = format!("The earlier terminals changed. {title}");
                        if items.is_empty() {
                            items.push(Item { value: value(""), label: "Resume here".into(),
                                description: "Start here and leave earlier terminals alone.".into(), ..Default::default() });
                        }
                    }
                    items.push(Item { value: value("cancel"), label: "Cancel".into(),
                        description: "Keep the current view and draft.".into(), ..Default::default() });
                    self.overlay = Some(Overlay::value_menu(&title, items).scoped_to(RESUME_PLACEMENT));
                    self.dirty = true;
                }
            }
        }
        if self.selection.is_some() || self.transcript.streaming {
            return;
        }
        let Some(result) = self.terminals.poll_created() else {
            return;
        };
        self.making.pop_front();
        let group=self.creating_group.take();
        let frontend_result = result.clone();
        let notice = result.as_ref().ok().and_then(|session| self.terminals.completion_notice(session));
        self.finish_new_session_creation(frontend_result.as_ref().err().map(String::as_str));
        self.dirty = true;
        let resumed_session = self.resuming.take();
        let resumed = resumed_session.is_some();
        let prompt = self.bound.as_mut().and_then(|bound| bound.resume_prompt.take())
            .filter(|prompt| resumed_session.as_ref() == Some(&prompt.session)
                && prompt.revision == self.input.content_revision);
        let created = std::mem::take(&mut self.creating);
        if let (Some(group),Ok(session))=(group,&result) {self.place_new_harness_chat(group,session.clone());}
        match result {
            Ok(session) if prompt.as_ref().is_some_and(|prompt| prompt.session != session
                && !self.terminals.reviews_resume(&prompt.session)) => {
                self.release_held("The resumed terminal did not match the session; the draft is kept");
                self.read_sidebar();
            }
            Ok(session) if resumed || created => {
                let before = self.transcript.work_notice().map(str::to_owned);
                self.bind_now(session.clone());
                if self.selection.is_none() && !self.bound.as_ref().is_some_and(|bound| !bound.stored && bound.session == session) {
                    let why = self.transcript.work_notice().filter(|now| before.as_deref() != Some(*now))
                        .map(str::to_owned).unwrap_or_else(|| session.selector().to_string());
                    let said = format!("{MADE_NOT_SHOWN} · {why}");
                    if !self.release_held(&said) { self.transcript.show_status(&said); }
                    self.read_sidebar();
                }
                if let Some(mut prompt) = prompt {
                    if let Some(bound) = self.bound.as_mut().filter(|bound| !bound.stored && bound.session == session
                        && !bound.link.as_ref().is_some_and(|link| link.state == CHAT_INIT_UNAVAILABLE)) {
                        prompt.revision = self.input.content_revision;
                        bound.resume_prompt = Some(prompt);
                        let words = notice.as_ref().map_or_else(|| RESUMING_PROMPT.to_owned(), |note| format!("{note} {RESUMING_PROMPT}"));
                        self.transcript.show_status(&words);
                        return;
                    }
                }
                if self.native.is_none() && self.selection.is_none() {
                    let said = self
                        .transcript
                        .work_notice()
                        .unwrap_or(native_controller::NATIVE_OPEN)
                        .to_owned();
                    self.release_held(&said);
                }
            }
            Ok(session) => {
                self.transcript.show_status(&format!("{MADE_MEANWHILE} · {}", session.selector()));
                self.read_sidebar();
            }
            Err(error) => {
                let what = if resumed {
                    "Resume in a terminal failed"
                } else {
                    "New terminal failed"
                };
                let said = format!("{what}: {error}");
                self.transcript.show_status(&said);
                self.release_held(&said);
                if let Some(session) = resumed_session {
                    if self.terminals.resume_review_changed(&session) && self.terminals.review_resume(&session, None).is_ok() {
                        self.resume_review = Some(session);
                        self.changed_review = true;
                    } else { self.keep_taken_back(session, &said); }
                }
            }
        }
        self.frontend_created(&frontend_result);
        if let Some(notice) = notice {
            let words = match self.transcript.work_notice() {
                Some(status) if status.starts_with(MADE_NOT_SHOWN) || status.starts_with(MADE_MEANWHILE) => format!("{status}. {notice}"),
                _ => notice,
            };
            self.transcript.show_status(&words);
        }
    }

    pub(super) fn end_terminal_transition(&mut self) -> bool {
        let prompt = self.bound.as_mut().and_then(|bound| bound.resume_prompt.take()).is_some();
        std::mem::take(&mut self.creating) | self.resuming.take().is_some() | self.resume_review.take().is_some()
            | self.review_prompt.take().is_some() | prompt
    }

    pub(super) fn runtimes(&self) -> crate::sidebar::runtimes::Runtimes {
        crate::sidebar::runtimes::Runtimes::new(self.terminals.runtime_display())
    }

    pub(super) fn resumes_in_a_terminal(&self, session: &SessionId) -> bool {
        self.runtimes().of(&session.provider, &session.flavor).is_none_or(|runtime| runtime.resumable)
    }

    pub(super) fn runtime_label(&self, session: &SessionId) -> String {
        self.runtimes().label(&crate::sidebar::RuntimeKey::of(session))
    }

    pub(super) fn begin_resume(&mut self, session: SessionId) {
        self.dirty = true;
        if !self.resumes_in_a_terminal(&session) {
            let label = self.runtime_label(&session);
            self.transcript.show_status(&format!("{label} sessions are read here: they resume in no terminal"));
            return;
        }
        if self.resuming.is_some() || self.resume_review.is_some() {
            self.transcript.show_status(RESUMING);
            return;
        }
        let again = session.clone();
        if !self.bind_admitted() || !self.making_admitted(move |ui| ui.begin_resume(again)) {
            return;
        }
        match self.terminals.resume_destinations() {
            Ok(Some(offers)) => {
                if offers.is_empty() {
                    self.transcript.show_warning("No valid Resume destinations; refresh the source");
                    return;
                }
                let items = offers.into_iter().map(|offer| Item {
                    value: serde_json::to_string(&(session.clone(), offer.name)).expect("Resume choice encoding"),
                    label: offer.label, description: "Resume this session in this workspace".into(), ..Default::default()
                }).collect();
                self.overlay = Some(Overlay::value_menu("Resume in workspace", items).scoped_to(RESUME_DESTINATIONS));
                return;
            }
            Ok(None) => {}
            Err(reason) => { self.transcript.show_warning(&format!("Resume destination: {reason}")); return; }
        }
        self.start_resume_in(session, None);
    }

    pub(super) fn confirm_resume_destination(&mut self, value: &str) {
        self.overlay = None;
        let choice = serde_json::from_str::<(SessionId, String)>(value).ok();
        let Some((session, key)) = choice else {
            self.transcript.show_warning("Invalid Resume destination; reopen the chooser");
            return;
        };
        self.start_resume_in(session, Some(&key));
    }

    fn start_resume_in(&mut self, session: SessionId, destination: Option<&str>) {
        self.dirty = true;
        let (again, place) = (session.clone(), destination.map(str::to_owned));
        if !self.resumes_in_a_terminal(&session) || self.resuming.is_some()
            || !self.bind_admitted() || !self.making_admitted(move |ui| ui.start_resume_in(again, place.as_deref())) { return; }
        self.place_new();
        let (cols, rows) = self.native_size();
        if self.terminals.reviews_resume(&session) {
            match self.terminals.review_resume(&session, destination) {
                Ok(()) => {
                    self.resume_review = Some(session);
                    self.changed_review = false;
                    self.transcript.show_status("Checking where this conversation is open. Press Esc to cancel.");
                }
                Err(reason) => self.transcript.show_warning(&reason),
            }
            return;
        }
        let result = match destination {
            Some(destination) => self.terminals.begin_resume_in(&session, destination, cols, rows),
            None => self.terminals.begin_resume(&session, cols, rows),
        };
        match result {
            Ok(()) => {
                self.resuming = Some(session);
                self.making.push_back(Instant::now());
                self.transcript.show_status(RESUMING);
            }
            Err(error) => self
                .transcript
                .show_status(&format!("Resume in a terminal: {error}")),
        }
    }

    pub(super) fn confirm_resume_placement(&mut self, review: &str, choice: &str) {
        let Some(session) = self.resume_review.take() else { return };
        let prompt = self.review_prompt.take();
        self.dirty = true;
        if choice == "cancel" {
            self.transcript.show_status("Resume cancelled. Your draft is kept.");
            return;
        }
        if !self.bind_admitted() { return; }
        if !self.making.is_empty() {
            self.resume_review = Some(session);
            self.review_prompt = prompt;
            let (review, choice) = (review.to_owned(), choice.to_owned());
            self.making_admitted(move |ui| ui.confirm_resume_placement(&review, &choice));
            return;
        }
        let (cols, rows) = self.native_size();
        match self.terminals.begin_reviewed_resume(&session, review, choice, cols, rows) {
            Ok(()) => {
                if let Some(prompt) = prompt.filter(|p| p.session == session && p.revision == self.input.content_revision
                    && matches!(choice, "" | "resume" | "move")) {
                    if let Some(bound) = self.bound.as_mut() {
                        bound.resume_prompt = Some(prompt);
                    }
                }
                self.resuming = Some(session);
                self.making.push_back(Instant::now());
                self.transcript.show_status(RESUMING);
            }
            Err(reason) => self.transcript.show_warning(&reason),
        }
    }

    pub(super) fn start_continue(&mut self, session: SessionId) {
        self.dirty = true;
        let again = session.clone();
        if self.resuming.is_some() || !self.bind_admitted() || !self.making_admitted(move |ui| ui.start_continue(again)) { return; }
        match self.terminals.review_continue(&session) {
            Ok(()) => {
                self.resume_review = Some(session);
                self.changed_review = false;
                self.transcript.show_status("Checking which harnesses can take a copy of this conversation. Press Esc to cancel.");
            }
            Err(reason) => self.transcript.show_warning(&reason),
        }
    }

    pub(super) fn resume_stored(&mut self, session: SessionId) {
        if self.terminals.reviews_resume(&session) && self.terminals.owns(&session) {
            self.begin_resume(session);
            return;
        }
        if self.bound.as_ref().is_none_or(|bound| bound.session != session) {
            if !self.bind_admitted() {
                return;
            }
            self.bind_stored(session.clone());
        }
        self.begin_resume(session);
    }

    pub(super) fn stored_session(&self, session: &SessionId) -> bool {
        self.sidebar
            .as_ref()
            .and_then(|panel| panel.offline_session(session))
            .is_some_and(|session| session.stored)
    }

    pub(super) fn refresh_offers(&mut self) {
        self.refresh_offers_with(false);
    }

    pub(super) fn refresh_offers_with(&mut self, force: bool) {
        let Some(panel) = self.sidebar.as_mut() else {
            return;
        };
        if let Err(error) = panel.set_apps(&mut self.sides, self.terminals.apps()) {
            self.transcript.show_warning(&error);
        }
        let readiness = self.terminals.offers_readiness();
        if force || panel.offers_readiness() != &readiness || panel.offers_due() {
            let offers = self.terminals.offers();
            let presentations=offers.iter().filter_map(|offer|self.terminals.offer_presentation(&offer.name)
                .map(|descriptor|(offer.name.clone(),descriptor))).collect();
            let providers = offers.iter().filter_map(|offer| {
                self.terminals.offer_provider(&offer.name)
                    .map(|provider| (offer.name.clone(), provider))
            }).collect();
            let brackets = offers.iter().filter_map(|offer| {
                self.terminals.offer_bracket(&offer.name)
                    .map(|bracket| (offer.name.clone(), bracket))
            }).collect();
            let short = self.terminals.short_offers();
            let unavailable = offers.iter().filter_map(|offer| {
                self.terminals.offer_unavailable(&offer.name)
                    .map(|why| (offer.name.clone(), why))
            }).collect();
            let unavailable: std::collections::BTreeMap<String, String> = unavailable;
            let steps = self.terminals.runtime_manage().map(|list| list.rows.into_iter()
                .filter(|row| row.step).flat_map(|row| {
                    let word = row.state.to_lowercase();
                    row.offers.into_iter().map(move |offer| (offer, word.clone()))
                })
                .filter(|(offer, _)| unavailable.contains_key(offer)).collect()).unwrap_or_default();
            let runtimes = self.terminals.runtime_display();
            crate::theme::set_runtime_facts(runtimes.clone());
            panel.set_offers_readiness(&mut self.sides, readiness);
            panel.set_offers_with(&mut self.sides, offers, providers, brackets, short);
            panel.set_offer_presentations(&mut self.sides,presentations);
            panel.set_runtimes(&mut self.sides, runtimes, unavailable, steps);
        }
    }

    pub(super) fn sidebar_opened(&mut self) {
        self.refresh_offers();
        let bound = self.bound_row();
        let every_root = self.terminals.lists_every_root();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.list_every_root(&mut self.sides, every_root);
            panel.set_bound(bound.as_ref(), &mut self.sides);
        }
        self.workspace_sources.relist = true;
        self.send_window_edits();
    }
}

fn status_line_enabled() -> bool {
    thread_local! {
        static READ: std::cell::Cell<Option<(Instant, bool)>> = const { std::cell::Cell::new(None) };
    }
    READ.with(|read| {
        if let Some((at, enabled)) = read.get() {
            if at.elapsed() < STATUS_SETTING_EVERY {
                return enabled;
            }
        }
        let enabled = crate::settings::status_line() != crate::statusline::Mode::Off;
        read.set(Some((Instant::now(), enabled)));
        enabled
    })
}

const STATUS_SETTING_EVERY: Duration = if false { Duration::ZERO } else { Duration::from_millis(250) };

