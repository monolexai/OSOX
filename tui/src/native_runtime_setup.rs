use crate::{
    login::{self, AuthTarget},
    rpc::RuntimeClient,
    runtime_setup::*,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

const QUERY_SECONDS: u64 = 10;

pub(crate) fn is_private_setup_event(event: &serde_json::Value) -> bool {
    event["id"]
        .as_str()
        .is_some_and(|id| id.starts_with("setup_auth_"))
        || (event["type"] == "response" && event["command"] == "auth_context")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeHandoffExit {
    Returned,
    Cancelled,
    Failed,
    Unknown,
}

#[derive(Clone)]
pub(crate) struct NativeAuthHandoff {
    id: String,
    selected: Selected,
    provider: String,
    api_key: bool,
    logout: bool,
    used: Arc<AtomicBool>,
}

impl NativeAuthHandoff {
    pub(crate) fn run(
        &self,
        release: impl FnOnce(),
    ) -> Result<NativeHandoffExit, login::AuthTerminalError> {
        if self.used.swap(true, Ordering::AcqRel) {
            return Err(login::AuthTerminalError {
                message: "This native authentication handoff was already used".into(),
                terminal_restored: true,
            });
        }
        if self.logout {
            login::spawn_logout_in_terminal(
                &self.selected.runtime_bin,
                Some(&self.provider),
                Some(&self.selected.target),
                release,
            )
            .map(|code| {
                if code == 0 {
                    NativeHandoffExit::Returned
                } else {
                    NativeHandoffExit::Failed
                }
            })
        } else {
            login::spawn_login_in_terminal(
                &self.selected.runtime_bin,
                Some(&self.provider),
                self.api_key,
                Some(&self.selected.target),
                release,
            )
            .map(|(status, _)| match login::classify_status(&status) {
                login::AuthExit::Success => NativeHandoffExit::Returned,
                login::AuthExit::Cancelled => NativeHandoffExit::Cancelled,
                login::AuthExit::Failed => NativeHandoffExit::Failed,
            })
        }
    }
}

#[derive(Clone)]
struct Selected {
    target: AuthTarget,
    route: AuthTarget,
    owner_epoch: String,
    needs_context: bool,
    context_ready: bool,
    runtime_bin: PathBuf,
    runtime: String,
    label: String,
    scope: String,
    binding: RuntimeSetupBinding,
}

#[derive(Clone)]
enum Action {
    Refresh,
    Login { provider: String, api_key: bool },
    Logout { provider: String },
    ConfirmLogout { provider: String },
}

struct Inventory {
    providers: Result<Vec<(String, String, String)>, String>,
    stored: Result<Vec<(String, String, String)>, String>,
}

struct Pending {
    binding: RuntimeSetupBinding,
    receiver: mpsc::Receiver<Inventory>,
}

struct PendingCapture {
    id: String,
    deadline: Option<Instant>,
}

pub(crate) struct NativeOxSetup {
    selected: Option<Selected>,
    catalog: RuntimeSetupCatalog,
    actions: BTreeMap<String, Action>,
    pending: Option<Pending>,
    queued: Option<Selected>,
    capture_pending: Option<PendingCapture>,
    pending_request: Option<RuntimeSetupRequest>,
    ready_handoff: Option<NativeAuthHandoff>,
    handoff: Option<NativeAuthHandoff>,
    revision: u64,
    changed: bool,
}

impl NativeOxSetup {
    pub(crate) fn new() -> Self {
        Self {
            selected: None,
            catalog: RuntimeSetupCatalog::default(),
            actions: BTreeMap::new(),
            pending: None,
            queued: None,
            capture_pending: None,
            pending_request: None,
            ready_handoff: None,
            handoff: None,
            revision: 0,
            changed: false,
        }
    }

    pub(crate) fn capture(
        &mut self,
        client: &mut RuntimeClient,
        runtime_bin: &Path,
    ) -> Result<(), String> {
        let profile = client.profile();
        let native = matches!(
            (profile.host.name.as_str(), profile.host.generation.as_str()),
            ("ox-runtime", "v0") | ("oxv1-client", "v1")
        );
        if client.is_unattached() || !native {
            return self
                .unavailable("The selected runtime does not expose native OX authentication");
        }
        #[cfg(unix)]
        let socket = client.socket_path().is_some();
        #[cfg(not(unix))]
        let socket = false;
        let needs_context =
            !socket && profile.host.name == "ox-runtime" && profile.host.generation == "v0";
        let runtime = format!("native:{}:{}", profile.host.name, profile.host.generation);
        let label = format!("OX {}", profile.host.generation);
        let scope = format!("{} / {}", profile.host.name, profile.session.id);
        let route = match AuthTarget::from_client_route(client) {
            Some(target) => target,
            None => {
                return self
                    .unavailable("The selected runtime's authentication route is unavailable")
            }
        };
        let same = self.selected.as_ref().is_some_and(|selected| {
            selected.route == route
                && selected.runtime_bin == runtime_bin
                && selected.owner_epoch == client.auth_owner_epoch()
        });
        if !same {
            self.capture_pending = None;
            self.queued = None;
            self.pending_request = None;
            self.ready_handoff = None;
            self.actions.clear();
            self.selected = Some(Selected {
                target: route.clone(),
                route,
                owner_epoch: client.auth_owner_epoch().to_owned(),
                needs_context,
                context_ready: !needs_context,
                runtime_bin: runtime_bin.to_owned(),
                runtime,
                label,
                scope,
                binding: RuntimeSetupBinding {
                    id: format!("native-ox:{}", uuid::Uuid::new_v4()),
                    epoch: uuid::Uuid::new_v4().to_string(),
                },
            });
            self.publish(None, "Refresh to read stored credential inventory");
        }
        if needs_context {
            if self
                .capture_pending
                .as_ref()
                .is_some_and(|pending| pending.deadline.is_some())
            {
                return Ok(());
            }
            let id = match client.begin_auth_context() {
                Ok(id) => id,
                Err(_) => {
                    return self.unavailable(
                        "The selected native authentication context could not be requested",
                    )
                }
            };
            let selected = self.selected.as_mut().expect("selected capture owner");
            selected.context_ready = false;
            self.capture_pending = Some(PendingCapture {
                id,
                deadline: Some(Instant::now() + Duration::from_secs(5)),
            });
            self.catalog.busy = true;
            if let Some(panel) = &mut self.catalog.panel {
                panel.busy = true;
            }
            self.changed = true;
        }
        Ok(())
    }

    fn unavailable(&mut self, reason: &str) -> Result<(), String> {
        self.selected = None;
        self.capture_pending = None;
        self.pending_request = None;
        self.ready_handoff = None;
        self.queued = None;
        self.actions.clear();
        self.catalog = RuntimeSetupCatalog {
            notice: reason.into(),
            ..Default::default()
        };
        self.changed = true;
        Err(reason.into())
    }

    pub(crate) fn catalog(&self) -> RuntimeSetupCatalog {
        self.catalog.clone()
    }

    pub(crate) fn capture_for_request(
        &mut self,
        request: &RuntimeSetupRequest,
        client: &mut RuntimeClient,
        runtime_bin: &Path,
    ) -> Result<(), String> {
        if let RuntimeSetupRequest::QueryOperation { id } = request {
            let handoff = self
                .handoff
                .as_ref()
                .filter(|handoff| &handoff.id == id)
                .cloned()
                .ok_or("The original native authentication handoff is unavailable")?;
            if !handoff.selected.needs_context {
                return Ok(());
            }
            if client.auth_owner_epoch() != handoff.selected.owner_epoch {
                return Err("The original stdio authentication owner is no longer available; its result remains unknown".into());
            }
            return self.capture(client, &handoff.selected.runtime_bin);
        }
        self.capture(client, runtime_bin)
    }

    pub(crate) fn owns_binding(&self, binding: &RuntimeSetupBinding) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|selected| &selected.binding == binding)
            || self
                .handoff
                .as_ref()
                .is_some_and(|handoff| &handoff.selected.binding == binding)
    }

    pub(crate) fn owns_request(&self, request: &RuntimeSetupRequest) -> bool {
        match request {
            RuntimeSetupRequest::MoreOperations { .. } => false,
            RuntimeSetupRequest::Open { runtime, .. } => {
                self.selected.as_ref().is_some_and(|selected| {
                    runtime
                        .as_ref()
                        .is_none_or(|runtime| runtime == &selected.runtime)
                })
            }
            RuntimeSetupRequest::Refresh { binding } | RuntimeSetupRequest::Detach { binding } => {
                binding.as_ref().map_or(self.selected.is_some(), |binding| {
                    self.owns_binding(binding)
                })
            }
            RuntimeSetupRequest::Invoke { binding, .. } => self.owns_binding(binding),
            RuntimeSetupRequest::QueryOperation { id } => self
                .handoff
                .as_ref()
                .is_some_and(|handoff| &handoff.id == id),
        }
    }

    pub(crate) fn begin(
        &mut self,
        request: RuntimeSetupRequest,
    ) -> Result<Option<NativeAuthHandoff>, String> {
        if !self.owns_request(&request) {
            return Err("This native setup binding is no longer selected".into());
        }
        if matches!(request, RuntimeSetupRequest::Detach { .. }) {
            self.pending_request = None;
            if self
                .actions
                .values()
                .any(|action| matches!(action, Action::ConfirmLogout { .. }))
            {
                self.publish(None, "Sign-out review cancelled; refresh the stored credential state before continuing");
            }
            return Ok(None);
        }
        if self.capture_pending.is_some() {
            if let RuntimeSetupRequest::Invoke {
                binding,
                values,
                ..
            } = &request
            {
                self.require_current(Some(binding))?;
                if !values.is_empty() {
                    return Err(
                        "Native OX authentication accepts input only in its native terminal".into(),
                    );
                }
            }
            self.pending_request = Some(request);
            return Ok(None);
        }
        match request {
            RuntimeSetupRequest::MoreOperations { .. } => return Err("This native facade does not expose a persistent operation journal".into()),
            RuntimeSetupRequest::Open { .. } => self.refresh_current()?,
            RuntimeSetupRequest::Refresh { binding } => {
                self.require_current(binding.as_ref())?;
                self.refresh_current()?;
            }
            RuntimeSetupRequest::Invoke {
                binding,
                action,
                values,
                ..
            } => {
                self.require_current(Some(&binding))?;
                let panel = self
                    .catalog
                    .panel
                    .as_ref()
                    .ok_or("Native setup is unavailable")?;
                if panel.operation.as_ref().is_some_and(|operation| operation.state == "handoff_pending") {
                    return Ok(None);
                }
                if !values.is_empty() {
                    return Err(
                        "Native OX authentication accepts input only in its native terminal".into(),
                    );
                }
                match self
                    .actions
                    .get(&action)
                    .cloned()
                    .ok_or("Native setup action is unavailable")?
                {
                    Action::Refresh => self.refresh_current()?,
                    Action::Logout { provider } => self.review_logout(&provider)?,
                    action => {
                        let (provider, api_key, logout) = match action {
                            Action::Login { provider, api_key } => (provider, api_key, false),
                            Action::ConfirmLogout { provider } => (provider, false, true),
                            Action::Refresh | Action::Logout { .. } => unreachable!(),
                        };
                        let selected = self
                            .selected
                            .as_ref()
                            .ok_or("Native setup is unavailable")?;
                        if selected.needs_context && !selected.context_ready {
                            return Err(
                                "Fresh context from the exact original stdio owner is required"
                                    .into(),
                            );
                        }
                        let handoff = NativeAuthHandoff {
                            id: format!("native-handoff:{}", uuid::Uuid::new_v4()),
                            selected: selected.clone(),
                            provider,
                            api_key,
                            logout,
                            used: Arc::new(AtomicBool::new(false)),
                        };
                        if let Some(selected) = &mut self.selected {
                            if selected.needs_context {
                                selected.context_ready = false;
                            }
                        }
                        self.handoff = Some(handoff.clone());
                        self.set_operation(
                            &handoff,
                            "handoff_pending",
                            "Continue in the native authentication terminal",
                        );
                        return Ok(Some(handoff));
                    }
                }
            }
            RuntimeSetupRequest::QueryOperation { id } => {
                let handoff = self
                    .handoff
                    .as_ref()
                    .filter(|handoff| handoff.id == id)
                    .cloned()
                    .ok_or("Native terminal handoff is unavailable")?;
                if handoff.selected.needs_context {
                    let selected = self
                        .selected
                        .clone()
                        .filter(|selected| selected.owner_epoch == handoff.selected.owner_epoch)
                        .ok_or("The original stdio authentication owner is no longer selected")?;
                    self.start_query(&selected)?;
                } else {
                    self.start_query(&handoff.selected)?;
                }
            }
            RuntimeSetupRequest::Detach { .. } => {
            }
        }
        Ok(None)
    }

    fn require_current(&self, binding: Option<&RuntimeSetupBinding>) -> Result<(), String> {
        let selected = self
            .selected
            .as_ref()
            .ok_or("Native setup is unavailable")?;
        if binding.is_some_and(|binding| binding != &selected.binding) {
            return Err("The original native setup owner is no longer selected".into());
        }
        Ok(())
    }

    fn refresh_current(&mut self) -> Result<(), String> {
        let selected = self.selected.clone().ok_or("Native setup is unavailable")?;
        self.start_query(&selected)
    }

    fn review_logout(&mut self, provider: &str) -> Result<(), String> {
        let selected = self
            .selected
            .as_ref()
            .ok_or("Native setup is unavailable")?;
        self.revision = self.revision.saturating_add(1);
        let key = format!("native-signout-review:{}", uuid::Uuid::new_v4());
        self.actions.clear();
        self.actions.insert(
            key.clone(),
            Action::ConfirmLogout {
                provider: provider.into(),
            },
        );
        self.actions
            .insert("native-refresh".into(), Action::Refresh);
        let panel = self
            .catalog
            .panel
            .as_mut()
            .ok_or("Native setup is unavailable")?;
        panel.revision = self.revision.to_string();
        panel.busy = false;
        panel.notice = "Review this shared native credential scope before applying sign-out".into();
        panel.rows = vec![
            RuntimeSetupRow {
                label: "Selected scope".into(),
                state: selected.scope.clone(),
                help: "The exact native runtime owns credential storage and sign-out".into(),
            },
            RuntimeSetupRow {
                label: "Provider".into(),
                state: provider.into(),
                help: "The native command removes this provider's stored credential in that scope"
                    .into(),
            },
            RuntimeSetupRow {
                label: "Other work using this credential".into(),
                state: "Could not check".into(),
                help: "This native interface does not report work that may share the credential"
                    .into(),
            },
        ];
        panel.actions = vec![
            RuntimeSetupAction {
                key,
                label: "Apply sign-out to this scope".into(),
                help: "Continue with the reviewed native sign-out target".into(),
                role: RuntimeSetupRole::SignOut,
                unavailable_reason: None,
                input: RuntimeSetupInput::None,
            },
            RuntimeSetupAction {
                key: "native-refresh".into(),
                label: "Cancel review and refresh".into(),
                help: "No sign-out has started".into(),
                role: RuntimeSetupRole::AccountStatus,
                unavailable_reason: None,
                input: RuntimeSetupInput::None,
            },
        ];
        self.catalog.revision = self.revision;
        self.catalog.notice = panel.notice.clone();
        self.catalog.busy = false;
        self.changed = true;
        Ok(())
    }

    fn start_query(&mut self, selected: &Selected) -> Result<(), String> {
        if selected.needs_context && !selected.context_ready {
            return Err("Fresh context from the exact original stdio owner is required".into());
        }
        if self.pending.as_ref().is_some_and(|pending| pending.binding == selected.binding) {
            self.queued = Some(selected.clone());
            if self
                .selected
                .as_ref()
                .is_some_and(|current| current.binding == selected.binding)
            {
                self.catalog.busy = true;
                if let Some(panel) = &mut self.catalog.panel {
                    panel.busy = true;
                }
                self.changed = true;
            }
            return Ok(());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let owner = selected.clone();
        std::thread::Builder::new()
            .name("native-ox-setup".into())
            .spawn(move || {
                let (inventory, owed) = read_inventory(&owner);
                let _ = sender.send(inventory);
                for mut child in owed.into_iter().flatten() { let _ = child.wait(); }
            })
            .map_err(|_| "Could not start the native credential inventory reader")?;
        self.pending = Some(Pending {
            binding: selected.binding.clone(),
            receiver,
        });
        if let Some(current) = self
            .selected
            .as_mut()
            .filter(|current| current.binding == selected.binding)
        {
            if current.needs_context {
                current.context_ready = false;
            }
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|current| current.binding == selected.binding)
        {
            self.catalog.busy = true;
            if let Some(panel) = &mut self.catalog.panel {
                panel.busy = true;
            }
            self.changed = true;
        }
        Ok(())
    }

    pub(crate) fn handoff_returned(
        &mut self,
        handoff: &NativeAuthHandoff,
        exit: NativeHandoffExit,
    ) {
        if self
            .handoff
            .as_ref()
            .is_none_or(|current| current.id != handoff.id)
        {
            return;
        }
        let (state, detail) = match exit {
            NativeHandoffExit::Returned => (
                "handoff_returned",
                "Native terminal returned; authentication completion is unconfirmed",
            ),
            NativeHandoffExit::Cancelled => (
                "handoff_cancelled",
                "Native terminal was interrupted; stored credential state will be read again",
            ),
            NativeHandoffExit::Failed => (
                "handoff_failed",
                "Native terminal failed; stored credential state will be read again",
            ),
            NativeHandoffExit::Unknown => (
                "handoff_unknown",
                "Native terminal result is unknown; stored credential state will be read again",
            ),
        };
        self.set_operation(handoff, state, detail);
        if handoff.selected.needs_context {
            if self
                .selected
                .as_ref()
                .is_some_and(|selected| selected.binding == handoff.selected.binding)
            {
                self.context_failure("The native terminal returned; fresh context from the exact original stdio owner is required");
            }
            return;
        }
        if self.start_query(&handoff.selected).is_err() {
            if let Some(panel) = self
                .catalog
                .panel
                .as_mut()
                .filter(|panel| panel.binding == handoff.selected.binding)
            {
                panel.notice =
                    "Native credential state could not be refreshed; query it again".into();
            }
        }
    }

    pub(crate) fn handoff_returned_for_client(
        &mut self,
        handoff: &NativeAuthHandoff,
        exit: NativeHandoffExit,
        client: &mut RuntimeClient,
        runtime_bin: &Path,
    ) {
        self.handoff_returned(handoff, exit);
        if !handoff.selected.needs_context {
            return;
        }
        if client.auth_owner_epoch() != handoff.selected.owner_epoch
            || runtime_bin != handoff.selected.runtime_bin
        {
            if self
                .selected
                .as_ref()
                .is_some_and(|selected| selected.binding == handoff.selected.binding)
            {
                self.context_failure("The original stdio authentication owner is no longer selected; its result remains unknown");
            }
            return;
        }
        if self.capture(client, runtime_bin).is_err() {
            return;
        }
        if let Some(selected) = &self.selected {
            self.pending_request = Some(RuntimeSetupRequest::Refresh {
                binding: Some(selected.binding.clone()),
            });
        }
    }

    pub(crate) fn on_event(&mut self, event: &serde_json::Value, client: &RuntimeClient) -> bool {
        let Some(id) = event["id"].as_str() else {
            return is_private_setup_event(event);
        };
        let ours = self
            .capture_pending
            .as_ref()
            .is_some_and(|pending| pending.id == id);
        if !ours {
            return is_private_setup_event(event);
        }
        self.capture_pending = None;
        if self.selected.as_ref().is_none_or(|selected| selected.owner_epoch != client.auth_owner_epoch())
            || event["type"] != "response"
            || event["command"] != "auth_context"
            || event["success"] != true
        {
            self.pending_request = None;
            self.context_failure("Could not read the selected runtime's authentication context");
            return true;
        }
        let target = match AuthTarget::from_client_with_context(client, &event["data"]) {
            Some(target) => target,
            None => {
                self.pending_request = None;
                self.context_failure(
                    "Fresh native authentication context is unavailable or malformed",
                );
                return true;
            }
        };
        let changed = self
            .selected
            .as_ref()
            .is_some_and(|selected| selected.target.store_address().is_some() && selected.target.store_address() != target.store_address());
        if let Some(selected) = &mut self.selected {
            selected.target = target;
            selected.context_ready = true;
            if changed {
                selected.binding = RuntimeSetupBinding {
                    id: format!("native-ox:{}", uuid::Uuid::new_v4()),
                    epoch: uuid::Uuid::new_v4().to_string(),
                };
            }
        }
        if changed {
            self.queued = None;
            self.pending = None;
            self.publish(None, "Native authentication custody changed; review the refreshed setup before authenticating");
        } else {
            let busy = self.pending.as_ref().is_some_and(|pending| {
                self.selected
                    .as_ref()
                    .is_some_and(|selected| selected.binding == pending.binding)
            });
            self.catalog.busy = busy;
            if let Some(panel) = &mut self.catalog.panel {
                panel.busy = busy;
            }
            self.changed = true;
        }
        if let Some(mut request) = self.pending_request.take() {
            if changed
                && matches!(
                    request,
                    RuntimeSetupRequest::Refresh { .. } | RuntimeSetupRequest::Open { .. }
                )
            {
                request = RuntimeSetupRequest::Refresh {
                    binding: self
                        .selected
                        .as_ref()
                        .map(|selected| selected.binding.clone()),
                };
            }
            match self.begin(request) {
                Ok(Some(handoff)) => self.ready_handoff = Some(handoff),
                Ok(None) => {}
                Err(reason) => self.context_failure(&reason),
            }
        }
        true
    }

    pub(crate) fn take_handoff(&mut self) -> Option<NativeAuthHandoff> {
        self.ready_handoff.take()
    }

    pub(crate) fn owes_response(&self) -> bool {
        self.capture_pending.is_some() || self.pending.is_some() || self.ready_handoff.is_some()
    }

    fn context_failure(&mut self, reason: &str) {
        self.catalog.busy = false;
        self.catalog.notice = reason.into();
        if let Some(panel) = &mut self.catalog.panel {
            panel.busy = false;
            panel.notice = reason.into();
            if let Some(operation) = &mut panel.operation {
                if operation.state == "handoff_pending" {
                    operation.state = "handoff_unknown".into();
                }
            }
        }
        self.changed = true;
    }

    fn set_operation(&mut self, handoff: &NativeAuthHandoff, state: &str, detail: &str) {
        if let Some(panel) = self
            .catalog
            .panel
            .as_mut()
            .filter(|panel| panel.binding == handoff.selected.binding)
        {
            panel.operation = Some(RuntimeSetupOperation {
                id: handoff.id.clone(),
                label: "Native terminal handoff (local observation)".into(),
                state: state.into(),
                detail: detail.into(),
            });
            self.changed = true;
        }
    }

    pub(crate) fn poll(&mut self) -> Option<RuntimeSetupCatalog> {
        if let Some(capture) = &mut self.capture_pending {
            if capture.deadline.is_some_and(|deadline| deadline <= Instant::now()) {
                capture.deadline = None;
                self.catalog.notice = "Waiting for the selected runtime's authentication context".into();
                if let Some(panel) = &mut self.catalog.panel {
                    panel.notice = self.catalog.notice.clone();
                }
                self.changed = true;
            }
        }
        let result = self
            .pending
            .as_ref()
            .and_then(|pending| match pending.receiver.try_recv() {
                Ok(inventory) => Some(Ok(inventory)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Native credential inventory reader stopped".to_owned()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = result {
            let pending = self.pending.take().expect("received from a pending query");
            if self
                .selected
                .as_ref()
                .is_some_and(|selected| selected.binding == pending.binding)
            {
                match result {
                    Ok(Inventory { providers: Err(reason), stored: Err(_) }) | Err(reason) => self.publish(None, &reason),
                    Ok(inventory) => self.publish(Some(inventory), "Stored credential inventory only; account identity and credential validity are not reported by this native interface"),
                }
            }
        }
        if self.pending.is_none() {
            if let Some(queued) = self.queued.take() {
                if self.start_query(&queued).is_err() {
                    if self
                        .selected
                        .as_ref()
                        .is_some_and(|selected| selected.binding == queued.binding)
                    {
                        self.publish(None, "Native credential inventory reader could not start");
                    }
                }
            }
        }
        if std::mem::take(&mut self.changed) {
            Some(self.catalog())
        } else {
            None
        }
    }

    fn publish(&mut self, inventory: Option<Inventory>, notice: &str) {
        let Some(selected) = &self.selected else {
            return;
        };
        self.revision = self.revision.saturating_add(1);
        self.actions.clear();
        let mut actions = vec![RuntimeSetupAction {
            key: "native-refresh".into(),
            label: "Refresh stored credential state".into(),
            help: "Read this exact native owner's provider inventory".into(),
            role: RuntimeSetupRole::AccountStatus,
            unavailable_reason: None,
            input: RuntimeSetupInput::None,
        }];
        self.actions
            .insert("native-refresh".into(), Action::Refresh);
        let mut rows = Vec::new();
        if let Some(inventory) = inventory {
            let no_providers = Vec::new();
            let providers = inventory.providers.as_ref().unwrap_or(&no_providers);
            if let Err(reason) = &inventory.providers {
                rows.push(RuntimeSetupRow { label: "Provider choices".into(), state: "Unknown".into(), help: reason.clone() });
            }
            let no_stored = Vec::new();
            let stored_rows = inventory.stored.as_ref().unwrap_or(&no_stored);
            if let Err(reason) = &inventory.stored {
                rows.push(RuntimeSetupRow { label: "Stored credential state".into(), state: "Unknown".into(), help: reason.clone() });
            }
            for (provider, label, kind) in providers {
                let stored = stored_rows.iter().any(|(id, _, stored_kind)| {
                    id == login::catalog_provider(provider) && stored_kind == kind
                });
                let state = if inventory.stored.is_err() { "Stored credential state unknown" }
                    else if stored { "Stored credential present" } else { "No stored credential reported" };
                rows.push(RuntimeSetupRow { label: format!("{label} ({kind})"), state: state.into(),
                    help: if kind == "ambient" { "Ambient credentials are resolved by the native owner and are not represented by stored inventory" } else { "This inventory does not validate credentials or identify an account" }.into() });
                let key = format!("native-login:{provider}:{kind}");
                self.actions.insert(
                    key.clone(),
                    Action::Login {
                        provider: provider.clone(),
                        api_key: kind == "api_key",
                    },
                );
                actions.push(RuntimeSetupAction {
                    key,
                    label: format!("Authenticate {label} ({kind})"),
                    help: "Continue in the selected owner's native authentication terminal".into(),
                    role: RuntimeSetupRole::Authenticate,
                    unavailable_reason: None,
                    input: RuntimeSetupInput::None,
                });
            }
            for (provider, label, kind) in stored_rows {
                let key = format!("native-logout:{provider}:{kind}");
                self.actions.insert(
                    key.clone(),
                    Action::Logout {
                        provider: provider.clone(),
                    },
                );
                actions.push(RuntimeSetupAction {
                    key,
                    label: format!("Sign out {label}"),
                    help: "Use the selected owner's native sign-out command".into(),
                    role: RuntimeSetupRole::SignOut,
                    unavailable_reason: None,
                    input: RuntimeSetupInput::None,
                });
            }
        } else {
            rows.push(RuntimeSetupRow {
                label: "Stored credential state".into(),
                state: "Unknown".into(),
                help: notice.into(),
            });
        }
        let operation = self
            .catalog
            .panel
            .as_ref()
            .filter(|panel| panel.binding == selected.binding)
            .and_then(|panel| panel.operation.clone());
        self.catalog = RuntimeSetupCatalog { revision: self.revision, scope: selected.scope.clone(), busy: false, notice: notice.into(),
            runtimes: vec![RuntimeSetupRuntime { key: selected.runtime.clone(), label: selected.label.clone(), state: "Native owner".into(),
                help: "Authentication uses this selected runtime's configured executable and custody context".into(), ..Default::default() }],
            panel: Some(RuntimeSetupPanel { binding: selected.binding.clone(), revision: self.revision.to_string(), runtime: selected.runtime.clone(),
                label: selected.label.clone(), scope: selected.scope.clone(), notice: notice.into(), busy: false, protected_input: false, rows, sections: vec![], actions, operation }), recent_operations: vec![], recent_cursor: None, operation: None };
        self.changed = true;
    }
}

fn read_inventory(selected: &Selected) -> (Inventory, [Option<std::process::Child>; 2]) {
    let (providers, providers_child) = query(selected, "providers");
    let (stored, stored_child) = query(selected, "logged-in");
    (Inventory { providers, stored }, [providers_child, stored_child])
}

type Query = (Result<Vec<(String, String, String)>, String>, Option<std::process::Child>);

fn query(selected: &Selected, verb: &str) -> Query {
    use std::{io::BufReader, process::Stdio};
    let mut command = login::auth_command(&selected.runtime_bin, verb, Some(&selected.target));
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return (Err("Native credential inventory could not start".into()), None),
    };
    let output = child.stdout.take().expect("piped inventory output");
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(parse_inventory(BufReader::new(output)));
    });
    let deadline = Instant::now() + Duration::from_secs(QUERY_SECONDS);
    let result = match receiver.recv_timeout(Duration::from_secs(QUERY_SECONDS)) {
        Ok(Ok(rows)) => loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break Ok(rows),
                Ok(Some(_)) => break Err("Native credential inventory is unavailable".into()),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                _ => break Err("Native credential inventory timed out".into()),
            }
        },
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("Native credential inventory timed out".into()),
    };
    if result.is_err() && matches!(child.try_wait(), Ok(None)) {
        #[cfg(unix)]
        {
            let pid = nix::unistd::Pid::from_raw(child.id() as i32);
            let _ = nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL);
        }
        let _ = child.kill();
    }
    match child.try_wait() {
        Ok(Some(_)) => (result, None),
        _ => (result, Some(child)),
    }
}

fn parse_inventory(input: impl std::io::BufRead) -> Result<Vec<(String, String, String)>, String> {
    let mut rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut malformed = false;
    for line in input.split(b'\n') {
        let line = line.map_err(|_| "Native credential inventory could not be read")?;
        let Ok(text) = std::str::from_utf8(&line) else {
            malformed = true;
            continue;
        };
        let text = text.strip_suffix('\r').unwrap_or(text);
        if text.is_empty() { continue; }
        let mut fields = text.split('\t');
        let parsed = match (fields.next(), fields.next(), fields.next()) {
            (Some(id), Some(label), Some(kind @ ("oauth" | "api_key" | "ambient")))
                if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    && !label.is_empty() && !label.chars().any(char::is_control) => (id, label, kind),
            _ => {
                malformed = true;
                continue;
            }
        };
        let (id, label, kind) = parsed;
        if seen.insert((id.to_owned(), kind.to_owned())) {
            rows.push((id.to_owned(), label.to_owned(), kind.to_owned()));
        }
    }
    if malformed && rows.is_empty() { return Err("Native credential inventory is malformed".into()); }
    Ok(rows)
}

