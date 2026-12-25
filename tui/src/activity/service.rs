use ox_status::{service::{Operation, Request, Response, VERSION}, Error};
use std::{io::{BufRead, BufReader, Write}, path::Path, process::{Child, Stdio},
    sync::mpsc, time::Duration};

pub(super) const RESULT_CAPACITY: usize = 2;

pub(super) struct Event { pub operation: Operation, pub response: Result<Response, Error> }
pub(super) struct Worker {
    requests: mpsc::SyncSender<Operation>,
    results: mpsc::Receiver<Event>,
    cancel: mpsc::SyncSender<()>,
}

impl Worker {
    pub fn start(runtime: &Path, wake: Option<crate::terminal_source::Wake>) -> Result<Self, String> {
        let runtime = runtime.to_owned();
        let plugin = crate::settings::status_plugin();
        Self::start_with(move || match plugin.split_first() {
            Some((program, args)) => crate::composer_notes::spawn(program, args, Stdio::null),
            None => crate::composer_notes::spawn("monostatus", &[], Stdio::null).or_else(|_| judge(&runtime)),
        }, wake)
    }

    pub fn judge(runtime: &Path, wake: Option<crate::terminal_source::Wake>) -> Result<Self, String> {
        let runtime = runtime.to_owned();
        Self::start_with(move || judge(&runtime), wake)
    }

    fn start_with(launch: impl FnOnce() -> std::io::Result<Child> + Send + 'static,
        wake: Option<crate::terminal_source::Wake>) -> Result<Self, String> {
        let (requests, incoming) = mpsc::sync_channel(1);
        let (outgoing, results) = mpsc::sync_channel(RESULT_CAPACITY);
        let (cancel, cancelled) = mpsc::sync_channel(1);
        let finished = cancel.clone();
        std::thread::Builder::new().name("jev-native-owner".into()).spawn(move || {
            own_service(launch, incoming, outgoing, cancelled, finished, wake);
        }).map_err(|_| "Jev service owner could not start".to_owned())?;
        Ok(Self { requests, results, cancel })
    }

    pub fn submit(&self, operation: Operation) -> bool { self.requests.try_send(operation).is_ok() }
    pub fn poll(&self) -> Option<Event> { self.results.try_recv().ok() }
}

fn judge(runtime: &Path) -> std::io::Result<Child> {
    crate::login::auth_command(runtime, "service", None)
        .args(["jev", "--stdio"]).env_remove("TYPESAFE_API_KEY_FILE")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn()
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.cancel.try_send(());
    }
}

struct NativeChild(Child);
impl Drop for NativeChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Finished(mpsc::SyncSender<()>);
impl Drop for Finished {
    fn drop(&mut self) { let _ = self.0.try_send(()); }
}

fn publish(outgoing: &mpsc::SyncSender<Event>, operation: Operation,
    response: Result<Response, Error>, wake: &Option<crate::terminal_source::Wake>) -> bool {
    if outgoing.send(Event { operation, response }).is_err() { return false; }
    if let Some(wake) = wake { wake(); }
    true
}

fn own_service(launch: impl FnOnce() -> std::io::Result<Child>,
    incoming: mpsc::Receiver<Operation>, outgoing: mpsc::SyncSender<Event>,
    cancelled: mpsc::Receiver<()>, finished: mpsc::SyncSender<()>,
    wake: Option<crate::terminal_source::Wake>) {
    if cancelled.try_recv().is_ok() { return; }
    let mut child = match launch() {
        Ok(child) => NativeChild(child),
        Err(_) => { publish(&outgoing, Operation::Probe, Err(Error::Transport), &wake); return; }
    };
    if cancelled.try_recv().is_ok() { return; }
    let (Some(mut input), Some(output)) = (child.0.stdin.take(), child.0.stdout.take()) else {
        publish(&outgoing, Operation::Probe, Err(Error::Unsupported), &wake);
        return;
    };
    let (lines, replies) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new().name("jev-native-replies".into()).spawn(move || {
        let mut reader = BufReader::new(output);
        loop {
            let mut bytes = Vec::new();
            let response = match reader.read_until(b'\n', &mut bytes) {
                Ok(n) if n > 0 =>
                    serde_json::from_slice::<Response>(&bytes).map_err(|_| Error::Unsupported),
                Ok(0) => Err(Error::Transport),
                _ => Err(Error::Unsupported),
            };
            let failed = response.is_err();
            if lines.send(response).is_err() || failed { break; }
        }
    });
    if reader.is_err() {
        publish(&outgoing, Operation::Probe, Err(Error::Unsupported), &wake);
        return;
    }
    let events = outgoing.clone();
    let notify = wake.clone();
    let worker = std::thread::Builder::new().name("jev-native-client".into()).spawn(move || {
        let _finished = Finished(finished);
        let mut serial = 0u64;
        let mut first = true;
        loop {
            let operation = if first { first = false; Operation::Probe } else {
                match incoming.recv() {
                    Ok(operation) => operation,
                    Err(_) => break,
                }
            };
            serial = serial.wrapping_add(1);
            let request = Request { version: VERSION, id: serial, operation: operation.clone() };
            let written = serde_json::to_vec(&request).ok()
                .is_some_and(|mut bytes| { bytes.push(b'\n'); input.write_all(&bytes).and_then(|()| input.flush()).is_ok() });
            let response = if written {
                replies.recv_timeout(Duration::from_secs(60)).unwrap_or(Err(Error::Transport))
            } else { Err(Error::Unsupported) };
            let failed = response.is_err();
            if !publish(&events, operation, response, &notify) || failed { break; }
        }
    });
    if worker.is_err() {
        publish(&outgoing, Operation::Probe, Err(Error::Unsupported), &wake);
        return;
    }
    let _ = cancelled.recv();
}

