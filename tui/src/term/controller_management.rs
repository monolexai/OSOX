use super::*;
use crate::management::{ActionKind, Center, DetailSource, DraftKey, Query, Snapshot};
#[path = "controller_management_role.rs"]
mod role_flow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ActionToken {
    Runtime(String),
    Source(crate::sidebar::PendingToken),
}
impl From<String> for ActionToken { fn from(id: String) -> Self { Self::Runtime(id) } }
impl From<&str> for ActionToken { fn from(id: &str) -> Self { Self::Runtime(id.into()) } }
impl ActionToken {
    fn matches_runtime(&self, id: Option<&str>) -> bool {
        matches!(self, Self::Runtime(expected) if Some(expected.as_str()) == id)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum ActionRoute { Runtime, Source { owner: String } }

#[derive(Default)]
struct Confirmation {
    painted: bool,
    inspecting: bool,
    scroll: usize,
    page_rows: usize,
    limit: usize,
}
impl Confirmation {
    fn page(&mut self, down: bool) {
        self.scroll = if down { self.scroll.saturating_add(self.page_rows).min(self.limit) }
            else { self.scroll.saturating_sub(self.page_rows) };
    }
    fn rows(&mut self, action: &crate::management::Action, route: Option<&ActionRoute>, draft: &str, notice: &str, width: usize, height: usize) -> Vec<String> {
        let title = if self.inspecting { "Action target".into() } else { format!("Confirm {:?}", action.action) };
        let mut lines = vec![format!("Owner: {}", action.target.owner), format!("Provider: {}", action.target.provider),
            format!("Flavor: {}", action.target.flavor), format!("Session: {}", action.target.session_id),
            format!("Generation: {}", action.expected_generation.as_deref().unwrap_or("unknown")),
            format!("Turn: {}", action.expected_turn_id.as_deref().unwrap_or("none")),
            match route { Some(ActionRoute::Source { owner }) => format!("Control owner: {owner}"), _ => "Control owner: current runtime".into() }];
        if let Some(operation) = &action.target_operation_id { lines.push(format!("Operation  {operation}")); }
        if let Some(continuation) = &action.continuation {
            lines.push(format!("Resume operation {} · execution {} · boot {} · revision {}",
                continuation.operation_id, continuation.execution_id, continuation.boot, continuation.revision));
        }
        if let Some(attention) = &action.attention {
            lines.push(format!("Request: {} / {} / {}", attention.target.session_id, attention.connection_id, attention.request_id));
            if let Some(turn) = &attention.turn_id { lines.push(format!("Request turn  {turn}")); }
            lines.push(attention.preview.clone());
        }
        if !draft.is_empty() { lines.push(format!("Draft: {draft}")); }
        if !notice.is_empty() { lines.push(notice.into()); }
        let clean = |line: &str| line.chars().filter(|ch| !ch.is_control()).collect::<String>();
        let lines: Vec<_> = lines.into_iter().flat_map(|line| crate::paint::wrap_cols(&clean(&line), width.max(1))).collect();
        self.page_rows = if width == 0 { 0 } else { height.saturating_sub(2) };
        self.limit = lines.len().saturating_sub(self.page_rows.max(1));
        self.scroll = self.scroll.min(self.limit);
        self.painted = self.page_rows != 0 && width >= crate::paint::cells(&title);
        let mut rows = vec![title];
        rows.extend(lines.into_iter().skip(self.scroll).take(self.page_rows));
        rows.push(if self.inspecting { "Esc back · PgUp/PgDn scroll" } else { "PgUp/PgDn · Enter confirm · Esc cancel" }.into());
        rows.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect()
    }
}
fn needs_confirmation(route: Option<&ActionRoute>, action: &crate::management::Action) -> bool {
    action.attention.as_ref().is_none_or(|attention| attention.response_form.is_none())
        && (matches!(route, Some(ActionRoute::Source { .. }))
            || matches!(action.action, ActionKind::Fork | ActionKind::Archive | ActionKind::Unarchive | ActionKind::Delete))
}

#[derive(Default)]
pub(super) struct Handoff {
    drafts: std::collections::BTreeMap<DraftKey, String>,
    form_drafts: std::collections::BTreeMap<DraftKey, crate::management::form::Draft>,
    uncertain: Vec<(ActionToken, crate::management::Action)>,
    notice: Option<String>,
}
impl Handoff {
    pub(super) fn uncertain(&self) -> bool { !self.uncertain.is_empty() }
}
pub(super) struct Management {
    pub center: Center,
    painted: Option<crate::management::Rendered>,
    next_runtime_refresh: Instant,
    reading_background: bool,
    refresh_detail: Option<crate::management::Target>,
    source: Snapshot,
    source_observed: bool,
    host: Snapshot,
    writer: Snapshot,
    writer_query: Option<(String, Query, bool)>,
    writer_pages: Option<Snapshot>,
    routes: std::collections::BTreeMap<crate::management::Target, PathBuf>,
    opens: std::collections::BTreeMap<crate::management::Target, PathBuf>,
    pending: Option<(crate::sidebar::PendingToken, Query)>,
    reading: Option<crate::management_host::Read>,
    pub(super) scroll: usize,
    action: Option<crate::management::Action>,
    action_route: Option<ActionRoute>,
    confirmation: Confirmation,
    action_choices: Vec<crate::management::Action>,
    drafts: std::collections::BTreeMap<DraftKey, String>,
    form_drafts: std::collections::BTreeMap<DraftKey, crate::management::form::Draft>,
    awaiting: Option<(ActionToken, crate::management::Action)>,
    role: Option<role_flow::RoleFlow>,
    opened: bool,
    respond: Option<bool>,
}
impl UiLoop {
    pub(super) fn take_management_handoff(&mut self, disconnected: bool) -> Handoff {
        if let Some(panel) = self.management.take() {
            self.management_drafts = panel.drafts;
            self.management_form_drafts = panel.form_drafts;
            if panel.awaiting.is_some() {
                self.management_pending = panel.awaiting;
            }
            self.scroll = panel.scroll;
        }
        if disconnected {
            if let Some(pending) = self.management_pending.take() {
                self.management_notice=Some(format!("Uncertain {:?} for {}/{}/{} after owner disconnect; request {} retained, no automatic resend",pending.1.action,pending.1.target.owner,pending.1.target.flavor,pending.1.target.session_id,pending.1.request_id));
                self.management_uncertain.push(pending);
            }
        }
        Handoff {
            drafts: std::mem::take(&mut self.management_drafts),
            form_drafts: std::mem::take(&mut self.management_form_drafts),
            uncertain: std::mem::take(&mut self.management_uncertain),
            notice: self.management_notice.take(),
        }
    }
    pub(super) fn restore_management_handoff(&mut self, handoff: Handoff) {
        self.management_drafts = handoff.drafts;
        self.management_form_drafts = handoff.form_drafts;
        self.management_uncertain = handoff.uncertain;
        self.management_notice = handoff.notice;
    }
    pub(super) fn management_action_pending(&self) -> bool {
        self.management_pending.is_some()
            || self
                .management
                .as_ref()
                .is_some_and(|p| p.awaiting.is_some())
    }
    pub(super) fn open_management(&mut self) {
        if self.management.is_some() {
            self.close_management();
            return;
        }
        self.management = Some(Management {
            center: Center {
                notice: self.management_notice.take().unwrap_or_default(),
                ..Default::default()
            },
            painted: None,
            next_runtime_refresh: Instant::now() + Duration::from_secs(3),
            reading_background: false,
            refresh_detail: None,
            source: Snapshot::default(),
            host: Snapshot::default(),
            writer: Snapshot::default(),
            writer_query: None,
            writer_pages: None,
            routes: Default::default(),
            opens: Default::default(),
            pending: None,
            reading: None,
            scroll: self.scroll,
            action: None,
            action_route: None,
            confirmation: Confirmation::default(),
            source_observed: false,
            action_choices: vec![],
            drafts: std::mem::take(&mut self.management_drafts),
            form_drafts: std::mem::take(&mut self.management_form_drafts),
            awaiting: self.management_pending.take(),
            role: None,
            opened: false,
            respond: std::mem::take(&mut self.answer_after_open).then_some(false),
        });
        self.scroll = 0;
        self.management_query(Query::default());
        if !self.management_uncertain.is_empty() {
            if let Some(panel) = self.management.as_mut() {
                panel.center.notice = format!(
                    "{} disconnected-owner action receipts remain uncertain; no requests resent",
                    self.management_uncertain.len()
                );
            }
        }
        self.dirty = true;
    }
    fn close_management(&mut self) {
        if let Some(panel) = self.management.take() {
            self.management_drafts = panel.drafts;
            self.management_form_drafts = panel.form_drafts;
            self.management_pending = panel.awaiting;
            self.scroll = panel.scroll;
        }
        self.dirty = true;
    }
    fn management_query(&mut self, query: Query) {
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        panel.center.notice = "Reading owner snapshots…".into();
        match self.source.begin_management_query(query.clone()) {
            Ok(token) => panel.pending = Some((token, query.clone())),
            Err(error) => panel.center.notice = error,
        }
        self.start_runtime_query(query, false);
    }
    fn start_runtime_query(&mut self, query: Query, background: bool) {
        self.start_runtime_query_with(query, background, crate::management_host::Read::start);
    }
    fn start_runtime_query_with(
        &mut self,
        query: Query,
        background: bool,
        make: impl FnOnce(Query, Option<PathBuf>) -> crate::management_host::Read,
    ) {
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        if panel.reading.is_some() {
            return;
        }
        let writer_allowed = match &query {
            Query::List { cursor, .. } => cursor.is_none(),
            Query::Detail { target, .. } => panel.writer.tasks.iter().any(|t| {
                t.current
                    && t.target.owner == target.owner
                    && t.target.provider == target.provider
                    && t.target.flavor == target.flavor
            }),
            Query::RoleCatalog { .. } | Query::RolePreview { .. } | Query::DetailMore { .. } => return,
        };
        if writer_allowed
            && !self.client.profile().session.id.is_empty()
            && panel.writer_query.is_none()
        {
            if let Ok(id) = self.client.send(ox_protocol::ui::Intent::Agent {
                request: serde_json::json!({"op":"management_observe","query":query}),
            }) {
                panel.writer_query = Some((id, query.clone(), background));
            }
        }
        let endpoint = match &query {
            Query::List { cursor, .. } => {
                if cursor.is_some() {
                    return;
                }
                None
            }
            Query::Detail { target, .. } => {
                if !matches!(target.provider.as_str(), "ox" | "oxv1") {
                    return;
                }
                let Some(path) = runtime_endpoint(panel, &panel.routes, target) else {
                    return;
                };
                Some(path)
            }
            Query::RoleCatalog { .. } | Query::RolePreview { .. } | Query::DetailMore { .. } => return,
        };
        panel.reading_background = background;
        panel.next_runtime_refresh = Instant::now() + Duration::from_secs(3);
        if background && matches!(query, Query::List { .. }) {
            panel.refresh_detail = panel
                .center
                .selected
                .clone()
                .filter(|target| runtime_endpoint(panel, &panel.routes, target).is_some());
        }
        panel.reading = Some(make(query, endpoint));
    }
    pub(super) fn poll_management(&mut self) {
        while let Some(response) = self.transcript.management_responses.pop_front() {
            if self.management.is_none() {
                if let Some((id, _)) = self.management_pending.as_ref() {
                    if id.matches_runtime(response.get("id").and_then(|v| v.as_str())) {
                        let (notice, known) = action_notice(&response);
                        self.transcript.show_status(&notice);
                        self.management_notice = Some(notice);
                        if known {
                            self.management_pending = None;
                        }
                        self.dirty = true;
                    }
                }
                continue;
            }
            let Some(panel) = self.management.as_mut() else {
                continue;
            };
            if panel.writer_query.as_ref().is_some_and(|(id, _, _)| {
                response.get("id").and_then(|v| v.as_str()) == Some(id.as_str())
            }) {
                let (_, query, background) =
                    panel.writer_query.take().expect("matched writer query");
                let pages = panel.writer_pages.take();
                let read = if response.get("success").and_then(|value| value.as_bool()) != Some(true) {
                    match pages {
                        Some(pages) => Ok(pages),
                        None => {
                            if !background {
                                panel.center.notice = "Writer management query refused; previous snapshot retained".into();
                            }
                            self.dirty = true;
                            continue;
                        }
                    }
                } else {
                    serde_json::from_value::<Snapshot>(
                        response.get("data").cloned().unwrap_or_default(),
                    )
                    .map(|page| match pages {
                        Some(mut pages) => {
                            for task in page.tasks {
                                crate::management::merge_task(
                                    &mut pages.tasks,
                                    task,
                                    matches!(query, Query::Detail { .. }),
                                );
                            }
                            for warning in page.warnings {
                                if !pages.warnings.contains(&warning) {
                                    pages.warnings.push(warning);
                                }
                            }
                            pages.next_cursor = page.next_cursor;
                            pages
                        }
                        None => page,
                    })
                };
                match read {
                    Ok(mut snapshot) => {
                        if let Some(cursor) = snapshot.next_cursor.take() {
                            let next = match &query {
                                Query::List { limit, .. } => Some(Query::List {
                                    cursor: Some(cursor),
                                    limit: *limit,
                                }),
                                Query::Detail { target, .. } => Some(Query::Detail {
                                    target: target.clone(),
                                    cursor: Some(cursor),
                                }),
                                _ => None,
                            };
                            if let Some(next) = next {
                                if let Ok(id) = self.client.send(ox_protocol::ui::Intent::Agent {
                                    request: serde_json::json!({"op":"management_observe","query":next}),
                                }) {
                                    panel.writer_query = Some((id, query, background));
                                    panel.writer_pages = Some(snapshot);
                                    continue;
                                }
                            }
                        }
                        admit_source_authority(&mut snapshot, DetailSource::Writer);
                        if let Err(error) = validate_management_snapshot(panel, &query) {
                            panel.center.notice = error;
                            self.dirty = true;
                            continue;
                        }
                        if matches!(query, Query::List { .. }) {
                            panel.writer = snapshot.clone();
                        } else {
                            for task in &snapshot.tasks {
                                if let Some(existing) = panel
                                    .writer
                                    .tasks
                                    .iter_mut()
                                    .find(|t| t.target == task.target)
                                {
                                    *existing = task.clone();
                                } else {
                                    panel.writer.tasks.push(task.clone());
                                }
                            }
                        }
                        if matches!(query, Query::List { .. }) {
                            let host = panel.host.clone();
                            Self::runtime_result(panel, Ok(host), &query, background, DetailSource::Observer);
                        } else {
                            Self::runtime_result(panel, Ok(snapshot), &query, background, DetailSource::Writer);
                        }
                    }
                    Err(error) => {
                        if !background {
                            panel.center.notice =
                                format!("Writer management query unavailable: {error}");
                        }
                    }
                }
                self.dirty = true;
                continue;
            }
            let Some((id, action)) = panel.awaiting.as_ref() else {
                continue;
            };
            if !id.matches_runtime(response.get("id").and_then(|v| v.as_str())) {
                continue;
            }
            let (notice, known) = action_notice(&response);
            let settled = owner_took(&response).then(|| DraftKey::of(action));
            panel.center.notice = notice;
            if known {
                panel.awaiting = None;
            }
            if let Some(key) = settled { settle_drafts(panel, &key); }
            self.dirty = true;
        }

        self.management_current();
        let landed = self
            .management
            .as_ref()
            .and_then(|p| p.reading.as_ref())
            .and_then(|read| read.poll());
        if let Some(result) = landed {
            let Some(panel) = self.management.as_mut() else {
                return;
            };
            let read = panel.reading.take().expect("read exists");
            if result.is_ok() {
                if let Err(error) = validate_management_snapshot(panel, &read.query) {
                    panel.center.notice = error;
                    self.dirty = true;
                    return;
                }
            }
            if result.is_err() && matches!(read.query, Query::List { .. }) {
                panel.routes.clear();
                panel.opens.clear();
            }
            let result = result.map(|observed| {
                if matches!(read.query, Query::List { .. }) {
                    panel.routes = observed.routes;
                    panel.opens = observed.opens;
                } else {
                    panel.routes.extend(observed.routes);
                    panel.opens.extend(observed.opens);
                }
                observed.snapshot
            });
            let background = panel.reading_background;
            Self::runtime_result(panel, result, &read.query, background, DetailSource::Observer);
            self.management_current();
            self.dirty = true;
        }
        self.settle_management_opening();
        let query = self
            .management
            .as_mut()
            .and_then(|panel| panel.runtime_query_due(Instant::now()));
        if let Some(query) = query {
            self.start_runtime_query(query, true);
        }
    }
    fn settle_management_opening(&mut self) {
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        if panel.pending.is_some() || panel.reading.is_some() || panel.writer_query.is_some() {
            return;
        }
        if !panel.opened {
            panel.opened = true;
            panel.center.select_asking();
            self.dirty = true;
        }
        if panel.respond.is_some() {
            self.begin_management_action(ActionKind::Respond);
            self.dirty = true;
        }
    }
    pub(super) fn management_completion(
        &mut self,
        token: crate::sidebar::PendingToken,
        result: Result<Snapshot, String>,
    ) {
        if self.role_completion(token, &result) {
            self.dirty = true;
            return;
        }
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        if panel.pending.as_ref().map(|p| p.0) != Some(token) {
            return;
        }
        let (_, query) = panel.pending.take().expect("matching request");
        Self::management_result(panel, result, &query, DetailSource::Source);
        self.management_current();
        self.dirty = true;
    }
    pub(super) fn management_action_completion(
        &mut self,
        token: crate::sidebar::PendingToken,
        result: Result<crate::management::Receipt, String>,
    ) {
        let pending = if let Some(panel) = self.management.as_ref() { panel.awaiting.as_ref() }
            else { self.management_pending.as_ref() };
        let Some((ActionToken::Source(expected), action)) = pending else { return; };
        if *expected != token { return; }
        let took = result.as_ref().is_ok_and(receipt_took);
        let key = DraftKey::of(action);
        let (notice, known) = match result {
            Ok(receipt) => receipt_notice(&receipt),
            Err(error) => (format!("Source action outcome unknown: {}; exact request retained, do not repeat", crate::management::preview(&error)), false),
        };
        if let Some(panel) = self.management.as_mut() {
            panel.center.notice = notice;
            if known { panel.awaiting = None; }
            if known && took { settle_drafts(panel, &key); }
        } else {
            self.transcript.show_status(&notice);
            self.management_notice = Some(notice);
            if known { self.management_pending = None; }
        }
        self.dirty = true;
    }
    fn runtime_result(
        panel: &mut Management,
        mut result: Result<Snapshot, String>,
        query: &Query,
        background: bool,
        source: DetailSource,
    ) {
        let notice = panel.center.notice.clone();
        let retained_revision = panel.center.revision;
        let native_observations = panel.center.detail_observations.clone();
        let native_detail = panel.center.detail.clone().filter(|detail| {
            panel
                .source
                .tasks
                .iter()
                .any(|task| task.target == detail.target)
        });
        if background && matches!(query, Query::List { .. }) {
            if let Ok(snapshot) = &mut result {
                for old in &panel.host.tasks {
                    if old.parent.is_some()
                        && !snapshot.tasks.iter().any(|task| task.target == old.target)
                    {
                        let mut old = old.clone();
                        old.freshness = crate::management::Freshness::Stale;
                        snapshot.tasks.push(old);
                    }
                }
            }
        }
        Self::management_result(panel, result, query, source);
        if background {
            panel.center.notice = notice;
            if let Some(detail) = native_detail
                .filter(|detail| panel.center.selected.as_ref() == Some(&detail.target))
            {
                panel.center.detail = Some(detail);
                if matches!(query, Query::List { .. }) {
                    panel.center.detail_observations = native_observations
                        .into_iter()
                        .filter(|observation| observation.revision == retained_revision
                            && panel.center.selected.as_ref() == Some(&observation.target))
                        .map(|mut observation| {
                            observation.revision = panel.center.revision;
                            observation
                        })
                        .collect();
                }
            }
        }
        panel.next_runtime_refresh = Instant::now() + Duration::from_secs(3);
    }
    pub(super) fn management_owes_response(&self) -> bool {
        self.management_pending.is_some()
            || self.management.as_ref().is_some_and(|p| {
                p.pending.is_some()
                    || p.reading.is_some()
                    || p.writer_query.is_some()
                    || p.awaiting.is_some()
                    || p.role.as_ref().is_some_and(|role| role.pending_token().is_some())
            })
    }
    fn management_result(
        panel: &mut Management,
        result: Result<Snapshot, String>,
        query: &Query,
        source: DetailSource,
    ) {
        if result.is_ok() {
            if let Err(error) = validate_management_snapshot(panel, query) {
                panel.center.notice = error;
                return;
            }
        }
        match result {
            Ok(mut snapshot) => {
                admit_source_authority(&mut snapshot, source);
                if source == DetailSource::Source { panel.source_observed = true; }
                match query {
                Query::Detail { target, .. } | Query::DetailMore { target } => {
                    let revision = panel.center.revision;
                    panel.center.observe_detail(target, revision, source, &snapshot);
                    let mut tasks = snapshot.tasks;
                    if source == DetailSource::Source { save_management_tasks(&mut panel.source.tasks, &tasks); }
                    for task in &mut tasks {
                        if let Some(owner) = source_owned_task(panel, &task.target) {
                            *task = owner.clone();
                        } else if let Some(writer) =
                            panel.writer.tasks.iter().find(|t| t.target == task.target)
                        {
                            let attention = std::mem::take(&mut task.attention);
                            let queued = std::mem::take(&mut task.queued_admissions);
                            *task = writer.clone();
                            task.attention = attention;
                            task.queued_admissions = queued;
                        }
                    }
                    let detail = tasks.iter().find(|t| &t.target == target).cloned();
                    if source != DetailSource::Source {
                        let observed: Vec<_> = tasks.iter().cloned().map(|mut task| {
                            if task.source_action_owner.take().is_some() {
                                for capability in &mut task.capabilities {
                                    if capability.action != ActionKind::Open {
                                        capability.available = false;
                                        capability.reason = Some("Source owner observation required before control".into());
                                    }
                                }
                            }
                            task
                        }).collect();
                        save_management_tasks(&mut panel.host.tasks, &observed);
                    }
                    for task in tasks {
                        if let Some(existing) = panel
                            .center
                            .snapshot
                            .tasks
                            .iter_mut()
                            .find(|t| t.target == task.target)
                        {
                            *existing = task;
                        } else {
                            panel.center.snapshot.tasks.push(task);
                        }
                    }
                    if let Some(task) = detail {
                        panel.center.install_detail(task, revision);
                        panel.center.notice = "Owner detail received".into();
                    }
                }
                Query::List { cursor, .. } => {
                    if source == DetailSource::Source {
                        let mut snapshot = snapshot;
                        if cursor.is_some() {
                            snapshot.warnings.push("Showing this source page; previous page replaced to keep memory bounded".into());
                        }
                        panel.source = snapshot;
                    } else {
                        panel.host = snapshot;
                    }
                    let mut merged = panel.source.clone();
                    for task in &panel.host.tasks {
                        if !merged.tasks.iter().any(|t| t.target == task.target) {
                            merged.tasks.push(task.clone());
                        }
                    }
                    for task in &panel.writer.tasks {
                        if source_owned_task(panel, &task.target).is_some() { continue; }
                        if let Some(existing) =
                            merged.tasks.iter_mut().find(|t| t.target == task.target)
                        {
                            *existing = task.clone();
                        } else {
                            merged.tasks.push(task.clone());
                        }
                    }
                    merged.scope = [panel.host.scope.as_str(),panel.source.scope.as_str()].into_iter()
                        .filter(|scope|!scope.is_empty()).collect::<Vec<_>>().join(" · ");
                    merged.warnings.extend(panel.host.warnings.clone());
                    if !panel.source.tasks.is_empty() && !panel.host.tasks.is_empty() {
                        merged.total_roots = None;
                        merged.loaded_roots = None;
                    } else if panel.source.tasks.is_empty() {
                        merged.total_roots = panel.host.total_roots;
                        merged.loaded_roots = panel.host.loaded_roots;
                        merged.freshness = panel.host.freshness;
                    }
                    merged.next_cursor = panel.source.next_cursor.clone();
                    panel.center.install(merged);
                    panel.center.notice = "Owner snapshot received · r refresh".into();
                }
                Query::RoleCatalog { .. } | Query::RolePreview { .. } => {}
            }
            },
            Err(error) => {
                if matches!(query, Query::List { .. }) {
                    if source == DetailSource::Source {
                        panel.source.warnings = vec![error.clone()];
                    } else {
                        panel.host.warnings = vec![error.clone()];
                    }
                }
                panel.center.notice = error.clone();
                panel.center.snapshot.warnings.push(error);
            }
        }
    }
    fn management_current(&mut self) {
        let bound = self.bound.as_ref().map(|b| b.session.clone());
        if let Some(panel) = self.management.as_mut() {
            let native = bound.as_ref().and_then(|bound| {
                let matches = panel
                    .source
                    .tasks
                    .iter()
                    .filter(|task| {
                        task.target.provider == bound.provider
                            && task.target.flavor == bound.flavor
                            && task.target.session_id == bound.native_id
                    })
                    .collect::<Vec<_>>();
                (matches.len() == 1).then(|| matches[0].target.clone())
            });
            for task in &mut panel.center.snapshot.tasks {
                if !panel
                    .source
                    .tasks
                    .iter()
                    .any(|source| source.target == task.target && source.allows(ActionKind::Open))
                    && !panel.opens.contains_key(&task.target)
                {
                    disable_open(task);
                }
                task.current = if task.source_action_owner.is_some() { false } else if bound.is_some() {
                    native.as_ref() == Some(&task.target)
                } else {
                    panel
                        .writer
                        .tasks
                        .iter()
                        .any(|writer| writer.current && writer.target == task.target)
                };
            }
            if let Some(task) = panel.center.detail.as_mut() {
                if !panel
                    .source
                    .tasks
                    .iter()
                    .any(|source| source.target == task.target && source.allows(ActionKind::Open))
                    && !panel.opens.contains_key(&task.target)
                {
                    disable_open(task);
                }
            }
        }
    }
    pub(super) fn management_rows_for_frame(
        &mut self,
        chrome: &compose::FooterChrome,
    ) -> Option<Vec<String>> {
        let panel = self.management.as_mut()?;
        let height = usize::from(self.view.rows);
        let width = self.view.main_width();
        let work = compose::work_rectangle(
            &self.transcript,
            "",
            0,
            None,
            None,
            crate::settings::autocomplete_max_visible(),
            width,
            height,
            chrome,
        );
        let contextual = panel
            .center
            .task()
            .and_then(|task| {
                task.cwd
                    .as_ref()
                    .map(|cwd| crate::terminal_source::CreateContext {
                        target: task.target.clone(),
                        cwd: PathBuf::from(cwd),
                    })
            })
            .is_some_and(|context| self.terminals.can_create_in(&context));
        let mut rows = panel.rows(width, height.saturating_sub(work.view.height));
        if contextual {
            if let Some(footer) = rows.last_mut() {
                *footer =
                    crate::paint::truncate_cells(&format!("N New terminal here · {footer}"), width);
            }
        }
        let last=rows.len().saturating_sub(1);
        for (at,row) in rows.iter_mut().enumerate() {
            *row=crate::ui::text_style::paint(row,
                if at==last {crate::ui::text_style::Level::Secondary} else {crate::ui::text_style::Level::Primary},
                None,false,at==0);
        }
        Some(rows)
    }
    pub(super) fn invalidate_management_hits(&mut self) {
        if let Some(panel) = self.management.as_mut() {
            panel.painted = None;
            panel.confirmation.painted = false;
            panel.confirmation.page_rows = 0;
            for draft in panel.form_drafts.values_mut() { draft.invalidate_view(); }
            if let Some(flow) = panel.role.as_mut() { flow.invalidate_view(); }
        }
    }
    pub(super) fn management_mouse(&mut self, mouse: lib_terminal_io::event::MouseEvent) {
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        if panel.action.is_some() || panel.role.is_some() {
            return;
        }
        let Hit::Main { row, col } = self.view.hit(mouse.column, mouse.row) else {
            return;
        };
        let Some(geometry) = self.content_geometry.as_ref() else {
            return;
        };
        let row = usize::from(row);
        let col = usize::from(col);
        if row < geometry.top || row >= geometry.top + geometry.visible {
            return;
        }
        let Some(frame) = &panel.painted else {
            return;
        };
        if frame.revision != panel.center.revision || col >= frame.list_width {
            return;
        }
        if matches!(mouse.kind, MouseEventKind::Down(_) | MouseEventKind::ScrollUp | MouseEventKind::ScrollDown) {
            panel.opened = true;
            panel.respond = None;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(source_row) = geometry.source_row(row) else { return; };
                let target = frame
                    .target(source_row, col)
                    .cloned();
                if let Some(target) = target {
                    if panel
                        .center
                        .visible()
                        .iter()
                        .any(|(task, _)| task.target == target)
                    {
                        panel.center.selected = Some(target);
                        panel.center.detail = None;
                        panel.center.revision = panel.center.revision.wrapping_add(1);
                        self.dirty = true;
                    }
                }
            }
            MouseEventKind::ScrollUp => {
                panel.center.move_by(-1);
                self.dirty = true;
            }
            MouseEventKind::ScrollDown => {
                panel.center.move_by(1);
                self.dirty = true;
            }
            _ => {}
        }
    }
    pub(super) fn management_paste(&mut self, text: String) {
        if let Some(panel) = self.management.as_mut() {
            if panel.center.searching {
                let remaining = 256usize.saturating_sub(panel.center.search.chars().count());
                panel
                    .center
                    .search
                    .extend(text.chars().filter(|c| !c.is_control()).take(remaining));
                panel.center.search_changed();
                self.dirty = true;
                return;
            }
            if let Some(flow) = panel.role.as_mut() {
                if let Err(error) = flow.paste(&text) { panel.center.notice = error; }
                self.dirty = true;
                return;
            }
            if let Some(action) = &panel.action {
                let key = DraftKey::of(action);
                if action.attention.as_ref().is_some_and(|a| a.response_form.is_some()) {
                    match panel.form_drafts.get_mut(&key) {
                        Some(draft) => if let Err(error) = draft.paste(&text) { panel.center.notice = error; },
                        None => panel.center.notice = "Structured draft unavailable; response not edited".into(),
                    }
                    self.dirty = true;
                    return;
                }
                panel.confirmation.painted = false;
                panel.drafts.entry(key).or_default().push_str(&text);
                self.dirty = true;
            }
        }
    }
    pub(super) fn management_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        if key
            .modifiers
            .contains(lib_terminal_io::event::KeyModifiers::CONTROL)
        {
            if key.code == KeyCode::Char('c') {
                if let Some(panel) = self.management.as_mut() {
                    panel.action = None;
                }
                self.close_management();
            }
            self.dirty = true;
            return Ok(None);
        }
        if self.management.as_ref().is_some_and(|p| p.center.searching) {
            if let Some(panel) = self.management.as_mut() {
                match key.code {
                    KeyCode::Esc => {
                        panel.center.search.clear();
                        panel.center.searching = false;
                    }
                    KeyCode::Enter => panel.center.searching = false,
                    KeyCode::Backspace => {
                        panel.center.search.pop();
                    }
                    KeyCode::Char(ch)
                        if !ch.is_control() && panel.center.search.chars().count() < 256 =>
                    {
                        panel.center.search.push(ch)
                    }
                    _ => {}
                }
                panel.center.search_changed();
            }
            self.dirty = true;
            return Ok(None);
        }
        if self.management.as_ref().is_some_and(|p| p.role.is_some()) {
            self.role_key(key);
            self.dirty = true;
            return Ok(None);
        }
        if self.management.as_ref().and_then(|p| p.action.as_ref())
            .is_some_and(|a| a.attention.as_ref().is_some_and(|a| a.response_form.is_some())) {
            self.management_form_key(key);
            self.dirty = true;
            return Ok(None);
        }
        if self.management.as_ref().is_some_and(|p| p.action.is_some()) {
            if let Some(panel) = self.management.as_mut() {
                if panel.confirmation.inspecting {
                    match key.code {
                        KeyCode::Esc | KeyCode::F(1) => panel.confirmation = Confirmation::default(),
                        KeyCode::PageUp | KeyCode::PageDown => panel.confirmation.page(key.code == KeyCode::PageDown),
                        _ => {}
                    }
                    self.dirty = true;
                    return Ok(None);
                }
                if panel.action.as_ref().is_some_and(|action| needs_confirmation(panel.action_route.as_ref(), action)) {
                    if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
                        panel.confirmation.page(key.code == KeyCode::PageDown);
                        self.dirty = true; return Ok(None);
                    }
                    if matches!(key.code, KeyCode::Tab | KeyCode::BackTab | KeyCode::Backspace | KeyCode::Char(_)) {
                        panel.confirmation.painted = false;
                    }
                } else if key.code == KeyCode::F(1) {
                    panel.confirmation.inspecting = true;
                    self.dirty = true;
                    return Ok(None);
                }
            }
            match key.code {
                KeyCode::Tab | KeyCode::BackTab => {
                    if let Some(panel) = self.management.as_mut() {
                        if !panel.action_choices.is_empty() {
                            let at = panel
                                .action_choices
                                .iter()
                                .position(|choice| {
                                    panel.action.as_ref().is_some_and(|action| {
                                        DraftKey::of(action) == DraftKey::of(choice)
                                    })
                                })
                                .unwrap_or(0);
                            let at = if key.code == KeyCode::BackTab {
                                (at + panel.action_choices.len() - 1) % panel.action_choices.len()
                            } else {
                                (at + 1) % panel.action_choices.len()
                            };
                            panel.action = Some(panel.action_choices[at].clone());
                            panel.confirmation = Confirmation::default();
                            if let Err(reason) = prepare_form_draft(panel) {
                                panel.action = None;
                                panel.center.notice = reason;
                            }
                        }
                    }
                }
                KeyCode::Esc => {
                    if let Some(p) = self.management.as_mut() {
                        p.action = None;
                        p.center.notice = "Action draft retained".into();
                    }
                }
                KeyCode::Enter => self.submit_management_action(),
                KeyCode::Backspace => {
                    if let Some(p) = self.management.as_mut() {
                        if let Some(action) = p.action.as_ref() {
                            p.drafts.entry(DraftKey::of(action)).or_default().pop();
                        }
                    }
                }
                KeyCode::Char(ch)
                    if key.modifiers.is_empty()
                        || key.modifiers == lib_terminal_io::event::KeyModifiers::SHIFT =>
                {
                    if let Some(p) = self.management.as_mut() {
                        if let Some(action) = p.action.as_ref() {
                            let key = DraftKey::of(action);
                            p.drafts.entry(key).or_default().push(ch);
                        }
                    }
                }
                _ => {}
            }
            self.dirty = true;
            return Ok(None);
        }
        if key.code != KeyCode::Char('a') {
            if let Some(panel) = self.management.as_mut() {
                panel.opened = true;
                panel.respond = None;
            }
        }
        match key.code {
            KeyCode::Esc
                if self
                    .management
                    .as_ref()
                    .is_some_and(|p| p.center.details_view) =>
            {
                if let Some(p) = self.management.as_mut() {
                    p.center.details_view = false;
                }
            }
            KeyCode::Char('?') | KeyCode::F(1) => {
                if let Some(p) = self.management.as_mut() {
                    p.center.details_view = !p.center.details_view;
                    p.center.detail_scroll = 0;
                }
            }
            KeyCode::PageDown | KeyCode::PageUp => {
                if let Some(p) = self.management.as_mut() {
                    p.center
                        .scroll_details(if key.code == KeyCode::PageDown { 5 } else { -5 });
                }
            }
            KeyCode::Char('h') => {
                if let Some(p) = self.management.as_mut() {
                    p.center.toggle_hidden();
                }
            }
            KeyCode::Char('H') => {
                if let Some(p) = self.management.as_mut() {
                    p.center.toggle_show_hidden();
                }
            }
            KeyCode::Esc => self.close_management(),
            KeyCode::Up => {
                if let Some(p) = self.management.as_mut() {
                    p.center.move_by(-1);
                }
            }
            KeyCode::Down => {
                if let Some(p) = self.management.as_mut() {
                    p.center.move_by(1);
                }
            }
            KeyCode::Tab => {
                if let Some(p) = self.management.as_mut() {
                    p.center.cycle_filter();
                }
            }
            KeyCode::Char('g') => {
                if let Some(p) = self.management.as_mut() {
                    p.center.cycle_group();
                }
            }
            KeyCode::Char(' ') => {
                if let Some(p) = self.management.as_mut() {
                    p.center.toggle_children();
                }
            }
            KeyCode::Char('r') => self.management_query(Query::default()),
            KeyCode::Char('p') => {
                if let Some(cursor) = self
                    .management
                    .as_ref()
                    .and_then(|p| p.source.next_cursor.clone())
                {
                    self.management_query(Query::List {
                        cursor: Some(cursor),
                        limit: 50,
                    });
                }
            }
            KeyCode::Char('d') => {
                if let Some(target) = self
                    .management
                    .as_ref()
                    .and_then(|p| p.center.selected.clone())
                {
                    self.management_query(Query::Detail { target, cursor: None });
                }
            }
            KeyCode::Char('/') => {
                if let Some(panel) = self.management.as_mut() {
                    panel.center.searching = true;
                }
            }
            KeyCode::Char('f') => self.begin_management_action(ActionKind::Fork),
            KeyCode::Char('A') => self.begin_management_action(ActionKind::Archive),
            KeyCode::Char('U') => self.begin_management_action(ActionKind::Unarchive),
            KeyCode::Char('D') => self.begin_management_action(ActionKind::Delete),
            KeyCode::Char('q') => self.begin_management_action(ActionKind::CancelQueued),
            KeyCode::Char('s') => self.begin_management_action(ActionKind::Send),
            KeyCode::Char('t') => self.begin_management_action(ActionKind::Steer),
            KeyCode::Char('i') => self.begin_management_action(ActionKind::Interrupt),
            KeyCode::Char('u') => self.begin_management_action(ActionKind::Resume),
            KeyCode::Char('c') => self.begin_management_action(ActionKind::Close),
            KeyCode::Char('R') => self.begin_role_new(),
            KeyCode::Char('e') => self.begin_management_action(ActionKind::New),
            KeyCode::Char('+') => self.begin_detail_more(),
            KeyCode::Char('a') => self.begin_management_action(ActionKind::Respond),
            KeyCode::Char('N') => {
                let context = self
                    .management
                    .as_ref()
                    .and_then(|panel| panel.center.task())
                    .and_then(|task| {
                        task.cwd
                            .as_ref()
                            .map(|cwd| crate::terminal_source::CreateContext {
                                target: task.target.clone(),
                                cwd: PathBuf::from(cwd),
                            })
                    });
                if let Some(context) =
                    context.filter(|context| self.terminals.can_create_in(context))
                {
                    self.close_management();
                    if self.management.is_none() {
                        self.new_management_task(context);
                    }
                } else if let Some(panel) = self.management.as_mut() {
                    panel.center.notice =
                        "New terminal here is unavailable for this selected owner/directory".into();
                }
            }
            KeyCode::Char('n') => {
                self.close_management();
                if self.management.is_none() {
                    self.new_root();
                }
            }
            KeyCode::Enter | KeyCode::Right => self.management_open(),
            _ => {}
        }
        self.dirty = true;
        Ok(None)
    }
    fn management_form_key(&mut self, key: KeyEvent) {
        let Some(panel) = self.management.as_mut() else { return; };
        if key.code == KeyCode::F(6) {
            let at = panel.action_choices.iter().position(|candidate|
                panel.action.as_ref().is_some_and(|action| DraftKey::of(action) == DraftKey::of(candidate))).unwrap_or(0);
            let count = panel.action_choices.len();
            if count != 0 {
                let next = if key.modifiers.contains(lib_terminal_io::event::KeyModifiers::SHIFT) { (at + count - 1) % count } else { (at + 1) % count };
                panel.action = Some(panel.action_choices[next].clone());
                panel.confirmation = Confirmation::default();
                if let Err(reason) = prepare_form_draft(panel) { panel.action = None; panel.center.notice = reason; }
            }
            return;
        }
        let Some(action) = panel.action.as_ref() else { return; };
        let result = panel.form_drafts.get_mut(&DraftKey::of(action))
            .ok_or_else(|| "Structured draft unavailable; response not sent".to_owned())
            .and_then(|draft| draft.key(key, management_now_ms()));
        match result {
            Ok(crate::management::form::Event::Submit) => self.submit_management_action(),
            Ok(crate::management::form::Event::Close) => { panel.action = None; panel.center.notice = "Response draft retained".into(); }
            Ok(crate::management::form::Event::Stay) => {},
            Err(reason) => panel.center.notice = reason,
        }
    }
    fn begin_detail_more(&mut self) {
        let decision = {
            let Some(panel) = self.management.as_mut() else { return; };
            let Some(target) = panel.center.task().map(|task| task.target.clone()) else { return; };
            let observed = panel.source_observed.then(|| panel.source.tasks.iter().find(|task| task.target == target)).flatten();
            match observed.and_then(|task| task.detail_progress.clone()) {
                Some(progress) if progress.more => Ok(target),
                Some(progress) => Err(progress.reason.unwrap_or_else(|| "No further bounded detail window for this task".into())),
                None => Err("This owner reports no further detail window for this task".into()),
            }
        };
        match decision {
            Ok(target) => self.management_query(Query::DetailMore { target }),
            Err(reason) => if let Some(panel) = self.management.as_mut() { panel.center.notice = reason; },
        }
    }
    fn answer_there(&mut self, socket: &Path) {
        let own = self.own_socket();
        self.close_management();
        self.switch_to_root(socket);
        self.tasks_after_open = self.selection.is_some();
        self.answer_after_open = self.tasks_after_open || self.own_socket() != own;
        if self.answer_after_open && !self.tasks_after_open {
            self.open_management();
        }
    }
    fn begin_management_action(&mut self, kind: ActionKind) {
        let own = self.own_socket();
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        if panel.awaiting.is_some() {
            panel.center.notice = "Owner action awaiting receipt; do not repeat".into();
            return;
        }
        if kind == ActionKind::Respond && !panel.opened {
            panel.center.select_asking();
            if panel.center.task().is_none_or(|task| task.attention.is_empty()) {
                panel.respond = Some(false);
                return;
            }
            panel.opened = true;
        }
        let read = panel.respond.take() == Some(true) || panel.center.detail.is_some();
        let Some(selected) = panel.center.task().cloned() else { return; };
        let (task, route) = if let Some(owner) = source_owned_task(panel, &selected.target) {
            (owner.clone(), ActionRoute::Source { owner: owner.target.owner.clone() })
        } else {
            (selected, ActionRoute::Runtime)
        };
        panel.action_route = Some(route.clone());
        panel.confirmation = Confirmation::default();
        let choices = if kind == ActionKind::Respond {
            task.attention
                .iter()
                .map(|attention| (Some(attention.clone()), None))
                .collect::<Vec<_>>()
        } else if kind == ActionKind::CancelQueued {
            task.queued_admissions
                .iter()
                .map(|queued| (None, Some(queued.id.clone())))
                .collect()
        } else {
            vec![(
                None,
                task.active_operation
                    .as_ref()
                    .map(|operation| operation.id.clone())
                    .filter(|_| kind == ActionKind::Interrupt),
            )]
        };
        if choices.is_empty() {
            if kind == ActionKind::Respond && !read {
                panel.respond = Some(true);
                self.management_query(Query::Detail { target: task.target, cursor: None });
                return;
            }
            panel.center.notice = "No exact pending request or queued admission available".into();
            return;
        }
        if kind == ActionKind::Respond && matches!(route, ActionRoute::Runtime) {
            if let Some(socket) = runtime_endpoint(panel, &panel.opens, &task.target).filter(|socket| Some(socket) != own.as_ref()) {
                self.answer_there(&socket);
                return;
            }
        }
        let serial = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        panel.action_choices = choices
            .into_iter()
            .enumerate()
            .map(
                |(index, (attention, target_operation_id))| crate::management::Action {
                    request_id: format!("ui-{}-{serial}-{index}", std::process::id()),
                    target: task.target.clone(),
                    action: kind,
                    expected_generation: task.generation.clone(),
                    expected_turn_id: task.turn_id.clone(),
                    target_operation_id,
                    continuation: if matches!(route, ActionRoute::Source { .. }) {
                        task.continuation.clone().filter(|_| kind == ActionKind::Resume)
                    } else { panel
                        .writer
                        .tasks
                        .iter()
                        .find(|writer| writer.target == task.target)
                        .and_then(|writer| writer.continuation.clone())
                        .or_else(|| task.continuation.clone())
                        .filter(|_| kind == ActionKind::Resume) },
                    attention,
                    text: None,
                    role: None,
                },
            )
            .collect();
        panel.action = panel.action_choices.first().cloned();
        if let Err(reason) = prepare_form_draft(panel) {
            panel.action = None;
            panel.center.notice = reason;
            return;
        }
        panel.center.notice = if panel.action.as_ref().is_some_and(|action| action.attention.as_ref().is_some_and(|a| a.response_form.is_some())) {
            "Answer each question, then F2 reviews answers or F4 reviews refusal; Enter on review sends".into()
        } else if kind == ActionKind::Resume {
            match task.resume_mode {
                Some(crate::management::ResumeMode::Load) => "Reopen this chat without sending a message.".into(),
                Some(crate::management::ResumeMode::Prompt) => "Write a prompt to resume this chat.".into(),
                None => String::new(),
            }
        } else { String::new() };
    }
    fn submit_management_action(&mut self) {
        let Some(panel) = self.management.as_mut() else {
            return;
        };
        let Some(mut action) = panel.action.take() else {
            return;
        };
        if needs_confirmation(panel.action_route.as_ref(), &action) && !panel.confirmation.painted {
            panel.center.notice = "Make room to display the captured target before confirming; action retained".into();
            panel.action = Some(action); return;
        }
        let resume_mode = match validate_captured_action(panel, &action) {
            Ok(mode) => mode,
            Err(reason) => {
                panel.center.notice = reason;
                panel.action = Some(action);
                return;
            }
        };
        let is_form = action.action == ActionKind::Respond
            && action.attention.as_ref().is_some_and(|a| a.response_form.is_some());
        if is_form {
            match panel.form_drafts.get(&DraftKey::of(&action))
                .ok_or_else(|| "Structured draft unavailable".to_owned())
                .and_then(|draft| draft.payload(management_now_ms())) {
                Ok(text) => action.text = Some(text),
                Err(reason) => { panel.center.notice = reason; panel.action = Some(action); return; }
            }
        } else if action.action == ActionKind::Resume
            && resume_mode == Some(crate::management::ResumeMode::Load)
        {
            if panel.drafts.get(&DraftKey::of(&action)).is_some_and(|text| !text.is_empty()) {
                panel.center.notice = "Owner resume loads the existing thread and takes no prompt; clear the draft before confirming".into();
                panel.action = Some(action);
                return;
            }
            action.text = None;
        } else if matches!(
            action.action,
            ActionKind::Send | ActionKind::Steer | ActionKind::Respond | ActionKind::Resume
        ) && !(action.action == ActionKind::Resume
            && action.continuation.is_some()
            && resume_mode != Some(crate::management::ResumeMode::Prompt))
        {
            let text = panel
                .drafts
                .get(&DraftKey::of(&action))
                .cloned()
                .unwrap_or_default();
            if text.trim().is_empty() {
                panel.center.notice = "Enter a response before sending".into();
                panel.action = Some(action);
                return;
            }
            action.text = Some(text);
        }
        if matches!(panel.action_route, Some(ActionRoute::Source { .. })) {
            match self.source.begin_management_action(action.clone()) {
                Ok(token) => {
                    if is_form { if let Some(draft) = panel.form_drafts.get_mut(&DraftKey::of(&action)) { draft.mark_submitted(); } }
                    panel.center.notice = "Waiting for the workspace to confirm the action".into();
                    panel.awaiting = Some((ActionToken::Source(token), action));
                }
                Err(error) => {
                    panel.center.notice = format!("Source action not admitted: {error}; captured action and draft retained");
                    panel.action = Some(action);
                }
            }
            return;
        }
        match self.client.send_tracked(ox_protocol::ui::Intent::Agent {
            request: serde_json::json!({"op":"management_action","action":action}),
        }) {
            Ok(id) => {
                panel.center.notice = "Waiting for the runtime to confirm the action".into();
                if is_form { if let Some(draft) = panel.form_drafts.get_mut(&DraftKey::of(&action)) { draft.mark_submitted(); } }
                panel.awaiting = Some((ActionToken::Runtime(id), action));
            }
            Err(failure) => {
                if let Some(id) = failure.request_id {
                    panel.center.notice = format!(
                        "Dispatch outcome uncertain: {}; exact request retained; do not repeat", failure.message
                    );
                    if is_form { if let Some(draft) = panel.form_drafts.get_mut(&DraftKey::of(&action)) { draft.mark_submitted(); } }
                    panel.awaiting = Some((ActionToken::Runtime(id), action));
                } else {
                    panel.center.notice = format!(
                        "Not dispatched: {}; captured action and draft retained", failure.message
                    );
                    panel.action = Some(action);
                }
            }
        }
    }
    fn management_open(&mut self) {
        let task = self
            .management
            .as_ref()
            .and_then(|p| p.center.task())
            .cloned();
        let Some(task) = task else {
            return;
        };
        if task.current {
            self.close_management();
            return;
        }
        if self.transcript.streaming {
            if let Some(p) = self.management.as_mut() {
                p.center.notice =
                    "Current turn is running; observe details here and open after it settles"
                        .into();
            }
            return;
        }
        let socket = self
            .management
            .as_ref()
            .and_then(|panel| panel.opens.get(&task.target).cloned());
        if let Some(socket) = socket {
            self.close_management();
            self.switch_to_root(&socket);
        } else {
            let Some(panel) = self.management.as_mut() else {
                return;
            };
            let matches = panel
                .source
                .tasks
                .iter()
                .filter(|source| {
                    source.target.provider == task.target.provider
                        && source.target.flavor == task.target.flavor
                        && source.target.session_id == task.target.session_id
                })
                .collect::<Vec<_>>();
            if matches.len() != 1
                || matches[0].target != task.target
            {
                panel.center.notice =
                    "No exact root or native owner binding; observation only".into();
                return;
            }
            let session = crate::sidebar::SessionId::new(
                &task.target.provider,
                &task.target.flavor,
                &task.target.session_id,
            );
            self.close_management();
            self.bind_stored(session);
        }
    }
}

fn validate_management_snapshot(
    panel: &Management,
    query: &Query,
) -> Result<(), String> {
    if let Query::Detail { target, .. } | Query::DetailMore { target } = query {
        if panel.center.selected.as_ref() != Some(target) {
            return Err("Management detail request changed; previous snapshot and drafts retained".into());
        }
    }
    Ok(())
}

fn admit_source_authority(snapshot: &mut Snapshot, lane: DetailSource) {
    for task in &mut snapshot.tasks {
        if lane != DetailSource::Source || task.target.owner.is_empty()
            || task.source_action_owner.as_deref() != Some(task.target.owner.as_str()) {
            task.source_action_owner = None;
        } else { task.current = false; }
    }
}
fn source_owned_task<'a>(panel: &'a Management, target: &crate::management::Target) -> Option<&'a crate::management::Task> {
    if !panel.source_observed { return None; }
    let mut matches = panel.source.tasks.iter().filter(|task| &task.target == target);
    let task = matches.next()?;
    if matches.next().is_some() || task.target.owner.is_empty()
        || task.source_action_owner.as_deref() != Some(task.target.owner.as_str()) { return None; }
    Some(task)
}
fn save_management_tasks(saved: &mut Vec<crate::management::Task>, tasks: &[crate::management::Task]) {
    for task in tasks {
        if let Some(existing) = saved.iter_mut().find(|old| old.target == task.target) { *existing = task.clone(); }
        else { saved.push(task.clone()); }
    }
}
fn receipt_notice(receipt: &crate::management::Receipt) -> (String, bool) {
    if receipt.outcome == crate::management::Outcome::Unknown {
        return (format!("Unknown: {}; exact request retained, do not repeat", crate::management::preview(&receipt.message)), false);
    }
    (format!("{:?}: {} — refresh to observe owner postcondition", receipt.outcome, crate::management::preview(&receipt.message)), true)
}
fn receipt_took(receipt: &crate::management::Receipt) -> bool {
    matches!(receipt.outcome, crate::management::Outcome::Completed | crate::management::Outcome::Accepted)
}
fn owner_took(response: &serde_json::Value) -> bool {
    response.get("success").and_then(|v| v.as_bool()) != Some(false)
        && serde_json::from_value::<crate::management::Receipt>(response.get("data").cloned().unwrap_or_default())
            .is_ok_and(|receipt| receipt_took(&receipt))
}
fn settle_drafts(panel: &mut Management, key: &DraftKey) {
    panel.drafts.remove(key);
    panel.form_drafts.remove(key);
}
fn management_now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis().min(u128::from(u64::MAX)) as u64).unwrap_or(u64::MAX)
}
fn prepare_form_draft(panel: &mut Management) -> Result<(), String> {
    let Some(action) = panel.action.as_ref() else { return Ok(()); };
    let Some(attention) = action.attention.as_ref() else { return Ok(()); };
    let Some(form) = attention.response_form.as_ref() else { return Ok(()); };
    let key = DraftKey::of(action);
    if let Some(draft) = panel.form_drafts.get_mut(&key) { return draft.reopen(); }
    let draft = crate::management::form::Draft::new(form.clone(), action.request_id.clone(), &attention.request_id)?;
    panel.form_drafts.insert(key, draft);
    Ok(())
}
fn validate_captured_action(
    panel: &Management,
    action: &crate::management::Action,
) -> Result<Option<crate::management::ResumeMode>, String> {
    let current = match panel.action_route.as_ref().unwrap_or(&ActionRoute::Runtime) {
        ActionRoute::Source { .. } => {
            source_owned_task(panel, &action.target).ok_or("Original source action authority is no longer admitted; draft retained")?
        }
        ActionRoute::Runtime => {
            let current = panel.writer.tasks.iter().find(|task| task.target == action.target)
                .or_else(|| panel.center.snapshot.tasks.iter().find(|task| task.target == action.target))
                .ok_or("Original action target is no longer observed; draft retained")?;
            current
        }
    };
    if current.generation != action.expected_generation || current.turn_id != action.expected_turn_id {
        return Err("Owner generation, turn or capability changed; review current target before sending. Draft retained".into());
    }
    if let Some(attention) = &action.attention {
        let detail = panel.center.detail.as_ref().filter(|detail| detail.target == action.target).unwrap_or(current);
        if !detail.attention.iter().any(|pending| {
            pending.target == attention.target
                && pending.request_id == attention.request_id
                && pending.connection_id == attention.connection_id
                && pending.turn_id == attention.turn_id
                && pending.response_form == attention.response_form
        }) {
            return Err(
                "Original request resolved or changed; its draft is retained and was not sent"
                    .into(),
            );
        }
    }
    Ok(current.resume_mode)
}

fn runtime_endpoint(
    panel: &Management,
    paths: &std::collections::BTreeMap<crate::management::Target, PathBuf>,
    target: &crate::management::Target,
) -> Option<PathBuf> {
    let mut target = target.clone();
    let mut seen = std::collections::BTreeSet::new();
    while seen.insert(target.clone()) {
        if let Some(path) = paths.get(&target) {
            return Some(path.clone());
        }
        target = panel
            .center
            .snapshot
            .tasks
            .iter()
            .find(|task| task.target == target)?
            .parent
            .clone()?;
    }
    None
}
fn disable_open(task: &mut crate::management::Task) {
    for capability in &mut task.capabilities {
        if capability.action == ActionKind::Open {
            capability.available = false;
            capability.reason = Some("No currently verified owner endpoint for this target".into());
        }
    }
}

fn action_notice(
    response: &serde_json::Value,
) -> (String, bool) {
    if response.get("success").and_then(|v| v.as_bool()) == Some(false) {
        return (
            format!(
                "Owner rejected action: {}; draft retained",
                response
                    .get("error")
                    .map_or_else(|| "unspecified owner refusal".into(), ToString::to_string)
            ),
            true,
        );
    }
    match serde_json::from_value::<crate::management::Receipt>(
        response.get("data").cloned().unwrap_or_default(),
    ) {
        Ok(receipt) => receipt_notice(&receipt),
        Err(error) => (
            format!(
                "Action outcome uncertain: {error}; draft and request retained, no automatic retry"
            ),
            false,
        ),
    }
}

impl Management {
    fn runtime_query_due(&mut self, now: Instant) -> Option<Query> {
        if self.pending.is_some()
            || self.reading.is_some()
            || self.writer_query.is_some()
            || self.action.is_some()
            || self.center.searching
            || self.awaiting.is_some()
        {
            return None;
        }
        if let Some(target) = self.refresh_detail.take() {
            if self.center.selected.as_ref() == Some(&target) {
                return Some(Query::Detail { target, cursor: None });
            }
        }
        if now < self.next_runtime_refresh {
            return None;
        }
        self.next_runtime_refresh = now + Duration::from_secs(3);
        Some(Query::default())
    }
    pub(super) fn rows(&mut self, width: usize, height: usize) -> Vec<String> {
        self.painted = None;
        if let Some(flow) = self.role.as_mut() {
            return flow.rows(&self.center.notice, width, height);
        }
        if let Some(action) = &self.action {
            if action.attention.as_ref().is_some_and(|a| a.response_form.is_some()) {
                return match self.form_drafts.get_mut(&DraftKey::of(action)) {
                    Some(draft) => draft.rows(action, &self.center.notice, width, height),
                    None => vec!["Structured response unavailable; Esc retains draft".into()],
                };
            }
            let draft = self
                .drafts
                .get(&DraftKey::of(action))
                .map(String::as_str)
                .unwrap_or("");
            if self.confirmation.inspecting || needs_confirmation(self.action_route.as_ref(), action) {
                return self.confirmation.rows(action, self.action_route.as_ref(), draft, &self.center.notice, width, height);
            }
            let selected_choice = self
                .action_choices
                .iter()
                .position(|choice| DraftKey::of(choice) == DraftKey::of(action))
                .map_or(1, |at| at + 1);
            let target = &action.target;
            let title = if action.action == ActionKind::CancelQueued { "Cancel queued input".into() }
                else { format!("{:?}", action.action) };
            let task = self.center.task().filter(|task| task.target == *target);
            let runtime = match (target.provider.as_str(), target.flavor.as_str()) {
                ("ox", "v0" | "v1") => "OX".into(),
                (provider, flavor) => format!("{provider} / {flavor}"),
            };
            let mut rows = vec![format!("{title} · {runtime}"),
                format!("Session  {}", target.session_id)];
            if let Some(task) = task {
                if !task.title.is_empty() && task.title != target.session_id { rows.push(format!("Chat  {}", task.title)); }
                let source = task.model_observation.as_ref();
                let basis = match source.map(|value| value.source) {
                    Some(crate::management::ModelSource::Admission) => "Last accepted",
                    Some(crate::management::ModelSource::SessionPreference) => "Preference",
                    _ => "Model",
                };
                let model = task.model.as_deref().unwrap_or("unknown");
                let provider = source.and_then(|value| value.selected.as_ref()).and_then(|config| config.provider.as_deref());
                rows.push(provider.map_or_else(|| format!("{basis}  {model}"), |name| format!("{basis}  {name}/{model}")));
            }
            if self.action_choices.len() > 1 {
                rows.push(format!("{selected_choice}/{} · Tab or Shift+Tab to change", self.action_choices.len()));
            }
            if let Some(operation) = &action.target_operation_id {
                if action.action == ActionKind::CancelQueued {
                    if let Some(preview) = self
                        .center
                        .task()
                        .and_then(|task| {
                            task.queued_admissions
                                .iter()
                                .find(|queued| &queued.id == operation)
                        })
                        .and_then(|queued| queued.preview.as_ref())
                    {
                        rows.push(format!("Queued input: {preview}"));
                    }
                }
                rows.push(format!("Operation  {operation}"));
            }
            if let Some(attention) = &action.attention {
                rows.push(format!("Request  {}", attention.request_id));
                rows.extend(crate::paint::wrap_words(&crate::management::preview(&attention.preview), width.max(1)));
            }
            let message = matches!(action.action, ActionKind::Send | ActionKind::Steer | ActionKind::Respond)
                || action.action == ActionKind::Resume && task.is_some_and(|t| t.resume_mode == Some(crate::management::ResumeMode::Prompt));
            let reserved = 1 + usize::from(message);
            rows.truncate(height.saturating_sub(reserved));
            if !self.center.notice.is_empty() {
                let notice = crate::paint::wrap_words(&self.center.notice, width.max(1));
                rows.extend(notice.into_iter().take(height.saturating_sub(rows.len() + reserved)));
            }
            if message {
                let text: String = draft.chars().filter(|ch| !ch.is_control()).collect();
                rows.push(if text.is_empty() { "> Type a message".into() }
                    else { format!("> {}", crate::selector::input_tail(&text, width.saturating_sub(2))) });
            }
            let hint = match (message, width >= 40) {
                (true, true) => "Enter send · F1 target · Esc keep draft",
                (true, false) => "Enter send  F1  Esc",
                (false, true) => "Enter confirm · F1 target · Esc back",
                (false, false) => "Enter apply  F1  Esc",
            };
            rows.push(hint.into());
            return rows
                .into_iter()
                .take(height)
                .map(|line| crate::paint::truncate_cells(&crate::management::preview(&line), width))
                .collect();
        }
        let mut frame = self.center.rendered(width, height.saturating_sub(1));
        if let Some(task) = self.center.task() {
            let actions = [
                (ActionKind::New, "e new session"),
                (ActionKind::Send, "s send"),
                (ActionKind::Steer, "t steer"),
                (ActionKind::Interrupt, "i interrupt active"),
                (ActionKind::CancelQueued, "q cancel queued"),
                (ActionKind::Resume, "u resume"),
                (ActionKind::Close, "c close"),
                (ActionKind::Respond, "a respond"),
                (ActionKind::Fork, "f fork"),
                (ActionKind::Archive, "A archive"),
                (ActionKind::Unarchive, "U unarchive"),
                (ActionKind::Delete, "D delete"),
            ]
            .into_iter()
            .filter(|(kind, _)| task.allows(*kind))
            .map(|(_, label)| label)
            .chain(task.allows_role_new().then_some("R new with role"))
            .chain(task.detail_progress.as_ref().is_some_and(|progress| progress.more).then_some("+ read more"))
            .collect::<Vec<_>>()
            .join(" · ");
            if !actions.is_empty() {
                frame
                    .rows
                    .insert(1, crate::paint::truncate_cells(&actions, width));
                for (row, _) in &mut frame.hits {
                    *row += 1;
                }
            }
        }
        let rows = frame.rows.clone();
        self.painted = Some(frame);
        rows
    }
}

