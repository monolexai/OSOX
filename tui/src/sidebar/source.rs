use super::model::{Asked, Edit, Group, Mark, Net, Node, NodeAction, Reference, Roster, Session, SessionId, Tree, WindowEdit, WindowView};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const FIXTURE_ENV: &str = "OX_SIDEBAR_FIXTURE";

pub const READ_ONLY: &str = "sidebar is read-only";

pub const LOADING: &str = "workspace arrangement is loading";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presentation {
    #[default]
    FromTree,
    Runtimes,
}

pub trait SidebarSource: Send {
    fn workspace_switch_ready(&self) -> bool { true }
    fn presentation(&self) -> Presentation { Presentation::FromTree }

    fn management_query(&mut self, _query: &crate::management::Query) -> Result<crate::management::Snapshot, String> {
        Err("task management source unavailable".into())
    }
    fn management_action(&mut self, _action: &crate::management::Action) -> Result<crate::management::Receipt, String> {
        Err("task management actions unavailable".into())
    }
    fn begin_management_query(&mut self, _query: crate::management::Query) -> Result<PendingToken, String> {
        Err("asynchronous task management unavailable".into())
    }
    fn begin_management_action(&mut self, _action: crate::management::Action) -> Result<PendingToken, String> {
        Err("asynchronous task actions unavailable".into())
    }

    fn begin_apply(&mut self, _edit: &Edit) -> Result<PendingToken, String> {
        Err("asynchronous sidebar edits are unavailable".into())
    }

    fn begin_place_created(&mut self, _group: String, _session: SessionId) -> Result<PendingToken, String> {
        Err("placing a newly created Chat is unavailable".into())
    }

    fn begin_history(&mut self, _group: &str, _before: Option<u64>) -> Result<PendingToken, String> {
        Err("asynchronous sidebar history is unavailable".into())
    }

    fn begin_group_at(&mut self, _group: &str, _revision: u64) -> Result<PendingToken, String> {
        Err(GROUP_AT_UNAVAILABLE.into())
    }

    fn poll_action(&mut self) -> Option<SourceCompletion> { None }

    fn services(&self) -> super::services::ServiceSnapshot { Default::default() }

    fn service(&mut self, _action: &super::services::ServiceAction) -> Result<super::services::ServiceSnapshot, String> {
        Err("workspace services are not configured".into())
    }

    fn begin_service(&mut self, _action: super::services::ServiceAction) -> Result<PendingToken, String> {
        Err("workspace services are not configured".into())
    }

    fn retry(&mut self) -> bool {
        false
    }

    fn changed(&mut self) -> bool;

    fn read(&mut self) -> Result<Tree, String>;

    fn apply(&mut self, edit: &Edit) -> Result<(), String>;

    fn history(&mut self, group: &str) -> Result<Vec<String>, String>;

    fn history_page(&mut self, group: &str, before: Option<u64>) -> Result<HistoryPage, String> {
        if before.is_some() {
            return Ok(HistoryPage::default());
        }
        self.history(group).map(|rows| HistoryPage { rows, ..HistoryPage::default() })
    }

    fn group_at(&mut self, _group: &str, _revision: u64) -> Result<GroupChange, String> {
        Err(KEEPS_NO_REVISIONS.into())
    }

    fn read_only(&self) -> bool;

    fn initial_view(&mut self) -> Option<WindowView> {
        None
    }

    fn viewed(&mut self, _view: Option<WindowView>) {}

    fn living(&mut self, _roots: &[crate::live::LiveRoot]) {}

    fn set_wake(&mut self, _wake: crate::terminal_source::Wake) {}

    fn sets_right_clicks(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingToken(pub u64);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryPage {
    pub rows: Vec<String>,
    pub older: Option<u64>,
    pub revisions: Vec<u64>,
}

pub const KEEPS_NO_REVISIONS: &str = "this sidebar source keeps no group's past revisions";

pub const GROUP_AT_UNAVAILABLE: &str = "asynchronous group changes are unavailable";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupChange {
    pub revision: u64,
    pub kind: String,
    pub at_ms: i64,
    pub surface: String,
    pub actor: Option<String>,
    pub proposal: Option<String>,
    pub group: Group,
}

#[derive(Clone, Debug)]
pub enum SourceCompletion {
    Management { token: PendingToken, result: Result<crate::management::Snapshot, String> },
    ManagementAction { token: PendingToken, result: Result<crate::management::Receipt, String> },
    Applied { token: PendingToken, result: Result<(), String> },
    History { token: PendingToken, group: String, before: Option<u64>, result: Result<HistoryPage, String> },
    Service { token: PendingToken, result: Result<super::services::ServiceSnapshot, String> },
    GroupAt { token: PendingToken, group: String, revision: u64, result: Result<GroupChange, String> },
}

enum Work {
    Management(PendingToken, crate::management::Query),
    ManagementAction(PendingToken, crate::management::Action),
    Refresh,
    Apply(PendingToken, Edit),
    PlaceCreated(PendingToken, String, SessionId),
    History(PendingToken, String, Option<u64>),
    Service(PendingToken, super::services::ServiceAction),
    GroupAt(PendingToken, String, u64),
    Viewed,
}

fn place_created(source: &mut dyn SidebarSource, group: &str, session: &SessionId) -> Result<(), String> {
    if source.read_only() { return Err(READ_ONLY.into()); }
    let tree = source.read()?;
    tree.groups.iter().find(|entry| entry.id == group && !entry.archived)
        .ok_or("The new Chat's group is no longer available; the Chat remains available")?;
    if tree.groups.iter().any(|entry| entry.nodes.iter().any(|node| &node.session == session)) { return Ok(()); }
    source.apply(&Edit::Place { group: group.into(), sessions: vec![session.clone()], parent: None, before: None })
}

#[derive(Default)]
struct Shown {
    waiting: bool,
    view: Option<WindowView>,
    living: Option<Vec<crate::live::LiveRoot>>,
}

type ViewSlot = std::sync::Arc<std::sync::Mutex<Shown>>;

fn hand_view(slot: &ViewSlot, source: &mut Box<dyn SidebarSource>) {
    let shown = std::mem::take(&mut *slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    if shown.waiting {
        source.viewed(shown.view);
    }
    if let Some(roots) = shown.living {
        source.living(&roots);
    }
}

pub const QUEUE_DEPTH: usize = 8;

enum Landed {
    Snapshot(Result<Tree, String>, bool),
    Action(SourceCompletion),
    View(WindowView),
}

type Told = std::sync::Arc<std::sync::Mutex<Option<crate::terminal_source::Wake>>>;

fn tell(painter: &Told) {
    let wake = painter.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if let Some(wake) = wake {
        wake();
    }
}

pub struct ResponsiveSource {
    presentation: Presentation,
    commands: std::sync::Arc<std::sync::mpsc::SyncSender<Work>>,
    results: std::sync::mpsc::Receiver<Landed>,
    tree: Option<Tree>,
    dirty: bool,
    error: Option<String>,
    read_only: bool,
    next: u64,
    pending: std::collections::VecDeque<PendingToken>,
    held: std::collections::VecDeque<Work>,
    completions: std::collections::VecDeque<SourceCompletion>,
    services: super::services::ServiceSnapshot,
    view: Option<WindowView>,
    viewed: ViewSlot,
    living: Vec<crate::live::LiveRoot>,
    told: Told,
    right_clicks_kept: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl ResponsiveSource {
    #[must_use]
    pub fn with_presentation(mut self, presentation: Presentation) -> Self {
        self.presentation = presentation;
        self
    }

    pub fn new(source: Box<dyn SidebarSource>) -> Self {
        let presentation = source.presentation();
        Self::start(move || source).with_presentation(presentation)
    }

    pub fn start(factory: impl FnOnce() -> Box<dyn SidebarSource> + Send + 'static) -> Self {
        use std::sync::mpsc::{sync_channel, RecvTimeoutError};
        let (commands, queue) = sync_channel(QUEUE_DEPTH + 1);
        let commands = std::sync::Arc::new(commands);
        let nudge = std::sync::Arc::downgrade(&commands);
        let (send, results) = sync_channel(4);
        let viewed: ViewSlot = std::sync::Arc::default();
        let slot = viewed.clone();
        let told: Told = std::sync::Arc::default();
        let painter = told.clone();
        let right_clicks_kept = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let keeps = right_clicks_kept.clone();
        let worker_error = std::thread::Builder::new().name("ox-sidebar-source".into()).spawn(move || {
            let mut source = factory();
            source.set_wake(std::sync::Arc::new(move || {
                if let Some(commands) = nudge.upgrade() {
                    let _ = commands.try_send(Work::Refresh);
                }
            }));
            let mut refresh = true;
            let mut asked = false;
            let publish = |source: &mut Box<dyn SidebarSource>, asked: &mut bool| -> Result<Option<String>, ()> {
                let result = source.read();
                let failed = match &result {
                    Ok(_) => None,
                    Err(error) => Some(error.clone()),
                };
                let current = result.as_ref().is_ok_and(|tree| !tree.revalidating);
                if current && !std::mem::replace(asked, true) {
                    if let Some(view) = source.initial_view() {
                        send.send(Landed::View(view)).map_err(|_| ())?;
                    }
                }
                keeps.store(source.sets_right_clicks(), std::sync::atomic::Ordering::Release);
                send.send(Landed::Snapshot(result, source.read_only())).map_err(|_| ())?;
                tell(&painter);
                Ok(failed)
            };
            loop {
                hand_view(&slot, &mut source);
                if refresh || source.changed() {
                    if publish(&mut source, &mut asked).is_err() { break; }
                    refresh = false;
                }
                let work = match queue.recv_timeout(std::time::Duration::from_millis(250)) {
                    Ok(Work::Refresh) => {
                        refresh = true;
                        continue;
                    }
                    Ok(Work::Viewed) | Err(RecvTimeoutError::Timeout) => continue,
                    Ok(work) => work,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let mut recheck_error = None;
                if matches!(&work, Work::Apply(..) | Work::PlaceCreated(..) | Work::Service(..)) && source.changed() {
                    match publish(&mut source, &mut asked) {
                        Ok(failed) => recheck_error = failed,
                        Err(()) => break,
                    }
                }
                let completion = match work {
                    Work::Management(token, query) => SourceCompletion::Management { token, result: source.management_query(&query) },
                    Work::ManagementAction(token, action) => SourceCompletion::ManagementAction { token, result: source.management_action(&action) },
                    Work::Apply(token, edit) => {
                        let result = if let Some(error) = recheck_error {
                            Err(error)
                        } else { source.apply(&edit) };
                        if result.is_ok() {
                            if publish(&mut source, &mut asked).is_err() { break; }
                        } else {
                            refresh = true;
                        }
                        SourceCompletion::Applied { token, result }
                    }
                    Work::PlaceCreated(token, group, session) => {
                        let result = if let Some(error) = recheck_error { Err(error) }
                            else { place_created(source.as_mut(), &group, &session) }
                            .map_err(|error|format!("Chat created. Use Add to group on its sidebar row. {error}"));
                        if result.is_ok() {
                            if publish(&mut source, &mut asked).is_err() { break; }
                        } else { refresh = true; }
                        SourceCompletion::Applied { token, result }
                    }
                    Work::History(token, group, before) => {
                        let result = source.history_page(&group, before);
                        SourceCompletion::History { token, group, before, result }
                    }
                    Work::GroupAt(token, group, revision) => {
                        let result = source.group_at(&group, revision);
                        SourceCompletion::GroupAt { token, group, revision, result }
                    }
                    Work::Refresh | Work::Viewed => continue,
                    Work::Service(token, action) => {
                        let result = if let Some(error) = recheck_error { Err(error) }
                            else { source.service(&action) };
                        SourceCompletion::Service { token, result }
                    }
                };
                if send.send(Landed::Action(completion)).is_err() { break; }
                tell(&painter);
            }
        }).err().map(|error| format!("sidebar source worker unavailable: {error}"));
        Self { presentation: Presentation::FromTree, commands, results, tree: None, dirty: worker_error.is_some(), error: worker_error,
            read_only: true, next: 0, pending: Default::default(), held: Default::default(), completions: Default::default(), services: Default::default(),
            view: None, viewed, living: Vec::new(), told,
            right_clicks_kept }
    }

    fn drain(&mut self) {
        while let Some(work) = self.held.pop_front() {
            if let Err(std::sync::mpsc::TrySendError::Full(work)) = self.commands.try_send(work) {
                self.held.push_front(work);
                break;
            }
        }
        for _ in 0..4 {
            let Ok(result) = self.results.try_recv() else { break; };
            match result {
                Landed::Snapshot(result, read_only) => {
                    self.read_only = read_only;
                    match result {
                        Ok(tree) => { self.tree = Some(tree); self.error = None; }
                        Err(error) => self.error = Some(error),
                    }
                    self.dirty = true;
                }
                Landed::Action(completion) => {
                    if let SourceCompletion::Service { result: Ok(snapshot), .. } = &completion {
                        self.services = snapshot.clone();
                    }
                    self.completions.push_back(completion);
                }
                Landed::View(view) => self.view = Some(view),
            }
        }
    }

    fn submit(&mut self, make: impl FnOnce(PendingToken) -> Work) -> Result<PendingToken, String> {
        self.next = self.next.checked_add(1).ok_or("sidebar operation counter exhausted")?;
        let token = PendingToken(self.next);
        match self.commands.try_send(make(token)) {
            Ok(()) => {}
            Err(std::sync::mpsc::TrySendError::Full(work)) => self.held.push_back(work),
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => return Err("sidebar worker unavailable".to_owned()),
        }
        self.pending.push_back(token);
        Ok(token)
    }
}

impl SidebarSource for ResponsiveSource {
    fn workspace_switch_ready(&self) -> bool { self.pending.is_empty() }
    fn presentation(&self) -> Presentation { self.presentation }
    fn begin_management_query(&mut self, query: crate::management::Query) -> Result<PendingToken, String> { self.submit(|token| Work::Management(token, query)) }
    fn begin_management_action(&mut self, action: crate::management::Action) -> Result<PendingToken, String> { self.submit(|token| Work::ManagementAction(token, action)) }
    fn changed(&mut self) -> bool { self.drain(); self.dirty }
    fn read(&mut self) -> Result<Tree, String> {
        self.drain(); self.dirty = false;
        if let Some(error) = &self.error { return Err(error.clone()); }
        self.tree.clone().ok_or_else(|| LOADING.into())
    }
    fn apply(&mut self, _: &Edit) -> Result<(), String> { Err("use begin_apply and await its completion".into()) }
    fn history(&mut self, _: &str) -> Result<Vec<String>, String> { Err("use begin_history and await its completion".into()) }
    fn read_only(&self) -> bool { self.read_only }
    fn begin_apply(&mut self, edit: &Edit) -> Result<PendingToken, String> {
        let edit = edit.clone();
        self.submit(|token| Work::Apply(token, edit))
    }
    fn begin_place_created(&mut self, group: String, session: SessionId) -> Result<PendingToken, String> {
        self.submit(|token| Work::PlaceCreated(token, group, session))
    }
    fn begin_history(&mut self, group: &str, before: Option<u64>) -> Result<PendingToken, String> {
        let group = group.to_owned(); self.submit(|token| Work::History(token, group, before))
    }
    fn group_at(&mut self, _: &str, _: u64) -> Result<GroupChange, String> { Err("use begin_group_at and await its completion".into()) }
    fn begin_group_at(&mut self, group: &str, revision: u64) -> Result<PendingToken, String> {
        let group = group.to_owned();
        self.submit(|token| Work::GroupAt(token, group, revision))
    }
    fn poll_action(&mut self) -> Option<SourceCompletion> {
        self.drain();
        let completion = self.completions.pop_front()?;
        let token = match &completion {
            SourceCompletion::Management { token, .. }
            | SourceCompletion::ManagementAction { token, .. }
            | SourceCompletion::Applied { token, .. }
            | SourceCompletion::History { token, .. }
            | SourceCompletion::Service { token, .. }
            | SourceCompletion::GroupAt { token, .. } => *token,
        };
        self.pending.retain(|pending| *pending != token);
        Some(completion)
    }
    fn services(&self) -> super::services::ServiceSnapshot { self.services.clone() }
    fn retry(&mut self) -> bool {
        let _ = self.commands.try_send(Work::Refresh);
        true
    }
    fn begin_service(&mut self, action: super::services::ServiceAction) -> Result<PendingToken, String> {
        self.submit(|token| Work::Service(token, action))
    }
    fn initial_view(&mut self) -> Option<WindowView> {
        self.drain();
        self.view.take()
    }
    fn viewed(&mut self, view: Option<WindowView>) {
        let mut shown = self.viewed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        shown.waiting = true;
        shown.view = view;
        drop(shown);
        let _ = self.commands.try_send(Work::Viewed);
    }
    fn living(&mut self, roots: &[crate::live::LiveRoot]) {
        if self.living == roots { return; }
        self.living = roots.to_vec();
        self.viewed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).living = Some(roots.to_vec());
        let _ = self.commands.try_send(Work::Viewed);
    }
    fn set_wake(&mut self, wake: crate::terminal_source::Wake) {
        *self.told.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(wake);
    }
    fn sets_right_clicks(&self) -> bool {
        self.right_clicks_kept.load(std::sync::atomic::Ordering::Acquire)
    }
}

pub struct NoSource;

pub(crate) fn history_scope() -> crate::management::Snapshot {
    crate::management::Snapshot {
        scope: "Saved chats in /resume".into(),
        total_roots: Some(0),
        ..Default::default()
    }
}

impl SidebarSource for NoSource {
    fn management_query(&mut self, _: &crate::management::Query)->Result<crate::management::Snapshot,String>{Ok(crate::management::Snapshot{scope:"no product session catalog configured".into(),total_roots:Some(0),..Default::default()})}
    fn changed(&mut self) -> bool {
        false
    }

    fn read(&mut self) -> Result<Tree, String> {
        Ok(Tree::default())
    }

    fn apply(&mut self, _edit: &Edit) -> Result<(), String> {
        Err(format!("{READ_ONLY}: no session store on this painter"))
    }

    fn history(&mut self, _group: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn read_only(&self) -> bool {
        true
    }
}

pub struct FixtureSource {
    path: PathBuf,
    seen: Option<SystemTime>,
}

impl FixtureSource {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), seen: None }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn mtime(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path).and_then(|meta| meta.modified()).ok()
    }

    fn load(&self) -> Result<Tree, String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|error| format!("sidebar fixture {}: {error}", self.path.display()))?;
        serde_json::from_str(&text)
            .map_err(|error| format!("sidebar fixture {}: {error}", self.path.display()))
    }

    fn store(&self, tree: &Tree) -> Result<(), String> {
        let mut value = serde_json::to_value(tree)
            .map_err(|error| format!("sidebar fixture {}: {error}", self.path.display()))?;
        if let Some(view) = self.kept_view() {
            value["view"] = view;
        }
        self.write(&value)
    }

    fn kept_view(&self) -> Option<serde_json::Value> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        serde_json::from_str::<serde_json::Value>(&text).ok()?.get("view").cloned()
    }

    fn write(&self, value: &serde_json::Value) -> Result<(), String> {
        let text = serde_json::to_string_pretty(value)
            .map_err(|error| format!("sidebar fixture {}: {error}", self.path.display()))?;
        std::fs::write(&self.path, format!("{text}\n"))
            .map_err(|error| format!("sidebar fixture {}: {error}", self.path.display()))
    }
}

impl SidebarSource for FixtureSource {
    fn changed(&mut self) -> bool {
        let now = self.mtime();
        now.is_some() && now != self.seen
    }

    fn read(&mut self) -> Result<Tree, String> {
        let tree = self.load()?;
        self.seen = self.mtime();
        Ok(tree)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), String> {
        let mut tree = self.load()?;
        apply_to(&mut tree, edit)?;
        self.store(&tree)
    }

    fn history(&mut self, _group: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn read_only(&self) -> bool {
        false
    }

    fn initial_view(&mut self) -> Option<WindowView> {
        serde_json::from_value(self.kept_view()?).ok()
    }

    fn viewed(&mut self, view: Option<WindowView>) {
        let Some(mut value) = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .filter(serde_json::Value::is_object)
        else {
            return;
        };
        value["view"] = serde_json::to_value(view).unwrap_or(serde_json::Value::Null);
        let _ = self.write(&value);
    }

    fn sets_right_clicks(&self) -> bool {
        true
    }
}

#[must_use]
pub fn from_env() -> Box<dyn SidebarSource> {
    let fixture = std::env::var(FIXTURE_ENV).ok().filter(|path| !path.trim().is_empty());
    let oxv1 = std::env::var("OXV1_HOST_ROOT").ok().filter(|path| !path.trim().is_empty());
    Box::new(ResponsiveSource::start(move || {
        let source: Box<dyn SidebarSource> = match (fixture, oxv1) {
            (Some(path), _) => Box::new(FixtureSource::new(path)),
            (None, Some(root)) => Box::new(OxV1Sessions::new(PathBuf::from(root).join("sessions"))),
            (None, None) => Box::new(NoSource),
        };
        Box::new(super::services::CliSource::new(source))
    }))
}

struct OxV1Sessions {
    root: PathBuf,
    seen: Option<Vec<(PathBuf, Option<SystemTime>)>>,
    scans: OxV1Scans,
}

impl OxV1Sessions {
    fn new(root: PathBuf) -> Self {
        Self { root, seen: None, scans: OxV1Scans::new() }
    }
}

impl SidebarSource for OxV1Sessions {
    fn management_query(&mut self, _: &crate::management::Query) -> Result<crate::management::Snapshot, String> {
        Ok(history_scope())
    }

    fn changed(&mut self) -> bool {
        let now = oxv1_stamps(&self.root);
        let changed = self.seen.as_ref() != Some(&now);
        self.seen = Some(now);
        changed
    }

    fn read(&mut self) -> Result<Tree, String> {
        Ok(oxv1_tree(&self.root, &mut self.scans))
    }

    fn apply(&mut self, _: &Edit) -> Result<(), String> {
        Err(READ_ONLY.into())
    }

    fn history(&mut self, _: &str) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn read_only(&self) -> bool {
        true
    }
}

pub struct OxV1Record {
    pub id: String,
    pub cwd: String,
    pub parent: Option<String>,
    pub started: String,
    pub title: String,
    pub named: bool,
    pub modified: Option<SystemTime>,
    pub mark: Mark,
    pub call: Option<String>,
    pub prompts: Vec<u64>,
    pub tasks: Vec<OxV1Task>,
}

#[derive(Clone)]
pub struct OxV1Task {
    pub call: String,
    pub name: String,
    pub machine: Option<String>,
    pub parallel: bool,
    pub asked: u64,
    pub ended: Option<u64>,
    pub mark: Mark,
}

pub const ASKS: &str = "request_user_input";

pub type OxV1Scans = std::collections::BTreeMap<PathBuf, OxV1Scan>;

#[derive(Default)]
pub struct OxV1Scan {
    read: u64,
    prompts: Vec<u64>,
    tasks: Vec<OxV1Task>,
    asks: Vec<String>,
    mark: Mark,
}

impl OxV1Scan {
    fn note(&mut self, raw: &str) {
        let Ok(record) = serde_json::from_str::<serde_json::Value>(raw) else { return };
        let message = &record["message"];
        let at = crate::sessions::json_timestamp_ms(Some(&record["timestamp"])).unwrap_or_default();
        if message["role"] == "user" {
            self.prompts.push(at);
        }
        if let Some(task) = self.tasks.iter_mut().find(|task| message["toolCallId"] == task.call.as_str()) {
            task.mark = if message["isError"] == true { Mark::Interrupted } else { Mark::Ended };
            task.ended = Some(at);
        }
        self.asks.retain(|call| message["toolCallId"] != call.as_str());
        for part in message["content"].as_array().into_iter().flatten().filter(|part| part["type"] == "toolCall") {
            let Some(call) = part["id"].as_str() else { continue };
            if part["name"] == ASKS {
                self.asks.push(call.to_owned());
            }
            if part["name"] != "Task" {
                continue;
            }
            self.tasks.push(OxV1Task {
                call: call.to_owned(),
                name: part["arguments"]["name"].as_str().map(oxv1_line).filter(|name| !name.is_empty())
                    .unwrap_or_else(|| agent_name(part["arguments"]["prompt"].as_str().unwrap_or_default())),
                machine: part["arguments"]["remote"]["machine"].as_str().map(str::to_owned),
                parallel: part["arguments"]["parallel"] == true,
                asked: at,
                ended: None,
                mark: Mark::Unknown,
            });
        }
    }
}

#[must_use]
pub fn agent_name(task: &str) -> String {
    let line = task.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let end = [". ", "? ", "! ", "。"].iter().filter_map(|stop| line.find(stop)).min().unwrap_or(line.len());
    oxv1_line(line[..end].trim_end_matches('.'))
}

#[must_use]
pub fn agent_words(mark: Mark) -> &'static str {
    match mark {
        Mark::Working => "working",
        Mark::Ended => "finished",
        Mark::Interrupted => "stopped before the end",
        _ => "",
    }
}

#[must_use]
pub fn oxv1_sessions_dir() -> Option<PathBuf> {
    ox_protocol::paths::home_directory().map(|home| ox_protocol::paths::host_root(&home).join("sessions"))
}

fn oxv1_modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

#[must_use]
pub fn oxv1_stamps(root: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mut stamps = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else { return stamps };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let env = dir.join("envelope.json");
        let journal = dir.join("session.jsonl");
        stamps.push((env.clone(), oxv1_modified(&env)));
        stamps.push((journal.clone(), oxv1_modified(&journal)));
    }
    stamps.sort();
    stamps
}

fn oxv1_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
}

fn oxv1_message_text(content: &serde_json::Value) -> String {
    match content {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(parts) => parts
            .iter()
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str().or_else(|| part["value"].as_str()))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn oxv1_read_dir(dir: &Path, scans: &mut OxV1Scans) -> Option<OxV1Record> {
    let mut record = oxv1_head(dir)?;
    let scan = oxv1_scan(&dir.join("session.jsonl"), scans);
    if record.parent.is_some() {
        record.mark = scan.mark;
    }
    let since = crate::sessions::json_timestamp_ms(Some(&serde_json::Value::String(record.started.clone()))).unwrap_or_default();
    record.tasks = scan.tasks.iter().filter(|task| task.asked >= since).cloned().collect();
    record.prompts = scan.prompts.clone();
    Some(record)
}

fn oxv1_head(dir: &Path) -> Option<OxV1Record> {
    use std::io::{BufRead, BufReader};
    let env_path = dir.join("envelope.json");
    let journal_path = dir.join("session.jsonl");
    let env_val: Option<serde_json::Value> = std::fs::read_to_string(&env_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());
    if env_val.as_ref().is_some_and(|v| v.get("catalogArchived").is_some()) {
        return None;
    }
    let mut id = env_val
        .as_ref()
        .and_then(|v| v["id"].as_str())
        .map(str::to_owned);
    let mut title = env_val
        .as_ref()
        .and_then(|v| v["title"].as_str())
        .filter(|title| !matches!(*title, "Delegated task" | "Remote delegated task" | "User child"))
        .map(oxv1_line)
        .unwrap_or_default();
    let named = !title.is_empty();
    let mut started = env_val
        .as_ref()
        .and_then(|v| v["created_at"].as_str())
        .map(str::to_owned)
        .unwrap_or_default();
    let mut cwd = String::new();
    let mut parent = None;
    let mut call = None;
    if let Ok(file) = std::fs::File::open(&journal_path) {
        for (index, raw) in BufReader::new(file).lines().take(32).enumerate() {
            let Ok(raw) = raw else { break };
            let Ok(record) = serde_json::from_str::<serde_json::Value>(&raw) else { continue };
            if index == 0 && record["type"] == "session" {
                if id.is_none() {
                    id = record["id"].as_str().map(str::to_owned);
                }
                if let Some(found) = record["cwd"].as_str() {
                    cwd = found.to_owned();
                }
                let agent = id.as_ref().is_some_and(|id| id.starts_with("child-") || id.starts_with("user-child-"));
                parent = record["parentSession"].as_str().filter(|_| agent).map(str::to_owned);
                call = record["childContext"]["source"]["call"].as_str().map(str::to_owned);
                if let Some(found) = record["timestamp"].as_str() {
                    started = found.to_owned();
                }
                if !title.is_empty() {
                    break;
                }
            }
            if title.is_empty() && record["message"]["role"] == "user" {
                let text = oxv1_message_text(&record["message"]["content"]);
                title = if parent.is_some() { agent_name(&text) } else { oxv1_line(&text) };
                if !cwd.is_empty() {
                    break;
                }
            }
        }
    }
    let id = id.or_else(|| dir.file_name().and_then(|name| name.to_str()).map(str::to_owned))?;
    let modified = oxv1_last_message(&journal_path)
        .or_else(|| crate::sessions::json_timestamp_ms(Some(&serde_json::Value::String(started.clone()))))
        .map(|ms| SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms))
        .or_else(|| oxv1_modified(&env_path).into_iter().chain(oxv1_modified(&journal_path)).max())
        .or_else(|| oxv1_modified(dir));
    Some(OxV1Record { id, cwd, parent, started, title, named, modified, mark: Mark::Unknown, call, prompts: Vec::new(), tasks: Vec::new() })
}

fn oxv1_scan<'a>(path: &Path, scans: &'a mut OxV1Scans) -> &'a OxV1Scan {
    use std::io::{BufRead, BufReader, Seek, SeekFrom};
    let scan = scans.entry(path.to_owned()).or_default();
    let Ok(mut file) = std::fs::File::open(path) else { return scan };
    if file.metadata().is_ok_and(|metadata| metadata.len() < scan.read) {
        *scan = OxV1Scan::default();
    }
    if file.seek(SeekFrom::Start(scan.read)).is_ok() {
        let mut reader = BufReader::new(file);
        let mut raw = String::new();
        let mut last = String::new();
        loop {
            raw.clear();
            match reader.read_line(&mut raw) {
                Ok(read) if raw.ends_with('\n') => scan.read += read as u64,
                _ => break,
            }
            if raw.contains("\"role\":\"user\"") || raw.contains("\"name\":\"Task\"") || raw.contains("\"toolName\":\"Task\"") || raw.contains(ASKS) {
                scan.note(&raw);
            }
            if raw.contains("\"type\":\"message\"") {
                std::mem::swap(&mut raw, &mut last);
            }
        }
        if !last.is_empty() {
            scan.mark = oxv1_end(&last);
        }
        if scan.mark == Mark::Working && !scan.asks.is_empty() {
            scan.mark = Mark::Blocked;
        }
    }
    scan
}

fn oxv1_end(last: &str) -> Mark {
    let Ok(record) = serde_json::from_str::<serde_json::Value>(last) else { return Mark::Unknown };
    let message = &record["message"];
    let calls = message["content"].as_array().into_iter().flatten().any(|part| part["type"] == "toolCall");
    match message["stopReason"].as_str() {
        _ if message["role"] != "assistant" || calls => Mark::Working,
        Some("error" | "aborted") => Mark::Interrupted,
        _ => Mark::Ended,
    }
}

pub fn oxv1_family(tree: &mut Tree, root: &OxV1Record, by_parent: &std::collections::BTreeMap<String, Vec<&OxV1Record>>) {
    let mut seen = std::collections::BTreeSet::from([root.id.clone()]);
    let mut left = vec![(root, SessionId::new("oxv1", "oxv1-cli", &root.id))];
    while let Some((record, parent)) = left.pop() {
        let agents = by_parent.get(&record.id).map(Vec::as_slice).unwrap_or_default();
        let asked = |at: u64, place: usize| Asked {
            question: record.prompts.iter().rev().find(|prompt| **prompt <= at).copied().unwrap_or_default(), at, place,
        };
        let open = |task: &OxV1Task| task.ended.is_none() && record.prompts.last().is_none_or(|last| *last <= task.asked);
        for agent in agents {
            if !seen.insert(agent.id.clone()) {
                continue;
            }
            let id = SessionId::new("oxv1", "oxv1-child", &agent.id);
            let task = record.tasks.iter().enumerate().find(|(_, task)| Some(&task.call) == agent.call.as_ref());
            let started = crate::sessions::json_timestamp_ms(Some(&serde_json::Value::String(agent.started.clone())))
                .or_else(|| task.map(|(_, task)| task.asked));
            let mark = match task {
                Some((_, task)) if matches!(agent.mark, Mark::Working | Mark::Blocked) && !open(task) => task.mark,
                _ => agent.mark,
            };
            let ended = agent.modified.filter(|_| !matches!(mark, Mark::Working | Mark::Blocked))
                .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
                .and_then(|since| u64::try_from(since.as_millis()).ok());
            tree.put(Session {
                id: id.clone(),
                title: task.filter(|_| !agent.named).map_or_else(|| agent.title.clone(), |(_, task)| task.name.clone()),
                path: if agent.cwd.is_empty() { root.cwd.clone() } else { agent.cwd.clone() },
                mark,
                status: agent_words(mark).to_owned(),
                parent: Some(parent.clone()),
                asked: task.map(|(place, task)| asked(task.asked, place)).or_else(|| started.map(|at| asked(at, 0))),
                started,
                ended,
                ..Session::default()
            });
            left.push((agent, id));
        }
        for (place, task) in record.tasks.iter().enumerate() {
            let listed = agents.iter().any(|agent| agent.call.as_ref() == Some(&task.call));
            if task.machine.is_none() && (listed || !open(task)) {
                continue;
            }
            let ahead: Vec<Option<u64>> = record.tasks[..place].iter()
                .filter(|other| other.asked == task.asked && !(other.parallel && task.parallel)).map(|other| other.ended).collect();
            let begun = task.machine.is_some() && (task.ended.is_some() || ahead.iter().all(Option::is_some));
            let mark = if begun && open(task) { Mark::Working } else { task.mark };
            tree.put(Session {
                id: SessionId::new("oxv1", "oxv1-task", &task.call),
                title: task.name.clone(),
                path: task.machine.clone().unwrap_or_else(|| record.cwd.clone()),
                mark,
                status: if begun { agent_words(mark) } else { "waiting for its turn" }.to_owned(),
                parent: Some(parent.clone()),
                asked: Some(asked(task.asked, place)),
                started: begun.then(|| ahead.iter().flatten().max().copied().unwrap_or(task.asked)),
                ended: task.ended,
                machine: task.machine.clone(),
                ..Session::default()
            });
        }
    }
}

#[must_use]
pub fn oxv1_net(record: &OxV1Record, by_parent: &std::collections::BTreeMap<String, Vec<&OxV1Record>>) -> Net {
    let mut machines = std::collections::BTreeSet::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut family = vec![record];
    while let Some(member) = family.pop() {
        if seen.insert(&member.id) {
            machines.extend(member.tasks.iter().filter_map(|task| task.machine.as_ref()));
            family.extend(by_parent.get(&member.id).into_iter().flatten());
        }
    }
    let sender = usize::from(record.id.starts_with("remote-child-"));
    match machines.len() + sender {
        0 if seen.len() == 1 => Net::Alone,
        0 => Net::Agents,
        1 => Net::Machine,
        _ => Net::Machines,
    }
}

fn oxv1_last_message(path: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut end = file.metadata().ok()?.len();
    let mut tail: Vec<u8> = Vec::new();
    while end > 0 {
        let start = end.saturating_sub((tail.len() as u64).max(64 * 1024));
        let mut chunk = vec![0; usize::try_from(end - start).ok()?];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut chunk).ok()?;
        chunk.extend_from_slice(&tail);
        tail = chunk;
        end = start;
        let whole = if start == 0 {
            0
        } else {
            match tail.iter().position(|byte| *byte == b'\n') {
                Some(at) => at + 1,
                None => continue,
            }
        };
        for line in tail[whole..].split(|byte| *byte == b'\n').rev() {
            let Ok(record) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
            if record["type"] == "message" && matches!(record["message"]["role"].as_str(), Some("user" | "assistant")) {
                if let Some(ms) = crate::sessions::json_timestamp_ms(Some(&record["message"]["timestamp"]))
                    .or_else(|| crate::sessions::json_timestamp_ms(Some(&record["timestamp"])))
                {
                    return Some(ms);
                }
            }
        }
        tail.truncate(whole);
    }
    None
}

fn oxv1_basename(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(cwd)
        .to_owned()
}

fn oxv1_label(cwd: &str, collided: bool) -> String {
    let base = oxv1_basename(cwd);
    if !collided {
        return base;
    }
    let parent = Path::new(cwd)
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty());
    match parent {
        Some(parent) => format!("{parent}/{base}"),
        None => base,
    }
}

fn oxv1_is_temp(cwd: &str) -> bool {
    cwd.starts_with("/tmp") || cwd.starts_with("/private/tmp") || cwd.starts_with("/var/folders")
}

#[must_use]
pub fn oxv1_records(root: &Path, scans: &mut OxV1Scans) -> Vec<OxV1Record> {
    oxv1_dirs(root).iter().filter_map(|dir| oxv1_read_dir(dir, scans)).collect()
}

pub(crate) fn oxv1_heads(root: &Path) -> Vec<OxV1Record> {
    oxv1_dirs(root).iter().filter_map(|dir| oxv1_head(dir)).collect()
}

fn oxv1_dirs(root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(root).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|dir| dir.is_dir()).collect()
}

fn oxv1_tree(root: &Path, scans: &mut OxV1Scans) -> Tree {
    let records = oxv1_records(root, scans);
    let mut by_parent: std::collections::BTreeMap<String, Vec<&OxV1Record>> = std::collections::BTreeMap::new();
    let mut projects: std::collections::BTreeMap<String, Vec<&OxV1Record>> = std::collections::BTreeMap::new();
    for record in &records {
        if let Some(parent) = &record.parent {
            by_parent.entry(parent.clone()).or_default().push(record);
        } else if !record.title.is_empty() && !record.cwd.is_empty() {
            projects.entry(record.cwd.clone()).or_default().push(record);
        }
    }
    let mut ordered: Vec<(String, Vec<&OxV1Record>)> = projects.into_iter().collect();
    for (_, list) in &mut ordered {
        list.sort_by(|a, b| b.modified.cmp(&a.modified));
    }
    ordered.sort_by(|a, b| {
        oxv1_is_temp(&a.0)
            .cmp(&oxv1_is_temp(&b.0))
            .then_with(|| b.1.first().map(|r| r.modified).cmp(&a.1.first().map(|r| r.modified)))
    });
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (cwd, _) in &ordered {
        *counts.entry(oxv1_basename(cwd)).or_default() += 1;
    }
    let mut tree = Tree::default();
    for (cwd, list) in ordered {
        let collided = counts.get(&oxv1_basename(&cwd)).copied().unwrap_or(0) > 1;
        let mut group = Group { id: cwd.clone(), label: oxv1_label(&cwd, collided), ..Group::default() };
        for record in list {
            let id = SessionId::new("oxv1", "oxv1-cli", &record.id);
            group.nodes.push(Node { id: record.id.clone(), session: id.clone(), parent: None });
            let net = oxv1_net(record, &by_parent);
            tree.sessions.insert(
                id.clone(),
                Session { id, title: record.title.clone(), path: cwd.clone(), detail: net.word().to_owned(), ..Session::default() },
            );
            oxv1_family(&mut tree, record, &by_parent);
        }
        tree.groups.push(group);
    }
    tree
}

pub(crate) fn apply_to(tree: &mut Tree, edit: &Edit) -> Result<(), String> {
    match edit {
        Edit::CreateGroup { id, label, first } => {
            new_group(tree, id, label)?;
            if let Some(session) = first {
                place(tree, session, id, None)?;
            }
        }
        Edit::GroupSessions { id, label, sessions } => {
            let mut roots: Vec<&SessionId> = Vec::new();
            for session in sessions {
                if !roots.contains(&session) && !under_selected(tree, session, sessions) {
                    roots.push(session);
                }
            }
            new_group(tree, id, label)?;
            for session in roots {
                place(tree, session, id, None)?;
            }
        }
        Edit::RenameGroup { id, label, purpose } => {
            let group = group_mut(tree, id)?;
            label.trim().clone_into(&mut group.label);
            group.purpose.clone_from(purpose);
            group.revision += 1;
        }
        Edit::SetSectionMemo { scope, text, .. } => {
            let memo = tree.ungrouped_memo.as_mut().ok_or("workspace section memo unavailable")?;
            if memo.scope != *scope {
                return Err("section memo changed; refresh before saving".into());
            }
            memo.revision = memo.revision.checked_add(1).ok_or("section memo revision exhausted")?;
            memo.text.clone_from(text);
        }
        Edit::SetNodeMemo { group, node, text } => {
            let current = group_mut(tree, group)?;
            if !current.nodes.iter().any(|item| &item.id == node) { return Err("memo node is missing".into()); }
            current.revision += 1;
            let notes = tree.node_memos.entry(group.clone()).or_default();
            if text.is_empty() { notes.remove(node); }
            else { notes.insert(node.clone(), text.clone()); }
        }
        Edit::Ungroup { id } => {
            let group = group_mut(tree, id)?;
            group.archived = true;
            group.revision += 1;
            let members: Vec<SessionId> = group.nodes.iter().map(|node| node.session.clone()).collect();
            for session in members {
                keep_loose(tree, &session);
            }
        }
        Edit::Add { group, session, parent } => {
            place(tree, session, group, parent.as_deref())?;
        }
        Edit::AlsoAdd { group, session } => {
            let target = group_mut(tree, group)?;
            if target.nodes.iter().any(|node| &node.session == session) {
                return Ok(());
            }
            target.nodes.push(Node { id: fresh_id(), session: session.clone(), parent: None });
            target.revision += 1;
            tree.kept.retain(|kept| kept != session);
        }
        Edit::Remove { group, node } => {
            let group = group_mut(tree, group)?;
            let at = index(group, node)?;
            let parent = group.nodes[at].parent.clone();
            let session = group.nodes.remove(at).session;
            for child in &mut group.nodes {
                if child.parent.as_deref() == Some(node.as_str()) {
                    child.parent.clone_from(&parent);
                }
            }
            group.revision += 1;
            keep_loose(tree, &session);
        }
        Edit::Node { group, node, action } => {
            let group = group_mut(tree, group)?;
            node_command(group, node, *action)?;
            group.revision += 1;
        }
        Edit::Restore { id } => {
            let group = tree
                .groups
                .iter_mut()
                .find(|group| &group.id == id)
                .ok_or_else(|| format!("missing group: {id}"))?;
            group.archived = false;
            group.revision += 1;
        }
        Edit::Archive { id } => {
            let group = group_mut(tree, id)?;
            group.archived = true;
            group.revision += 1;
        }
        Edit::Place { group, sessions, parent, before } => {
            let mut roots: Vec<&SessionId> = Vec::new();
            for session in sessions {
                if !roots.contains(&session) && !under_selected(tree, session, sessions) {
                    roots.push(session);
                }
            }
            for session in roots {
                place_at(tree, session, group, parent.as_deref(), before.as_deref())?;
            }
        }
        Edit::RenameSession { session, title } => {
            let title = title.trim();
            let known = tree
                .sessions
                .get_mut(session)
                .ok_or_else(|| format!("unknown session: {}", session.native_id))?;
            title.clone_into(&mut known.title);
            known.named = true;
        }
        Edit::ClearSessionName { session } => {
            let known = tree
                .sessions
                .get_mut(session)
                .ok_or_else(|| format!("unknown session: {}", session.native_id))?;
            known.title.clone_from(&session.native_id);
            known.named = false;
        }
        Edit::SetRightClicks { session, value } => {
            let known = tree
                .sessions
                .get_mut(session)
                .ok_or_else(|| format!("unknown session: {}", session.native_id))?;
            known.right_clicks = Some(*value);
        }
        Edit::Window(edit) => window_edit(tree, edit)?,
    }
    reseat_loose(tree);
    let loose = tree.ungrouped.clone();
    tree.hidden_terminals.retain(|hidden| loose.contains(hidden));
    tree.revision += 1;
    Ok(())
}

fn new_group(tree: &mut Tree, id: &str, label: &str) -> Result<(), String> {
    if tree.groups.iter().any(|group| group.id == id) {
        return Err(format!("group exists: {id}"));
    }
    tree.groups.push(Group {
        id: id.to_owned(),
        label: label.trim().to_owned(),
        ..Group::default()
    });
    Ok(())
}

fn under_selected(tree: &Tree, session: &SessionId, selection: &[SessionId]) -> bool {
    let Some(group) = tree
        .groups
        .iter()
        .filter(|group| !group.archived)
        .find(|group| group.nodes.iter().any(|node| &node.session == session))
    else {
        return false;
    };
    let mut parent = group
        .nodes
        .iter()
        .find(|node| &node.session == session)
        .and_then(|node| node.parent.clone());
    for _ in 0..group.nodes.len() {
        let Some(up) = parent.as_deref().and_then(|id| group.nodes.iter().find(|node| node.id == id)) else {
            return false;
        };
        if selection.contains(&up.session) {
            return true;
        }
        parent.clone_from(&up.parent);
    }
    false
}

fn window_edit(tree: &mut Tree, edit: &WindowEdit) -> Result<(), String> {
    match edit {
        WindowEdit::Live(edit) => tree.live_view.as_mut().ok_or("Live runtime grouping is unavailable")?.edit(edit)?,
        WindowEdit::Move { group, up } => {
            let at = tree
                .groups
                .iter()
                .position(|found| &found.id == group)
                .ok_or_else(|| format!("no such group: {group}"))?;
            let other = if *up { at.checked_sub(1) } else { Some(at + 1) };
            if let Some(other) = other.filter(|other| *other < tree.groups.len()) {
                tree.groups.swap(at, other);
            }
        }
        WindowEdit::Hide { group } => {
            let at = tree
                .groups
                .iter()
                .position(|found| &found.id == group)
                .ok_or_else(|| format!("no such group: {group}"))?;
            let hidden = tree.groups.remove(at);
            tree.hidden.push(hidden);
            tree.folds.groups.retain(|id| id != group);
            tree.folds.nodes.retain(|(id, _)| id != group);
        }
        WindowEdit::Mount { group } => {
            if tree.groups.iter().any(|found| &found.id == group) {
                return Ok(());
            }
            let at = tree
                .hidden
                .iter()
                .position(|found| &found.id == group)
                .ok_or_else(|| format!("no hidden group: {group}"))?;
            let mounted = tree.hidden.remove(at);
            tree.groups.push(mounted);
        }
        WindowEdit::Fold { group, node, folded } => {
            if let Some(node) = node {
                let key = (group.clone(), node.clone());
                tree.folds.nodes.retain(|found| found != &key);
                if *folded {
                    tree.folds.nodes.push(key);
                }
            } else {
                tree.folds.groups.retain(|found| found != group);
                if *folded {
                    tree.folds.groups.push(group.clone());
                }
            }
        }
        WindowEdit::ShiftLoose { session, up } => {
            let at = tree
                .kept
                .iter()
                .position(|kept| kept == session)
                .ok_or_else(|| format!("not a saved entry: {}", session.native_id))?;
            let other = if *up { at.checked_sub(1) } else { Some(at + 1) };
            if let Some(other) = other.filter(|other| *other < tree.kept.len()) {
                let neighbour = tree.kept[other].clone();
                tree.kept.swap(at, other);
                let shown = |id: &SessionId| tree.ungrouped.iter().position(|loose| loose == id);
                if let (Some(one), Some(two)) = (shown(session), shown(&neighbour)) {
                    tree.ungrouped.swap(one, two);
                }
            }
        }
        WindowEdit::Forget { session } => {
            let at = tree
                .kept
                .iter()
                .position(|kept| kept == session)
                .ok_or_else(|| format!("not a saved entry: {}", session.native_id))?;
            tree.kept.remove(at);
            let held = tree
                .groups
                .iter()
                .chain(&tree.hidden)
                .filter(|group| !group.archived)
                .any(|group| group.nodes.iter().any(|node| &node.session == session));
            if !held {
                tree.sessions.remove(session);
                tree.ungrouped.retain(|loose| loose != session);
            }
        }
        WindowEdit::Keep { session } => {
            keep_loose(tree, session);
        }
        WindowEdit::MoveTerminal { session, before } => {
            if !tree.ungrouped.contains(session) {
                return Err(format!("{NOT_LOOSE}: {}", session.native_id));
            }
            if before.as_ref() == Some(session) {
                return Ok(());
            }
            if let Some(before) = before.as_ref().filter(|before| !tree.ungrouped.contains(before)) {
                return Err(format!("view_slot_missing: {}", before.native_id));
            }
            tree.ungrouped.retain(|loose| loose != session);
            let at = before
                .as_ref()
                .and_then(|before| tree.ungrouped.iter().position(|loose| loose == before))
                .unwrap_or(tree.ungrouped.len());
            tree.ungrouped.insert(at, session.clone());
        }
        WindowEdit::HideTerminal { session } => {
            if !tree.ungrouped.contains(session) {
                return Err(format!("{NOT_LOOSE}: {}", session.native_id));
            }
            if tree.hidden_terminals.contains(session) {
                return Ok(());
            }
            tree.hidden_terminals.push(session.clone());
        }
        WindowEdit::ShowTerminal { session } => {
            let at = tree
                .hidden_terminals
                .iter()
                .position(|hidden| hidden == session)
                .ok_or_else(|| format!("no hidden terminal: {}", session.native_id))?;
            tree.hidden_terminals.remove(at);
        }
        WindowEdit::MountReference { id, db, topic } => {
            mountable(tree, id)?;
            tree.references.push(Reference {
                id: id.clone(),
                db: Some(db.clone()),
                topic: topic.clone(),
                collapsed: false,
                roster: Some(Roster::Unavailable { reason: READS_NO_ROSTER.into() }),
            });
        }
        WindowEdit::MoveReference { id, before } => {
            let at = mounted_reference(tree, id)?;
            if before.as_ref() == Some(id) {
                return Ok(());
            }
            let mount = tree.references.remove(at);
            let slot = match before {
                None => Some(tree.references.len()),
                Some(before) => tree.references.iter().position(|reference| &reference.id == before),
            };
            let Some(slot) = slot else {
                tree.references.insert(at, mount);
                return Err(format!("view_slot_missing: {}", before.as_deref().unwrap_or_default()));
            };
            tree.references.insert(slot, mount);
        }
        WindowEdit::DetachReference { id } => {
            let at = mounted_reference(tree, id)?;
            tree.references.remove(at);
        }
        WindowEdit::FoldReference { id, folded } => {
            let at = mounted_reference(tree, id)?;
            tree.references[at].collapsed = *folded;
        }
    }
    Ok(())
}

pub(crate) const READS_NO_ROSTER: &str = "the fixture reads no collaboration database";

const NOT_LOOSE: &str = "not a loose row of this window";

fn mountable(tree: &Tree, id: &str) -> Result<(), String> {
    if tree.references.iter().any(|reference| reference.id == id) {
        return Err("reference_already_mounted".into());
    }
    if tree.groups.iter().any(|group| group.id == id) {
        return Err("duplicate_reference_mount".into());
    }
    Ok(())
}

fn mounted_reference(tree: &Tree, id: &str) -> Result<usize, String> {
    tree.references
        .iter()
        .position(|reference| reference.id == id)
        .ok_or_else(|| "reference_not_mounted".to_owned())
}

fn keep_loose(tree: &mut Tree, session: &SessionId) {
    if !tree.is_grouped(session) && !tree.kept.contains(session) {
        tree.kept.push(session.clone());
    }
}

fn node_command(group: &mut Group, node: &str, action: NodeAction) -> Result<(), String> {
    let at = index(group, node)?;
    let parent = group.nodes[at].parent.clone();
    if action == NodeAction::Flatten {
        let end = subtree_end(group, at);
        for child in &mut group.nodes[at..end] {
            child.parent.clone_from(&parent);
        }
        return Ok(());
    }
    let peers: Vec<String> = group
        .nodes
        .iter()
        .filter(|other| other.parent == parent)
        .map(|other| other.id.clone())
        .collect();
    let peer = peers
        .iter()
        .position(|id| id == node)
        .ok_or_else(|| format!("missing peer: {node}"))?;
    let (target, before) = match action {
        NodeAction::Indent => {
            if peer == 0 {
                return Ok(());
            }
            (Some(peers[peer - 1].clone()), None)
        }
        NodeAction::Outdent => {
            let Some(parent) = parent else {
                return Ok(());
            };
            let at = index(group, &parent)?;
            let grand = group.nodes[at].parent.clone();
            let next = group
                .nodes
                .iter()
                .skip(subtree_end(group, at))
                .find(|other| other.parent == grand)
                .map(|other| other.id.clone());
            (grand, next)
        }
        NodeAction::Up => {
            if peer == 0 {
                return Ok(());
            }
            (parent, Some(peers[peer - 1].clone()))
        }
        NodeAction::Down => {
            if peer + 1 == peers.len() {
                return Ok(());
            }
            (parent, peers.get(peer + 2).cloned())
        }
        NodeAction::Flatten => unreachable!("answered above"),
    };
    move_node(group, node, target.as_deref(), before.as_deref())
}

fn move_node(
    group: &mut Group,
    node: &str,
    parent: Option<&str>,
    before: Option<&str>,
) -> Result<(), String> {
    let start = index(group, node)?;
    let end = subtree_end(group, start);
    let mut moving = group.nodes[start..end].to_vec();
    if before == Some(node) && moving[0].parent.as_deref() == parent {
        return Ok(());
    }
    let inside =
        |id: Option<&str>| id.is_some_and(|id| moving.iter().any(|child| child.id == id));
    if inside(parent) || inside(before) {
        return Err("cannot move a node into its own subtree".into());
    }
    group.nodes.drain(start..end);
    if let Some(parent) = parent {
        index(group, parent)?;
    }
    let at = if let Some(before) = before {
        let at = index(group, before)?;
        if group.nodes[at].parent.as_deref() != parent {
            return Err("the node to insert before is not a sibling".into());
        }
        at
    } else if let Some(parent) = parent {
        subtree_end(group, index(group, parent)?)
    } else {
        group.nodes.len()
    };
    moving[0].parent = parent.map(str::to_owned);
    group.nodes.splice(at..at, moving);
    Ok(())
}

fn group_mut<'a>(tree: &'a mut Tree, id: &str) -> Result<&'a mut Group, String> {
    let group = tree
        .groups
        .iter_mut()
        .find(|group| group.id == id)
        .ok_or_else(|| format!("missing group: {id}"))?;
    if group.archived {
        return Err(format!("archived group: {id}"));
    }
    Ok(group)
}

fn index(group: &Group, node: &str) -> Result<usize, String> {
    group
        .nodes
        .iter()
        .position(|other| other.id == node)
        .ok_or_else(|| format!("missing node: {node}"))
}

fn subtree_end(group: &Group, at: usize) -> usize {
    let mut members = vec![group.nodes[at].id.clone()];
    let mut end = at + 1;
    while end < group.nodes.len()
        && group.nodes[end]
            .parent
            .as_ref()
            .is_some_and(|parent| members.iter().any(|id| id == parent))
    {
        members.push(group.nodes[end].id.clone());
        end += 1;
    }
    end
}

fn place(
    tree: &mut Tree,
    session: &SessionId,
    group: &str,
    parent: Option<&str>,
) -> Result<(), String> {
    place_at(tree, session, group, parent, None)
}

fn place_at(
    tree: &mut Tree,
    session: &SessionId,
    group: &str,
    parent: Option<&str>,
    before: Option<&str>,
) -> Result<(), String> {
    let source = tree.groups.iter().filter(|group| !group.archived)
        .find(|group| group.nodes.iter().any(|node| &node.session == session)).map(|group| group.id.clone());
    let destination = group.to_owned();
    let mut moving = lift(tree, session);
    if moving.is_empty() {
        moving.push(Node {
            id: fresh_id(),
            session: session.clone(),
            parent: None,
        });
    }
    tree.ungrouped.retain(|id| id != session);
    tree.kept.retain(|id| id != session);
    let group = group_mut(tree, group)?;
    let at = match (before, parent) {
        (Some(before), _) => {
            let at = index(group, before)?;
            if group.nodes[at].parent.as_deref() != parent {
                return Err("invalid_slot: before node is not a sibling".into());
            }
            at
        }
        (None, Some(parent)) => subtree_end(group, index(group, parent)?),
        (None, None) => group.nodes.len(),
    };
    let moved: Vec<String> = moving.iter().map(|node| node.id.clone()).collect();
    moving[0].parent = parent.map(str::to_owned);
    group.nodes.splice(at..at, moving);
    group.revision += 1;
    if let Some(source) = source.filter(|source| source != &destination) {
        let carried: Vec<(String, String)> = tree.node_memos.get_mut(&source).map(|notes| {
            moved.into_iter().filter_map(|node| notes.remove(&node).map(|text| (node, text))).collect()
        }).unwrap_or_default();
        tree.node_memos.entry(destination).or_default().extend(carried);
    }
    Ok(())
}

fn lift(tree: &mut Tree, session: &SessionId) -> Vec<Node> {
    for group in tree.groups.iter_mut().filter(|group| !group.archived) {
        let Some(start) = group.nodes.iter().position(|node| &node.session == session) else {
            continue;
        };
        let end = subtree_end(group, start);
        group.revision += 1;
        return group.nodes.drain(start..end).collect();
    }
    Vec::new()
}

fn reseat_loose(tree: &mut Tree) {
    let hidden_holds = |tree: &Tree, id: &SessionId| {
        tree.hidden
            .iter()
            .filter(|group| !group.archived)
            .any(|group| group.nodes.iter().any(|node| &node.session == id))
    };
    let mut loose: Vec<SessionId> = std::mem::take(&mut tree.ungrouped)
        .into_iter()
        .filter(|id| !tree.is_grouped(id) && !hidden_holds(tree, id))
        .collect();
    let known: Vec<SessionId> = tree.sessions.values().filter(|session| session.parent.is_none()).map(|session| session.id.clone()).collect();
    for id in known {
        if !tree.is_grouped(&id) && !hidden_holds(tree, &id) && !loose.contains(&id) {
            loose.push(id);
        }
    }
    tree.ungrouped = loose;
}

pub(crate) fn fresh_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("n{nanos:x}-{:x}", NEXT.fetch_add(1, Ordering::SeqCst))
}

#[must_use]
pub fn session_of(id: &SessionId, title: &str) -> Session {
    Session {
        id: id.clone(),
        title: title.to_owned(),
        ..Session::default()
    }
}

