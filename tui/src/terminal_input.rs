use lib_terminal_io::event::{Event, KeyCode, KeyModifiers};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Input {
    held: Vec<Event>,
    said: String,
    at: Option<Instant>,
}

impl Input {
    pub fn pending(&self) -> bool { !self.held.is_empty() }

    pub fn expired(&mut self, now: Instant) -> Vec<Event> {
        let patience = Duration::from_millis(if self.said.len() < 3 { 50 } else { 1000 });
        if self.at.is_some_and(|at| now.saturating_duration_since(at) >= patience) { self.typed() } else { vec![] }
    }

    pub fn push(&mut self, event: Event, now: Instant) -> Vec<Event> {
        let Event::Key(key) = &event else { return vec![event] };
        let KeyCode::Char(ch) = key.code else { return self.typed_then(event) };
        let modifiers = key.modifiers - KeyModifiers::SHIFT;
        if ch == ']' && modifiers == KeyModifiers::ALT {
            let typed = self.typed();
            self.hold(event, now);
            return typed;
        }
        if self.held.is_empty() { return vec![event]; }
        let ends = (ch == '\\' && modifiers == KeyModifiers::ALT) || (ch == 'g' && modifiers == KeyModifiers::CONTROL);
        if ends && self.said.len() > 3 {
            crate::theme::answered(&self.said);
            self.typed();
            return vec![];
        }
        self.said.push(ch);
        if modifiers.is_empty() && is_colour_answer(&self.said) {
            self.hold(event, now);
            return vec![];
        }
        self.typed_then(event)
    }

    fn hold(&mut self, event: Event, now: Instant) {
        self.held.push(event);
        self.at = Some(now);
    }

    fn typed(&mut self) -> Vec<Event> {
        self.said.clear();
        self.at = None;
        std::mem::take(&mut self.held)
    }

    fn typed_then(&mut self, event: Event) -> Vec<Event> {
        let mut typed = self.typed();
        typed.push(event);
        typed
    }
}

fn is_colour_answer(said: &str) -> bool {
    said.chars().enumerate().all(|(at, ch)| match at {
        0 => ch == '1',
        1 => matches!(ch, '0' | '1'),
        2 => ch == ';',
        3..=40 => ch.is_ascii_alphanumeric() || matches!(ch, ':' | '/' | '#'),
        _ => false,
    })
}
