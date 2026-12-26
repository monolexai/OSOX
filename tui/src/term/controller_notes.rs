use super::*;

impl UiLoop {
    fn note_draft(&mut self) -> String {
        let key = self.draft_key();
        let next = self.note_drafts.len() + 1;
        self.note_drafts.entry(key).or_insert_with(|| format!("d{next}")).clone()
    }

    pub(super) fn poll_notes(&mut self) {
        if !self.notes.enabled() {
            return;
        }
        let draft = self.note_draft();
        if self.native.is_none() {
            let state = (draft.clone(), self.input.notes.revision(), self.input.cursor);
            if self.note_sent.as_ref() != Some(&state) {
                let product = crate::hotkeys::product_name();
                let host = match self.bound.as_ref() {
                    Some(bound) if product == "02" => format!("02/{}",
                        bound.link.as_ref().and_then(|link| link.provider.as_deref()).unwrap_or(&bound.session.provider)),
                    _ => product.to_owned(),
                };
                let cwd = self.bound.as_ref().and_then(|bound| bound.path.clone()).filter(|path| !path.is_empty())
                    .or_else(|| std::env::current_dir().ok().map(|dir| dir.display().to_string()));
                self.notes.edit(&draft, state.1, self.input.as_str(), state.2, self.input.notes.own, &host, cwd.as_deref());
                self.input.notes.heard();
                self.note_sent = Some(state);
            }
        }
        for view in self.notes.views() {
            if view.draft != draft {
                continue;
            }
            match view.write.as_ref() {
                Some(write) => {
                    if self.input.apply_note_write(view.rev, write) {
                        self.history.reset_browse();
                    }
                }
                None => self.input.take_note_view(&view),
            }
            self.dirty = true;
        }
        let reason = self.notes.reason();
        if reason != self.note_reason {
            self.note_reason = reason;
            self.dirty = true;
        }
    }

    pub(super) fn note_key(&mut self, key: KeyEvent) -> bool {
        if !self.notes.enabled() || self.palette.is_some() || self.input.jump.is_some() || self.native.is_some()
            || key.code != KeyCode::Char('_')
            || !(key.modifiers.is_empty() || key.modifiers == lib_terminal_io::event::KeyModifiers::SHIFT)
            || !self.input.on_note() {
            return false;
        }
        let draft = self.note_draft();
        self.notes.act(&draft, self.input.notes.revision(), self.input.as_str(), self.input.cursor);
        true
    }

    pub(super) fn notes_command(&mut self, line: &str) -> bool {
        let words: Vec<_> = line.split_whitespace().collect();
        if words.first() != Some(&"/notes") {
            return false;
        }
        let on = match words.as_slice() {
            ["/notes", "on"] => true,
            ["/notes", "off"] => false,
            _ => {
                self.transcript.show_warning("Use /notes on or /notes off");
                self.dirty = true;
                return true;
            }
        };
        match crate::settings::set_composer_notes(on) {
            Ok(()) => {
                let mut notes = crate::composer_notes::Host::new(crate::settings::composer_notes());
                if let Some(wake) = self.loop_wake.as_ref() {
                    notes.set_wake(wake.clone());
                }
                self.notes = notes;
                self.note_sent = None;
                self.note_reason = None;
                self.input.notes.marks.clear();
                self.input.notes.note = None;
                self.transcript.show_status(if on { "Notes on" } else { "Notes off" });
            }
            Err(error) => self.transcript.show_error(&error),
        }
        self.dirty = true;
        true
    }

    pub(super) fn note_paint(&self) -> (Vec<crate::composer_notes::Mark>, Option<String>) {
        if self.native.is_some() {
            return (Vec::new(), None);
        }
        let reason = if self.input.is_empty() { None } else { self.note_reason.clone() };
        let note = self.input.note_at_caret().map(str::to_owned).or(reason);
        (self.input.notes.marks.clone(), note)
    }
}
