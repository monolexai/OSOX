use ox_protocol::ui::{CanonicalFrontier, History, HostProfile, Intent, Signal};
use ox_protocol::serialize_json_line;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;
use std::time::Instant;

#[derive(Clone)]
pub(crate) struct Cleanup(
    Arc<Mutex<Vec<(Child, Instant, bool)>>>,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
);
impl Default for Cleanup {
    fn default() -> Self {
        Self(
            Default::default(),
            Default::default(),
            Arc::new(AtomicBool::new(true)),
        )
    }
}
impl Cleanup {
    fn retain(&self, child: Child) {
        if !self.2.load(Ordering::Acquire) {
            eprintln!(
                "owned child {}: late cleanup unresolved; no process signal sent",
                child.id()
            );
        }
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((child, Instant::now(), false));
    }
    pub(crate) fn close(&self) {
        self.2.store(false, Ordering::Release);
    }
    pub(crate) fn poll(&self) -> Vec<String> {
        let mut notices = Vec::new();
        self.0.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|(child, started, reported)| {
            match child.try_wait() {
                Ok(Some(_)) => { notices.push(format!("Owned child {} reaped", child.id())); false },
                _ => {
                    if !*reported && started.elapsed() >= Duration::from_secs(2) {
                        *reported = true;
                        notices.push(format!("Owned child {} has not exited after EOF; retained for inspection, not killed", child.id()));
                    }
                    true
                }
            }
        });
        notices
    }
    pub(crate) fn unresolved(&self) -> Vec<u32> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(child, _, _)| child.id())
            .collect()
    }
}

struct Reservation(Arc<AtomicUsize>);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct AttemptChild {
    child: Option<Child>,
    cleanup: Cleanup,
}
impl AttemptChild {
    fn take(mut self) -> Child {
        self.child.take().expect("attempt child")
    }
}
impl std::ops::Deref for AttemptChild {
    type Target = Child;
    fn deref(&self) -> &Child {
        self.child.as_ref().expect("attempt child")
    }
}
impl std::ops::DerefMut for AttemptChild {
    fn deref_mut(&mut self) -> &mut Child {
        self.child.as_mut().expect("attempt child")
    }
}
impl Drop for AttemptChild {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            self.cleanup.retain(child);
        }
    }
}

#[derive(Clone)]
pub(crate) struct Preparation {
    cancelled: Arc<AtomicBool>,
    deadline: Option<Instant>,
    cleanup: Cleanup,
    _reservation: Arc<Reservation>,
}

impl Preparation {
    pub(crate) fn new(timeout: Duration) -> Self {
        Self::with_cleanup(Some(timeout), Cleanup::default())
    }
    pub(crate) fn with_cleanup(timeout: Option<Duration>, cleanup: Cleanup) -> Self {
        cleanup.1.fetch_add(1, Ordering::AcqRel);
        let reservation = Arc::new(Reservation(cleanup.1.clone()));
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            deadline: timeout.map(|timeout| Instant::now() + timeout),
            cleanup,
            _reservation: reservation,
        }
    }
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err("selection cancelled".into());
        }
        if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err("rpc hello timeout".into());
        }
        Ok(())
    }
}

#[cfg(unix)]
fn initial_line<R: Read + std::os::fd::AsFd>(
    reader: &mut R,
    preparation: &Preparation,
) -> Result<String, String> {
    let tick = rustix::event::Timespec::try_from(Duration::from_millis(50)).expect("poll tick");
    let mut bytes = Vec::new();
    loop {
        preparation.check()?;
        let mut watched = [rustix::event::PollFd::new(
            &*reader,
            rustix::event::PollFlags::IN,
        )];
        match rustix::event::poll(&mut watched, Some(&tick)) {
            Ok(0) => continue,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(format!("rpc hello poll: {error}")),
        }
        let mut byte = [0];
        match reader.read(&mut byte) {
            Ok(0) => return Err("rpc closed before hello".into()),
            Ok(_) if byte[0] == b'\n' => {
                return String::from_utf8(bytes).map_err(|e| format!("rpc hello: {e}"))
            }
            Ok(_) => bytes.push(byte[0]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("rpc hello: {error}")),
        }
    }
}
#[cfg(not(unix))]
fn initial_tcp_line(
    stream: &mut std::net::TcpStream,
    preparation: &Preparation,
) -> Result<String, String> {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let mut bytes = Vec::new();
    loop {
        preparation.check()?;
        let mut byte = [0u8; 1];
        match stream.read(&mut byte) {
            Ok(0) => return Err("rpc closed before hello".into()),
            Ok(_) if byte[0] == b'\n' => {
                let _ = stream.set_read_timeout(None);
                return String::from_utf8(bytes).map_err(|e| format!("rpc hello: {e}"));
            }
            Ok(_) => bytes.push(byte[0]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => return Err(format!("rpc hello: {error}")),
        }
    }
}

#[cfg(not(unix))]
fn initial_stdout_line(
    stdout: std::process::ChildStdout,
    preparation: &Preparation,
) -> Result<(String, BufReader<std::process::ChildStdout>), String> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let outcome = match reader.read_line(&mut line) {
            Ok(0) => Err("rpc closed before hello".into()),
            Ok(_) => Ok((line, reader)),
            Err(error) => Err(format!("rpc hello: {error}")),
        };
        let _ = tx.send(outcome);
    });
    loop {
        preparation.check()?;
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("rpc closed before hello".into()),
        }
    }
}

#[path = "rpc_canonical.rs"]
pub(crate) mod canonical;

const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const OTHER_WINDOW: Duration = Duration::from_secs(1);
pub(crate) const ATTACHED: &str = "TUI attached";

#[derive(Debug)]
pub(crate) struct SendFailure {
    pub request_id: Option<String>,
    pub message: String,
}
impl SendFailure {
    fn before_write(message: String) -> Self {
        Self { request_id: None, message }
    }
}

pub struct RuntimeClient {
    auth_owner_epoch: String,
    preparation: Option<Preparation>,
    deferred: Mutex<std::collections::VecDeque<Value>>,
    snapshot_frontier: Option<SnapshotProjection>,
    child: Option<Child>,
    stdin: Option<Box<dyn Write + Send>>,
    events: Option<Receiver<Result<Value, String>>>,
    stderr: Option<Receiver<String>>,
    next_id: u64,
    wait_on_drop: bool,
    #[cfg(unix)]
    socket: Option<std::os::unix::net::UnixStream>,
    #[cfg(not(unix))]
    tcp: Option<std::net::TcpStream>,
    socket_path: Option<PathBuf>,
    profile: HostProfile,
    unattached: bool,
    observing: bool,
    owned_fresh_stdio: bool,
    remote: bool,
}

struct SnapshotProjection {
    frontier: CanonicalFrontier,
    messages: std::collections::BTreeSet<String>,
    completed_tools: std::collections::BTreeSet<String>,
}

pub(crate) const UNATTACHED: &str = "no session open · ⏎ on a sidebar row opens it · New starts one";

fn new_auth_owner_epoch() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl RuntimeClient {
    pub(crate) fn unattached(cwd: String) -> Self {
        Self {
            auth_owner_epoch: new_auth_owner_epoch(),
            deferred: Mutex::new(Default::default()),
            snapshot_frontier: None,
            preparation: None,
            child: None,
            stdin: None,
            events: None,
            stderr: None,
            next_id: 1,
            wait_on_drop: false,
            #[cfg(unix)]
            socket: None,
            #[cfg(not(unix))]
            tcp: None,
            socket_path: None,
            profile: HostProfile {
                agent_operations: None,
                protocol: ox_protocol::ui::UI_PROTOCOL,
                host: ox_protocol::ui::HostIdentity {
                    name: String::new(),
                    generation: String::new(),
                    version: String::new(),
                },
                session: ox_protocol::ui::SessionInfo {
                    id: String::new(),
                    cwd,
                    attached: false,
                },
                history: History::Paged,
                stream: false,
                capabilities: std::collections::BTreeSet::new(),
                commands: Vec::new(),
                header: Vec::new(),
            },
            unattached: true,
            observing: false,
            owned_fresh_stdio: false,
            remote: false,
        }
    }

    pub(crate) fn is_unattached(&self) -> bool {
        self.unattached
    }

    pub(crate) fn is_observing(&self) -> bool {
        self.observing
    }

    pub(crate) fn auth_owner_epoch(&self) -> &str {
        &self.auth_owner_epoch
    }

    pub(crate) fn begin_auth_context(&mut self) -> Result<String, String> {
        self.start_auth_context(Some(format!("setup_auth_{}", uuid::Uuid::new_v4())))
    }

    fn start_auth_context(&mut self, id: Option<String>) -> Result<String, String> {
        self.check_preparation()?;
        if self.unattached {
            return Err(UNATTACHED.into());
        }
        let id = id.unwrap_or_else(|| {
            let id = format!("req_{}", self.next_id);
            self.next_id += 1;
            id
        });
        let request = json!({"type":"auth_context","id":id,"sessionId":self.profile.session.id});
        let line = serialize_json_line(&request).map_err(|error| error.to_string())?;
        let writer = self.stdin.as_mut().ok_or("rpc stdin closed")?;
        writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|error| error.to_string())?;
        Ok(id)
    }

    pub(crate) fn auth_context(&mut self) -> Option<Value> {
        let id = self.start_auth_context(None).ok()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.as_ref()?.recv_timeout(left) {
                Ok(Ok(event)) if event["type"] == "response" && event["id"] == id => {
                    return (event["success"] == true).then(|| event["data"].clone());
                }
                Ok(Ok(event)) => {
                    self.deferred.lock().unwrap_or_else(|error| error.into_inner()).push_back(event);
                }
                _ => return None,
            }
        }
    }

    pub(crate) fn request_bootstrap(&mut self, intent: Intent) -> Result<Value, String> {
        let id = self.send(intent)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            self.check_preparation()?;
            if Instant::now() >= deadline {
                return Err("bootstrap response timeout".into());
            }
            match self
                .events
                .as_ref()
                .ok_or("rpc stdout closed")?
                .recv_timeout(Duration::from_millis(50))
            {
                Ok(Ok(event))
                    if event.get("id").and_then(Value::as_str) == Some(&id)
                        && event.get("type").and_then(Value::as_str) == Some("response") =>
                {
                    return Ok(event)
                }
                Ok(Ok(event)) => {
                    let mut deferred = self.deferred.lock().unwrap_or_else(|e| e.into_inner());
                    deferred.push_back(event);
                }
                Ok(Err(error)) => return Err(error),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err("rpc stdout closed".into()),
            }
        }
    }

    pub(crate) fn install_snapshot_frontier(
        &mut self,
        frontier: CanonicalFrontier,
        messages: std::collections::BTreeSet<String>,
        completed_tools: std::collections::BTreeSet<String>,
    ) {
        self.snapshot_frontier = Some(SnapshotProjection { frontier, messages, completed_tools });
    }

    fn covered_by_snapshot(&self, event: &Value) -> bool {
        let Some(snapshot) = &self.snapshot_frontier else { return false };
        let frontier = &snapshot.frontier;
        let Some(cursor) = event.get("canonical")
            .and_then(|cursor| serde_json::from_value::<CanonicalFrontier>(cursor.clone()).ok()) else { return false };
        if cursor.session_id != frontier.session_id || cursor.sequence > frontier.sequence {
            return false;
        }
        match event["type"].as_str().unwrap_or_default() {
            "message_start" | "message_update" | "message_end" => event["canonical"]["messageId"]
                .as_str().is_some_and(|id| snapshot.messages.contains(id)),
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end" => event["toolCallId"]
                .as_str().is_some_and(|id| snapshot.completed_tools.contains(id)),
            "agent_start" | "turn_start" | "agent_end" | "agent_settled"
            | "compaction_start" | "compaction_end" | "auto_retry_start" | "auto_retry_end"
            | "summarization_retry_scheduled" | "summarization_retry_attempt_start"
            | "summarization_retry_finished" | "branch_summary_start" | "branch_summary_end" => true,
            "response" => event["command"] == "prompt",
            _ => false,
        }
    }
    pub(crate) fn from_remote(
        transport: crate::terminal_source::RemoteOxTransport,
    ) -> Result<Self, String> {
        let profile = accept_hello(&transport.hello)?;
        if profile.session.attached {
            return Err(ATTACHED.into());
        }
        Ok(Self {
            auth_owner_epoch: new_auth_owner_epoch(),
            deferred: Mutex::new(Default::default()),
            snapshot_frontier: None,
            preparation: None,
            child: None,
            stdin: Some(transport.writer),
            events: Some(transport.events),
            stderr: None,
            next_id: 1,
            wait_on_drop: false,
            #[cfg(unix)]
            socket: None,
            #[cfg(not(unix))]
            tcp: None,
            socket_path: None,
            profile,
            unattached: false,
            observing: false,
            owned_fresh_stdio: false,
            remote: true,
        })
    }

    pub fn spawn(bin: &Path, extra: &[String]) -> Result<Self, String> {
        Self::spawn_in(bin, extra, None)
    }

    pub fn spawn_in(bin: &Path, extra: &[String], cwd: Option<&Path>) -> Result<Self, String> {
        let mut args = vec!["rpc".to_string()];
        args.extend(extra.iter().cloned());
        let mut command = Command::new(bin);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0000_0200);
        let mut child = command
            .spawn()
            .map_err(|error| format!("spawn {} rpc: {error}", bin.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "rpc stdin missing".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "rpc stdout missing".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "rpc stderr missing".to_string())?;
        let (tx, rx) = mpsc::sync_channel(128);
        let (err_tx, err_rx) = mpsc::sync_channel(128);
        thread::spawn(move || read_stderr(stderr, &err_tx));
        let profile = open_stream(BufReader::new(stdout), tx, canonical::Display::default())
            .map_err(|error| not_started(error, &err_rx))?;
        Ok(Self {
            auth_owner_epoch: new_auth_owner_epoch(),
            deferred: Mutex::new(Default::default()),
            snapshot_frontier: None,
            preparation: None,
            child: Some(child),
            stdin: Some(Box::new(stdin)),
            events: Some(rx),
            stderr: Some(err_rx),
            next_id: 1,
            wait_on_drop: true,
            #[cfg(unix)]
            socket: None,
            #[cfg(not(unix))]
            tcp: None,
            socket_path: None,
            profile,
            unattached: false,
            observing: false,
            owned_fresh_stdio: false,
            remote: false,
        })
    }

    pub fn spawn_root(bin: &Path, extra: &[String]) -> Result<Self, String> {
        Self::spawn_root_in(bin, extra, None)
    }

    pub fn spawn_root_in(bin: &Path, extra: &[String], cwd: Option<&Path>) -> Result<Self, String> {
        let cleanup = Cleanup::default();
        let mut client = match Self::spawn_root_prepared_in(
            bin,
            extra,
            cwd,
            Preparation::with_cleanup(Some(HELLO_TIMEOUT), cleanup.clone()),
        ) {
            Ok(client) => client,
            Err(error) => {
                cleanup.poll();
                cleanup.close();
                for pid in cleanup.unresolved() {
                    eprintln!("owned child {pid}: initial hello cleanup unresolved; no process signal sent");
                }
                return Err(error);
            }
        };
        client.finish_preparation();
        Ok(client)
    }

    pub(crate) fn spawn_fresh_root_prepared(
        bin: &Path,
        launch: &crate::fresh_startup::Launch,
        preparation: Preparation,
    ) -> Result<Self, String> {
        preparation.check()?;
        let mut client = Self::spawn_root_prepared(bin, &launch.runtime_args(), preparation)
            .map_err(|error| format!("Fresh startup {} unresolved: {error}; retain and query the same operation; no automatic retry", launch.operation_id()))?;
        if !client.is_persistent() && client.child.is_some() && client.stdin.is_some() {
            client.owned_fresh_stdio = true;
        }
        Ok(client)
    }

    pub(crate) fn spawn_root_prepared(
        bin: &Path,
        extra: &[String],
        preparation: Preparation,
    ) -> Result<Self, String> {
        Self::spawn_root_prepared_in(bin, extra, None, preparation)
    }

    pub(crate) fn spawn_root_prepared_in(
        bin: &Path,
        extra: &[String],
        cwd: Option<&Path>,
        preparation: Preparation,
    ) -> Result<Self, String> {
        preparation.check()?;
        let mut args = vec!["rpc".to_string()];
        args.extend(extra.iter().cloned());
        let found;
        let bin = if bin.as_os_str().is_empty() {
            found = crate::resolve_runtime_bin()?;
            found.as_path()
        } else {
            bin
        };
        let mut command = Command::new(bin);
        command
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("OX_ROOT_DETACH", "1");
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0000_0200 | 0x0800_0000);
        }
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        let child = command
            .spawn()
            .map_err(|error| format!("spawn {} rpc: {error}", bin.display()))?;
        let mut child = AttemptChild {
            child: Some(child),
            cleanup: preparation.cleanup.clone(),
        };
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "rpc stdin missing".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "rpc stdout missing".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "rpc stderr missing".to_string())?;
        let (err_tx, err_rx) = mpsc::sync_channel(128);
        thread::spawn(move || read_stderr(stderr, &err_tx));
        #[cfg(unix)]
        let (line, reader) = {
            let mut stdout = stdout;
            let line = match initial_line(&mut stdout, &preparation) {
                Ok(line) => line,
                Err(error) => {
                    drop(stdin);
                    return Err(not_started(error, &err_rx));
                }
            };
            (line, BufReader::new(stdout))
        };
        #[cfg(not(unix))]
        let (line, reader) = match initial_stdout_line(stdout, &preparation) {
            Ok(pair) => pair,
            Err(error) => {
                drop(stdin);
                return Err(not_started(error, &err_rx));
            }
        };
        let listening: Value = serde_json::from_str(line.trim()).map_err(|error| {
            err_rx
                .recv_timeout(Duration::from_millis(200))
                .ok()
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| format!("rpc listening json: {error}"))
        })?;
        let socket = match Signal::from_value(listening) {
            Signal::Listening { socket, .. } => socket,
            Signal::Hello(hello) => {
                accept_hello(&hello)?;
                let mut client = Self::over_stdio(child.take(), stdin, reader, &hello, err_rx)?;
                client.preparation = Some(preparation);
                return Ok(client);
            }
            _ => return Err("rpc did not announce a socket".into()),
        };
        let connected = Self::connect_prepared(Path::new(&socket), preparation);
        if connected.as_ref().map_or_else(|error| error == ATTACHED, |_| true) {
            reap_independent(child.take());
        }
        let mut client = connected?;
        client.stderr = Some(err_rx);
        Ok(client)
    }

    fn over_stdio(
        child: Child,
        stdin: std::process::ChildStdin,
        reader: BufReader<std::process::ChildStdout>,
        hello: &Value,
        stderr: Receiver<String>,
    ) -> Result<Self, String> {
        let profile = accept_hello(hello)?;
        let (tx, rx) = mpsc::sync_channel(128);
        let display = match &profile.history {
            History::JournalFile { path } => canonical::Display::catch_up(Path::new(path))?,
            History::Paged | History::Pushed | History::Unknown => canonical::Display::default(),
        };
        thread::spawn(move || read_jsonl_then_close(reader, tx, display));
        Ok(Self {
            auth_owner_epoch: new_auth_owner_epoch(),
            deferred: Mutex::new(Default::default()),
            snapshot_frontier: None,
            preparation: None,
            child: Some(child),
            stdin: Some(Box::new(stdin)),
            events: Some(rx),
            stderr: Some(stderr),
            next_id: 1,
            wait_on_drop: true,
            #[cfg(unix)]
            socket: None,
            #[cfg(not(unix))]
            tcp: None,
            socket_path: None,
            profile,
            unattached: false,
            observing: false,
            owned_fresh_stdio: false,
            remote: false,
        })
    }

    pub fn connect(socket: &Path) -> Result<Self, String> {
        let mut client = Self::connect_prepared(socket, Preparation::new(HELLO_TIMEOUT))?;
        client.finish_preparation();
        Ok(client)
    }

    pub(crate) fn connect_session_view(socket: &Path) -> Result<Self, String> {
        let mut client = Self::connect_session_prepared(socket, Preparation::new(HELLO_TIMEOUT))?;
        client.finish_preparation();
        Ok(client)
    }

    pub(crate) fn connect_session_prepared(socket: &Path, preparation: Preparation) -> Result<Self, String> {
        match Self::connect_prepared_once(socket, preparation.clone(), false) {
            Err(error) if error == ATTACHED => Self::observe_prepared(socket, preparation),
            result => result,
        }
    }

    pub(crate) fn observe_prepared(socket: &Path, preparation: Preparation) -> Result<Self, String> {
        Self::connect_prepared_once(socket, preparation, true)
    }

    pub(crate) fn connect_prepared(
        socket: &Path,
        preparation: Preparation,
    ) -> Result<Self, String> {
        let began = Instant::now();
        loop {
            match Self::connect_prepared_once(socket, preparation.clone(), false) {
                Err(error) if error == ATTACHED => {
                    if preparation.check().is_err() || began.elapsed() >= OTHER_WINDOW {
                        return Err(error);
                    }
                    thread::sleep(Duration::from_millis(250));
                }
                result => return result,
            }
        }
    }

    #[cfg(not(unix))]
    fn connect_prepared_once(
        socket: &Path,
        preparation: Preparation,
        observing: bool,
    ) -> Result<Self, String> {
        preparation.check()?;
        let stream = crate::live::connect_tcp_descriptor(socket, Duration::from_secs(2))
            .map_err(|error| format!("rpc connect {}: {error}", socket.display()))?;
        let mut client = Self::over_tcp_prepared(stream, preparation, observing)?;
        client.socket_path = Some(socket.to_path_buf());
        Ok(client)
    }

    #[cfg(not(unix))]
    fn over_tcp_prepared(
        mut stream: std::net::TcpStream,
        preparation: Preparation,
        observing: bool,
    ) -> Result<Self, String> {
        let hello = initial_tcp_line(&mut stream, &preparation)?;
        let mut reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|error| format!("rpc clone: {error}"))?,
        );
        let value: Value = serde_json::from_str(hello.trim())
            .map_err(|error| format!("rpc hello json: {error}"))?;
        let profile = accept_hello(&value)?;
        if !observing && profile.session.attached {
            return Err(ATTACHED.into());
        }
        stream
            .set_write_timeout(Some(Duration::from_millis(250)))
            .map_err(|e| format!("rpc write timeout: {e}"))?;
        let journal = match &profile.history {
            History::JournalFile { path } => Some(std::path::PathBuf::from(path)),
            History::Paged | History::Pushed | History::Unknown => None,
        };
        let mut display = match journal.as_deref() {
            Some(path) => canonical::Display::catch_up_with(path, || preparation.check())?,
            None => canonical::Display::default(),
        };
        let mut writer = stream
            .try_clone()
            .map_err(|error| format!("rpc clone: {error}"))?;
        let line = joining(observing).raw_line()?;
        writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|error| format!("rpc attach: {error}"))?;
        if let Some(path) = journal.as_deref() {
            display.fold_journal_with(path, || preparation.check())?;
        }
        if !observing && refused_occupancy_tcp(&mut reader) {
            return Err(ATTACHED.into());
        }
        if !observing {
            let _ = tell_view(&mut writer, true);
        }
        let tcp = stream
            .try_clone()
            .map_err(|error| format!("rpc clone: {error}"))?;
        let (tx, rx) = mpsc::sync_channel(128);
        thread::spawn(move || read_jsonl_then_close(reader, tx, display));
        Ok(Self {
            auth_owner_epoch: new_auth_owner_epoch(),
            deferred: Mutex::new(Default::default()),
            snapshot_frontier: None,
            preparation: Some(preparation),
            child: None,
            stdin: Some(Box::new(writer)),
            events: Some(rx),
            stderr: None,
            next_id: 1,
            wait_on_drop: false,
            tcp: Some(tcp),
            socket_path: None,
            profile,
            unattached: false,
            observing,
            owned_fresh_stdio: false,
            remote: false,
        })
    }

    #[cfg(unix)]
    fn connect_prepared_once(
        socket: &Path,
        preparation: Preparation,
        observing: bool,
    ) -> Result<Self, String> {
        preparation.check()?;
        use rustix::net::{socket as new_socket, AddressFamily, SocketAddrUnix, SocketType};
        use std::os::unix::net::UnixStream;
        let fd =
            new_socket(AddressFamily::UNIX, SocketType::STREAM, None).map_err(|e| e.to_string())?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC).map_err(|e| e.to_string())?;
        let stream = UnixStream::from(fd);
        stream.set_nonblocking(true).map_err(|e| e.to_string())?;
        let place = crate::socket_address::SocketAddress::of(socket);
        let address = SocketAddrUnix::new(place.path()).map_err(|e| e.to_string())?;
        match rustix::net::connect(&stream, &address) {
            Ok(()) => {}
            Err(rustix::io::Errno::INPROGRESS) => {
                let tick = rustix::event::Timespec::try_from(Duration::from_millis(50))
                    .expect("connect tick");
                loop {
                    preparation.check()?;
                    let mut fds = [rustix::event::PollFd::new(
                        &stream,
                        rustix::event::PollFlags::OUT,
                    )];
                    match rustix::event::poll(&mut fds, Some(&tick)) {
                        Ok(0) | Err(rustix::io::Errno::INTR) => continue,
                        Ok(_) => {
                            rustix::net::sockopt::socket_error(&stream)
                                .map_err(|e| e.to_string())?
                                .map_err(|e| e.to_string())?;
                            break;
                        }
                        Err(error) => return Err(error.to_string()),
                    }
                }
            }
            Err(error) => return Err(format!("rpc connect {}: {error}", socket.display())),
        }
        stream
            .set_nonblocking(false)
            .map_err(|e| format!("rpc connect blocking mode: {e}"))?;
        let mut client = Self::over_socket_prepared(stream, preparation, observing)?;
        client.socket_path = Some(socket.to_path_buf());
        Ok(client)
    }

    #[must_use]
    pub(crate) fn socket_path(&self) -> Option<&Path> {
        self.socket_path.as_deref()
    }

    #[cfg(unix)]
    pub(crate) fn over_socket(stream: std::os::unix::net::UnixStream) -> Result<Self, String> {
        let mut client = Self::over_socket_prepared(stream, Preparation::new(HELLO_TIMEOUT), false)?;
        client.finish_preparation();
        Ok(client)
    }

    #[cfg(unix)]
    fn over_socket_prepared(
        mut stream: std::os::unix::net::UnixStream,
        preparation: Preparation,
        observing: bool,
    ) -> Result<Self, String> {
        let hello = initial_line(&mut stream, &preparation)?;
        let mut reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|error| format!("rpc clone: {error}"))?,
        );
        let value: Value = serde_json::from_str(hello.trim())
            .map_err(|error| format!("rpc hello json: {error}"))?;
        let profile = accept_hello(&value)?;
        if !observing && profile.session.attached {
            return Err(ATTACHED.into());
        }
        stream
            .set_write_timeout(Some(Duration::from_millis(250)))
            .map_err(|e| format!("rpc write timeout: {e}"))?;
        let journal = match &profile.history {
            History::JournalFile { path } => Some(std::path::PathBuf::from(path)),
            History::Paged | History::Pushed | History::Unknown => None,
        };
        let mut display = match journal.as_deref() {
            Some(path) => canonical::Display::catch_up_with(path, || preparation.check())?,
            None => canonical::Display::default(),
        };
        let mut writer = stream
            .try_clone()
            .map_err(|error| format!("rpc clone: {error}"))?;
        let line = joining(observing).raw_line()?;
        writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|error| format!("rpc attach: {error}"))?;
        if let Some(path) = journal.as_deref() {
            display.fold_journal_with(path, || preparation.check())?;
        }
        if !observing && refused_occupancy(&mut reader) {
            return Err(ATTACHED.into());
        }
        if !observing {
            let _ = tell_view(&mut writer, true);
        }
        let socket = stream
            .try_clone()
            .map_err(|error| format!("rpc clone: {error}"))?;
        let (tx, rx) = mpsc::sync_channel(128);
        thread::spawn(move || read_jsonl_then_close(reader, tx, display));
        Ok(Self {
            auth_owner_epoch: new_auth_owner_epoch(),
            deferred: Mutex::new(Default::default()),
            snapshot_frontier: None,
            preparation: Some(preparation),
            child: None,
            stdin: Some(Box::new(writer)),
            events: Some(rx),
            stderr: None,
            next_id: 1,
            wait_on_drop: false,
            socket: Some(socket),
            socket_path: None,
            profile,
            unattached: false,
            observing,
            owned_fresh_stdio: false,
            remote: false,
        })
    }

    pub fn detach(&mut self) {
        self.stdin.take();
        self.events.take();
        #[cfg(unix)]
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        #[cfg(not(unix))]
        if let Some(tcp) = self.tcp.take() {
            let _ = tcp.shutdown(std::net::Shutdown::Both);
        }
    }

    pub(crate) fn retire(&mut self, cleanup: &Cleanup) {
        self.detach();
        self.stderr.take();
        if let Some(child) = self.child.take() {
            if self.wait_on_drop {
                cleanup.retain(child);
            } else {
                reap_independent(child);
            }
        }
        self.wait_on_drop = false;
    }

    #[must_use]
    pub fn profile(&self) -> &HostProfile {
        &self.profile
    }

    pub(crate) fn is_persistent(&self) -> bool {
        #[cfg(unix)]
        { self.remote || self.socket.is_some() }
        #[cfg(not(unix))]
        { self.remote || self.tcp.is_some() }
    }

    pub(crate) fn owns_fresh_stdio(&self) -> bool {
        self.owned_fresh_stdio && !self.is_persistent() && self.child.is_some() && self.stdin.is_some()
    }
    pub(crate) fn supports_interactive_view(&self) -> bool {
        self.is_persistent() || self.owns_fresh_stdio()
    }

    pub fn prompt(&mut self, message: &str) -> Result<String, String> {
        self.send(Intent::Prompt {
            message: message.to_owned(),
            images: Vec::new(),
        })
    }

    pub fn follow_up(&mut self, message: &str) -> Result<String, String> {
        self.send(Intent::FollowUp {
            message: message.to_owned(),
        })
    }

    pub fn abort(&mut self) -> Result<String, String> {
        self.send(Intent::Abort)
    }

    pub fn abort_compaction(&mut self) -> Result<String, String> {
        self.send(Intent::AbortCompaction)
    }

    pub fn abort_retry(&mut self) -> Result<String, String> {
        self.send(Intent::AbortRetry)
    }

    pub fn abort_bash(&mut self) -> Result<String, String> {
        self.send(Intent::AbortBash)
    }

    pub fn try_stderr(&self) -> Option<String> {
        self.stderr.as_ref()?.try_recv().ok()
    }

    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, String> {
        if !self.wait_on_drop {
            return Ok(None);
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        child
            .try_wait()
            .map_err(|error| format!("rpc wait: {error}"))
    }

    pub(crate) fn check_preparation(&self) -> Result<(), String> {
        self.preparation.as_ref().map_or(Ok(()), Preparation::check)
    }

    pub(crate) fn finish_preparation(&mut self) {
        self.preparation = None;
    }

    pub(crate) fn prepare_ui(&mut self, cleanup: Cleanup) {
        self.preparation = Some(Preparation::with_cleanup(None, cleanup));
    }

    pub fn try_event(&self) -> Result<Option<Value>, String> {
        self.check_preparation()?;
        if self.unattached {
            return Ok(None);
        }
        for _ in 0..128 {
            let queued = self.deferred.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            let event = match queued {
                Some(event) => event,
                None => match self.events.as_ref().ok_or("rpc stdout closed")?.try_recv() {
                    Ok(result) => result?,
                    Err(mpsc::TryRecvError::Empty) => return Ok(None),
                    Err(mpsc::TryRecvError::Disconnected) => return Err(self.child_io_error("rpc stdout closed")),
                },
            };
            if !self.covered_by_snapshot(&event) {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Option<Value>, String> {
        if self.unattached {
            return Err(UNATTACHED.into());
        }
        let deadline = Instant::now() + timeout;
        loop {
            self.check_preparation()?;
            let queued = self.deferred.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            let event = match queued {
                Some(event) => event,
                None => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    let left = if self.preparation.is_some() {
                        left.min(Duration::from_millis(50))
                    } else { left };
                    match self.events.as_ref().ok_or("rpc stdout closed")?.recv_timeout(left) {
                        Ok(result) => result?,
                        Err(RecvTimeoutError::Timeout) => return Ok(None),
                        Err(RecvTimeoutError::Disconnected) => return Err(self.child_io_error("rpc stdout closed")),
                    }
                }
            };
            if !self.covered_by_snapshot(&event) {
                return Ok(Some(event));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }

    fn child_io_error(&self, context: &str) -> String {
        let detail = self
            .stderr
            .as_ref()
            .and_then(|stderr| stderr.recv_timeout(Duration::from_millis(200)).ok());
        match detail.filter(|text| !text.trim().is_empty()) {
            Some(text) => format!("{context}: {}", text.chars().take(4096).collect::<String>()),
            None => context.into(),
        }
    }

    pub fn send(&mut self, intent: Intent) -> Result<String, String> {
        self.send_tracked(intent).map_err(|failure| failure.message)
    }

    pub(crate) fn send_tracked(&mut self, intent: Intent) -> Result<String, SendFailure> {
        self.check_preparation().map_err(SendFailure::before_write)?;
        if self.unattached {
            return Err(SendFailure::before_write(UNATTACHED.into()));
        }
        if self.observing && session_input(&intent) {
            self.take_session_writer().map_err(SendFailure::before_write)?;
        }
        let id = format!("req_{}", self.next_id);
        self.next_id += 1;
        let mut command = intent.to_value();
        if matches!(intent, Intent::GetHistory { .. }) {
            command["lz4"] = json!(true);
        }
        command["id"] = json!(id);
        let line = serialize_json_line(&command)
            .map_err(|error| SendFailure::before_write(error.to_string()))?;
        let stdin = self.stdin.as_mut()
            .ok_or_else(|| SendFailure::before_write("rpc stdin closed".into()))?;
        let result = stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush());
        if let Err(error) = result {
            return Err(SendFailure {
                request_id: Some(id),
                message: self.child_io_error(&format!("rpc stdin: {error}")),
            });
        }
        Ok(id)
    }

    pub fn send_raw(&mut self, intent: &Intent) -> Result<(), String> {
        if self.unattached {
            return Err(UNATTACHED.into());
        }
        let line = intent.raw_line()?;
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "rpc stdin closed".to_string())?;
        let result = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush());
        if let Err(error) = result {
            return Err(self.child_io_error(&format!("rpc stdin: {error}")));
        }
        Ok(())
    }

    pub(crate) fn tell_view(&mut self, shown: bool) {
        if self.observing || self.unattached || self.remote {
            return;
        }
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = tell_view(stdin, shown);
        }
    }

    fn take_session_writer(&mut self) -> Result<(), String> {
        let path = self.socket_path.as_deref().ok_or("Missing session connection")?;
        let mut writer = Self::connect_prepared_once(path, Preparation::new(HELLO_TIMEOUT), false)?;
        writer.finish_preparation();
        writer.next_id = self.next_id;
        writer.snapshot_frontier = self.snapshot_frontier.take();
        writer.deferred = std::mem::take(&mut self.deferred);
        *self = writer;
        Ok(())
    }
}

fn joining(observing: bool) -> Intent {
    if observing {
        return Intent::Observe;
    }
    let environment: serde_json::Map<String, Value> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?.into())))
        .collect();
    Intent::Attach {
        search_path: std::env::var_os("PATH").map(|path| path.to_string_lossy().into_owned()),
        environment: Some(environment.into()),
    }
}

fn tell_view(writer: &mut (impl Write + ?Sized), shown: bool) -> Result<(), String> {
    let line = Intent::ControllerView { shown }.raw_line()?;
    writer.write_all(line.as_bytes()).and_then(|()| writer.flush()).map_err(|error| error.to_string())
}

fn session_input(intent: &Intent) -> bool {
    matches!(intent,
        Intent::Prompt { .. } | Intent::FollowUp { .. } | Intent::Steer { .. }
        | Intent::SubmitQueued { .. } | Intent::Abort | Intent::AbortBash
        | Intent::AbortCompaction | Intent::AbortRetry | Intent::Retry
        | Intent::ExecutionDecision { .. } | Intent::SetModel { .. }
        | Intent::SetThinkingLevel { .. } | Intent::SetModelAndThinking { .. }
        | Intent::SetModelThinkingLevel { .. } | Intent::CycleModel | Intent::CycleThinkingLevel
        | Intent::Bash { .. } | Intent::NewSession | Intent::SwitchSession { .. }
        | Intent::Compact { .. } | Intent::Fork { .. } | Intent::NavigateTree { .. }
        | Intent::CancelAdmission { .. } | Intent::ResumeAdmission { .. } | Intent::ClearQueue
    )
}

impl Drop for RuntimeClient {
    fn drop(&mut self) {
        if let Some(preparation) = self.preparation.take() {
            self.retire(&preparation.cleanup);
            return;
        }
        self.stdin.take();
        self.events.take();
        self.stderr.take();
        #[cfg(unix)]
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        #[cfg(not(unix))]
        if let Some(tcp) = self.tcp.take() {
            let _ = tcp.shutdown(std::net::Shutdown::Both);
        }
        if self.wait_on_drop {
            if let Some(child) = self.child.as_mut() {
                let _ = child.wait();
            }
        } else if let Some(child) = self.child.take() {
            reap_independent(child);
        }
    }
}

fn reap_independent(mut child: Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    thread::spawn(move || { let _ = child.wait(); });
}

#[cfg(unix)]
fn refused_occupancy(reader: &mut BufReader<std::os::unix::net::UnixStream>) -> bool {
    if reader.get_ref().set_nonblocking(true).is_err() {
        return false;
    }
    let refused = matches!(reader.fill_buf(), Ok(bytes) if first_line_is_busy(bytes));
    let _ = reader.get_ref().set_nonblocking(false);
    refused
}

#[cfg(not(unix))]
fn refused_occupancy_tcp(reader: &mut BufReader<std::net::TcpStream>) -> bool {
    if reader.get_ref().set_nonblocking(true).is_err() {
        return false;
    }
    let refused = matches!(reader.fill_buf(), Ok(bytes) if first_line_is_busy(bytes));
    let _ = reader.get_ref().set_nonblocking(false);
    refused
}

fn first_line_is_busy(bytes: &[u8]) -> bool {
    let Some(end) = bytes.iter().position(|byte| *byte == b'\n') else {
        return false;
    };
    serde_json::from_slice::<Value>(&bytes[..end])
        .is_ok_and(|value| matches!(Signal::from_value(value), Signal::Busy { .. }))
}

fn accept_hello(hello: &Value) -> Result<HostProfile, String> {
    HostProfile::parse(hello).map_err(|error| format!("rpc hello: {error}"))
}

fn open_stream(
    reader: impl BufRead + Send + 'static,
    tx: mpsc::SyncSender<Result<Value, String>>,
    display: canonical::Display,
) -> Result<HostProfile, String> {
    open_stream_within(reader, tx, display, HELLO_TIMEOUT)
}

fn open_stream_within(
    reader: impl BufRead + Send + 'static,
    tx: mpsc::SyncSender<Result<Value, String>>,
    mut display: canonical::Display,
    bound: Duration,
) -> Result<HostProfile, String> {
    let (profile_tx, profile_rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut reader = reader;
        let mut first = String::new();
        let profile = match reader.read_line(&mut first) {
            Ok(0) => Err("rpc hello: host closed the stream without a hello".to_owned()),
            Err(error) => Err(format!("rpc hello: {error}")),
            Ok(_) => serde_json::from_str::<Value>(first.trim())
                .map_err(|error| format!("rpc hello json: {error}"))
                .and_then(|value| {
                    accept_hello(&value)
                }),
        };
        let profile = profile.and_then(|profile| {
            if let History::JournalFile { path } = &profile.history {
                display = canonical::Display::catch_up(Path::new(path))?;
            }
            Ok(profile)
        });
        let refused = profile.is_err();
        let _ = profile_tx.send(profile);
        if refused {
            return;
        }
        read_jsonl_then_close(reader, tx, display);
    });
    profile_rx
        .recv_timeout(bound)
        .unwrap_or_else(|_| Err(format!("host sent no hello within {} s", bound.as_secs())))
}

static PAINTER: std::sync::OnceLock<crate::terminal_source::Wake> = std::sync::OnceLock::new();

pub(crate) fn set_wake(wake: crate::terminal_source::Wake) {
    let _ = PAINTER.set(wake);
}

fn wake_painter() {
    if let Some(wake) = PAINTER.get() {
        wake();
    }
}

pub(crate) fn read_jsonl(
    stdout: impl BufRead,
    tx: &mpsc::SyncSender<Result<Value, String>>,
    canonical: canonical::Display,
) {
    read_records(stdout, tx, canonical);
}

fn read_jsonl_then_close(
    stdout: impl BufRead,
    tx: mpsc::SyncSender<Result<Value, String>>,
    canonical: canonical::Display,
) {
    read_records(stdout, &tx, canonical);
    drop(tx);
    wake_painter();
}

fn read_records(
    mut stdout: impl BufRead,
    tx: &mpsc::SyncSender<Result<Value, String>>,
    mut canonical: canonical::Display,
) {
    let mut line = Vec::new();
    loop {
        line.clear();
        if let Err(error) = stdout.read_until(b'\n', &mut line) {
            let _ = tx.send(Err(format!("rpc stdout: {error}")));
            return;
        }
        let Some(record) = line.strip_suffix(b"\n") else {
            return;
        };
        let record = record.strip_suffix(b"\r").unwrap_or(record);
        if record.is_empty() {
            continue;
        }
        let Some(value) = std::str::from_utf8(record).ok()
            .and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
            continue;
        };
        let events = canonical.accept(value);
        match events {
            Ok(events) => {
                for event in events {
                    if tx.send(Ok(event)).is_err() {
                        return;
                    }
                    wake_painter();
                }
            }
            Err(error) => {
                let _ = tx.send(Err(error));
                return;
            }
        }
    }
}

fn not_started(error: String, words: &Receiver<String>) -> String {
    match words.recv_timeout(Duration::from_millis(200)) {
        Ok(words) if words.starts_with("ox: ") => words[4..].to_owned(),
        Ok(words) if !words.trim().is_empty() => format!("{error}: {words}"),
        _ => error,
    }
}

fn read_stderr(stderr: impl Read, tx: &mpsc::SyncSender<String>) {
    let mut reader = BufReader::new(stderr);
    loop {
        let mut bytes = Vec::new();
        match (&mut reader).take(64 * 1024).read_until(b'\n', &mut bytes) {
            Ok(0) => return,
            Ok(_) => {
                let text = String::from_utf8_lossy(&bytes)
                    .trim_end_matches(['\r', '\n'])
                    .to_owned();
                if text.is_empty() {
                    continue;
                }
                if tx.send(text).is_err() {
                    return;
                }
            }
            Err(_) => return,
        }
    }
}

