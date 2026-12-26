use crate::live::LiveRoot;
use crate::paint::Transcript;
use crate::sidebar::panel::root_name;
use crate::term::controller::ZoneEvent;
use crate::term::sides::{Side, Sides, SliceId};
use ox_protocol::ui::Signal;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const WATCH_WIDTH: usize = 24;
pub(crate) const WATCH_ROWS: usize = 6;
pub(crate) const WATCH_REFRESH: Duration = Duration::from_secs(2);
const TEXT_ROWS: usize = 3;
const WATCH_QUEUE: usize = 64;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WatchState {
    pub(crate) streaming: bool,
    pub(crate) last_tool: Option<String>,
    pub(crate) last_text: String,
    pub(crate) turns: usize,
    pub(crate) settled_at: Option<Instant>,
    pub(crate) gone: bool,
}

pub(crate) struct WatchPanel {
    slice: SliceId,
    side: Side,
    session_id: String,
    cwd: String,
    attached: bool,
    state: WatchState,
    observer: Observer,
    refreshed: Instant,
}

impl WatchPanel {
    pub(crate) fn open(sides: &mut Sides, root: &LiveRoot, side: Side) -> Self {
        let observer = Observer::start(root.socket.clone(), journal_of(root));
        Self::open_with(sides, root, observer, side)
    }

    pub(crate) fn open_with(
        sides: &mut Sides,
        root: &LiveRoot,
        observer: Observer,
        side: Side,
    ) -> Self {
        if crate::sidebar::panel::width_of(sides, side) < WATCH_WIDTH {
            sides.declare(side, WATCH_WIDTH);
        }
        let slice = sides.open_slice(side, WATCH_ROWS);
        sides.animate(slice, Some(WATCH_REFRESH));
        let panel = Self {
            slice,
            side,
            session_id: root.session_id.clone(),
            cwd: root.cwd.clone(),
            attached: root.attached,
            state: WatchState::default(),
            observer,
            refreshed: Instant::now(),
        };
        panel.write(sides);
        panel
    }

    pub(crate) fn close(self, sides: &mut Sides) {
        sides.close_slice(self.slice);
        if sides.slices(self.side) == 0 {
            sides.declare(self.side, 0);
        }
    }

    pub(crate) fn slice(&self) -> SliceId {
        self.slice
    }

    pub(crate) fn tick(&mut self, sides: &mut Sides) {
        if self.refreshed.elapsed() < WATCH_REFRESH {
            return;
        }
        self.refreshed = Instant::now();
        let mut newest = None;
        while let Ok(state) = self.observer.updates.try_recv() {
            newest = Some(state);
        }
        if let Some(state) = newest.filter(|state| *state != self.state) {
            self.state = state;
            self.write(sides);
        }
    }

    pub(crate) fn rows(&self) -> Vec<String> {
        let mut rows = Vec::with_capacity(WATCH_ROWS);
        rows.push(format!("watch {}", root_name(&self.cwd)));
        rows.push(self.status());
        rows.extend(text_rows(&self.state.last_text));
        rows.push(format!("{} · {} turns", short(&self.session_id), self.state.turns));
        rows.truncate(WATCH_ROWS);
        rows.resize(WATCH_ROWS, String::new());
        rows
    }

    pub(crate) fn event(
        &mut self,
        _sides: &mut Sides,
        transcript: &mut Transcript,
        event: ZoneEvent,
    ) {
        if let ZoneEvent::Click(hit) = event {
            if hit.row == 0 {
                self.announce(transcript);
            }
        }
    }

    fn status(&self) -> String {
        let mut status = if self.state.streaming {
            match &self.state.last_tool {
                Some(tool) => format!("tool: {tool}"),
                None => "streaming…".to_owned(),
            }
        } else {
            "idle".to_owned()
        };
        if self.state.gone {
            status.push_str(" (gone)");
        }
        status
    }

    fn announce(&self, transcript: &mut Transcript) {
        let held = if self.attached { "attached" } else { "unattached" };
        transcript.show_status(&format!("{} · {} · {held}", self.session_id, self.cwd));
    }

    fn write(&self, sides: &mut Sides) {
        let rows = self.rows();
        for (slot, row) in sides.slice_slots(self.slice).iter_mut().zip(&rows) {
            slot.set(row);
        }
    }
}

fn text_rows(text: &str) -> Vec<String> {
    let mut rows: Vec<String> = crate::paint::wrap_cols(&one_line(text), WATCH_WIDTH)
        .into_iter()
        .take(TEXT_ROWS)
        .collect();
    rows.resize(TEXT_ROWS, String::new());
    rows
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn short(session_id: &str) -> String {
    session_id.chars().take(8).collect()
}

fn reduce(state: &mut WatchState, signal: Signal) -> bool {
    let before = state.clone();
    match signal {
        Signal::AgentStart => {
            state.streaming = true;
            state.last_tool = None;
        }
        Signal::AgentSettled => {
            state.streaming = false;
            state.turns += 1;
            state.settled_at = Some(Instant::now());
        }
        Signal::ToolStart(packet) | Signal::ToolEnd(packet) => {
            if let Some(name) = packet["toolName"].as_str() {
                state.last_tool = Some(name.to_owned());
            }
        }
        Signal::MessageEnd(packet) => {
            if let Some(text) = assistant_text(&packet) {
                state.last_text = text;
            }
        }
        _ => {}
    }
    *state != before
}

fn assistant_text(packet: &Value) -> Option<String> {
    let message = packet.get("message")?;
    if message["role"] != "assistant" {
        return None;
    }
    if let Some(text) = message["content"].as_str() {
        return Some(text.to_owned());
    }
    let blocks = message["content"].as_array()?;
    let text = blocks
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join(" ");
    (!text.trim().is_empty()).then_some(text)
}

fn journal_of(root: &LiveRoot) -> Option<PathBuf> {
    (!root.session_file.is_empty()).then(|| PathBuf::from(&root.session_file))
}

pub(crate) struct Observer {
    updates: Receiver<WatchState>,
    alive: Arc<AtomicBool>,
}

impl Observer {
    pub(crate) fn start(socket: PathBuf, journal: Option<PathBuf>) -> Self {
        let (updates, states) = mpsc::sync_channel(WATCH_QUEUE);
        let alive = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&alive);
        std::thread::spawn(move || observe(&socket, journal.as_deref(), &updates, &flag));
        Self { updates: states, alive }
    }

}

impl Drop for Observer {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

#[cfg(unix)]
struct Bounded {
    stream: std::os::unix::net::UnixStream,
    alive: Arc<AtomicBool>,
}

#[cfg(unix)]
impl std::io::Read for Bounded {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::ErrorKind;
        loop {
            if !self.alive.load(Ordering::Relaxed) {
                return Ok(0);
            }
            match self.stream.read(buf) {
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) => {}
                other => return other,
            }
        }
    }
}

#[cfg(unix)]
fn observe(
    socket: &Path,
    journal: Option<&Path>,
    updates: &SyncSender<WatchState>,
    alive: &Arc<AtomicBool>,
) {
    use ox_protocol::ui::Intent;
    use std::io::{BufRead, BufReader, Write};
    let mut state = WatchState::default();
    let gone = |mut state: WatchState| {
        state.gone = true;
        let _ = updates.send(state);
    };
    let Ok(stream) = std::os::unix::net::UnixStream::connect(crate::socket_address::SocketAddress::of(socket).path()) else {
        return gone(state);
    };
    if stream.set_read_timeout(Some(WATCH_REFRESH)).is_err() {
        return gone(state);
    }
    let Ok(mut writer) = stream.try_clone() else {
        return gone(state);
    };
    let mut reader = BufReader::new(Bounded { stream, alive: Arc::clone(alive) });
    let mut hello = String::new();
    if reader.read_line(&mut hello).is_err() || hello.trim().is_empty() {
        return gone(state);
    }
    let Ok(intent) = Intent::Observe.raw_line() else {
        return gone(state);
    };
    if writer
        .write_all(intent.as_bytes())
        .and_then(|()| writer.flush())
        .is_err()
    {
        return gone(state);
    }
    let display = match journal {
        Some(path) => crate::rpc::canonical::Display::catch_up(path).unwrap_or_default(),
        None => crate::rpc::canonical::Display::default(),
    };
    let (packets, stream_rx) = mpsc::sync_channel(WATCH_QUEUE);
    std::thread::spawn(move || crate::rpc::read_jsonl(reader, &packets, display));
    for packet in stream_rx {
        let Ok(value) = packet else { break };
        if reduce(&mut state, Signal::from_value(value)) && updates.send(state.clone()).is_err() {
            return;
        }
    }
    if alive.load(Ordering::Relaxed) {
        gone(state);
    }
}

#[cfg(not(unix))]
fn observe(
    _socket: &Path,
    _journal: Option<&Path>,
    updates: &SyncSender<WatchState>,
    _alive: &Arc<AtomicBool>,
) {
    let _ = updates.send(WatchState { gone: true, ..WatchState::default() });
}

