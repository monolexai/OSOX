use crate::sidebar::SessionId;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    pub task_id: String,
    pub attempt_id: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub key: Key,
    pub text: String,
    pub target: Option<SessionId>,
    pub journal: Option<std::path::PathBuf>,
    pub label: String,
    pub status: String,
    pub running: bool,
    pub completed: bool,
    pub failed: bool,
    pub needs_attention: bool,
    pub model: Option<String>,
    pub tokens: Option<(u64, u64)>,
    pub age_ms: Option<u64>,
    pub activity: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Rows {
    rows: Vec<Row>,
    selected: Option<Key>,
}

#[derive(Clone, Debug)]
pub(crate) struct Clock {
    age: Duration,
    since: Option<Instant>,
    recorded_age_ms: Option<u64>,
}
impl Clock {
    pub fn new(age_ms: u64, running: bool, recorded_age_ms:Option<u64>) -> Self {
        Self { age: Duration::from_millis(age_ms), since: running.then(Instant::now), recorded_age_ms }
    }
    pub fn milliseconds(&self) -> u64 {
        let age=self.age.saturating_add(self.since.map_or(Duration::ZERO,|at|at.elapsed()));
        age.as_millis().min(u128::from(u64::MAX)) as u64
    }
    pub fn running(&self)->bool {self.since.is_some()}
    pub fn observe_recorded_age(&mut self,age:Option<u64>) {
        let Some(age)=age else{return;};
        self.recorded_age_ms=Some(self.recorded_age_ms.map_or(age,|old|old.max(age)));
        if self.running()&&age>self.milliseconds() {
            self.age=Duration::from_millis(age);self.since=Some(Instant::now());
        }
    }
    pub fn retain_before(&mut self,before:&Self) {
        if !self.running() {return;}
        let recorded=self.recorded_age_ms;
        *self=before.clone();
        self.observe_recorded_age(recorded);
    }
    pub fn settle(&mut self, native_duration: Option<u64>) {
        self.age=Duration::from_millis(native_duration.unwrap_or_else(||self.milliseconds()));
        self.since=None;
    }
}

impl Rows {
    pub fn replace(&mut self, incoming: Vec<Row>) {
        let mut pending = incoming;
        self.rows.retain_mut(|old| {
            if let Some(at) = pending.iter().position(|row| row.key.task_id == old.key.task_id) {
                *old = pending.remove(at);
                true
            } else { false }
        });
        for row in pending {
            if !self.rows.iter().any(|old| old.key.task_id == row.key.task_id) { self.rows.push(row); }
        }
        if self.selected.as_ref().is_some_and(|key|
            !self.rows.iter().any(|row| &row.key == key && row.target.is_some())) {
            self.selected = None;
        }
    }

    pub fn rows(&self) -> &[Row] { &self.rows }
    pub fn selected(&self) -> Option<&Key> { self.selected.as_ref() }
    pub fn select(&mut self, key: &Key) -> bool {
        if !self.rows.iter().any(|row| &row.key == key && row.target.is_some()) { return false; }
        self.selected = Some(key.clone());
        true
    }
    pub fn target(&self) -> Option<&SessionId> {
        let key = self.selected.as_ref()?;
        self.rows.iter().find(|row| &row.key == key)?.target.as_ref()
    }
}

