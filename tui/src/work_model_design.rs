use crate::frontend_control::{
    FrontendAction, FrontendCompletion, FrontendControl, FrontendRequest, FrontendState,
};
use crate::terminal_source::Wake;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
        Arc,
    },
};

struct EmptySource;
impl crate::sidebar::SidebarSource for EmptySource {
    fn read_only(&self) -> bool {
        true
    }
    fn changed(&mut self) -> bool {
        false
    }
    fn read(&mut self) -> Result<crate::sidebar::Tree, String> {
        Ok(Default::default())
    }
    fn apply(&mut self, _: &crate::sidebar::Edit) -> Result<(), String> {
        Err("Inert fixture has no native organization writer".into())
    }
    fn history(&mut self, _: &str) -> Result<Vec<String>, String> {
        Ok(vec![])
    }
}
struct Control {
    revision: Option<u64>,
    opened: bool,
    frame: u64,
    sent_frame: u64,
    script: VecDeque<Value>,
    sender: Option<SyncSender<Value>>,
    dropped: Arc<AtomicU64>,
}
impl FrontendControl for Control {
    fn set_wake(&mut self, _: Wake) {}
    fn poll(&mut self) -> Option<FrontendRequest> {
        let revision = self.revision?;
        let action = if !self.opened {
            self.opened = true;
            FrontendAction::OpenWorkModelDesign
        } else if self.frame > self.sent_frame {
            let intent = self.script.pop_front()?;
            self.sent_frame = self.frame;
            FrontendAction::WorkModelDesignIntent { intent }
        } else {
            return None;
        };
        Some(FrontendRequest {
            command_id: format!("design-{}-{}", self.opened, self.frame),
            expected_revision: revision,
            action,
        })
    }
    fn observed(&mut self, state: FrontendState) {
        self.revision = Some(state.revision);
    }
    fn complete(&mut self, completion: FrontendCompletion) {
        self.publish(json!({"kind":"control_result","command":completion.command_id,"outcome":format!("{:?}",completion.outcome)}));
    }
    fn work_model_observed(&mut self, value: Value) {
        self.frame += 1;
        self.publish(json!({"kind":"frame","sequence":self.frame,"value":value}));
    }
}
impl Control {
    fn publish(&self, value: Value) {
        if self
            .sender
            .as_ref()
            .is_some_and(|s| s.try_send(value).is_err())
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}
fn read(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Fixture input exceeds 4 MiB".into());
    }
    Ok(bytes)
}
pub fn run(args: &[String]) -> Result<i32, String> {
    let mut directory = None;
    let mut report = None;
    let mut script = None;
    let mut replay = None;
    let mut mode = "sticky".to_string();
    let (mut cols, mut rows) = (120u16, 36u16);
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--help" {
            println!("ox-work-model-design --state-dir NEW_DIR [--mode sticky|scroll|inline] [--report NEW_JSONL] [--script INTENTS.json]\nox-work-model-design --replay INTENTS.json [--cols N --rows N]\nOpt-in OX shell with synthetic sources; no runtime, provider, PTY target or app store.");
            return Ok(0);
        }
        let value = args.get(i + 1).ok_or("A fixture option needs its value")?;
        match args[i].as_str() {
            "--state-dir" => directory = Some(PathBuf::from(value)),
            "--report" => report = Some(PathBuf::from(value)),
            "--script" => script = Some(PathBuf::from(value)),
            "--replay" => replay = Some(PathBuf::from(value)),
            "--mode" => mode = value.clone(),
            "--cols" => cols = value.parse().map_err(|_| "Invalid columns")?,
            "--rows" => rows = value.parse().map_err(|_| "Invalid rows")?,
            other => return Err(format!("Unknown fixture option {other}")),
        };
        i += 2;
    }
    if let Some(path) = replay {
        let intents: Vec<crate::term::work_model_design::Intent> =
            serde_json::from_slice(&read(&path)?).map_err(|e| e.to_string())?;
        let report = crate::term::work_model_design::replay(intents, cols, rows)?;
        println!(
            "{}",
            serde_json::to_string(&report).map_err(|e| e.to_string())?
        );
        return Ok(0);
    }
    let directory = directory
        .ok_or("Pass an explicit isolated --state-dir; no default app directory is used")?;
    std::fs::create_dir(&directory)
        .map_err(|e| format!("Use a new fixture state directory: {e}"))?;
    let directory = directory.canonicalize().map_err(|e| e.to_string())?;
    std::env::set_var("OX_CODING_AGENT_DIR", &directory);
    for key in [
        "OX_HOME",
        "OX_AUTH_DIR",
        "OX_CODING_AGENT_SESSION_DIR",
        "OX_RUNTIME_SOCKETS",
    ] {
        std::env::set_var(key, directory.join("inert-sources"));
    }
    std::env::set_var("OX_RUNTIME_BIN", directory.join("no-native-runtime"));
    let script: VecDeque<Value> = script
        .as_deref()
        .map(|p| {
            read(p).and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()))
        })
        .transpose()?
        .unwrap_or_default();
    let dropped = Arc::new(AtomicU64::new(0));
    let (mut sender, mut worker) = (None, None);
    if let Some(path) = report {
        use std::io::Write;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::sync_channel::<Value>(64);
        let lost = dropped.clone();
        sender = Some(tx);
        worker = Some(std::thread::spawn(move || -> Result<(), String> {
            let mut file = file;
            for value in rx {
                serde_json::to_writer(&mut file, &value).map_err(|e| e.to_string())?;
                file.write_all(b"\n").map_err(|e| e.to_string())?;
                file.flush().map_err(|e| e.to_string())?;
            }
            serde_json::to_writer(&mut file,&json!({"kind":"evidence_end","discarded_observations":lost.load(Ordering::Relaxed)})).map_err(|e|e.to_string())?;
            file.write_all(b"\n").map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            Ok(())
        }));
    }
    let control = Control {
        revision: None,
        opened: false,
        frame: 0,
        sent_frame: 0,
        script,
        sender,
        dropped,
    };
    let result = crate::term::run_work_model_design(
        &mode,
        Box::new(EmptySource),
        Box::new(crate::terminal_source::NoTerminals),
        Box::new(control),
    );
    if let Some(worker) = worker {
        worker
            .join()
            .map_err(|_| "Fixture observation worker failed")??;
    }
    result
}
