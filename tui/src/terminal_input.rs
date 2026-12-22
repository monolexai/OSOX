use lib_terminal_io::event::Event;
use std::time::Instant;

#[derive(Default)]
pub struct Input {}

impl Input {
    pub fn pending(&self) -> bool { false }

    pub fn expired(&mut self, _now: Instant) -> Vec<Event> { vec![] }

    pub fn push(&mut self, event: Event, _now: Instant) -> Vec<Event> { vec![event] }
}

