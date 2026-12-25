use super::*;
use crate::term::{clipboard_payload, ClipboardPaste};
use lib_terminal_io::event::KeyModifiers;
use std::sync::{atomic::{AtomicBool, Ordering}, mpsc::{Receiver, TryRecvError}, Arc};

const QUIET: Duration = Duration::from_millis(300);
const READING: &str = "Reading the clipboard…";
const SENDS_AFTER: &str = "Sends when the clipboard arrives · Enter sends without it · Esc keeps the draft";

struct Paste {
    id: u64,
    since: Instant,
    wanted: Arc<AtomicBool>,
    arrives: Receiver<Result<ClipboardPaste, String>>,
}

impl Drop for Paste {
    fn drop(&mut self) {
        self.wanted.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Pastes {
    reads: Vec<Paste>,
    serial: u64,
    held: std::collections::VecDeque<Event>,
    said: Option<(&'static str, Instant)>,
}

impl Pastes {
    pub(super) fn quiet_for(&self, now: Instant) -> Option<Duration> {
        let since = self.reads.iter().map(|read| read.since).min()?;
        Some((since + QUIET).saturating_duration_since(now)).filter(|left| !left.is_zero())
    }

    pub(super) fn unread(&self) -> bool {
        !self.reads.is_empty()
    }
}

impl UiLoop {
    pub(super) fn paste_clipboard(&mut self) {
        self.pastes.serial += 1;
        let id = self.pastes.serial;
        let (send, arrives) = std::sync::mpsc::channel();
        let wanted = Arc::new(AtomicBool::new(true));
        let (asked, wake) = (wanted.clone(), self.loop_wake.clone());
        let started = std::thread::Builder::new().name("ox-clipboard".into()).spawn(move || {
            let _ = send.send(clipboard_payload(&asked));
            if let Some(wake) = wake { wake(); }
        });
        match started {
            Ok(_) => {
                self.input.expect_paste(id);
                self.pastes.reads.push(Paste { id, since: Instant::now(), wanted, arrives });
            }
            Err(error) => self.transcript.show_status(&error.to_string()),
        }
        self.dirty = true;
    }

    pub(super) fn poll_pastes(&mut self) {
        let mut waiting = Vec::new();
        for read in std::mem::take(&mut self.pastes.reads) {
            if !self.input.expects_paste(read.id) { continue; }
            let arrived = match read.arrives.try_recv() {
                Ok(arrived) => arrived,
                Err(TryRecvError::Empty) => { waiting.push(read); continue; }
                Err(TryRecvError::Disconnected) => Err("clipboard unavailable".into()),
            };
            let caret = self.input.cursor;
            let length = self.input.as_str().chars().count();
            let at = self.input.take_paste(read.id).unwrap_or(caret).min(length);
            match arrived {
                Ok(ClipboardPaste::Text(text)) => {
                    self.input.cursor = at;
                    apply_paste_in(&text, &mut self.input, None, &mut self.history,
                        self.bound.is_none().then(|| Path::new(&self.transcript.cwd)));
                    let grown = self.input.as_str().chars().count().saturating_sub(length);
                    self.input.paste_landed(read.id, at, grown);
                    if caret != at {
                        self.input.cursor = if caret > at { caret + grown } else { caret };
                    }
                }
                Ok(ClipboardPaste::Image(reference)) => self.input.insert_image(&reference),
                Err(error) => self.transcript.show_status(&error),
            }
            self.history.reset_browse();
            self.refresh_palette();
            self.dirty = true;
        }
        self.pastes.reads = waiting;
        if !self.pastes.unread() {
            while let Some(event) = self.pastes.held.pop_back() { self.ready.push_front(event); }
        }
        let slow = self.pastes.unread() && self.pastes.quiet_for(Instant::now()).is_none();
        let say = slow.then_some(if self.pastes.held.is_empty() { READING } else { SENDS_AFTER });
        if self.pastes.said.map(|(said, _)| said) != say {
            if let Some((said, at)) = self.pastes.said.take() { self.transcript.withdraw_status(said, at); }
            if let Some(say) = say {
                self.transcript.show_status(say);
                self.pastes.said = self.transcript.status_said_at().map(|at| (say, at));
            }
            self.dirty = true;
        }
    }

    pub(super) fn hold_for_paste(&mut self, event: Event) -> Option<Event> {
        if !self.pastes.unread() || self.overlay.is_some() || self.native.is_some() || self.sides.focused().is_some() {
            return Some(event);
        }
        let holding = !self.pastes.held.is_empty();
        match &event {
            Event::Key(key) if key.kind == KeyEventKind::Release => return Some(event),
            Event::Key(key) if key.code == KeyCode::Enter && !key.modifiers.contains(KeyModifiers::SHIFT) => {
                if holding { self.input.forget_pastes(); } else { self.pastes.held.push_back(event); }
            }
            Event::Key(key) if holding && key.code == KeyCode::Esc => self.pastes.held.clear(),
            Event::Key(key) if holding && key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL => {
                self.pastes.held.clear();
                return Some(event);
            }
            Event::Key(_) | Event::Paste(_) if holding => self.pastes.held.push_back(event),
            _ => return Some(event),
        }
        None
    }
}
