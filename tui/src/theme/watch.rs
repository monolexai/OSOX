use super::{preferences::Inputs, resolved::{self, Built, Context}};
use lib_presentation::ThemeSelection;
use std::{collections::{BTreeMap, BTreeSet}, path::PathBuf, sync::{Arc, Condvar, Mutex, OnceLock}, thread, time::Duration};

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
struct Request { id: u64, logical: PathBuf, context: Context, preview: Option<ThemeSelection> }
struct Reply { id: u64, committed: Result<Built,String>, preview: Option<Result<Built,String>> }
const UNWATCHED_POLL: Duration = Duration::from_millis(500);
const SAFETY_CAPTURE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Mailbox { pending: Option<Request>, reply: Option<Reply>, wake: Option<Wake>, stop: bool, files_moved: bool }
#[derive(Default)]
struct Shared {
    mailbox: Mutex<Mailbox>, changed: Condvar,
}

fn watched(shared: &Arc<Shared>) -> crate::file_watches::Watches {
    let woken = shared.clone();
    crate::file_watches::Watches::new("ox-theme-files", UNWATCHED_POLL, Arc::new(move || {
        woken.mailbox.lock().unwrap_or_else(|error| error.into_inner()).files_moved = true;
        woken.changed.notify_one();
    }))
}

fn inputs_beside(logical: &std::path::Path) -> BTreeSet<PathBuf> {
    let themes = logical.with_file_name("themes");
    let mut paths: BTreeSet<PathBuf> = [logical.to_path_buf(), logical.with_file_name("presentation.json"),
        themes.join("terminal.json"), themes].into();
    if let Some(directory) = logical.parent().filter(|directory| !directory.as_os_str().is_empty()) {
        paths.insert(directory.to_path_buf());
    }
    paths
}

fn inputs_of(inputs: &Inputs, dependencies: &BTreeMap<PathBuf,String>) -> BTreeSet<PathBuf> {
    let mut paths = inputs_beside(&inputs.logical);
    paths.extend([inputs.settings_path.clone(), inputs.user_path.clone(), inputs.themes_dir.clone()]);
    paths.extend(dependencies.keys().cloned());
    let targets: Vec<PathBuf> = paths.iter().flat_map(|path| link_chain(path)).collect();
    paths.extend(targets);
    paths
}

fn link_chain(path: &std::path::Path) -> Vec<PathBuf> {
    const HOPS: usize = 8;
    let mut chain = Vec::new();
    let mut at = path.to_path_buf();
    while chain.len() < HOPS && std::fs::symlink_metadata(&at).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        let Ok(named) = std::fs::read_link(&at) else { break };
        let Some(directory) = at.parent() else { break };
        at = if named.is_absolute() { named } else { directory.join(named) };
        chain.push(at.clone());
    }
    if !chain.is_empty() {
        if let Ok(resolved) = std::fs::canonicalize(path) { chain.push(resolved); }
    }
    chain
}

struct Preview { selection: ThemeSelection, captured: Arc<Inputs>, valid: bool }
struct Driver {
    shared: Arc<Shared>, worker: Option<thread::JoinHandle<()>>,
    id: u64, logical: PathBuf, context: Context,
    committed: Option<Arc<Built>>, committed_problem: Option<String>, preview: Option<Preview>, loading: bool,
}

pub(crate) struct Update { pub changed: bool, pub problem: Option<String> }
static DRIVER: OnceLock<Mutex<Driver>> = OnceLock::new();

impl Driver {
    fn new(logical: PathBuf, context: Context, wake: Option<Wake>) -> Self {
        let shared = Arc::new(Shared::default());
        shared.mailbox.lock().unwrap_or_else(|error| error.into_inner()).wake = wake;
        let reader = shared.clone();
        let worker = thread::spawn(move || read_loop(reader));
        let committed = super::built().filter(|value|value.inputs.logical == logical);
        let mut result = Self { shared, worker: Some(worker), id: 0, logical, context,
            committed, committed_problem:None, preview: None, loading: false };
        result.request();
        result
    }

    fn request(&mut self) {
        self.id = self.id.wrapping_add(1);
        self.loading = true;
        if let Some(preview) = self.preview.as_mut() { preview.valid = false; }
        self.shared.mailbox.lock().unwrap_or_else(|error| error.into_inner()).pending = Some(Request {
            id: self.id, logical: self.logical.clone(), context: self.context,
            preview: self.preview.as_ref().map(|value| value.selection.clone()),
        });
        self.shared.changed.notify_one();
    }

    fn poll(&mut self) -> Option<Update> {
        let logical = crate::settings::settings_path();
        let context = Context::capture();
        if self.context != context || self.logical != logical {
            if self.logical != logical { self.preview = None; self.committed = super::built().filter(|value|value.inputs.logical==logical); self.committed_problem=None; }
            self.context = context; self.logical = logical; self.request();
        }
        let reply = self.shared.mailbox.try_lock().ok()?.reply.take()?;
        if reply.id != self.id { return None; }
        self.loading = false;
        let mut problem = None;
        match reply.committed {
            Ok(committed) => { self.committed = Some(Arc::new(committed)); self.committed_problem=None; }
            Err(error) => { self.committed_problem=Some(format!("Theme: {error}")); problem=self.committed_problem.clone(); }
        }
        let selected = if self.preview.is_some() {
            match reply.preview {
                Some(Ok(preview)) => {
                    if let Some(state) = self.preview.as_mut() { state.valid = true; }
                    Some(preview)
                }
                Some(Err(error)) => { problem = Some(format!("Theme preview: {error}")); None }
                None => None,
            }
        } else { self.committed.as_ref().map(|value| (**value).clone()) };
        let changed = if let Some(selected) = selected {
            if problem.is_none() && !selected.diagnostics.is_empty() {
                problem = Some(format!("Theme: {}",selected.diagnostics.join("; ")));
            }
            super::publish(selected, problem.clone());
            true
        } else {
            super::problem(problem.clone());
            false
        };
        Some(Update { changed, problem })
    }

    fn preview(&mut self, selection: ThemeSelection) -> Result<(),String> {
        let captured = self.preview.as_ref().map(|value| value.captured.clone())
            .or_else(|| self.committed.as_ref().map(|value| value.inputs.clone()))
            .ok_or("appearance is not loaded yet")?;
        self.preview = Some(Preview { selection, captured, valid: false });
        self.request();
        Ok(())
    }

    fn save(&mut self) -> Result<(),String> {
        if self.loading { return Err("Theme preview is still loading".into()); }
        let preview = self.preview.as_ref().ok_or("No theme preview is active")?;
        resolved::build(Inputs::capture_at(self.logical.clone())?, Context::capture(), Some(&preview.selection))?;
        preview.captured.save_selection(&preview.selection)?;
        self.preview = None;
        self.request();
        Ok(())
    }

    fn cancel(&mut self) {
        if self.preview.take().is_none() { return; }
        if let Some(committed) = self.committed.as_ref() {
            let context = Context::capture();
            let selected = resolved::reproject(committed, context).ok().flatten()
                .unwrap_or_else(|| (**committed).clone());
            super::publish(selected, self.committed_problem.clone());
        }
        self.request();
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        self.shared.mailbox.lock().unwrap_or_else(|error| error.into_inner()).stop = true;
        self.shared.changed.notify_one();
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}

fn read_loop(shared: Arc<Shared>) {
    let mut last_request: Option<Request> = None;
    let mut dependencies = BTreeMap::new();
    let mut last_signature: Option<String> = None;
    let mut last_error: Option<String> = None;
    let mut watched = watched(&shared);
    loop {
        let (request, force) = {
            let mut mailbox = shared.mailbox.lock().unwrap_or_else(|error| error.into_inner());
            if mailbox.pending.is_none() && !mailbox.stop && !mailbox.files_moved {
                let wait = if watched.complete() && last_error.is_none() { SAFETY_CAPTURE } else { UNWATCHED_POLL };
                mailbox = shared.changed.wait_timeout(mailbox, wait).unwrap_or_else(|error| error.into_inner()).0;
            }
            if mailbox.stop { return; }
            mailbox.files_moved = false;
            let force = mailbox.pending.is_some();
            if let Some(request) = mailbox.pending.take() { last_request = Some(request); }
            let Some(request) = last_request.clone() else { continue };
            (request, force)
        };
        let captured = Inputs::capture_at(request.logical.clone());
        let reply = match captured {
            Ok(inputs) => {
                let signature = current_signature(&inputs, &dependencies);
                if !force && last_error.is_none() && signature.as_ref().ok() == last_signature.as_ref() {
                    watched.track(inputs_of(&inputs, &dependencies));
                    continue;
                }
                let committed = resolved::build(inputs.clone(), request.context, None);
                let preview = request.preview.as_ref().map(|choice| resolved::build(inputs.clone(), request.context, Some(choice)));
                let mut selected_dependencies = BTreeMap::new();
                if let Ok(value) = &committed { selected_dependencies.extend(value.dependencies.clone()); }
                if let Some(Ok(value)) = &preview { selected_dependencies.extend(value.dependencies.clone()); }
                let error = committed.as_ref().err().cloned().or_else(|| preview.as_ref().and_then(|value| value.as_ref().err().cloned()));
                if error.is_none() {
                    dependencies = selected_dependencies;
                    last_signature = Some(signature_for(&inputs, &dependencies));
                }
                watched.track(inputs_of(&inputs, &dependencies));
                if !force && error.is_some() && error == last_error { continue; }
                last_error = error;
                Reply { id: request.id, committed, preview }
            }
            Err(error) => {
                watched.track(inputs_beside(&request.logical));
                if !force && last_error.as_ref() == Some(&error) { continue; }
                last_error = Some(error.clone());
                Reply { id: request.id, committed: Err(error), preview: None }
            }
        };
        let wake = {
            let mut mailbox = shared.mailbox.lock().unwrap_or_else(|error| error.into_inner());
            if mailbox.stop { return; }
            mailbox.reply = Some(reply);
            mailbox.wake.clone()
        };
        if let Some(wake) = wake { wake(); }
    }
}

fn signature_for(inputs: &Inputs, dependencies: &BTreeMap<PathBuf,String>) -> String {
    lib_presentation::revision(format!("{}\n{dependencies:?}",inputs.revision).as_bytes())
}
fn current_signature(inputs: &Inputs, dependencies: &BTreeMap<PathBuf,String>) -> Result<String,String> {
    let mut current = BTreeMap::new();
    for path in dependencies.keys() {
        current.insert(path.clone(), super::files::content_revision(super::files::read_optional(path)?.as_deref()));
    }
    Ok(signature_for(inputs,&current))
}

fn with_driver<T>(action: impl FnOnce(&mut Driver) -> T) -> T {
    let driver = DRIVER.get_or_init(|| Mutex::new(Driver::new(crate::settings::settings_path(),Context::capture(),None)));
    action(&mut driver.lock().unwrap_or_else(|error| error.into_inner()))
}

pub(super) fn start(wake: Option<Wake>) {
    with_driver(|driver| {
        driver.shared.mailbox.lock().unwrap_or_else(|error| error.into_inner()).wake = wake;
        driver.cancel();
        driver.request();
    });
}
pub(super) fn poll() -> Option<Update> { with_driver(Driver::poll) }
pub(super) fn reload() { with_driver(Driver::request); }
pub(super) fn preview(selection: ThemeSelection) -> Result<(),String> { with_driver(|driver|driver.preview(selection)) }
pub(super) fn save() -> Result<(),String> { with_driver(Driver::save) }
pub(super) fn cancel() { if let Some(driver) = DRIVER.get() { driver.lock().unwrap_or_else(|error| error.into_inner()).cancel(); } }
pub(super) fn previewing() -> bool { DRIVER.get().is_some_and(|driver|driver.lock().unwrap_or_else(|error| error.into_inner()).preview.is_some()) }
pub(super) fn preview_status() -> &'static str {
    DRIVER.get().map_or("not loaded",|driver| {
        let driver = driver.lock().unwrap_or_else(|error|error.into_inner());
        if driver.loading { "loading" } else if driver.preview.as_ref().is_some_and(|preview|preview.valid) { "unsaved" } else { "invalid" }
    })
}

