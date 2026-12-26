use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Write as _},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
};

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) on: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Write {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) text: String,
    pub(crate) cursor: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct View {
    pub(crate) draft: String,
    pub(crate) rev: u64,
    pub(crate) note: Option<String>,
    pub(crate) marks: Vec<Mark>,
    pub(crate) write: Option<Write>,
}

enum Line {
    Edit(String, String),
    Other(String, String),
}

#[derive(Default)]
struct Shared {
    views: Vec<View>,
    reason: Option<String>,
}

#[derive(Default)]
struct Process {
    ended: bool,
    stderr: Option<String>,
    child: Option<Child>,
}

pub(crate) struct Host {
    command: Vec<String>,
    wake: Option<Wake>,
    shared: Arc<Mutex<Shared>>,
    process: Option<Arc<Mutex<Process>>>,
    out: Option<mpsc::Sender<Line>>,
}

impl Host {
    pub(crate) fn new(command: Vec<String>) -> Self {
        Self { command, wake: None, shared: Arc::default(), process: None, out: None }
    }

    pub(crate) fn enabled(&self) -> bool {
        !self.command.is_empty()
    }

    pub(crate) fn set_wake(&mut self, wake: Wake) {
        self.wake = Some(wake);
    }

    pub(crate) fn edit(&mut self, draft: &str, rev: u64, text: &str, cursor: usize, own: bool, host: &str, cwd: Option<&str>) {
        self.send(Line::Edit(draft.into(), json!({"type":"edit","draft":draft,"rev":rev,"text":text,"cursor":cursor,"own":own,"host":host,"cwd":cwd}).to_string()));
    }

    pub(crate) fn act(&mut self, draft: &str, rev: u64, text: &str, cursor: usize) {
        self.send(Line::Other(draft.into(), json!({"type":"act","draft":draft,"rev":rev,"key":"_","text":text,"cursor":cursor}).to_string()));
    }

    pub(crate) fn views(&mut self) -> Vec<View> {
        self.shared.lock().map(|mut shared| std::mem::take(&mut shared.views)).unwrap_or_default()
    }

    pub(crate) fn reason(&self) -> Option<String> {
        self.shared.lock().ok().and_then(|shared| shared.reason.clone())
    }

    fn send(&mut self, line: Line) {
        if self.command.is_empty() {
            return;
        }
        if self.process.as_ref().is_some_and(|process| process.lock().is_ok_and(|process| process.ended)) {
            self.out = None;
        }
        let line = match &self.out {
            Some(out) => match out.send(line) {
                Ok(()) => return,
                Err(mpsc::SendError(line)) => line,
            },
            None => line,
        };
        self.out = self.start();
        if let Some(out) = &self.out {
            let _ = out.send(line);
        }
    }

    fn start(&mut self) -> Option<mpsc::Sender<Line>> {
        let (program, args) = self.command.split_first()?;
        let mut child = match spawn(program, args, Stdio::piped) {
            Ok(child) => child,
            Err(error) => {
                if let Ok(mut shared) = self.shared.lock() {
                    shared.reason = Some(format!("composer notes: {program}: {error}"));
                }
                return None;
            }
        };
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };
        let process = Arc::new(Mutex::new(Process { child: Some(child), ..Process::default() }));
        if let Some(old) = self.process.replace(process.clone()) {
            stop(&old);
        }
        let errors = process.clone();
        let reading_errors = thread::Builder::new().name("ox-notes-stderr".into()).spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    if let Ok(mut process) = errors.lock() {
                        process.stderr = Some(line);
                    }
                }
            }
        }).ok();
        let (shared, wake) = (self.shared.clone(), self.wake.clone());
        let _ = thread::Builder::new().name("ox-notes-read".into()).spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let Some(view) = parse(&line) else { continue };
                if let Ok(mut shared) = shared.lock() {
                    shared.views.push(view);
                    shared.reason = None;
                }
                if let Some(wake) = &wake { wake(); }
            }
            if let Ok(mut process) = process.lock() {
                process.ended = true;
            }
            stop(&process);
            if let Some(reading) = reading_errors {
                let _ = reading.join();
            }
            let reason = process.lock().ok().and_then(|process| process.stderr.clone());
            if let Ok(mut shared) = shared.lock() {
                shared.reason = Some(reason.unwrap_or_else(|| "composer notes plugin ended".into()));
            }
            if let Some(wake) = &wake { wake(); }
        });
        let (sender, receiver) = mpsc::channel::<Line>();
        let _ = thread::Builder::new().name("ox-notes-write".into()).spawn(move || {
            let mut stdin = stdin;
            while let Ok(first) = receiver.recv() {
                let mut batch = vec![first];
                batch.extend(receiver.try_iter());
                let mut later = HashSet::new();
                let mut kept = Vec::new();
                for line in batch.into_iter().rev() {
                    match line {
                        Line::Edit(draft, text) => if later.insert(draft) { kept.push(text) },
                        Line::Other(draft, text) => { later.remove(&draft); kept.push(text) }
                    }
                }
                for text in kept.into_iter().rev() {
                    if stdin.write_all(text.as_bytes()).and_then(|()| stdin.write_all(b"\n")).is_err() {
                        return;
                    }
                }
                if stdin.flush().is_err() {
                    return;
                }
            }
        });
        let _ = sender.send(Line::Other(String::new(), json!({"type":"start","host":crate::hotkeys::logo()}).to_string()));
        Some(sender)
    }
}

pub(crate) fn spawn(program: &str, args: &[String], stderr: fn() -> Stdio) -> std::io::Result<Child> {
    let spawn = |program: &std::ffi::OsStr| Command::new(program).args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(stderr()).spawn();
    spawn(std::ffi::OsStr::new(program)).or_else(|error| {
        let installed = (error.kind() == std::io::ErrorKind::NotFound && !program.contains(['/', '\\']))
            .then(|| std::env::var_os("OPENCLIS_HOME").map(std::path::PathBuf::from)
                .or_else(|| ox_protocol::paths::home_directory().map(|home| home.join(".openclis"))))
            .flatten()
            .map(|root| root.join("bin").join(format!("{program}{}", std::env::consts::EXE_SUFFIX)));
        match installed {
            Some(path) => spawn(path.as_os_str()).map_err(|_| error),
            None => Err(error),
        }
    })
}

fn stop(process: &Arc<Mutex<Process>>) {
    let child = process.lock().ok().and_then(|mut process| process.child.take());
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.out = None;
        if let Some(process) = self.process.take() {
            stop(&process);
        }
    }
}

fn parse(line: &str) -> Option<View> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value["type"] != "view" {
        return None;
    }
    let at = |value: &Value| value.as_u64().and_then(|at| usize::try_from(at).ok());
    let marks = value["marks"].as_array().map(|marks| marks.iter().filter_map(|mark| {
        let (start, end) = (at(&mark["start"])?, at(&mark["end"])?);
        (start <= end).then_some(Mark { start, end, on: mark["kind"] == "on" })
    }).collect()).unwrap_or_default();
    let write = value.get("write").and_then(|write| {
        let (start, end) = (at(&write["start"])?, at(&write["end"])?);
        (start <= end).then(|| Some(Write { start, end, text: write["text"].as_str()?.to_owned(), cursor: at(&write["cursor"]) })).flatten()
    });
    Some(View {
        draft: value["draft"].as_str()?.to_owned(),
        rev: value["rev"].as_u64()?,
        note: value["note"].as_str().map(|note| note.lines().next().unwrap_or_default().to_owned()),
        marks,
        write,
    })
}
