use super::*;
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SessionKey {
    Workspace { context: String, session: Box<SessionKey> },
    Canonical(String),
    Bound { provider: String, flavor: String, session: String },
    BoundSource(String),
    Root {
        host: String,
        generation: String,
        session: String,
        endpoint: Option<PathBuf>,
    },
}
impl SessionKey {
    pub(super) fn bound(session: crate::sidebar::SessionId) -> Self {
        Self::Bound { provider: session.provider, flavor: session.flavor, session: session.native_id }
    }

    pub(super) fn of(
        profile: &ox_protocol::ui::HostProfile,
        accepted: Option<&canonical_core::source::CanonicalSessionKeyOpenV1>,
        endpoint: Option<PathBuf>,
    ) -> Self {
        if let Some(key) = accepted {
            return Self::Canonical(key.stable_id());
        }
        Self::Root {
            host: profile.host.name.clone(),
            generation: profile.host.generation.clone(),
            session: profile.session.id.clone(),
            endpoint,
        }
    }
}
#[derive(Clone)]
pub(super) struct Draft {
    editor:LineEditor,
    selection: Option<crate::prompt_selection::Selection>,
    preferences: BTreeMap<String,crate::prompt_selection::Selection>,
    failure:Option<super::delivery_failure::Failure>,
}
#[derive(Default)]
pub(super) struct Drafts {
    entries: BTreeMap<SessionKey, Draft>,
    pub(super) selection: Option<crate::prompt_selection::Selection>,
    pub(super) selection_revision:u64,
    pub(super) preferences: BTreeMap<String,crate::prompt_selection::Selection>,
    pub(super) failure:Option<super::delivery_failure::Failure>,
    pub(super) queued:BTreeMap<SessionKey,Vec<crate::paint::CompactionQueued>>,
}
impl Drafts {
    const COUNT: usize = 32;
    const PREFERENCE_BYTES:usize=64*1024;
    pub(super) fn remember_failure(&mut self,current:&SessionKey,failure:super::delivery_failure::Failure) {
        let source=failure.source.clone();
        let replace=|slot:&mut Option<super::delivery_failure::Failure>|{
            if slot.as_ref().is_some_and(|old|old.matches(&source,failure.selector.as_deref())&&old.submission>failure.submission){return;}
            *slot=Some(failure.clone());
        };
        if current==&source{replace(&mut self.failure);}
        else if let Some(draft)=self.entries.get_mut(&source){replace(&mut draft.failure);}
        else{
            let optional=self.entries.iter().filter(|(_,draft)|draft.editor.is_empty()&&draft.selection.is_none())
                .map(|(key,_)|key.clone()).collect::<Vec<_>>();
            if optional.len()>=Self::COUNT{self.entries.remove(&optional[0]);}
            self.entries.insert(source,Draft{editor:LineEditor::default(),selection:None,preferences:Default::default(),failure:Some(failure)});
        }
    }
    pub(super) fn dismiss_failure(&mut self,source:&SessionKey,selector:Option<&str>,submission:u64) {
        let clear=|slot:&mut Option<super::delivery_failure::Failure>|{
            if slot.as_ref().is_some_and(|failure|failure.matches(source,selector)&&failure.submission==submission){*slot=None;}
        };
        clear(&mut self.failure);
        if let Some(draft)=self.entries.get_mut(source){clear(&mut draft.failure);}
    }
    pub(super) fn delivery_succeeded(&mut self,source:&SessionKey,selector:Option<&str>,submission:u64) {
        let clear=|slot:&mut Option<super::delivery_failure::Failure>|{
            if slot.as_ref().is_some_and(|failure|failure.matches(source,selector)&&submission>failure.submission){*slot=None;}
        };
        clear(&mut self.failure);
        if let Some(draft)=self.entries.get_mut(source){clear(&mut draft.failure);}
    }
    pub(super) fn delivery_refused(&mut self, submission: u64, reason: &str) -> bool {
        use super::delivery_failure::Failure;
        let mut changed = false;
        let mut refuse = |slot: &mut Option<Failure>| {
            if let Some(failure) = slot.as_mut().filter(|failure| failure.uncertain && failure.submission == submission) {
                *failure = Failure::new(failure.source.clone(), failure.selector.clone(), submission,
                    failure.context, false, reason);
                changed = true;
            }
        };
        refuse(&mut self.failure);
        for draft in self.entries.values_mut() {
            refuse(&mut draft.failure);
        }
        changed
    }

    pub(super) fn delivery_observed(&mut self,submission:u64)->bool {
        let mut cleared=false;
        let mut clear=|slot:&mut Option<super::delivery_failure::Failure>|{
            if slot.as_ref().is_some_and(|failure|failure.uncertain&&failure.submission==submission){*slot=None;cleared=true;}
        };
        clear(&mut self.failure);
        for draft in self.entries.values_mut(){clear(&mut draft.failure);}
        cleared
    }
    pub(super) fn remember_selection(&mut self,selection:crate::prompt_selection::Selection){
        let Some(key)=selection.model_key() else{return;};
        if selection.bytes()>Self::PREFERENCE_BYTES{return;}
        if self.preferences.len()>=Self::COUNT&&!self.preferences.contains_key(&key){self.preferences.pop_first();}
        self.preferences.insert(key.clone(),selection);
        while self.preferences.values().map(|s|s.bytes()).sum::<usize>()>Self::PREFERENCE_BYTES {
            let Some(old)=self.preferences.keys().find(|old|*old!=&key).cloned() else{break;};
            self.preferences.remove(&old);
        }
    }
    pub(super) fn selection_applied(&mut self,revision:u64,selection:&crate::prompt_selection::Selection){
        if self.selection_revision==revision&&self.selection.as_ref()==Some(selection){self.selection=None;}
    }
    pub(super) fn holds_text(&self) -> bool {
        self.selection.is_some()
            || self.entries.values().any(|d| !d.editor.is_empty() || d.selection.is_some())
            || self.queued.values().any(|rows| !rows.is_empty())
    }
    pub(super) fn contains(&self, key: &SessionKey) -> bool {
        self.entries.get(key).is_some_and(|d|!d.editor.is_empty()||d.selection.is_some()) || self.queued.get(key).is_some_and(|rows| !rows.is_empty())
    }
    pub(super) fn save(&mut self, key: SessionKey, input: &LineEditor) {
        if input.is_empty() && self.selection.is_none() && self.preferences.is_empty() && self.failure.is_none() {
            self.entries.remove(&key);
        } else {
            if input.is_empty()&&self.selection.is_none() {
                let optional=self.entries.iter().filter(|(k,d)|*k!=&key&&d.editor.is_empty()&&d.selection.is_none()).map(|(k,_)|k.clone()).collect::<Vec<_>>();
                if optional.len()>=Self::COUNT {self.entries.remove(&optional[0]);}
            }
            self.entries.insert(
                key,
                Draft {
                    editor:input.draft_copy(),
                    selection: self.selection.clone(),
                    preferences:self.preferences.clone(),
                    failure:self.failure.clone(),
                },
            );
        }
    }
    pub(super) fn restore(&mut self, key: &SessionKey, input: &mut LineEditor) {
        input.clear();
        self.selection_revision=self.selection_revision.saturating_add(1);
        self.selection = None;
        self.preferences.clear();
        self.failure=None;
        if let Some(draft) = self.entries.remove(key) {
            input.restore_draft(draft.editor);
            self.selection = draft.selection;
            self.preferences = draft.preferences;
            self.failure = draft.failure;
        }
    }
}
pub(super) struct PreparedSession {
    pub(super) client: RuntimeClient,
    pub(super) profile: ox_protocol::ui::HostProfile,
    pub(super) transcript: Transcript,
    pub(super) catalog: plugins::Catalog,
    pub(super) commands: Vec<slash::SlashItem>,
    pub(super) history: History,
    pub(super) paged: Option<crate::history::PagedCursor>,
    pub(super) runtime_bin: PathBuf,
}
impl PreparedSession {
    pub(super) fn load(runtime_bin: &Path, client: RuntimeClient) -> Result<Self, String> {
        let mut prepared = RecordedSession::load(runtime_bin, client)?.materialize()?;
        prepared.confirm_selection()?;
        Ok(prepared)
    }

    pub(super) fn confirm_selection(&mut self) -> Result<(), String> {
        if self.client.is_observing() || !crate::session_commands::native_picker(&self.profile) { return Ok(()); }
        let session_id = self.profile.session.id.clone();
        if session_id.is_empty() { return Err("Prepared session has no exact identity".into()); }
        let response = self.client.request_bootstrap(ox_protocol::ui::Intent::ConfirmSessionSelection {
            session_id: session_id.clone(),
        }).map_err(|error| format!("Selection persistence is uncertain: {error}; inspect the current selection before retrying"))?;
        if response["success"] != true {
            return Err(response["error"].as_str().unwrap_or("Native session selection was not accepted").into());
        }
        if response["data"]["preferenceStatus"] == "unconfirmed" {
            self.transcript.show_warning("Session selected. Saving this choice could not be confirmed; the next launch may reopen another session.");
        }
        Ok(())
    }

    pub(super) fn unattached(runtime_bin: &Path, mut transcript: Transcript) -> Self {
        let cwd = std::env::current_dir()
            .map(|dir| dir.to_string_lossy().into_owned())
            .unwrap_or_default();
        let client = RuntimeClient::unattached(cwd);
        let profile = client.profile().clone();
        transcript.set_unattached();
        let catalog = plugins::Catalog::default();
        let commands = slash::command_items(&catalog, &profile);
        Self {
            client,
            profile,
            transcript,
            catalog,
            commands,
            history: History {
                entries: Vec::new(),
                index: None,
                draft: String::new(),
                ..Default::default()
            },
            paged: None,
            runtime_bin: runtime_bin.to_path_buf(),
        }
    }
}

pub(super) struct RecordedSession {
    client: RuntimeClient,
    catalog: plugins::Catalog,
    runtime_bin: PathBuf,
    replies: Vec<serde_json::Value>,
    stats: serde_json::Value,
    history: crate::history::PreparedHistory,
    activity: Option<serde_json::Value>,
    inflight: Vec<serde_json::Value>,
    appearance: Appearance,
}

struct Appearance {
    theme: crate::ui::syntax::CodeTheme,
    hide_thinking: bool,
    mermaid: String,
    math: bool,
    padding: usize,
    tool_limit: crate::settings::ToolOutputLimit,
    output_format: String,
    output_view: String,
    cache_notices: bool,
    header: Option<Vec<String>>,
    resources: Option<Vec<String>>,
    model_scope: Option<String>,
    trust_warning: bool,
}
impl Appearance {
    fn read(profile: &ox_protocol::ui::HostProfile, catalog: &plugins::Catalog) -> Self {
        let quiet = crate::settings::quiet_startup();
        let scope = if !quiet && profile.has(Capability::Model) {
            crate::settings::enabled_models()
                .filter(|ids| !ids.is_empty())
                .map(|ids| format!("Model scope: {} (Ctrl+P to cycle)", ids.join(", ")))
        } else {
            None
        };
        Self {
            theme: crate::settings::code_theme(),
            hide_thinking: crate::settings::hide_thinking(),
            mermaid: crate::settings::mermaid_mode(),
            math: crate::settings::math_rendering(),
            padding: crate::settings::output_pad(),
            tool_limit: crate::settings::tool_output_limit(),
            output_format: crate::settings::output_format(),
            output_view: crate::settings::output_view(),
            cache_notices: crate::settings::show_cache_miss_notices(),
            header: (!quiet).then(|| crate::hotkeys::header_lines(false, profile, None)),
            resources: (!quiet && profile.has(Capability::Resources))
                .then(|| plugins::startup_resource_lines(catalog, false, crate::editorial::is_ox(profile))),
            model_scope: scope,
            trust_warning: profile.has(Capability::Trust)
                && crate::trust::untrusted_warning_needed(Path::new(&profile.session.cwd)),
        }
    }
}
impl RecordedSession {
    fn load(runtime_bin: &Path, client: RuntimeClient) -> Result<Self, String> {
        let runtime_bin = crate::runtime_bin_for_host(
            &client.profile().host.name,
            &crate::settings::hosts(),
            runtime_bin,
            std::env::var_os("OX_RUNTIME_BIN").is_some_and(|value| !value.is_empty()),
        );
        Self::load_selected_executable(&runtime_bin, client)
    }

    fn load_selected_executable(runtime_bin: &Path, mut client: RuntimeClient) -> Result<Self, String> {
        use ox_protocol::ui::Intent;
        #[cfg(unix)]
        if !client.supports_interactive_view() {
            return Err("Host has no persistent socket; use --once for stdio-only hosts".into());
        }
        let profile = client.profile().clone();
        let runtime_bin = runtime_bin.to_path_buf();
        let snapshot = if !client.is_observing() && profile.has(Capability::BootstrapSnapshot) {
            let response = client.request_bootstrap(Intent::GetBootstrap)?;
            let data = &response["data"];
            match serde_json::from_value::<ox_protocol::ui::CanonicalFrontier>(data["frontier"].clone()) {
                Ok(frontier) if response["success"] == true => {
                    let history = crate::history::PreparedHistory::from_snapshot_tree(&data["history"]);
                    let (mut messages, tools) = history.snapshot_keys();
                    let inflight: Vec<serde_json::Value> = data["inflightMessages"].as_array().into_iter().flatten()
                        .filter(|entry| entry["messageId"].as_str().is_some_and(|id| !id.is_empty()))
                        .cloned().collect();
                    for entry in &inflight {
                        if let Some(id) = entry["messageId"].as_str() {
                            messages.insert(id.into());
                        }
                    }
                    let state = serde_json::json!({
                        "type":"response", "command":"get_state", "success":true, "data":data["state"]
                    });
                    let stats = serde_json::json!({
                        "type":"response", "command":"get_session_stats", "success":true, "data":data["stats"]
                    });
                    client.install_snapshot_frontier(frontier, messages, tools);
                    Some((state, stats, history, data["state"].clone(), inflight))
                }
                _ => None,
            }
        } else {
            None
        };
        let state = match &snapshot {
            Some((state, ..)) => state.clone(),
            None => client.request_bootstrap(Intent::GetState)?,
        };
        let mut replies = vec![state];
        for (capability, intent) in [
            (Capability::Model, Intent::GetAvailableModels { refresh: false }),
            (Capability::Thinking, Intent::GetAvailableThinkingLevels),
        ] {
            if profile.has(capability) && (!client.is_observing() || capability == Capability::Model) {
                replies.push(client.request_bootstrap(intent)?);
            }
        }
        let (stats, history, activity, inflight) = match snapshot {
            Some((_, stats, history, activity, inflight)) => (stats, history, Some(activity), inflight),
            None => (
                client.request_bootstrap(Intent::GetSessionStats)?,
                crate::history::prepare(&mut client, &profile)?,
                replies[0].get("data").cloned(),
                Vec::new(),
            ),
        };
        let catalog = plugins::scan_painter();
        let appearance = Appearance::read(&profile, &catalog);
        client.check_preparation()?;
        Ok(Self {
            client,
            catalog,
            runtime_bin,
            replies,
            stats,
            history,
            activity,
            inflight,
            appearance,
        })
    }
    pub(super) fn materialize(self) -> Result<PreparedSession, String> {
        self.client.check_preparation()?;
        let profile = self.client.profile().clone();
        let mut transcript = Transcript::default();
        transcript.set_code_theme(self.appearance.theme);
        transcript.hide_thinking = self.appearance.hide_thinking;
        transcript.mermaid_mode = self.appearance.mermaid;
        transcript.math_source = !self.appearance.math;
        transcript.output_pad = self.appearance.padding;
        transcript.tool_output_limit = self.appearance.tool_limit;
        transcript.output_format = self.appearance.output_format;
        transcript.output_view = self.appearance.output_view;
        transcript.show_cache_miss = self.appearance.cache_notices;
        for response in self.replies {
            transcript.apply_response(&response);
        }
        if let Some(header) = self.appearance.header {
            transcript.replace_header(header);
        }
        if let Some(scope) = self.appearance.model_scope {
            transcript.record([scope]);
        }
        if let Some(resources) = self.appearance.resources {
            transcript.replace_resources(resources);
        }
        transcript.set_host(&profile);
        paint_tmux_warning(&mut transcript);
        crate::trust::paint_untrusted_observation(&mut transcript, self.appearance.trust_warning);
        let paged = self.history.apply(&mut transcript);
        if self
            .stats
            .get("success")
            .and_then(serde_json::Value::as_bool)
            != Some(false)
        {
            if let Some(data) = self.stats.get("data") {
                transcript.ingest_stats(&ox_protocol::ui::SessionStatsData::from_value(data));
            }
        }
        for entry in self.inflight {
            transcript.apply(&serde_json::json!({"type":"message_start", "message":entry["message"]}));
            transcript.apply(&serde_json::json!({"type":"message_update", "message":entry["message"]}));
        }
        if let Some(activity) = self.activity {
            transcript.restore_snapshot_activity(&activity);
        }
        let commands = slash::command_items(&self.catalog, &profile);
        let mut history = History {
            entries: Vec::new(),
            index: None,
            draft: String::new(),
            ..Default::default()
        };
        for text in transcript.take_replay_users() {
            history.push(&text);
        }
        Ok(PreparedSession {
            client: self.client,
            profile,
            transcript,
            catalog: self.catalog,
            commands,
            history,
            paged,
            runtime_bin: self.runtime_bin,
        })
    }
}

pub(super) enum SelectionTarget {
    Observe { path: PathBuf },
    Attach {
        path: PathBuf,
    },
    New {
        bin: PathBuf,
        cwd: Option<PathBuf>,
        launch: Option<crate::fresh_startup::Launch>,
    },
    Reopen {
        bin: PathBuf,
        session: String,
    },
    Continue {
        bin: PathBuf,
        session: String,
        row: Option<crate::sidebar::SessionId>,
    },
    Remote {
        transport: Receiver<Result<crate::terminal_source::RemoteOxTransport, String>>,
        session: crate::sidebar::SessionId,
        source: Option<(String, String)>,
    },
}
pub(super) struct Selection {
    control: crate::rpc::Preparation,
    result: Receiver<Result<RecordedSession, String>>,
}
impl Selection {
    pub(super) fn begin(
        target: SelectionTarget,
        runtime_bin: PathBuf,
        cleanup: crate::rpc::Cleanup,
        session_view: bool,
    ) -> Self {
        let control = crate::rpc::Preparation::with_cleanup(None, cleanup);
        let worker_control = control.clone();
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let outcome = (|| {
                let connect = if session_view { RuntimeClient::connect_session_prepared } else { RuntimeClient::connect_prepared };
                let (client, selected_bin) = match target {
                    SelectionTarget::Observe { path } => {
                        (RuntimeClient::observe_prepared(&path, worker_control.clone())?, None)
                    }
                    SelectionTarget::Attach { path } => {
                        (connect(&path, worker_control.clone())?, None)
                    }
                    SelectionTarget::New { bin, cwd, launch } => {
                        let client = if let Some(launch) = &launch {
                            RuntimeClient::spawn_fresh_root_prepared(&bin, launch, worker_control.clone())?
                        } else {
                            RuntimeClient::spawn_root_prepared_in(&bin, &[], cwd.as_deref(), worker_control.clone())?
                        };
                        (client, Some(bin))
                    },
                    SelectionTarget::Reopen { bin, session } => {
                        let args = ["--session".to_string(), session.clone()];
                        loop {
                            let opened = match crate::live::writer_root(&session) {
                                Ok(Some(owner)) => connect(Path::new(&owner.socket_path), worker_control.clone())
                                    .map(|client| (client, None)),
                                Ok(None) => RuntimeClient::spawn_root_prepared(&bin, &args, worker_control.clone())
                                    .map(|client| (client, Some(bin.clone()))),
                                Err(error) => Err(error),
                            };
                            match opened {
                                Ok(opened) => break opened,
                                Err(error) => {
                                    worker_control.check().map_err(|_| error)?;
                                    std::thread::sleep(Duration::from_millis(500));
                                }
                            }
                        }
                    },
                    SelectionTarget::Continue { bin, session, .. } => {
                        let session = crate::sessions::holding_conversation(&session)
                            .map_or(session, |journal| journal.to_string_lossy().into_owned());
                        let holder = |control: crate::rpc::Preparation| -> Result<Option<RuntimeClient>, String> {
                            crate::live::writer_root(&session)?
                                .map(|owner| connect(Path::new(&owner.socket_path), control))
                                .transpose()
                        };
                        match holder(worker_control.clone())? {
                            Some(client) => (client, None),
                            None => match RuntimeClient::spawn_root_prepared(&bin, &["--session".to_string(), session.clone()], worker_control.clone()) {
                                Ok(client) => (client, Some(bin)),
                                Err(error) if error.contains(ox_protocol::session::LIVE_WRITER_REFUSAL) =>
                                    (holder(worker_control.clone())?.ok_or(error)?, None),
                                Err(error) => return Err(error),
                            },
                        }
                    },
                    SelectionTarget::Remote { transport, .. } => {
                        let remote = loop {
                            match transport.recv_timeout(Duration::from_millis(50)) {
                                Ok(result) => break result?,
                                Err(mpsc::RecvTimeoutError::Timeout) => worker_control.check()?,
                                Err(mpsc::RecvTimeoutError::Disconnected) => {
                                    return Err("Remote OX bridge ended before opening".into());
                                }
                            }
                        };
                        (RuntimeClient::from_remote(remote)?, None)
                    },
                };
                let prepared = match selected_bin {
                    Some(bin) => RecordedSession::load_selected_executable(&bin, client)?,
                    None => RecordedSession::load(&runtime_bin, client)?,
                };
                worker_control.check()?;
                Ok(prepared)
            })();
            let _ = tx.send(outcome);
        });
        Self { control, result }
    }
    pub(super) fn poll(&self) -> Option<Result<RecordedSession, String>> {
        match self.result.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("selection worker ended".into())),
        }
    }
}
impl Drop for Selection {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

const ROOTS_LIVE: Duration = Duration::from_millis(500);
const ROOTS_QUIET: Duration = Duration::from_secs(30);

pub(super) struct RootSnapshot {
    requests: mpsc::SyncSender<()>,
    results: Receiver<(Result<crate::live::Listing, String>, bool)>,
    latest: Vec<crate::live::LiveRoot>,
    next: Instant,
    pending: bool,
    moved: std::sync::Arc<std::sync::atomic::AtomicBool>,
    watched: bool,
    wake: std::sync::Arc<std::sync::Mutex<Option<crate::terminal_source::Wake>>>,
    owed: bool,
}
impl RootSnapshot {
    pub(super) fn new() -> Self { Self::with(crate::live::survey) }

    fn with(survey: impl Fn() -> Result<crate::live::Listing, String> + Send + 'static) -> Self {
        let (requests, rx) = mpsc::sync_channel(1);
        let (tx, results) = mpsc::sync_channel(1);
        let moved = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let marked = moved.clone();
        let wake: std::sync::Arc<std::sync::Mutex<Option<crate::terminal_source::Wake>>> = Default::default();
        let (changed, landed) = (wake.clone(), wake.clone());
        std::thread::spawn(move || {
            let mut watches = crate::file_watches::Watches::new("ox-root-sockets", ROOTS_LIVE,
                std::sync::Arc::new(move || {
                    marked.store(true, std::sync::atomic::Ordering::Release);
                    let wake = changed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                    if let Some(wake) = wake { wake(); }
                }));
            while rx.recv().is_ok() {
                let result = survey();
                if let Ok(listing) = &result { watches.track(listing.inputs.iter().cloned().collect()); }
                if tx.send((result, watches.complete())).is_err() {
                    break;
                }
                let wake = landed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                if let Some(wake) = wake { wake(); }
            }
        });
        Self {
            requests,
            results,
            latest: Vec::new(),
            next: Instant::now(),
            pending: false,
            moved,
            wake,
            watched: false,
            owed: false,
        }
    }
    pub(super) fn set_wake(&mut self, wake: crate::terminal_source::Wake) {
        *self.wake.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(wake);
    }
    pub(super) fn poll(&mut self) -> Option<String> {
        let mut error = None;
        if let Ok((result, watched)) = self.results.try_recv() {
            self.pending = false;
            self.watched = watched;
            match result {
                Ok(listing) => self.latest = listing.roots,
                Err(message) => error = Some(message),
            }
            self.next = self.next.min(Instant::now() + self.cadence());
        }
        if self.moved.swap(false, std::sync::atomic::Ordering::AcqRel) { self.owed = true; }
        if !self.pending && (self.owed || Instant::now() >= self.next) {
            self.pending = self.requests.try_send(()).is_ok();
            if self.pending { self.owed = false; }
            self.next = Instant::now() + self.cadence();
        }
        error
    }
    fn cadence(&self) -> Duration {
        if self.latest.is_empty() && self.watched { ROOTS_QUIET } else { ROOTS_LIVE }
    }
    pub(super) fn rows(&self) -> Vec<crate::live::LiveRoot> {
        self.latest.clone()
    }
}


