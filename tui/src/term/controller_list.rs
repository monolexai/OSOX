use super::*;
use lib_terminal_io::event::KeyModifiers;

const RESTS: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Arrows {
    #[default]
    Composer,
    Pressed,
    List,
}

#[derive(Default)]
pub(super) struct ListKeys {
    arrows: Arrows,
    rests: Option<Instant>,
}

fn steps(key: &KeyEvent) -> bool {
    key.modifiers.is_empty()
        && matches!(key.code, KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End)
}

impl UiLoop {
    pub(super) fn list_pressed(&mut self) {
        let Some(panel) = self.sidebar.as_ref() else { return; };
        if self.overlay.is_some() || self.management.is_some() || self.cover.is_some() || panel.keeps_keyboard() {
            return;
        }
        let opens = self.opening() || panel.cursor_on_screen();
        let arrows = if panel.cursor_starts() { Arrows::Composer } else if opens { Arrows::Pressed } else { Arrows::List };
        if self.sides.focused() == Some(panel.slice()) {
            self.sides.focus(None);
        }
        self.list_keys = ListKeys { arrows, rests: None };
        self.dirty = true;
    }

    pub(super) fn arrows_to_list(&mut self) {
        self.sides.focus(None);
        self.list_keys = ListKeys { arrows: Arrows::List, rests: None };
    }

    pub(super) fn give_arrows_back(&mut self) {
        self.list_keys = ListKeys::default();
    }

    fn opening(&self) -> bool {
        self.selection.is_some() || self.pending_bind.is_some()
    }

    fn list_has_arrows(&self) -> bool {
        self.sides.focused().is_none() && self.overlay.is_none() && !self.sidebar_out_of_sight()
            && match self.list_keys.arrows {
                Arrows::Composer => false,
                Arrows::Pressed => self.opening() || self.input.is_empty() && self.native.is_none(),
                Arrows::List => true,
            }
    }

    pub(super) fn list_steps(&self, event: &Event) -> bool {
        matches!(event, Event::Key(key) if key.kind != KeyEventKind::Release && steps(key)) && self.list_has_arrows()
    }

    pub(super) fn list_key(&mut self, key: KeyEvent) -> Result<bool, String> {
        if self.list_keys.arrows == Arrows::Composer {
            return Ok(false);
        }
        let Some(id) = self.sidebar.as_ref().map(|panel| panel.slice()).filter(|_| self.list_has_arrows()) else {
            self.give_arrows_back();
            return Ok(false);
        };
        self.dirty = true;
        if steps(&key) {
            self.list_keys = ListKeys {
                arrows: Arrows::List,
                rests: self.workspace_local_roots().then(|| Instant::now() + RESTS),
            };
            self.zone_event(ZoneEvent::Key { id, key })?;
            return Ok(true);
        }
        if key.code == KeyCode::Enter && key.modifiers.is_empty() && self.list_keys.arrows == Arrows::List {
            let shown = |ui: &Self| ui.sidebar.as_ref().is_some_and(|panel| panel.cursor_on_screen());
            self.list_keys.rests = None;
            if !shown(self) {
                self.zone_event(ZoneEvent::Key { id, key })?;
            }
            if shown(self) || self.opening() || self.overlay.is_some() {
                self.give_arrows_back();
            }
            return Ok(true);
        }
        let writes = matches!(key.code, KeyCode::Char(_)) && !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        let held = writes && self.write_to_rested(&Event::Key(key))?;
        self.give_arrows_back();
        Ok(held)
    }

    pub(super) fn write_to_rested(&mut self, event: &Event) -> Result<bool, String> {
        if self.list_keys.rests.take().is_none() {
            return Ok(false);
        }
        self.open_rested()?;
        if self.selection.is_none() {
            return Ok(false);
        }
        self.hold_event(event.clone());
        Ok(true)
    }

    fn open_rested(&mut self) -> Result<(), String> {
        let terminals = &self.terminals;
        let request = self.sidebar.as_mut()
            .and_then(|panel| panel.rest_request(&mut self.transcript, &|session| terminals.owns(session)));
        if request.is_some() { self.sidebar_request(request)?; }
        Ok(())
    }

    pub(super) fn poll_list_keys(&mut self) -> Result<(), String> {
        if self.sides.focused().is_some() { self.give_arrows_back(); }
        if self.selection.is_none() && self.list_keys.rests.is_some_and(|at| Instant::now() >= at) {
            self.list_keys.rests = None;
            if self.list_has_arrows() { self.open_rested()?; }
        }
        let arrows = self.list_has_arrows();
        if let Some(panel) = self.sidebar.as_mut() {
            panel.set_arrows(&mut self.sides, arrows);
        }
        Ok(())
    }

    pub(super) fn list_rests(&self) -> Option<Duration> {
        self.list_keys.rests.filter(|_| self.selection.is_none()).map(|at| at.saturating_duration_since(Instant::now()))
    }

    pub(super) fn write_what_was_typed(&mut self) {
        let mut typed = String::new();
        for event in self.held_input.drain(..) {
            match event {
                Event::Paste(text) => typed.push_str(&text),
                Event::Key(key) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) => match key.code {
                    KeyCode::Char(ch) => typed.push(ch),
                    KeyCode::Backspace => { typed.pop(); }
                    _ => {}
                },
                _ => {}
            }
        }
        if !typed.is_empty() {
            self.input.insert_str(&typed);
            self.give_arrows_back();
        }
    }
}
