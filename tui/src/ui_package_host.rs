use lib_ui_package::{
    self as wire, CanonicalSnapshot, HostHello, HostMessage, PluginMessage, Shutdown, UiPackage,
};
use crate::{
    terminal_source::Wake,
    ui_extensions::{UiExtensionHost, UiExtensionUpdate},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);
const UPDATE_INTERVAL: Duration = Duration::from_secs(5);
const COMMAND_BYTES: usize = 512 * 1024;
const SUPPORTED_CAPABILITIES: &[wire::Capability] = &[
    wire::Capability::CanonicalNavigation,
    wire::Capability::Surface,
    wire::Capability::PassivePreview,
];

#[derive(Default)]
struct Input {
    enabled: bool,
    closed: bool,
    snapshots: BTreeMap<String, CanonicalSnapshot>,
    wake: Option<Wake>,
    last_status: Option<String>,
}

#[derive(Default)]
struct Updates {
    queue: VecDeque<UiExtensionUpdate>,
    mounted: BTreeSet<String>,
    invalidations: VecDeque<UiExtensionUpdate>,
}
type Output = Arc<Mutex<Updates>>;

pub struct Places {
    pub executable: PathBuf,
    pub home: PathBuf,
    pub journal: PathBuf,
}
type Find = Arc<dyn Fn() -> Result<Places, String> + Send + Sync>;

pub struct Host {
    input: Arc<Mutex<Input>>,
    updates: Output,
    started: bool,
    done: Option<Receiver<()>>,
    places: Find,
}
impl Host {
    pub fn new(places: impl Fn() -> Result<Places, String> + Send + Sync + 'static) -> Self {
        Self {
            input: Arc::new(Mutex::new(Input::default())),
            updates: Arc::new(Mutex::new(Updates::default())),
            started: false,
            done: None,
            places: Arc::new(places),
        }
    }
    fn shutdown_worker(&mut self) -> Result<(), String> {
        if let Ok(mut input) = self.input.lock() {
            input.closed = true;
            input.enabled = false;
            input.snapshots.clear();
        }
        if let Some(done) = self.done.take() {
            done.recv_timeout(Duration::from_secs(45)).map_err(|_| {
                "UI process shutdown unconfirmed; original custody journals retained"
            })?;
        }
        Ok(())
    }
}
impl UiExtensionHost for Host {
    fn enabled(&self) -> bool {
        self.input
            .lock()
            .map(|input| input.enabled)
            .unwrap_or(false)
    }
    fn set_wake(&mut self, wake: Wake) {
        if let Ok(mut input) = self.input.lock() {
            input.wake = Some(wake);
        }
    }
    fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if enabled && !self.started {
            let input = self.input.clone();
            let output = self.updates.clone();
            let places = self.places.clone();
            let (finished, done) = mpsc::sync_channel(1);
            thread::Builder::new()
                .name("vi02-ui-packages".into())
                .spawn(move || {
                    supervise(input, output, places);
                    let _ = finished.send(());
                })
                .map_err(|e| e.to_string())?;
            self.done = Some(done);
            self.started = true;
        }
        let mut input = self.input.lock().map_err(|_| "UI input unavailable")?;
        input.enabled = enabled;
        input.last_status = None;
        if !enabled {
            input.snapshots.clear();
        }
        Ok(())
    }
    fn publish_snapshot(&mut self, snapshot: CanonicalSnapshot) -> Result<(), String> {
        let mut input = self.input.lock().map_err(|_| "UI input unavailable")?;
        input.snapshots.insert(snapshot.instance_epoch.clone(), snapshot);
        Ok(())
    }
    fn poll(&mut self) -> Option<UiExtensionUpdate> {
        let mut updates = self.updates.lock().ok()?;
        let update = updates
            .invalidations
            .pop_front()
            .or_else(|| updates.queue.pop_front())?;
        match &update {
            UiExtensionUpdate::Mount { instance_epoch, .. } => {
                updates.mounted.insert(instance_epoch.clone());
            }
            UiExtensionUpdate::Disconnected { instance_epoch, .. } => {
                updates.mounted.remove(instance_epoch);
            }
            _ => {}
        }
        Some(update)
    }
    fn shutdown(&mut self) -> Result<(), String> {
        self.shutdown_worker()
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.shutdown_worker();
    }
}

fn publish(input: &Arc<Mutex<Input>>, output: &Output, update: UiExtensionUpdate) -> bool {
    let Ok(mut updates) = output.lock() else {
        return false;
    };
    match &update {
        UiExtensionUpdate::Disconnected { instance_epoch, .. } => {
            updates.queue.retain(|old| match old {
                UiExtensionUpdate::Mount {
                    instance_epoch: epoch,
                    ..
                } => epoch != instance_epoch,
                UiExtensionUpdate::Model { model, .. } => model.instance_epoch != *instance_epoch,
                _ => true,
            });
            if updates.mounted.contains(instance_epoch) {
                updates.invalidations.push_back(update);
            }
        }
        UiExtensionUpdate::Mount { instance_epoch, contribution_id, .. } => {
            updates.queue.retain(|old| match old {
                UiExtensionUpdate::Mount { instance_epoch: epoch, contribution_id: id, .. } => {
                    epoch != instance_epoch || id != contribution_id
                }
                UiExtensionUpdate::Model { model, .. } => {
                    model.instance_epoch != *instance_epoch || model.contribution_id != *contribution_id
                }
                _ => true,
            });
            updates.queue.push_back(update);
        }
        UiExtensionUpdate::Model { model: next, .. } => {
            updates.queue.retain(|old| match old {
                UiExtensionUpdate::Model { model, .. } => {
                    model.instance_epoch != next.instance_epoch || model.contribution_id != next.contribution_id
                }
                _ => true,
            });
            updates.queue.push_back(update);
        }
        UiExtensionUpdate::Status { .. } => {
            updates
                .queue
                .retain(|old| !matches!(old, UiExtensionUpdate::Status { .. }));
            updates.queue.push_back(update);
        }
        UiExtensionUpdate::Catalog { .. } => {
            updates
                .queue
                .retain(|old| !matches!(old, UiExtensionUpdate::Catalog { .. }));
            updates.queue.push_back(update);
        }
    }
    drop(updates);
    let wake = input.lock().ok().and_then(|input| input.wake.clone());
    if let Some(wake) = wake {
        wake();
    }
    true
}
fn status(input: &Arc<Mutex<Input>>, output: &Output, reason: String) {
    let reason: String = reason
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect();
    if let Ok(mut input) = input.lock() {
        if input.last_status.as_ref() == Some(&reason) { return; }
        input.last_status = Some(reason.clone());
    }
    let _ = publish(input, output, UiExtensionUpdate::Status { reason });
}

fn supervise(input: Arc<Mutex<Input>>, output: Output, places: Find) {
    let mut manager = None;
    let mut active: BTreeMap<String, Instance> = BTreeMap::new();
    let mut next_inspect = Instant::now();
    let mut previously_enabled = false;
    let mut failed_activations: BTreeMap<String, Value> = BTreeMap::new();
    let mut listed = None;
    loop {
        let (enabled, closed, snapshots) = match input.lock() {
            Ok(mut input) => (input.enabled, input.closed, std::mem::take(&mut input.snapshots)),
            Err(_) => (false, true, BTreeMap::new()),
        };
        if !enabled || closed {
            if let Some(manager) = manager.as_ref() {
                let draining = std::mem::take(&mut active);
                for (_, instance) in draining {
                    retire(instance, manager, &input, &output, "UI panels disabled");
                }
            }
            if closed {
                return;
            }
            previously_enabled = false;
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        if !previously_enabled {
            next_inspect = Instant::now();
            previously_enabled = true;
            failed_activations.clear();
        }
        if manager.is_none() {
            match Manager::native(&places) {
                Ok(ready) => {
                    for reason in ready.reconcile() {
                        status(&input, &output, reason);
                    }
                    manager = Some(ready);
                }
                Err(reason) => {
                    status(&input, &output, reason);
                    if let Ok(mut input) = input.lock() {
                        input.enabled = false;
                    }
                    continue;
                }
            }
        }
        let manager = manager.as_ref().expect("manager initialized above");
        if Instant::now() >= next_inspect {
            next_inspect = Instant::now() + UPDATE_INTERVAL;
            match manager.catalog() {
                Ok(selected_list) => {
                    if listed != Some(selected_list.len()) {
                        listed = Some(selected_list.len());
                        let _ = publish(&input, &output, UiExtensionUpdate::Catalog { packages: selected_list.len() });
                    }
                    let present: BTreeSet<String> = selected_list
                        .iter()
                        .map(|s| s.descriptor.package.clone())
                        .collect();
                    let removed: Vec<String> = active
                        .keys()
                        .filter(|pkg| !present.contains(*pkg))
                        .cloned()
                        .collect();
                    for pkg in removed {
                        if let Some(old) = active.remove(&pkg) {
                            retire(old, manager, &input, &output, "UI package removed");
                        }
                    }
                    failed_activations.retain(|pkg, _| present.contains(pkg));
                    for selected in selected_list {
                        let pkg = selected.descriptor.package.clone();
                        let unchanged = active
                            .get(&pkg)
                            .is_some_and(|old| old.selected.activation == selected.activation);
                        if unchanged || failed_activations.get(&pkg) == Some(&selected.activation) {
                            continue;
                        }
                        let activation = selected.activation.clone();
                        match Instance::launch(manager, selected) {
                            Ok(replacement) => {
                                if !input
                                    .lock()
                                    .map(|input| input.enabled && !input.closed)
                                    .unwrap_or(false)
                                {
                                    retire(
                                        replacement,
                                        manager,
                                        &input,
                                        &output,
                                        "UI panels disabled during admission",
                                    );
                                    continue;
                                }
                                if let Some(old) = active.remove(&pkg) {
                                    retire(
                                        old,
                                        manager,
                                        &input,
                                        &output,
                                        "UI package replaced",
                                    );
                                }
                                let mut mounted_ok = true;
                                for contribution in &replacement.selected.descriptor.contributions {
                                    if !publish(
                                        &input,
                                        &output,
                                        UiExtensionUpdate::Mount {
                                            package: pkg.clone(),
                                            instance_epoch: replacement.hello.instance_epoch.clone(),
                                            contribution_id: contribution.id.clone(),
                                            label: contribution.label.clone(),
                                            capabilities: replacement.negotiated_capabilities.clone(),
                                        },
                                    ) {
                                        mounted_ok = false;
                                        break;
                                    }
                                }
                                if mounted_ok {
                                    active.insert(pkg, replacement);
                                } else {
                                    retire(
                                        replacement,
                                        manager,
                                        &input,
                                        &output,
                                        "UI update queue overflow",
                                    );
                                }
                            }
                            Err(reason) => {
                                let lock_busy = reason.contains("another OpenCLIs mutation owns")
                                    || reason.contains("mutation_lock_unavailable");
                                if !lock_busy {
                                    failed_activations.insert(pkg.clone(), activation);
                                }
                                status(
                                    &input,
                                    &output,
                                    format!("UI package {pkg} unavailable: {reason}"),
                                );
                            }
                        }
                    }
                }
                Err(reason) => {
                    status(
                        &input,
                        &output,
                        format!("UI package catalog unavailable: {reason}"),
                    );
                }
            }
        }
        let mut failed_pkgs: Vec<(String, String)> = Vec::new();
        for (pkg, instance) in &mut active {
            let mut failed = None;
            if let Some(snapshot) = snapshots.get(&instance.hello.instance_epoch) {
                if let Err(reason) = instance.snapshot(snapshot.clone()) {
                    failed = Some(reason);
                }
            }
            if failed.is_none() {
                match instance.poll() {
                    Ok(Some(model)) => {
                        if !publish(
                            &input,
                            &output,
                            UiExtensionUpdate::Model {
                                package: pkg.clone(),
                                model,
                            },
                        ) {
                            failed = Some("UI update queue overflow".into());
                        }
                    }
                    Ok(None) => {}
                    Err(reason) => failed = Some(reason),
                }
            }
            if let Some(reason) = failed {
                failed_pkgs.push((pkg.clone(), reason));
            }
        }
        for (pkg, reason) in failed_pkgs {
            if let Some(instance) = active.remove(&pkg) {
                failed_activations.insert(pkg, instance.selected.activation.clone());
                retire(instance, manager, &input, &output, &reason);
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogResponse {
    #[serde(default)]
    packages: Vec<Selected>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Selected {
    activation: Value,
    descriptor: UiPackage,
}

struct Manager {
    executable: PathBuf,
    home: PathBuf,
    journal: PathBuf,
}
impl Manager {
    fn native(places: &Find) -> Result<Self, String> {
        let Places { executable, home, journal } = places()?;
        fs::create_dir_all(&journal).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&journal, fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self {
            executable,
            home,
            journal,
        })
    }
    fn ask(&self, args: &[&str], request: Option<&Value>) -> Result<Value, String> {
        let mut last = String::new();
        for attempt in 0..16 {
            match self.ask_once(args, request) {
                Ok(value) => return Ok(value),
                Err((reason, true)) if attempt + 1 < 16 => {
                    last = reason;
                    thread::sleep(Duration::from_millis(75));
                }
                Err((reason, _)) => return Err(reason),
            }
        }
        Err(last)
    }
    fn ask_once(&self, args: &[&str], request: Option<&Value>) -> Result<Value, (String, bool)> {
        let mut command = Command::new(&self.executable);
        command
            .arg("ui")
            .args(args)
            .env("OPENCLIS_HOME", &self.home)
            .stdin(if request.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| (e.to_string(), false))?;
        let output = child.stdout.take().ok_or_else(|| ("OpenCLIs stdout unavailable".into(), false))?;
        let errors = child.stderr.take().ok_or_else(|| ("OpenCLIs stderr unavailable".into(), false))?;
        let output = collect(output, COMMAND_BYTES);
        let errors = collect(errors, 8192);
        if let Some(request) = request {
            let bytes = serde_json::to_vec(request).map_err(|e| (e.to_string(), false))?;
            let mut stdin = child.stdin.take().ok_or_else(|| ("OpenCLIs stdin unavailable".into(), false))?;
            thread::spawn(move || {
                let _ = stdin.write_all(&bytes);
            });
        }
        let deadline = Instant::now() + COMMAND_TIMEOUT;
        let result = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = cleanup_child(&mut child);
                    return Err(("OpenCLIs UI command timed out or lost its child".into(), false));
                }
            }
        };
        let bytes = output
            .recv_timeout(Duration::from_millis(250))
            .map_err(|_| ("OpenCLIs output unavailable".into(), false))?
            .map_err(|e| (e, false))?;
        if !result.success() {
            let detail = errors
                .recv_timeout(Duration::from_millis(250))
                .ok()
                .and_then(Result::ok)
                .map(|raw| String::from_utf8_lossy(&raw).trim().to_owned())
                .unwrap_or_default();
            let lock_busy = detail.contains("another OpenCLIs mutation owns")
                || detail.contains("mutation_lock_unavailable");
            let cmd = args.first().unwrap_or(&"unknown");
            let message = if detail.is_empty() {
                format!("OpenCLIs UI command {cmd} failed ({result})")
            } else {
                format!("OpenCLIs UI command {cmd} failed ({result}): {detail}")
            };
            return Err((message, lock_busy));
        }
        serde_json::from_slice(&bytes).map_err(|_| ("OpenCLIs UI response invalid".into(), false))
    }
    fn catalog(&self) -> Result<Vec<Selected>, String> {
        let mut response: CatalogResponse =
            serde_json::from_value(self.ask(&["list", "--json"], None)?)
                .map_err(|e| e.to_string())?;
        response.packages.retain(|pkg| {
            pkg.descriptor
                .capabilities
                .contains(&wire::Capability::Surface)
        });
        response.packages.sort_by_key(|pkg| {
            let nav_first = !pkg
                .descriptor
                .capabilities
                .contains(&wire::Capability::CanonicalNavigation);
            (nav_first, pkg.descriptor.package.clone())
        });
        Ok(response.packages)
    }
    fn observe_reservation(&self, id: &str) -> Result<Value, String> {
        self.ask(&["reservation", id, "--json"], None)
    }
    fn observe_retention(&self, id: &str) -> Result<wire::supply::RetentionObservation, String> {
        serde_json::from_value(self.ask(&["retention", id, "--json"], None)?)
            .map_err(|e| e.to_string())
    }
    fn cancel(&self, id: &str, digest: &str) -> Result<(), String> {
        let _ = self.ask(
            &["cancel-reservation", "--request-stdin", "--json"],
            Some(&json!({"reservationId":id,"expectedSha256":digest})),
        );
        let original = self.observe_reservation(id)?;
        if original["reservation"]["state"] != "cancelled" {
            return Err("Original UI reservation cancellation unconfirmed".into());
        }
        Ok(())
    }
    fn release(&self, id: &str) -> Result<(), String> {
        let _ = self.ask(&["release", id, "--json"], None);
        let value = self.observe_retention(id)?;
        if !value.retention.released {
            return Err("UI retention release unconfirmed; journal retained".into());
        }
        Ok(())
    }
    fn reconcile(&self) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let Ok(entries) = fs::read_dir(&self.journal) else {
            return vec!["Original UI process journals are unreadable; retained".into()];
        };
        let mut notices = Vec::new();
        for entry in entries {
            if Instant::now() >= deadline {
                notices.push(format!("Additional original UI process journals retained; inspect {}", self.journal.display()));
                break;
            }
            let journal = entry
                .map_err(|e| e.to_string())
                .and_then(|entry| Journal::read(&entry.path()));
            let journal = match journal {
                Ok(journal) => journal,
                Err(_) => {
                    notices.push("Malformed original UI process journal retained".into());
                    continue;
                }
            };
            let id = &journal.reservation_id;
            let result = (|| -> Result<(), String> {
                let original = self.observe_reservation(id)?;
                match original["reservation"]["state"].as_str() {
                    Some("cancelled") => {
                        journal.remove(self);
                        Ok(())
                    }
                    Some("reserved") => Err(
                        "original reserved consumer cannot be adopted or cancelled by a new host"
                            .into(),
                    ),
                    Some("committed") => {
                        let retained = self.observe_retention(id)?;
                        if retained.retention.released {
                            journal.remove(self);
                            return Ok(());
                        }
                        if retained.consumer_state != wire::supply::ProcessState::Departed
                            || retained.runner_state != wire::supply::ProcessState::Departed
                        {
                            return Err(
                                "original consumer or runner live, unbound, or uncertain".into()
                            );
                        }
                        self.ask(
                            &["recover", id, "--expected", &retained.sha256, "--json"],
                            None,
                        )?;
                        if !self.observe_retention(id)?.retention.released {
                            return Err("native recovery unconfirmed".into());
                        }
                        journal.remove(self);
                        Ok(())
                    }
                    _ => Err("unknown original reservation state".into()),
                }
            })();
            if let Err(reason) = result {
                notices.push(format!(
                    "Original UI custody {id} retained: {reason}; no old child respawned"
                ));
            }
        }
        notices
    }
}

fn collect(reader: impl Read + Send + 'static, limit: usize) -> Receiver<Result<Vec<u8>, String>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = reader
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                if bytes.len() > limit {
                    Err("UI command output exceeded limit".into())
                } else {
                    Ok(bytes)
                }
            });
        let _ = tx.send(result);
    });
    rx
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Journal {
    schema: String,
    reservation_id: String,
    activation: Value,
    reserved_sha256: Option<String>,
    retention_id: Option<String>,
    spawn_attempted: bool,
    runner_pid: Option<u32>,
}
impl Journal {
    fn read(path: &Path) -> Result<Self, String> {
        let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if metadata.len() > 32 * 1024 {
            return Err("UI journal is not a bounded regular file".into());
        }
        serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }
    fn path(&self, manager: &Manager) -> PathBuf {
        manager
            .journal
            .join(format!("{}.json", self.reservation_id))
    }
    fn save(&self, manager: &Manager) -> Result<(), String> {
        let path = self.path(manager);
        let staging = path.with_extension("next");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&staging).map_err(|e| e.to_string())?;
        file.write_all(&serde_json::to_vec(self).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        fs::rename(staging, path).map_err(|e| e.to_string())?;
        File::open(&manager.journal)
            .and_then(|directory| directory.sync_all())
            .map_err(|e| e.to_string())
    }
    fn remove(&self, manager: &Manager) {
        let _ = fs::remove_file(self.path(manager));
    }
}

struct Instance {
    selected: Selected,
    hello: HostHello,
    negotiated_capabilities: Vec<wire::Capability>,
    child: Child,
    send: SyncSender<Vec<u8>>,
    receive: Receiver<Result<PluginMessage, String>>,
    overflow: Arc<AtomicBool>,
    journal: Journal,
    snapshot: Option<CanonicalSnapshot>,
    pending_snapshot: Option<CanonicalSnapshot>,
    response_deadline: Option<Instant>,
}
impl Instance {
    fn launch(manager: &Manager, selected: Selected) -> Result<Self, String> {
        let mut journal = Journal {
            schema: "vi02.ui-process-journal.v1".into(),
            reservation_id: uuid::Uuid::new_v4().simple().to_string(),
            activation: selected.activation.clone(),
            reserved_sha256: None,
            retention_id: None,
            spawn_attempted: false,
            runner_pid: None,
        };
        journal.save(manager)?;
        let reserve = manager.ask(
            &["reserve", "--request-stdin", "--json"],
            Some(&json!({"expected":selected.activation,"reservationId":journal.reservation_id})),
        );
        let reserved = manager
            .observe_reservation(&journal.reservation_id)
            .map_err(|e| {
                format!(
                    "Original UI reservation unavailable ({:?}): {e}; journal retained",
                    reserve.err()
                )
            })?;
        if reserved["reservation"]["state"] != "reserved" {
            return Err("Original UI reservation mismatch; journal retained".into());
        }
        let digest = reserved["sha256"]
            .as_str()
            .ok_or("UI reservation digest missing")?
            .to_owned();
        journal.reserved_sha256 = Some(digest.clone());
        journal.save(manager)?;
        let resource = match manager.ask(
            &[
                "resource",
                &selected.descriptor.executable,
                "--request-stdin",
                "--json",
            ],
            Some(&json!({"expected":selected.activation})),
        ) {
            Ok(resource) => resource,
            Err(reason) => {
                if manager
                    .cancel(&journal.reservation_id, &digest)
                    .is_ok()
                {
                    journal.remove(manager);
                }
                return Err(reason);
            }
        };
        let executable = match validate_resource(&resource) {
            Ok(executable) => executable,
            Err(reason) => {
                if manager
                    .cancel(&journal.reservation_id, &digest)
                    .is_ok()
                {
                    journal.remove(manager);
                }
                return Err(reason);
            }
        };
        let committed = manager.ask(
            &["commit-reservation", "--request-stdin", "--json"],
            Some(&json!({"reservationId":journal.reservation_id,"expectedSha256":digest})),
        );
        let original = manager.observe_reservation(&journal.reservation_id)?;
        if original["reservation"]["state"] != "committed" {
            return Err(format!(
                "Original UI commit unconfirmed ({:?}); no child started",
                committed.err()
            ));
        }
        let retention = &original["retention"];
        let id = retention["id"]
            .as_str()
            .ok_or("Committed UI retention unavailable")?
            .to_owned();
        journal.retention_id = Some(id.clone());
        journal.spawn_attempted = true;
        journal.save(manager)?;
        let child = Command::new(executable)
            .arg("serve")
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(reason) => {
                if manager.release(&id).is_ok() {
                    journal.remove(manager);
                }
                return Err(format!("UI child spawn failed: {reason}"));
            }
        };
        journal.runner_pid = Some(child.id());
        if let Err(reason) = journal.save(manager) {
            cleanup_child(&mut child);
            return Err(format!(
                "{reason}; original child stopped, retention journal retained"
            ));
        }
        let attached = manager.ask(
            &["attach", "--request-stdin", "--json"],
            Some(&json!({"retentionId":id,"runnerPid":child.id()})),
        );
        let binding = manager.observe_retention(&id).and_then(|binding| {
            if binding.retention.runner.as_ref().map(|runner| runner.pid) != Some(child.id()) {
                return Err("UI direct-child attach binding mismatch".into());
            }
            Ok(())
        });
        if binding.is_err() {
            if cleanup_child(&mut child) && manager.release(&id).is_ok() {
                journal.remove(manager);
            }
            return Err(format!(
                "Original UI attach unconfirmed ({:?}); child stopped or retention held",
                attached.err()
            ));
        }
        let hello = HostHello {
            protocol: wire::EXTENSION_PROTOCOL.into(),
            instance_epoch: uuid::Uuid::new_v4().simple().to_string(),
            capabilities: selected.descriptor.capabilities.iter().copied()
                .filter(|capability| SUPPORTED_CAPABILITIES.contains(capability)).collect(),
        };
        let (send, receive, overflow) = match transport(&mut child) {
            Ok(transport) => transport,
            Err(reason) => {
                if cleanup_child(&mut child) && manager.release(&id).is_ok() {
                    journal.remove(manager);
                }
                return Err(reason);
            }
        };
        let mut instance = Self {
            selected,
            hello,
            negotiated_capabilities: Vec::new(),
            child,
            send,
            receive,
            overflow,
            journal,
            snapshot: None,
            pending_snapshot: None,
            response_deadline: None,
        };
        let ready = instance.handshake();
        if let Err(reason) = ready {
            instance.stop(manager);
            return Err(reason);
        }
        Ok(instance)
    }
    fn handshake(&mut self) -> Result<(), String> {
        self.send(HostMessage::Hello(self.hello.clone()))?;
        match self
            .receive
            .recv_timeout(RESPONSE_TIMEOUT)
            .map_err(|_| "UI handshake timed out")??
        {
            PluginMessage::Ready(ready) => {
                self.negotiated_capabilities = ready.capabilities;
                Ok(())
            }
            _ => Err("UI child sent a model before handshake".into()),
        }
    }
    fn send(&self, message: HostMessage) -> Result<(), String> {
        self.send
            .try_send(wire::encode_frame(&message)?)
            .map_err(|_| "UI child input is stalled or closed".into())
    }
    fn snapshot(&mut self, snapshot: CanonicalSnapshot) -> Result<(), String> {
        if !self.admit(&snapshot) {
            return Ok(());
        }
        if self.response_deadline.is_some() {
            self.pending_snapshot = Some(snapshot);
            return Ok(());
        }
        self.send(HostMessage::Snapshot(snapshot.clone()))?;
        self.snapshot = Some(snapshot);
        self.response_deadline
            .get_or_insert(Instant::now() + RESPONSE_TIMEOUT);
        Ok(())
    }
    fn admit(&self, snapshot: &CanonicalSnapshot) -> bool {
        match self.pending_snapshot.as_ref().or(self.snapshot.as_ref()) {
            Some(previous) if previous.scope == snapshot.scope => snapshot.validate_after(previous).is_ok(),
            Some(previous) => snapshot.scope.view_epoch > previous.scope.view_epoch,
            None => true,
        }
    }
    fn poll(&mut self) -> Result<Option<wire::SurfaceModel>, String> {
        if self.overflow.load(Ordering::Acquire) {
            return Err("UI child output exceeded its bounded queue".into());
        }
        if self.child.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err(format!("UI package {} exited", self.selected.descriptor.package));
        }
        match self.receive.try_recv() {
            Ok(Ok(PluginMessage::Model(model))) => {
                self.response_deadline = None;
                if let Some(pending) = self.pending_snapshot.take() {
                    self.snapshot(pending)?;
                }
                if self.response_deadline.is_some() {
                    Ok(None)
                } else {
                    Ok(Some(model))
                }
            }
            Ok(Ok(PluginMessage::Ready(_))) => Err("UI child repeated handshake".into()),
            Ok(Err(reason)) => Err(reason),
            Err(mpsc::TryRecvError::Disconnected) => Err("UI child output closed".into()),
            Err(mpsc::TryRecvError::Empty) => {
                if self
                    .response_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    Err(format!("UI package {} response timed out", self.selected.descriptor.package))
                } else {
                    Ok(None)
                }
            }
        }
    }
    fn stop(mut self, manager: &Manager) -> bool {
        let _ = self.send(HostMessage::Shutdown(Shutdown {
            instance_epoch: self.hello.instance_epoch.clone(),
            reason: "Host disposed UI instance".into(),
        }));
        let deadline = Instant::now() + Duration::from_millis(150);
        while Instant::now() < deadline {
            if self.child.try_wait().ok().flatten().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if cleanup_child(&mut self.child) {
            if let Some(id) = &self.journal.retention_id {
                if manager.release(id).is_ok() {
                    self.journal.remove(manager);
                    return true;
                }
            }
        }
        false
    }
}

fn validate_resource(resource: &Value) -> Result<PathBuf, String> {
    let path = PathBuf::from(
        resource["executable"]
            .as_str()
            .ok_or("UI executable path unavailable")?,
    );
    let mut file = File::open(&path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut chunk = [0u8; 16384];
    loop {
        let count = file.read(&mut chunk).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        hash.update(&chunk[..count]);
    }
    if format!("{:x}", hash.finalize()) != resource["sha256"].as_str().unwrap_or("") {
        return Err("UI executable content digest mismatch".into());
    }
    Ok(path)
}

fn transport(
    child: &mut Child,
) -> Result<
    (
        SyncSender<Vec<u8>>,
        Receiver<Result<PluginMessage, String>>,
        Arc<AtomicBool>,
    ),
    String,
> {
    let mut stdin = child.stdin.take().ok_or("UI child stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("UI child stdout unavailable")?;
    let stderr = child.stderr.take().ok_or("UI child stderr unavailable")?;
    let (send, writes) = mpsc::sync_channel::<Vec<u8>>(4);
    let (events, receive) = mpsc::sync_channel(8);
    let overflow = Arc::new(AtomicBool::new(false));
    let failed = overflow.clone();
    let write_events = events.clone();
    thread::spawn(move || {
        while let Ok(bytes) = writes.recv() {
            if stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_err() {
                let _ = write_events.try_send(Err("UI child stdin closed".into()));
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let frame =
                read_frame(&mut reader).and_then(|bytes| wire::decode_plugin_message(&bytes));
            let done = frame.is_err();
            if events.try_send(frame).is_err() {
                failed.store(true, Ordering::Release);
                break;
            }
            if done {
                break;
            }
        }
    });
    thread::spawn(move || {
        let mut stderr = stderr;
        let mut chunk = [0u8; 4096];
        while stderr.read(&mut chunk).is_ok_and(|n| n != 0) {}
    });
    Ok((send, receive, overflow))
}

fn read_frame(reader: &mut impl BufRead) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|e| e.to_string())?;
        if available.is_empty() {
            return Err("UI child output closed or partial frame".into());
        }
        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |n| n + 1);
        if bytes.len() + count > wire::MAX_FRAME_BYTES {
            return Err("UI child frame exceeded 256 KiB".into());
        }
        let complete = available[count - 1] == b'\n';
        bytes.extend_from_slice(&available[..count]);
        reader.consume(count);
        if complete {
            return Ok(bytes);
        }
    }
}

fn cleanup_child(child: &mut Child) -> bool {
    if child.try_wait().ok().flatten().is_some() {
        return true;
    }
    let _ = child.kill();
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if child.try_wait().ok().flatten().is_some() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}
fn retire(
    instance: Instance,
    manager: &Manager,
    input: &Arc<Mutex<Input>>,
    output: &Output,
    reason: &str,
) {
    let package = instance.selected.descriptor.package.clone();
    let epoch = instance.hello.instance_epoch.clone();
    let _ = publish(
        input,
        output,
        UiExtensionUpdate::Disconnected {
            package,
            instance_epoch: epoch,
            reason: reason.into(),
        },
    );
    if !instance.stop(manager) {
        status(
            input,
            output,
            "UI process departure or retention release unconfirmed; original journal retained"
                .into(),
        );
    }
}

