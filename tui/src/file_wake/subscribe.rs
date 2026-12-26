use super::event::{WhenEvent, WhenKind};
use super::fingerprint::FileFingerprint;
use super::native::{self, NativeWatch};
use super::observe::{peek, Observation};
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

pub const DEFAULT_FILE_POLL: Duration = Duration::from_millis(250);
pub const ARMED_SAFETY: Duration = Duration::from_secs(30);
pub(crate) const ARM_RETRY: Duration = Duration::from_secs(30);
const EVENT_SETTLE: Duration = Duration::from_millis(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWakeSpec {
    pub path: PathBuf,
    pub poll: Duration,
}

impl FileWakeSpec {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            poll: DEFAULT_FILE_POLL,
        }
    }
}

pub struct Watch {
    stop: Arc<AtomicBool>,
    polled: Arc<Polled>,
}

impl Watch {
    pub fn is_finished(&self) -> bool {
        self.polled.ended.load(Ordering::Acquire)
    }

    pub fn stop(&mut self) -> io::Result<()> {
        self.stop.store(true, Ordering::Release);
        self.polled.end()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub fn subscribe_file_into(spec: FileWakeSpec, sender: SyncSender<WhenEvent>) -> io::Result<Watch> {
    check_spec(&spec)?;
    start_watch(spec, sender)
}

fn check_spec(spec: &FileWakeSpec) -> io::Result<()> {
    if spec.path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file wake path must not be empty",
        ));
    }
    Ok(())
}

fn start_watch(spec: FileWakeSpec, sender: SyncSender<WhenEvent>) -> io::Result<Watch> {
    let stop = Arc::new(AtomicBool::new(false));
    let poller = poller()?;
    let now = Instant::now();
    let polled = Arc::new_cyclic(|me| Polled {
        spec,
        me: Weak::clone(me),
        stop: Arc::clone(&stop),
        dirty: AtomicBool::new(false),
        arming: AtomicBool::new(false),
        state: Mutex::new(Some(PolledState {
            file: FileState::default(),
            sender,
            due: now,
            native: None,
            arm_at: now,
        })),
        ended: AtomicBool::new(false),
        failure: Mutex::new(None),
    });
    lock(&poller.polled).push(Arc::clone(&polled));
    poller.thread.unpark();
    Ok(Watch { stop, polled })
}

#[derive(Debug)]
struct PendingObservation {
    event: WhenEvent,
    checkpoint: Option<FileFingerprint>,
}

fn is_terminal(kind: WhenKind) -> bool {
    matches!(kind, WhenKind::Missing)
}

#[derive(Default)]
struct FileState {
    checkpoint: Option<FileFingerprint>,
    pending: Option<PendingObservation>,
    last_terminal: Option<WhenKind>,
}

enum Stepped {
    Continue,
    Disconnected,
}

fn step(spec: &FileWakeSpec, state: &mut FileState, sender: &SyncSender<WhenEvent>) -> Stepped {
    if state.pending.is_none() {
        let Observation {
            mut event,
            checkpoint: next_checkpoint,
        } = peek(&spec.path, state.checkpoint.as_ref());

        let recovered = state.last_terminal.is_some() && !is_terminal(event.kind);
        if recovered && event.kind == WhenKind::Unchanged {
            event.kind = WhenKind::Baseline;
        }

        let repeated_terminal =
            is_terminal(event.kind) && state.last_terminal == Some(event.kind);
        if event.is_quiet() || repeated_terminal {
            if let Some(next_checkpoint) = next_checkpoint {
                state.checkpoint = Some(next_checkpoint);
            }
            if !is_terminal(event.kind) {
                state.last_terminal = None;
            }
            return Stepped::Continue;
        }
        state.pending = Some(PendingObservation {
            event,
            checkpoint: next_checkpoint,
        });
    }

    let pending_observation = state.pending.take().expect("pending observation");
    let kind = pending_observation.event.kind;
    match sender.try_send(pending_observation.event) {
        Ok(()) => {
            if let Some(next_checkpoint) = pending_observation.checkpoint {
                state.checkpoint = Some(next_checkpoint);
            }
            state.last_terminal = is_terminal(kind).then_some(kind);
        }
        Err(TrySendError::Full(event)) => {
            state.pending = Some(PendingObservation {
                event,
                checkpoint: pending_observation.checkpoint,
            });
        }
        Err(TrySendError::Disconnected(_)) => return Stepped::Disconnected,
    }
    Stepped::Continue
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Poller {
    thread: Thread,
    polled: Arc<Mutex<Vec<Arc<Polled>>>>,
}

fn poller() -> io::Result<&'static Poller> {
    static POLLER: OnceLock<Poller> = OnceLock::new();
    static STARTING: Mutex<()> = Mutex::new(());
    if let Some(poller) = POLLER.get() {
        return Ok(poller);
    }
    let _starting = lock(&STARTING);
    if let Some(poller) = POLLER.get() {
        return Ok(poller);
    }
    let polled: Arc<Mutex<Vec<Arc<Polled>>>> = Arc::default();
    let worker = Arc::clone(&polled);
    let join = thread::Builder::new()
        .name("ox-wake".to_string())
        .spawn(move || poll_all(&worker))?;
    Ok(POLLER.get_or_init(|| Poller {
        thread: join.thread().clone(),
        polled,
    }))
}

fn poll_all(polled: &Mutex<Vec<Arc<Polled>>>) {
    loop {
        let entries = lock(polled).clone();
        let mut next: Option<Instant> = None;
        for entry in &entries {
            if let Some(due) = entry.step_if_due() {
                next = Some(next.map_or(due, |next| next.min(due)));
            }
        }
        lock(polled).retain(|entry| !entry.ended.load(Ordering::Acquire));
        match next.map(|due| due.saturating_duration_since(Instant::now())) {
            Some(wait) => thread::park_timeout(wait),
            None => thread::park(),
        }
    }
}

struct Polled {
    spec: FileWakeSpec,
    me: Weak<Polled>,
    stop: Arc<AtomicBool>,
    dirty: AtomicBool,
    arming: AtomicBool,
    state: Mutex<Option<PolledState>>,
    ended: AtomicBool,
    failure: Mutex<Option<io::Error>>,
}

struct PolledState {
    file: FileState,
    sender: SyncSender<WhenEvent>,
    due: Instant,
    native: Option<NativeWatch>,
    arm_at: Instant,
}

impl Polled {
    fn step_if_due(&self) -> Option<Instant> {
        let mut guard = lock(&self.state);
        let state = guard.as_mut()?;
        if self.dirty.swap(false, Ordering::AcqRel) {
            state.due = state.due.min(Instant::now() + EVENT_SETTLE);
        }
        let outcome = if self.stop.load(Ordering::Acquire) {
            Ok(Stepped::Disconnected)
        } else if state.due > Instant::now() {
            return Some(state.due);
        } else {
            panic::catch_unwind(AssertUnwindSafe(|| {
                step(&self.spec, &mut state.file, &state.sender)
            }))
        };
        let failure = match outcome {
            Ok(Stepped::Continue) => {
                let now = Instant::now();
                if state.native.is_none() && now >= state.arm_at && !self.arming.swap(true, Ordering::AcqRel) {
                    state.arm_at = now + ARM_RETRY;
                    self.arm_later();
                }
                let waits = state.native.is_some() && state.file.pending.is_none();
                let next = if waits { self.spec.poll.max(ARMED_SAFETY) } else { self.spec.poll };
                state.due = now + next;
                return Some(state.due);
            }
            Ok(Stepped::Disconnected) => None,
            Err(_) => Some(io::Error::other("file wake worker panicked")),
        };
        self.finish(&mut guard, failure);
        None
    }

    fn arm_later(&self) {
        let me = Weak::clone(&self.me);
        let spawned = thread::Builder::new().name("ox-wake-arm".to_string()).spawn(move || {
            let Some(polled) = me.upgrade() else { return };
            let native = polled.arm();
            if let Some(state) = lock(&polled.state).as_mut() {
                state.native = state.native.take().or(native);
            }
            polled.arming.store(false, Ordering::Release);
        });
        if spawned.is_err() {
            self.arming.store(false, Ordering::Release);
        }
    }

    fn arm(&self) -> Option<NativeWatch> {
        let me = Weak::clone(&self.me);
        let poller = poller().ok()?.thread.clone();
        let woken = poller.clone();
        let native = native::arm(
            &self.spec.path,
            Arc::new(move || {
                if let Some(polled) = me.upgrade() {
                    polled.dirty.store(true, Ordering::Release);
                    woken.unpark();
                }
            }),
        )?;
        self.dirty.store(true, Ordering::Release);
        poller.unpark();
        Some(native)
    }

    fn finish(&self, state: &mut Option<PolledState>, failure: Option<io::Error>) {
        *state = None;
        if failure.is_some() {
            *lock(&self.failure) = failure;
        }
        self.ended.store(true, Ordering::Release);
    }

    fn end(&self) -> io::Result<()> {
        let mut state = lock(&self.state);
        if state.is_some() {
            self.finish(&mut state, None);
        }
        drop(state);
        lock(&self.failure).take().map_or(Ok(()), Err)
    }
}
