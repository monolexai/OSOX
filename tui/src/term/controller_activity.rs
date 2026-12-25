use super::*;
use crate::sidebar::{Mark, SessionId};

impl UiLoop {
    pub(super) fn poll_activity(&mut self) {
        self.activity.manage(self.overlay.as_ref().is_some_and(|overlay| overlay.kind == Kind::Jev));
        crate::program_status::shows(self.conversation_shown());
        let current = self.active_session();
        let asks = self.bound.is_none() && self.transcript.asks();
        let current_mark = if asks { Mark::Blocked } else { current.as_ref().map_or(Mark::Idle, |session| self.sidebar.as_ref()
            .and_then(|panel| panel.tree().session(session)).map_or(
                if self.transcript.has_status() { Mark::Working } else { Mark::Idle }, |row| row.mark)) };
        let mut input = None;
        if self.activity.enabled {
            if let Some(session) = &current {
                let transcript = if self.bound.is_some() {
                    self.conversation.as_ref().map(display_controller::Conversation::transcript)
                } else { Some(&self.transcript) };
                let text = transcript.map(crate::activity::accepted_excerpt).unwrap_or_default();
                let mark = current_mark;
                let identity = self.display.as_ref().map_or_else(|| format!("{:?}", self.draft_key()),
                    |display| format!("{}|{:?}", session.selector(), display.expected()));
                let identity = self.workspace_activity_identity(identity);
                input = Some(crate::activity::Input { session: session.clone(), identity, text, mark,
                    running: self.transcript.has_status() || mark == Mark::Working });
            }
        }
        self.activity.tick(input, self.loop_wake.clone());
        if let Some(models) = self.activity.models.take() {
            if self.overlay.as_ref().is_some_and(|overlay| overlay.kind == Kind::Jev) {
                self.overlay = Some(crate::selector::Overlay::judge_models(judge_model_rows(&models)));
                self.dirty = true;
            }
        }
        if let Some(overlay) = self.overlay.as_mut().filter(|overlay| overlay.kind == Kind::Jev && overlay.title.starts_with("Judges")) {
            let title = format!("Judges · {} {} · {}", crate::activity::picked(), self.activity.sign_in.label(), self.activity.connection);
            if overlay.title != title { overlay.title = title; self.dirty = true; }
        }
        let line = self.activity.summary(current.as_ref(), current_mark);
        self.dirty |= self.transcript.set_activity_status(line, self.activity.nerd);
        let mut attention = crate::activity::attention(current_mark, self.activity.nerd);
        if let Some(line) = attention.as_mut().filter(|_| asks) {
            line.text.push_str(&format!("{}/tasks, then a, answers", crate::glyphs::separator()));
        }
        self.dirty |= self.transcript.set_native_attention(attention);
    }

    fn conversation_shown(&self) -> Option<crate::program_status::Conversation> {
        let id = &self.transcript.session_id;
        if self.client.is_unattached() || id.is_empty() {
            return None;
        }
        let given = self.transcript.session_name.trim();
        let kept = || self.sidebar.as_ref()?
            .kept_title(&SessionId::new(self.current_ox_provider(), self.current_ox_flavor(), id));
        Some(crate::program_status::Conversation {
            id: id.clone(),
            name: if given.is_empty() { kept().unwrap_or_default() } else { given.to_owned() },
            working: self.transcript.has_status(),
            question: self.transcript.question(),
        })
    }

    pub(super) fn open_jev_connection(&mut self) {
        use crate::selector::{Item, Overlay};
        self.activity.manage(true);
        self.activity.probe();
        let active = self.active_session();
        let mut items = judge_rows(self.bound_status().as_ref(), active.as_ref(), self.activity.enabled);
        items.extend(vec![
            Item { value: "model".into(), label: "Pick the model".into(),
                description: crate::settings::judge_model(),
                help: "TypeSafe Jev, a model of a company you signed in to with /login, or one on your own server. The end of the conversation on screen goes to the model you pick.".into(), ..Default::default() },
            Item { value: "test".into(), label: "Test the model".into(),
                help: "Sends a small made-up example to the picked model; no conversation is sent.".into(), ..Default::default() },
            Item { value: "key".into(), label: "Set / replace API key".into(),
                description: "TypeSafe (Jev)".into(),
                help: "Hidden input; saves to OX auth. Saving a key does not turn the estimate on.".into(), ..Default::default() },
            Item { value: "remove".into(), label: "Remove stored key".into(),
                description: "TypeSafe (Jev)".into(),
                help: "Removes the stored key only. An environment key remains active.".into(), ..Default::default() },
            Item { value: "refresh".into(), label: "Refresh connection state".into(),
                help: "Reads OX auth status without a network request.".into(), ..Default::default() },
            Item { value: "back".into(), label: "Back to settings".into(), ..Default::default() },
        ]);
        self.overlay = Some(Overlay::jev(items));
        self.dirty = true;
    }

    pub(super) fn jev_action(&mut self, action: &str) -> Result<(), String> {
        if action == "back" {
            self.overlay = Some(crate::commands::settings_overlay(&self.transcript, &self.profile));
            self.dirty = true;
            return Ok(());
        }
        if action == "model" {
            if !self.activity.list_models() { self.transcript.show_status("The model list is not ready; try again"); }
            self.overlay = Some(crate::selector::Overlay::judge_models(judge_model_rows(&[])));
            self.dirty = true;
            return Ok(());
        }
        if let Some(name) = action.strip_prefix("pick:") {
            match crate::settings::set_judge_model(name) {
                Ok(()) => self.activity.invalidate(),
                Err(error) => self.transcript.show_error(&error),
            }
        }
        match action {
            "test" => self.activity.test_connection(),
            "refresh" => self.activity.invalidate(),
            "key" | "remove" => {
                let runtime = self.activity.runtime().to_path_buf();
                self.activity.invalidate();
                let result = if action == "key" {
                    crate::login::spawn_login_in_terminal(&runtime, Some("typesafe"), true, None, || self.device.release())
                        .map(|(status, _)| status.success())
                } else {
                    crate::login::spawn_logout_in_terminal(&runtime, Some("typesafe"), None, || self.device.release())
                        .map(|code| code == 0)
                };
                let restored = if result.as_ref().err().is_none_or(|error| error.terminal_restored) {
                    self.device.reacquire()
                } else { Ok(()) };
                self.prev_frame.clear();
                self.dirty = true;
                restored?;
                match result {
                    Ok(true) => self.transcript.show_status(if action == "key" { "TypeSafe key saved in OX authentication" }
                        else { "Stored TypeSafe key removed; environment credentials are unchanged" }),
                    Ok(false) => self.transcript.show_status("Jev authentication cancelled or unsuccessful"),
                    Err(error) if error.terminal_restored => self.transcript.show_error(&error.message),
                    Err(error) => return Err(error.message),
                }
            }
            _ => {},
        }
        self.open_jev_connection();
        Ok(())
    }
}

fn judge_model_rows(models: &[String]) -> Vec<crate::selector::Item> {
    use crate::selector::Item;
    let current = crate::settings::judge_model();
    let jev = format!("typesafe/{}", ox_status::MODEL);
    let mut rows = vec![Item { value: "judges".into(), label: "Back to judges".into(), ..Default::default() }];
    rows.extend(std::iter::once(&jev).chain(models).map(|name| Item { value: format!("pick:{name}"), label: name.clone(),
        description: if *name == current { "picked".into() } else { String::new() }, ..Default::default() }));
    rows
}

fn judge_rows(status: Option<&crate::statusline::Snapshot>, active: Option<&SessionId>, jev_on: bool) -> Vec<crate::selector::Item> {
    use crate::selector::Item;
    let codex = match status.filter(|status| status.session.provider == "codex") {
        None => "no Codex session on screen".to_owned(),
        Some(status) => match (status.approval.as_deref(), status.reviewer.as_deref()) {
            (Some("never"), _) => "off · approval never".to_owned(),
            (Some(approval), Some("auto_review")) => format!("on · auto-review answers ({approval})"),
            (Some(approval), _) => format!("off · you answer ({approval})"),
            (None, _) => "unknown".to_owned(),
        },
    };
    let claude = match status.filter(|status| status.session.provider == "claude") {
        None => "no Claude Code session on screen".to_owned(),
        Some(status) => match status.permissions.as_deref() {
            Some("auto") => "on · auto mode".to_owned(),
            Some(mode) => format!("off · {mode}"),
            None => "unknown".to_owned(),
        },
    };
    let mut rows = vec![
        Item { value: "judge-jev".into(), label: "02 activity estimate".into(),
            description: format!("{} · {}", crate::activity::judge(), if jev_on { "on" } else { "off" }),
            help: "02's own advisory judge: one footer segment for the conversation on screen. Turn it on or off in Settings › Activity estimate; its model and health are below.".into(),
            ..Default::default() },
        Item { value: "judge-codex".into(), label: "Codex approval review".into(), description: codex,
            help: "Codex's own judge: approvals_reviewer = auto_review with approval_policy on-request; model codex-auto-review, changed only by a model catalog. Set it in Codex; 02 shows the mode and each review, and never judges approvals itself.".into(),
            ..Default::default() },
        Item { value: "judge-claude".into(), label: "Claude Code permission classifier".into(), description: claude,
            help: "Claude Code's own judge in auto mode: permissions.defaultMode = auto; model CLAUDE_CODE_AUTO_MODE_MODEL (Sonnet 5 by default). Set it in Claude Code; 02 shows the mode.".into(),
            ..Default::default() },
    ];
    if let Some(session) = active.filter(|id| matches!(id.provider.as_str(), "ox" | "oxv1")) {
        rows.push(Item {
            value: "judge-ox".into(),
            label: "OX runtime activity".into(),
            description: format!("{} · {}", session.provider, session.flavor),
            help: "Direct OX Root reports live activity directly over ox-wire.".into(),
            ..Default::default()
        });
    }
    rows
}

