use crate::sidebar::{Mark, SessionId};
use ox_status::{Activity, Observation};
use ox_status::service::{CredentialStatus, CredentialSource, Operation};
use std::time::{Duration, Instant};

mod service;
use service::Worker;

pub(crate) fn accepted_excerpt(transcript: &crate::paint::Transcript) -> String {
    let mut lines = transcript.lines().iter().enumerate().rev().take(64)
        .filter(|(index, _)| !transcript.origin_at(*index).is_some_and(|(_, origin)| origin.starts_with("echo:")))
        .take(32).map(|(_, line)| {
            let start = line.char_indices().rev().nth(4_000).map_or(0, |(at, _)| at);
            crate::paint::strip_ansi(&line[start..]).into_owned()
        }).collect::<Vec<_>>();
    lines.reverse();
    ox_status::bounded_text(&lines.join("\n"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Input {
    pub session: SessionId,
    pub identity: String,
    pub text: String,
    pub mark: Mark,
    pub running: bool,
}

struct Entry {
    input: Input,
    revision: u64,
    changed: Instant,
    attempted: Option<Instant>,
    decision: Option<Shown>,
    outcome: Option<&'static str>,
}

#[derive(Clone)]
struct Shown {
    activity: Option<Activity>,
    line: Option<ox_status::Line>,
    model: String,
}

fn judge_name(model: &str) -> &str {
    let model = model.rsplit('/').next().unwrap_or(model);
    if model.starts_with("jev") { "Jev" } else { model }
}

pub(crate) fn picked() -> String { judge_name(&crate::settings::judge_model()).to_owned() }

pub(crate) fn judge() -> String {
    match crate::settings::status_plugin().first() {
        Some(program) => program.rsplit(['/', '\\']).next().unwrap_or(program).to_owned(),
        None => picked(),
    }
}

pub(crate) struct Status {
    pub enabled: bool,
    pub nerd: bool,
    worker: Option<Worker>,
    started: bool,
    current: Option<Entry>,
    serial: u64,
    inflight: bool,
    next: Instant,
    runtime: std::path::PathBuf,
    managing: bool,
    judge: Option<Worker>,
    judge_after: Instant,
    credential: CredentialStatus,
    pub sign_in: CredentialStatus,
    pub connection: String,
    trouble: Option<&'static str>,
    failures: u32,
    restart_after: Option<Instant>,
    restarts: u32,
    stopped: bool,
    pub models: Option<Vec<String>>,
}

fn backoff(failures: u32) -> Duration {
    Duration::from_secs(2u64.saturating_mul(1 << failures.saturating_sub(1).min(5)).min(60))
}

impl Default for Status {
    fn default() -> Self {
        Self { enabled: crate::settings::jev_status(), nerd: crate::settings::nerd_status_icons(),
            worker: None, started: false, current: None, serial: 0, inflight: false,
            next: Instant::now(), runtime: Default::default(),
            managing: false, judge: None, judge_after: Instant::now(), credential: Default::default(), sign_in: Default::default(), connection: "Not tested".into(),
            trouble: None, failures: 0, restart_after: None, restarts: 0, stopped: false, models: None }
    }
}

impl Status {
    pub fn with_runtime(runtime: std::path::PathBuf) -> Self { Self { runtime, ..Self::default() } }
    pub fn runtime(&self) -> &std::path::Path { &self.runtime }
    pub fn manage(&mut self, managing: bool) { self.managing = managing; }
    pub fn invalidate(&mut self) {
        self.worker = None;
        self.started = false;
        self.current = None;
        self.inflight = false;
        self.next = Instant::now();
        self.credential = CredentialStatus::default();
        self.judge = None;
        self.judge_after = Instant::now();
        self.trouble = None;
        self.restart_after = None;
        self.stopped = false;
        self.failures = 0;
        self.restarts = 0;
    }
    pub fn test_connection(&mut self) {
        if self.judge.as_ref().is_some_and(|judge| judge.submit(Operation::Test)) {
            self.connection = "Testing…".into();
        } else { self.connection = "Service busy or unavailable; try again".into(); }
    }

    pub fn configure(&mut self, enabled: bool, nerd: bool) {
        self.nerd = nerd;
        if self.enabled != enabled {
            self.enabled = enabled;
            self.worker = None;
            self.current = None;
            self.inflight = false;
            self.started = false;
            self.next = Instant::now();
            self.restart_after = None;
            self.stopped = false;
            self.failures = 0;
            self.restarts = 0;
        }
    }

    pub fn tick(&mut self, input: Option<Input>, wake: Option<crate::terminal_source::Wake>) {
        if !self.managing {
            self.judge = None;
        } else if self.judge.is_none() && Instant::now() >= self.judge_after {
            self.connection = "Checking…".into();
            match Worker::judge(&self.runtime, wake.clone()) {
                Ok(judge) => self.judge = Some(judge),
                Err(error) => self.connection = error,
            }
        }
        for _ in 0..service::RESULT_CAPACITY {
            let Some(event) = self.judge.as_ref().and_then(Worker::poll) else { break; };
            self.accept_judge(event);
        }
        if !self.enabled {
            self.worker = None;
            self.started = false;
            return;
        }
        if !self.started && !self.stopped && self.restart_after.is_none_or(|at| Instant::now() >= at) {
            self.started = true;
            match Worker::start(&self.runtime, wake) {
                Ok(worker) => self.worker = Some(worker),
                Err(_) => self.stopped = true,
            }
        }
        let now = Instant::now();
        for _ in 0..service::RESULT_CAPACITY {
            let Some(event) = self.worker.as_ref().and_then(Worker::poll) else { break; };
            self.accept_event(event, now);
        }
        let input = input.map(|mut input| { input.text = ox_status::bounded_text(&input.text); input })
            .filter(|input| !input.text.is_empty() && !native_wins(input.mark));
        match input {
            None => self.current = None,
            Some(input) if self.current.as_ref().is_some_and(|entry| entry.input == input) => {}
            Some(input) => {
                let kept = self.current.as_ref().filter(|entry| entry.input.session == input.session
                    && entry.input.mark == input.mark && entry.input.running == input.running
                    && entry.input.identity == input.identity).and_then(|entry| entry.decision.clone());
                self.serial = self.serial.wrapping_add(1);
                self.current = Some(Entry { input, revision: self.serial, changed: now, attempted: None, decision: kept, outcome: None });
            }
        }
        if self.inflight || now < self.next || self.stopped { return; }
        let Some(worker) = &self.worker else { return; };
        let failures = self.failures;
        let Some(entry) = self.current.as_mut().filter(|entry| {
            let quiet = Duration::from_millis(if entry.input.running { 1_500 } else { 600 });
            now.duration_since(entry.changed) >= quiet && entry.outcome.is_none()
                && entry.attempted.is_none_or(|at| failures > 0 && now.duration_since(at) >= backoff(failures))
        }) else { return; };
        let mut request = Observation::new(entry.input.identity.clone(), entry.revision, &entry.input.text, entry.input.running);
        request.idle = idle(entry.input.mark);
        if worker.submit(Operation::Classify { observation: request }) {
            entry.attempted = Some(now);
            entry.outcome = None;
            self.inflight = true;
            self.next = now + Duration::from_secs(2);
        }
    }

    fn accept_judge(&mut self, event: service::Event) {
        let response = match event.response {
            Ok(response) => response,
            Err(error) => {
                self.connection = error.to_string();
                self.judge = None;
                self.judge_after = Instant::now() + Duration::from_secs(5);
                return;
            }
        };
        if response.credential.binding.is_some() && self.sign_in.binding != response.credential.binding { self.resume(); }
        if self.sign_in != response.credential || self.connection == "Checking…" { self.connection = self.trouble.unwrap_or("Not tested").into(); }
        self.sign_in = response.credential;
        match event.operation {
            Operation::Difficulty { .. } | Operation::Classify { .. } => {}
            Operation::Models => self.models = Some(response.models.unwrap_or_default()),
            Operation::Probe => {
                if self.sign_in.source == CredentialSource::Missing { self.connection = "Not signed in".into(); }
            }
            Operation::Test => {
                if matches!(response.result, Ok(Some(_))) { self.resume(); }
                self.connection = match response.result {
                    Ok(Some(decision)) if decision.activity == Some(Activity::Verifying) => "Ready".into(),
                    Ok(Some(_)) => "Answered the example wrong; pick another model".into(),
                    Ok(None) => "Unavailable".into(),
                    Err(error) => connection_error(error).into(),
                };
            }
        }
    }

    fn accept_event(&mut self, event: service::Event, now: Instant) {
        let response = match event.response {
            Ok(response) => response,
            Err(_) => {
                self.inflight = false;
                self.worker = None;
                self.started = false;
                self.restarts = self.restarts.saturating_add(1);
                self.restart_after = Some(now + backoff(self.restarts));
                self.trouble = Some("Unavailable");
                if let Some(entry) = self.current.as_mut() { entry.attempted = None; }
                return;
            }
        };
        if response.credential.binding.is_some() && self.credential.binding != response.credential.binding { self.resume(); }
        if self.credential != response.credential {
            if let Some(entry) = self.current.as_mut() { entry.decision = None; entry.attempted = None; entry.outcome = None; }
        }
        self.credential = response.credential;
        if let Operation::Classify { observation } = event.operation {
            self.accept_completion(ox_status::Completion { observation, decision: response.result.map(Option::unwrap_or_default) });
        }
    }

    fn resume(&mut self) {
        self.stopped = false;
        self.failures = 0;
        if self.inflight { return; }
        if let Some(entry) = self.current.as_mut().filter(|entry| entry.outcome.is_none()) { entry.attempted = None; }
    }

    fn accept_completion(&mut self, completion: ox_status::Completion) {
        self.inflight = false;
        self.trouble = completion.decision.as_ref().err().map(|error| connection_error(*error));
        if !self.enabled { return; }
        let entry = self.current.as_mut().filter(|entry| entry.revision == completion.observation.revision && entry.input.identity == completion.observation.identity);
        if let Some(entry) = entry {
            match completion.decision {
                Ok(decision) => {
                    let activity = decision.activity.filter(|activity| effective(entry.input.mark, *activity).is_some());
                    entry.decision = (activity.is_some() || decision.line.is_some())
                        .then_some(Shown { activity, line: decision.line, model: decision.model });
                    self.failures = 0;
                    self.restarts = 0;
                    entry.outcome = Some("judged");
                }
                Err(error) => {
                    self.failures = self.failures.saturating_add(1);
                    if matches!(error, ox_status::Error::MissingKey | ox_status::Error::InvalidKey
                        | ox_status::Error::Http(401 | 403) | ox_status::Error::Unsupported) { self.stopped = true; }
                }
            }
        }
    }

    pub fn probe(&self) {
        if let Some(judge) = &self.judge { judge.submit(Operation::Probe); }
    }

    pub fn list_models(&self) -> bool {
        self.judge.as_ref().is_some_and(|judge| judge.submit(Operation::Models))
    }

    pub fn summary(&self, session: Option<&SessionId>, mark: Mark) -> Option<crate::status_style::Line> {
        use crate::status_style::{self, Line};
        if !self.enabled { return None; }
        let shown = self.current.as_ref().filter(|entry| session == Some(&entry.input.session)).and_then(|entry| entry.decision.as_ref());
        if let Some(line) = shown.and_then(|shown| shown.line.as_ref()) {
            let text: String = line.text.lines().next().unwrap_or_default().chars().filter(|ch| !ch.is_control()).collect();
            let text = match &line.icon {
                Some(icon) => format!("{} {text}", glyph(&icon.unicode, &icon.nerd, self.nerd)),
                None => text,
            };
            return (!text.is_empty()).then(|| Line::new(status_style::plugin(line.tone), text));
        }
        let estimate = shown.and_then(|shown| Some((effective(mark, shown.activity?)?, &shown.model)));
        let Some((activity, model)) = estimate else {
            let mark = crate::glyphs::pick("⚖", "⚖", "judge");
            let text = if self.credential.source == CredentialSource::Missing { mark.to_owned() }
                else if self.stopped || self.failures >= 3 { format!("{mark} {}", crate::glyphs::pick("⚠", "\u{f071}", "!")) }
                else { return None; };
            return Some(Line::new(status_style::Role::Unavailable, text));
        };
        Some(Line::new(status_style::estimate(activity), format!("{} {} ({})", icon(activity, self.nerd), activity.label(), judge_name(model))))
    }
}

fn connection_error(error: ox_status::Error) -> &'static str {
    match error {
        ox_status::Error::MissingKey => "Not signed in",
        ox_status::Error::Http(401 | 403) => "Key rejected",
        ox_status::Error::Http(429) => "Rate limited",
        ox_status::Error::AuthChanged => "Key changed; try again",
        ox_status::Error::AuthUnavailable => "Locked / unavailable",
        _ => "Unavailable",
    }
}

pub(crate) fn native_wins(mark: Mark) -> bool {
    matches!(mark, Mark::Blocked | Mark::Interrupted | Mark::Gone)
}

pub(crate) fn effective(mark: Mark, activity: Activity) -> Option<Activity> {
    if native_wins(mark) || activity == Activity::Other { return None; }
    if idle(mark) && !activity.attention() { return None; }
    Some(activity)
}

fn idle(mark: Mark) -> bool { matches!(mark, Mark::Idle | Mark::Ended | Mark::Unknown) }

pub(crate) fn icon(activity: Activity, nerd: bool) -> &'static str { glyph(activity.unicode_icon(), activity.nerd_icon(), nerd) }

fn glyph<'a>(unicode: &'a str, nerd_icon: &'a str, nerd: bool) -> &'a str {
    if crate::glyphs::ascii(){"*"}else if nerd||crate::glyphs::mode()==crate::glyphs::Mode::Nerd { nerd_icon } else { unicode }
}

pub(crate) fn attention(mark: Mark, nerd: bool) -> Option<crate::status_style::Line> {
    (mark == Mark::Blocked).then(|| crate::status_style::Line::new(crate::status_style::native(mark),
        format!("{} {}", native_icon(mark, nerd), native_label(mark))))
}

pub(crate) fn native_icon(mark: Mark, nerd: bool) -> &'static str {
    if crate::glyphs::ascii()||!nerd&&crate::glyphs::mode()!=crate::glyphs::Mode::Nerd { return mark.glyph(); }
    match mark {
        Mark::Working => "\u{f0ae2}",
        Mark::Blocked => "\u{ea6c}",
        Mark::Ended => "\u{eab2}",
        Mark::Idle => "\u{eacc}",
        Mark::This => "\u{ea9c}",
        Mark::Unknown => "?",
        Mark::Gone => "\u{ea76}",
        Mark::Interrupted => "\u{ead7}",
    }
}

fn native_label(mark: Mark) -> &'static str {
    match mark {
        Mark::Working => "Working", Mark::Idle | Mark::This => "Ready",
        Mark::Blocked => "Needs input", Mark::Ended => "Turn complete",
        Mark::Interrupted => "Interrupted", Mark::Unknown => "Presence unavailable",
        Mark::Gone => "Offline",
    }
}

