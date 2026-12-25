use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceAction {
    Refresh,
    Start,
    RestartHost,
    Stop { confirmed_directory: PathBuf },
    InspectOperation { operation_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceSnapshot {
    pub directory: Option<PathBuf>,
    pub workspace: String,
    pub namespace: String,
    pub compatibility: String,
    pub installed: String,
    pub announcement: String,
    pub process_identity: String,
    pub readiness: String,
    pub observed_at: String,
    pub operation_id: Option<String>,
    pub operation_state: String,
    pub details: Vec<String>,
}

impl Default for ServiceSnapshot {
    fn default() -> Self {
        Self { directory: None, workspace: "not selected".into(), namespace: "not resolved".into(),
            compatibility: "NOT ESTABLISHED".into(), installed: "not inspected".into(), announcement: "UNKNOWN".into(),
            process_identity: "UNVERIFIED".into(), readiness: "UNKNOWN".into(), observed_at: "not observed".into(),
            operation_id: None, operation_state: "none".into(), details: vec![] }
    }
}

impl ServiceSnapshot {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("Workspace: {}", self.workspace),
            format!("Service: {}", self.directory.as_ref().map_or_else(|| "not selected".into(), |p| p.display().to_string())),
            format!("Namespace: {}", self.namespace),
            format!("Compatibility: {}", self.compatibility),
            format!("Installed: {}", self.installed),
            format!("Announcement: {}", self.announcement),
            format!("Process identity: {}", self.process_identity),
            format!("Readiness: {}", self.readiness),
            format!("Observed: {}", self.observed_at),
            "Restart host: Headless only; paired PTY is preserved".into(),
            "Stop service: both dedicated jobs; terminal sessions may be interrupted".into(),
        ];
        if let Some(id) = &self.operation_id { lines.push(format!("Operation: {id} / {}", self.operation_state)); }
        lines.extend(self.details.iter().cloned());
        lines
    }
}

pub struct CliSource {
    source: Box<dyn super::source::SidebarSource>,
    snapshot: ServiceSnapshot,
}

impl CliSource {
    pub fn new(source: Box<dyn super::source::SidebarSource>) -> Self {
        Self { source, snapshot: Default::default() }
    }

    fn run(&mut self, action: &ServiceAction) -> Result<ServiceSnapshot, String> {
        let directory = std::env::var_os("OX_WORKSPACE_SERVICE_DIRECTORY").map(PathBuf::from)
            .ok_or("select OX_WORKSPACE_SERVICE_DIRECTORY before inspecting services")?;
        if !directory.is_absolute() || directory.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir)) {
            return Err("service directory must be an absolute clean path".into());
        }
        self.snapshot.directory = Some(directory.clone());
        let executable = std::env::var_os("OX_MONOWORKSPACE_BIN").unwrap_or_else(|| "monoworkspace".into());
        let version = cli_output(&executable, &["--version".into()])?;
        self.snapshot.installed = version.trim().to_owned();
        let query = |verb: &str, operation: Option<&str>| -> Result<serde_json::Value, String> {
            let mut args = vec!["workspace-service".into(), verb.into(), "--directory".into(), directory.as_os_str().to_owned()];
            if let Some(id) = operation { args.extend(["--operation-id".into(), id.into()]); }
            serde_json::from_str(&cli_output(&executable, &args)?).map_err(|e| format!("invalid service JSON: {e}"))
        };
        match action {
            ServiceAction::Refresh => self.accept_status(query("status", None)?)?,
            ServiceAction::InspectOperation { operation_id } => {
                self.accept_receipt(query("operation", Some(operation_id))?)?;
            }
            action => {
                self.accept_status(query("status", None)?)?;
                let verb = match action {
                    ServiceAction::Start => "start",
                    ServiceAction::RestartHost => "restart-host",
                    ServiceAction::Stop { .. } => "stop",
                    _ => unreachable!(),
                };
                let id = super::source::fresh_id();
                self.snapshot.operation_id = Some(id.clone());
                self.snapshot.operation_state = "UNCERTAIN — inspect original operation".into();
                match query(verb, Some(&id)) {
                    Ok(value) => { if let Err(error) = self.accept_receipt(value) { self.snapshot.details = vec![error]; } }
                    Err(error) => self.snapshot.details = vec![error],
                }
            }
        }
        Ok(self.snapshot.clone())
    }

    fn accept_status(&mut self, value: serde_json::Value) -> Result<(), String> {
        let ready = value["ready"].as_bool().ok_or("service readiness missing")?;
        let profile = &value["profile"];
        self.snapshot.workspace = json_text(&profile["spec"], "workspaceDataDir")?.into();
        self.snapshot.namespace = format!("app={} / PTY={}", json_text(&profile["spec"], "appId")?, json_text(profile, "ptySocketDir")?);
        self.snapshot.process_identity = if ready && value["live"].is_object() { "VERIFIED by owner" } else { "UNVERIFIED" }.into();
        self.snapshot.readiness = if ready { "READY" } else { "NOT READY" }.into();
        self.snapshot.announcement = "not used as readiness evidence".into();
        self.snapshot.observed_at = format!("Unix {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs());
        self.snapshot.details = vec![format!("PTY process={}; Headless process={}", value["pty"]["pid"], value["host"]["pid"])];
        if let Some(reason) = value["reason"].as_str() { self.snapshot.details.push(reason.into()); }
        Ok(())
    }

    fn accept_receipt(&mut self, value: serde_json::Value) -> Result<(), String> {
        let state = json_text(&value, "state")?;
        self.snapshot.operation_state = format!("{}{}", state.to_uppercase(), if value["error"].is_null() { "" } else { " WITH ERROR" });
        self.snapshot.details = vec![format!("Result: {}", value["error"]), format!("Steps: {}", value["steps"])];
        Ok(())
    }
}

fn json_text<'a>(value: &'a serde_json::Value, key: &str) -> Result<&'a str, String> {
    value[key].as_str().filter(|s| !s.chars().any(char::is_control))
        .ok_or_else(|| format!("service field missing or invalid: {key}"))
}

fn cli_output(executable: &std::ffi::OsStr, args: &[std::ffi::OsString]) -> Result<String, String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    const MAX: u64 = 256 * 1024;
    let mut child = Command::new(executable).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("MonoWorkspace unavailable: {e}"))?;
    let (send, receive) = std::sync::mpsc::sync_channel(2);
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    for (is_stdout, reader) in [(true, Box::new(stdout) as Box<dyn Read + Send>), (false, Box::new(stderr) as Box<dyn Read + Send>)] {
        let send = send.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = reader.take(MAX + 1).read_to_end(&mut bytes).map_err(|e| e.to_string()).and_then(|_| {
                if bytes.len() as u64 > MAX { Err("service CLI output limit exceeded".into()) }
                else { String::from_utf8(bytes).map_err(|e| e.to_string()) }
            });
            let _ = send.send((is_stdout, result));
        });
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(10)),
            _ => { let _ = child.kill(); let _ = child.wait(); return Err("service CLI timed out; query the original operation ID".into()); }
        }
    }
    let mut stdout = String::new(); let mut stderr = String::new();
    for _ in 0..2 {
        let (is_stdout, result) = receive.recv_timeout(std::time::Duration::from_millis(100)).map_err(|_| "service CLI output incomplete")?;
        if is_stdout { stdout = result?; } else { stderr = result?; }
    }
    if stdout.trim().is_empty() { Ok(stderr) } else { Ok(stdout) }
}

impl super::source::SidebarSource for CliSource {
    fn management_query(&mut self, query: &crate::management::Query) -> Result<crate::management::Snapshot,String> { self.source.management_query(query) }
    fn management_action(&mut self, action: &crate::management::Action) -> Result<crate::management::Receipt,String> { self.source.management_action(action) }
    fn changed(&mut self) -> bool { self.source.changed() }
    fn read(&mut self) -> Result<super::model::Tree, String> { self.source.read() }
    fn apply(&mut self, edit: &super::model::Edit) -> Result<(), String> { self.source.apply(edit) }
    fn history(&mut self, group: &str) -> Result<Vec<String>, String> { self.source.history(group) }
    fn history_page(&mut self, group: &str, before: Option<u64>) -> Result<super::source::HistoryPage, String> { self.source.history_page(group, before) }
    fn group_at(&mut self, group: &str, revision: u64) -> Result<super::source::GroupChange, String> { self.source.group_at(group, revision) }
    fn read_only(&self) -> bool { self.source.read_only() }
    fn initial_view(&mut self) -> Option<super::model::WindowView> { self.source.initial_view() }
    fn viewed(&mut self, view: Option<super::model::WindowView>) { self.source.viewed(view); }
    fn living(&mut self, roots: &[crate::live::LiveRoot]) { self.source.living(roots); }
    fn set_wake(&mut self, wake: crate::terminal_source::Wake) { self.source.set_wake(wake); }
    fn sets_right_clicks(&self) -> bool { self.source.sets_right_clicks() }
    fn service(&mut self, action: &ServiceAction) -> Result<ServiceSnapshot, String> {
        match self.run(action) {
            Ok(snapshot) => Ok(snapshot),
            Err(error) => {
                self.snapshot.readiness = "UNKNOWN".into();
                self.snapshot.details = vec![error];
                Ok(self.snapshot.clone())
            }
        }
    }
}

