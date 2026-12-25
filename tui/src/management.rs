pub use ox_protocol::management::*;
use crate::palette::{self, Style};
use std::collections::{BTreeMap, BTreeSet};
pub(crate) mod form;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DraftKey {
    pub target: Target,
    pub action: ActionKind,
    pub attention: Option<(Target, String, String, Option<String>)>,
    pub response_form: Option<String>,
    pub operation: Option<String>,
    pub continuation: Option<(String, String, u64, String)>,
}
impl DraftKey {
    pub fn of(action: &Action) -> Self {
        Self {
            target: action.target.clone(),
            action: action.action,
            attention: action.attention.as_ref().map(|a| {
                (
                    a.target.clone(),
                    a.connection_id.clone(),
                    a.request_id.clone(),
                    a.turn_id.clone(),
                )
            }),
            response_form: action.attention.as_ref().and_then(|a| a.response_form.as_ref())
                .map(|form| serde_json::to_string(form).expect("response form serializes")),
            operation: action.target_operation_id.clone(),
            continuation: action.continuation.as_ref().map(|c| {
                (
                    c.operation_id.clone(),
                    c.execution_id.clone(),
                    c.revision,
                    c.boot.clone(),
                )
            }),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    NeedsYou,
    Working,
    Ready,
    Inactive,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grouping {
    #[default]
    Project,
    Status,
    Model,
}
pub(crate) struct Rendered {
    pub rows: Vec<String>,
    pub hits: Vec<(usize, Target)>,
    pub list_width: usize,
    pub revision: u64,
}
impl Rendered {
    pub fn target(&self, row: usize, col: usize) -> Option<&Target> {
        if col >= self.list_width {
            return None;
        }
        self.hits
            .iter()
            .find(|(line, _)| *line == row)
            .map(|(_, target)| target)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetailSource {
    Source,
    Observer,
    Writer,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DetailObservation {
    pub target: Target,
    pub revision: u64,
    source: DetailSource,
    scope: String,
    source_revision: Option<String>,
    observed_at_ms: Option<u64>,
    freshness: Freshness,
    warnings: Vec<String>,
}
#[derive(Default)]
pub(crate) struct Center {
    pub snapshot: Snapshot,
    pub selected: Option<Target>,
    pub expanded: BTreeSet<Target>,
    pub hidden: BTreeSet<Target>,
    pub show_hidden: bool,
    pub details_view: bool,
    pub detail_scroll: usize,
    pub detail_scroll_limit: std::cell::Cell<usize>,
    pub filter: Filter,
    pub grouping: Grouping,
    pub notice: String,
    pub search: String,
    pub searching: bool,
    pub detail: Option<Task>,
    pub detail_observations: Vec<DetailObservation>,
    pub revision: u64,
    pub row_order: BTreeMap<Target, (Status, usize)>,
    pub next_order: usize,
}
impl Center {
    pub fn install(&mut self, mut snapshot: Snapshot) {
        for task in &mut snapshot.tasks {
            task.bound();
        }
        self.detail = None;
        self.detail_observations.clear();
        self.revision = self.revision.wrapping_add(1);
        self.snapshot = snapshot;
        let present: BTreeSet<Target> = self.snapshot.tasks.iter().map(|t| t.target.clone()).collect();
        self.row_order.retain(|target, _| present.contains(target));
        let statuses: Vec<(Target, Status)> = self.snapshot.tasks.iter().map(|t| (t.target.clone(), self.status(t))).collect();
        for (target, status) in statuses {
            let keep = self.row_order.get(&target).is_some_and(|(old, _)| *old == status);
            if !keep {
                let seq = self.next_order;
                self.next_order = self.next_order.wrapping_add(1);
                self.row_order.insert(target, (status, seq));
            }
        }
        let visible = self.visible();
        if !visible
            .iter()
            .any(|(task, _)| Some(&task.target) == self.selected.as_ref())
        {
            self.selected = visible.first().map(|(task, _)| task.target.clone());
            self.detail_scroll = 0;
            self.detail = None;
        }
    }
    pub fn select_asking(&mut self) {
        let rows = self.visible();
        let asks = |task: &Task| self.status(task) == Status::NeedsYou;
        let target = rows.iter().find(|(task, _)| task.current && asks(task))
            .or_else(|| rows.iter().find(|(task, _)| asks(task)))
            .map(|(task, _)| task.target.clone());
        if let Some(target) = target.filter(|target| self.selected.as_ref() != Some(target)) {
            self.detail_scroll = 0;
            self.selected = Some(target);
            self.detail = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }
    fn is_hidden(&self, task: &Task) -> bool {
        let mut current = Some(&task.target);
        let mut seen = BTreeSet::new();
        while let Some(target) = current {
            if self.hidden.contains(target) {
                return true;
            }
            if !seen.insert(target) {
                break;
            }
            current = self.snapshot.tasks.iter()
                .find(|candidate| &candidate.target == target)
                .and_then(|candidate| candidate.parent.as_ref());
        }
        false
    }
    pub fn toggle_hidden(&mut self) {
        let Some(target) = self.selected.clone() else {
            return;
        };
        let hidden = self
            .snapshot
            .tasks
            .iter()
            .find(|t| t.target == target)
            .is_some_and(|t| self.is_hidden(t));
        if hidden {
            let mut current = Some(target);
            let mut seen = BTreeSet::new();
            while let Some(id) = current {
                if !seen.insert(id.clone()) {
                    break;
                }
                self.hidden.remove(&id);
                current = self
                    .snapshot
                    .tasks
                    .iter()
                    .find(|t| t.target == id)
                    .and_then(|t| t.parent.clone());
            }
        } else {
            self.hidden.insert(target);
        }
        self.visibility_changed();
    }
    pub fn toggle_show_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        if self.show_hidden {
            self.filter = Filter::All;
            self.search.clear();
            self.expanded
                .extend(self.snapshot.tasks.iter().map(|t| t.target.clone()));
        }
        self.visibility_changed();
    }
    fn visibility_changed(&mut self) {
        let rows = self.visible();
        if rows.iter().any(|(task, _)| Some(&task.target) == self.selected.as_ref()) {
            self.layout_changed();
        } else {
            let selected = rows.first().map(|(task, _)| task.target.clone());
            self.selected = selected;
            self.revision = self.revision.wrapping_add(1);
            self.detail = None;
            self.detail_observations.clear();
            self.detail_scroll = 0;
        }
    }
    pub fn scroll_details(&mut self, delta: isize) {
        self.detail_scroll = self
            .detail_scroll
            .min(self.detail_scroll_limit.get())
            .saturating_add_signed(delta)
            .min(self.detail_scroll_limit.get());
        self.details_view = true;
    }
    pub fn status(&self, root: &Task) -> Status {
        let mut status = effective_status(root);
        let mut seen = BTreeSet::new();
        let mut pending = vec![root.target.clone()];
        while let Some(parent) = pending.pop() {
            if !seen.insert(parent.clone()) {
                continue;
            }
            for task in self
                .snapshot
                .tasks
                .iter()
                .filter(|t| t.parent.as_ref() == Some(&parent))
            {
                let next = effective_status(task);
                if priority(next) < priority(status) {
                    status = next;
                }
                pending.push(task.target.clone());
            }
        }
        status
    }
    pub fn visible(&self) -> Vec<(&Task, usize)> {
        let mut roots: Vec<_> = self
            .snapshot
            .tasks
            .iter()
            .filter(|t| {
                t.parent.as_ref().is_none_or(|parent| {
                    !self
                        .snapshot
                        .tasks
                        .iter()
                        .any(|candidate| &candidate.target == parent)
                })
            })
            .filter(|t| self.matches(self.status(t)))
            .collect();
        roots.sort_by_key(|t| (
            if self.grouping == Grouping::Status { priority(self.status(t)) } else { 0 },
            self.group(t),
            self.row_order.get(&t.target).map_or(usize::MAX, |(_, seq)| *seq),
            t.title.clone(),
            t.target.clone(),
        ));
        let mut rows = vec![];
        let mut seen = BTreeSet::new();
        for root in roots {
            self.append(root, 0, &mut seen, &mut rows);
        }
        if self.search.trim().is_empty() {
            return rows;
        }
        let needle = self.search.to_lowercase();
        let mut wanted = BTreeSet::new();
        for task in &self.snapshot.tasks {
            let haystack = format!(
                "{} {} {} {} {} {} {} {}",
                task.title,
                task.target.session_id,
                task.target.provider,
                task.target.flavor,
                task.project.as_deref().unwrap_or(""),
                task.cwd.as_deref().unwrap_or(""),
                task.model.as_deref().unwrap_or(""),
                task.prompt.as_deref().unwrap_or("")
            )
            .to_lowercase();
            if haystack.contains(&needle) {
                wanted.insert(task.target.clone());
                let mut parent = task.parent.clone();
                let mut seen = BTreeSet::new();
                while let Some(id) = parent {
                    if !seen.insert(id.clone()) {
                        break;
                    }
                    wanted.insert(id.clone());
                    parent = self
                        .snapshot
                        .tasks
                        .iter()
                        .find(|t| t.target == id)
                        .and_then(|t| t.parent.clone());
                }
            }
        }
        rows.into_iter()
            .filter(|(task, _)| wanted.contains(&task.target))
            .collect()
    }
    pub fn search_changed(&mut self) {
        self.detail_scroll = 0;
        self.revision = self.revision.wrapping_add(1);
        self.detail = None;
        let rows = self.visible();
        if !rows
            .iter()
            .any(|(t, _)| Some(&t.target) == self.selected.as_ref())
        {
            self.selected = rows.first().map(|(t, _)| t.target.clone());
        }
    }
    fn append<'a>(
        &'a self,
        task: &'a Task,
        depth: usize,
        seen: &mut BTreeSet<Target>,
        rows: &mut Vec<(&'a Task, usize)>,
    ) {
        if (!self.show_hidden && self.is_hidden(task)) || !seen.insert(task.target.clone()) {
            return;
        }
        rows.push((task, depth));
        if self.expanded.contains(&task.target) || !self.search.trim().is_empty() {
            for child in self
                .snapshot
                .tasks
                .iter()
                .filter(|t| t.parent.as_ref() == Some(&task.target))
            {
                self.append(child, depth + 1, seen, rows);
            }
        }
    }
    fn matches(&self, status: Status) -> bool {
        match self.filter {
            Filter::All => true,
            Filter::NeedsYou => status == Status::NeedsYou,
            Filter::Working => status == Status::Working,
            Filter::Ready => status == Status::Ready,
            Filter::Inactive => status == Status::Inactive,
        }
    }
    fn group(&self, t: &Task) -> String {
        match self.grouping {
            Grouping::Project => t
                .project
                .clone()
                .or_else(|| t.cwd.clone())
                .unwrap_or_else(|| "Project unknown".into()),
            Grouping::Status => format!("{:?}", self.status(t)),
            Grouping::Model => t.model.clone().unwrap_or_else(|| "Model unknown".into()),
        }
    }
    pub fn task(&self) -> Option<&Task> {
        self.detail
            .as_ref()
            .filter(|t| Some(&t.target) == self.selected.as_ref())
            .or_else(|| {
                self.snapshot
                    .tasks
                    .iter()
                    .find(|t| Some(&t.target) == self.selected.as_ref())
            })
    }
    pub fn move_by(&mut self, delta: isize) {
        let rows = self.visible();
        if rows.is_empty() {
            return;
        }
        let old = rows
            .iter()
            .position(|(t, _)| Some(&t.target) == self.selected.as_ref())
            .unwrap_or(0);
        let at = old.saturating_add_signed(delta).min(rows.len() - 1);
        let target = rows[at].0.target.clone();
        if self.selected.as_ref() != Some(&target) {
            self.detail_scroll = 0;
            self.selected = Some(target);
            self.detail = None;
            self.revision = self.revision.wrapping_add(1);
        }
    }
    pub fn cycle_filter(&mut self) {
        self.filter = match self.filter {
            Filter::All => Filter::NeedsYou,
            Filter::NeedsYou => Filter::Working,
            Filter::Working => Filter::Ready,
            Filter::Ready => Filter::Inactive,
            Filter::Inactive => Filter::All,
        };
        let snap = self.snapshot.clone();
        self.install(snap);
    }
    pub fn cycle_group(&mut self) {
        self.layout_changed();
        self.grouping = match self.grouping {
            Grouping::Project => Grouping::Status,
            Grouping::Status => Grouping::Model,
            Grouping::Model => Grouping::Project,
        };
    }
    pub fn toggle_children(&mut self) {
        self.layout_changed();
        if let Some(id) = self.selected.clone() {
            if !self.expanded.remove(&id) {
                self.expanded.insert(id);
            }
        }
    }
    fn layout_changed(&mut self) {
        let previous = self.revision;
        self.revision = self.revision.wrapping_add(1);
        self.detail_observations.retain(|observation| {
            observation.revision == previous
                && self.selected.as_ref() == Some(&observation.target)
        });
        for observation in &mut self.detail_observations {
            observation.revision = self.revision;
        }
    }
    pub fn install_detail(&mut self, mut task: Task, revision: u64) {
        if self.revision == revision && self.selected.as_ref() == Some(&task.target) {
            task.bound();
            self.detail = Some(task);
        }
    }
    pub fn observe_detail(
        &mut self,
        target: &Target,
        revision: u64,
        source: DetailSource,
        snapshot: &Snapshot,
    ) {
        if self.revision != revision || self.selected.as_ref() != Some(target) {
            return;
        }
        self.detail_observations.retain(|old| {
            old.target == *target && old.revision == revision && old.source != source
        });
        self.detail_observations.push(DetailObservation {
            target: target.clone(),
            revision,
            source,
            scope: preview(&snapshot.scope),
            source_revision: snapshot.source_revision.as_deref().map(preview),
            observed_at_ms: snapshot.observed_at_ms,
            freshness: snapshot.freshness,
            warnings: snapshot.warnings.iter().map(|s| preview(s)).collect(),
        });
    }
    fn detail_observations(&self) -> impl Iterator<Item = &DetailObservation> {
        self.detail_observations.iter().filter(|observation| {
            self.selected.as_ref() == Some(&observation.target)
                && self.revision == observation.revision
        })
    }
    fn detail_observation_rows(&self, compact: bool) -> Vec<String> {
        let observations: Vec<_> = self.detail_observations().collect();
        let mut rows = Vec::new();
        if compact {
            let count: usize = observations.iter().map(|o| o.warnings.len()).sum();
            if let Some(warning) = observations.iter().find_map(|o| o.warnings.first()) {
                let more = if count > 1 { format!(" (+{} more)", count - 1) } else { String::new() };
                rows.push(format!("! Detail: {warning}{more}"));
            }
            if let Some(observation) = observations.iter().find(|o| !o.warnings.is_empty()).or_else(|| observations.last()) {
                rows.push(format!("Detail scope: {} · {:?}", observation.scope, observation.freshness));
            }
        } else {
            for observation in observations {
                for warning in &observation.warnings {
                    rows.push(format!("! Detail {:?}: {warning}", observation.source));
                }
                rows.push(format!("Detail {:?} scope: {}", observation.source, observation.scope));
                rows.push(format!("Detail {:?} · observed {} · revision {}", observation.freshness,
                    seen(observation.observed_at_ms), observation.source_revision.as_deref().unwrap_or("unknown")));
            }
        }
        rows
    }
    pub fn rendered(&self, width: usize, height: usize) -> Rendered {
        if self.details_view {
            let mut detail = Vec::new();
            if !self.notice.is_empty() {
                detail.extend(crate::paint::wrap_words(
                    &preview(&self.notice),
                    width.max(1),
                ));
            }
            for warning in &self.snapshot.warnings {
                if warning!=&self.notice {
                    detail.extend(crate::paint::wrap_words(&format!("! {}",preview(warning)),width.max(1)));
                }
            }
            detail.extend(self.detail_rows(width));
            let budget = height.saturating_sub(2);
            self.detail_scroll_limit
                .set(detail.len().saturating_sub(budget.max(1)));
            let start = self
                .detail_scroll
                .min(detail.len().saturating_sub(budget.max(1)));
            let mut rows = vec![palette::styled(&format!(
                "Details {}-{}/{} · PgUp/PgDn scroll",
                start + 1,
                (start + budget).min(detail.len()),
                detail.len()
            ), Style::Key)];
            rows.extend(detail.into_iter().skip(start).take(budget));
            rows.push(palette::styled("PgUp/PgDn scroll · ? back", Style::Dim));
            return Rendered {
                rows: rows
                    .into_iter()
                    .take(height)
                    .map(|line| crate::paint::truncate_cells(&line, width))
                    .collect(),
                hits: vec![],
                list_width: 0,
                revision: self.revision,
            };
        }
        let roots: Vec<_> = self
            .snapshot
            .tasks
            .iter()
            .filter(|t| t.parent.is_none())
            .collect();
        let hidden: Vec<_> = self
            .snapshot
            .tasks
            .iter()
            .filter(|task| self.is_hidden(task))
            .collect();
        let tabs = [
            (Filter::All, "All", roots.len()),
            (
                Filter::NeedsYou,
                "Needs you",
                roots
                    .iter()
                    .filter(|t| self.status(t) == Status::NeedsYou)
                    .count(),
            ),
            (
                Filter::Working,
                "Working",
                roots
                    .iter()
                    .filter(|t| self.status(t) == Status::Working)
                    .count(),
            ),
            (
                Filter::Ready,
                "Ready",
                roots
                    .iter()
                    .filter(|t| self.status(t) == Status::Ready)
                    .count(),
            ),
            (
                Filter::Inactive,
                "Inactive",
                roots
                    .iter()
                    .filter(|t| self.status(t) == Status::Inactive)
                    .count(),
            ),
        ];
        let header_left = {
            let title = palette::styled("Task Command Center", Style::Key);
            let group_meta = palette::styled(&format!(" · Group: {:?} (g)", self.grouping), Style::Dim);
            let hidden_meta = if self.hidden.is_empty() {
                String::new()
            } else {
                palette::styled(
                    &format!(" · {} hidden{}", hidden.len(), if self.show_hidden { " (shown)" } else { "" }),
                    Style::Metadata,
                )
            };
            format!("{title}{group_meta}{hidden_meta}")
        };
        let header_right = palette::styled("? details", Style::Metadata);
        let header_line = {
            let left_w = crate::paint::cells(&header_left);
            let right_w = crate::paint::cells(&header_right);
            if left_w + right_w + 2 <= width {
                format!("{header_left}{}{header_right}", " ".repeat(width - left_w - right_w))
            } else {
                crate::paint::truncate_cells(&header_left, width)
            }
        };
        let tab_bar = render_filter_tabs(&tabs, self.filter, width);
        let divider = palette::styled(&crate::glyphs::pick("─", "─", "-").repeat(width), Style::Border);
        let mut out = vec![header_line, tab_bar, divider];
        if self.searching || !self.search.is_empty() {
            out.push(palette::styled(&format!(
                "/ {}{}",
                preview(&self.search),
                if self.searching {
                    " ▌ · Enter keep · Esc clear"
                } else {
                    " · / edit"
                }
            ), Style::Accent));
        }
        let line = |text: String| {
            if crate::paint::cells(&text) <= width { text }
            else { format!("{}… F1", crate::paint::truncate_cells(&text, width.saturating_sub(4))) }
        };
        if !self.notice.is_empty() {
            out.push(palette::styled(&line(preview(&self.notice)), Style::Accent));
        }
        if let Some(warning) = self.snapshot.warnings.first() {
            out.push(palette::styled(&line(format!(
                "! {}{}",
                preview(warning),
                if self.snapshot.warnings.len() > 1 {
                    format!(" (+{} warnings)", self.snapshot.warnings.len() - 1)
                } else {
                    String::new()
                }
            )), Style::Stopped));
        }
        let footer = palette::styled(if width >= 84 {
            "Tab filter · / search · g group · Space children · Enter open · d details · r refresh"
        } else if width>=43 {
            "Enter open · / search · Tab filter · r read"
        } else { "Enter open · r read" }, Style::Dim);
        let tail = palette::styled(
            if width<43 { "F1 details · Esc back" }
            else if self.snapshot.next_cursor.is_some() {
                "? details · H hidden · h restore · p next · Esc back"
            } else {
                "? details · H hidden · h hide/restore · Esc back"
            },
            Style::Dim,
        );
        let body = height.saturating_sub(out.len() + 2);
        let wide = width >= 100;
        let list_width = if wide { width * 55 / 100 } else { width };
        let list_height = if wide {
            body
        } else {
            body.saturating_sub(5).max(1)
        };
        let mut list = vec![styled_columns_header(list_width)];
        let rows = self.visible();
        let has_children_set: BTreeSet<&Target> = self
            .snapshot
            .tasks
            .iter()
            .filter_map(|t| t.parent.as_ref())
            .collect();
        let mut rendered = Vec::new();
        let mut group = String::new();
        for (idx, (task, depth)) in rows.iter().enumerate() {
            let next = self.group(task);
            if *depth == 0 && group != next {
                let heading = format!("{} {}", crate::glyphs::pick("─", "─", "-"), preview(&next));
                rendered.push((palette::styled(&crate::paint::truncate_cells(&heading, list_width), Style::Metadata), false, None));
                group = next;
            }
            let selected = Some(&task.target) == self.selected.as_ref();
            let status = self.status(task);
            let has_children = has_children_set.contains(&task.target);
            let expanded = self.expanded.contains(&task.target);
            let is_last_child = *depth > 0 && rows.get(idx + 1).is_none_or(|(_, d)| *d < *depth);
            let line = styled_task_row(
                task,
                *depth,
                has_children,
                expanded,
                is_last_child,
                self.is_hidden(task),
                status,
                selected,
                list_width,
            );
            rendered.push((line, selected, Some(task.target.clone())));
        }
        let selected = rendered
            .iter()
            .position(|(_, selected, _)| *selected)
            .unwrap_or(0);
        let budget = list_height.saturating_sub(1);
        let start = selected
            .saturating_sub(budget / 2)
            .min(rendered.len().saturating_sub(budget));
        let mut hits = Vec::new();
        for (line, _, target) in rendered.into_iter().skip(start).take(budget) {
            if let Some(target) = target {
                hits.push((out.len() + list.len(), target));
            }
            list.push(line);
        }
        if list.len() == 1 {
            list.push(palette::styled("No matching rows in this observed scope", Style::Dim));
        }
        let detail_width = if wide {
            width.saturating_sub(list_width + 3)
        } else {
            width
        };
        let detail = if wide {
            self.detail_rows(detail_width)
        } else {
            self.compact_detail_rows(detail_width)
        };
        if wide {
            let sep = palette::styled(crate::glyphs::pick("│", "│", "|"), Style::Border);
            for index in 0..body {
                let left = list.get(index).map(String::as_str).unwrap_or("");
                let right = detail.get(index).map(String::as_str).unwrap_or("");
                out.push(format!("{} {sep} {right}", pad_ansi(left, list_width)));
            }
        } else {
            out.extend(list.into_iter().take(list_height));
            let remain = height.saturating_sub(out.len() + 2);
            out.extend(detail.into_iter().take(remain));
        }
        out.push(footer);
        out.push(tail);
        hits.retain(|(row, _)| *row < height);
        Rendered {
            rows: out
                .into_iter()
                .take(height)
                .map(|line| crate::paint::truncate_cells(&line, width))
                .collect(),
            hits,
            list_width,
            revision: self.revision,
        }
    }
    fn compact_detail_rows(&self, width: usize) -> Vec<String> {
        let Some(task) = self.task() else {
            return vec!["Details — select a task".into()];
        };
        let mut rows = vec![
            format!(
                "Details — {}{} · {}",
                if task.current { "● " } else { "" },
                task.title,
                status_label(effective_status(task))
            ),
            format!(
                "Model {}{} · Branch {} · {:?}",
                task.model.as_deref().unwrap_or("unknown"),
                model_source_label(task),
                task.branch.as_deref().unwrap_or("unknown"),
                task.freshness
            ),
        ];
        if !task.queued_admissions.is_empty() {
            rows.push(format!("{} queued · q choose input", task.queued_admissions.len()));
        }
        if let Some(active)=&task.active_operation {
            rows.push(format!("{} · {}",active.status.as_deref().unwrap_or("Pending"),active.id));
        }
        rows.extend(role_summary_row(task));
        rows.extend(config_role_summary_row(task));
        rows.extend(usage_rows(task));
        rows.extend(detail_progress_rows(task));
        rows.extend(self.detail_observation_rows(true));
        rows.push("F1 details · PgUp/PgDn scroll".into());
        let text = task
            .attention
            .first()
            .map(|a| format!("Needs you at {}: {}", a.target.session_id, a.preview))
            .or_else(|| task.preview.clone())
            .or_else(|| task.prompt.clone())
            .unwrap_or_else(|| "No bounded preview supplied by owner".into());
        rows.extend(
            crate::paint::wrap_cols(&preview(&text), width.max(1))
                .into_iter()
                .take(3),
        );
        rows.into_iter()
            .flat_map(|line| crate::paint::wrap_words(&preview(&line), width.max(1)))
            .collect()
    }
    fn detail_rows(&self, width: usize) -> Vec<String> {
        let Some(task) = self.task() else {
            return vec!["Details — select a task".into()];
        };
        let mut out = vec![
            format!(
                "Details — {}{}",
                if task.current { "● " } else { "" },
                task.title
            ),
            format!(
                "{} / {} / {}",
                task.target.provider, task.target.flavor, task.target.session_id
            ),
            format!(
                "{} · {:?} · observed {}",
                status_label(effective_status(task)),
                task.freshness,
                seen(task.observed_at_ms)
            ),
        ];
        if let Some(project) = task.project.as_ref().or(task.cwd.as_ref()) {
            out.push(format!("Project: {project}"));
        }
        if task.model.is_some() || task.model_observation.is_some() {
            out.push(format!(
                "Model: {}{}",
                task.model.as_deref().unwrap_or("unknown"),
                model_source_label(task)
            ));
        }
        if let Some(observation) = &task.model_observation {
            if let Some(config) = &observation.selected {
                if let Some(provider) = &config.provider {
                    out.push(format!("Provider: {provider}"));
                }
                if let Some(thinking) = &config.thinking {
                    out.push(format!("Thinking: {thinking}"));
                }
            }
            if observation.configured.is_some() && observation.configured != observation.selected {
                let config = observation.configured.as_ref().unwrap();
                out.push(format!(
                    "Stored preference: {} / {} / {}",
                    config.provider.as_deref().unwrap_or("unknown"),
                    config.model.as_deref().unwrap_or("unknown"),
                    config.thinking.as_deref().unwrap_or("unknown")
                ));
            }
        }
        if let Some(branch) = &task.branch {
            out.push(format!("Branch: {branch}"));
        }
        if let Some(active) = &task.active_operation {
            out.push(format!("Operation  {} · {}",active.status.as_deref().unwrap_or("Pending"),active.id));
        }
        if !task.queued_admissions.is_empty() {
            out.push(format!("{} queued · q choose the input to cancel",task.queued_admissions.len()));
        }
        for attention in &task.attention {
            out.push(format!("Needs you · {} · {}",attention.target.session_id,attention.preview));
        }
        out.extend(usage_rows(task));
        out.extend(detail_progress_rows(task));
        out.extend(role_observation_rows(task));
        out.extend(config_role_rows(task));
        let mut available = Vec::new();
        let mut unavailable = BTreeMap::<String,Vec<String>>::new();
        for kind in [
            ActionKind::Open,
            ActionKind::New,
            ActionKind::Send,
            ActionKind::Steer,
            ActionKind::Interrupt,
            ActionKind::CancelQueued,
            ActionKind::Resume,
            ActionKind::Close,
            ActionKind::Respond,
            ActionKind::Fork,
            ActionKind::Archive,
            ActionKind::Unarchive,
            ActionKind::Delete,
        ] {
            if task.allows(kind) {
                available.push(format!("{kind:?}"));
            } else {
                let reason=task.capabilities.iter().find(|c| c.action==kind).and_then(|c|c.reason.as_deref())
                    .filter(|text| !text.trim().is_empty()).unwrap_or("Owner supplied no reason");
                unavailable.entry(bounded_evidence(reason)).or_default().push(format!("{kind:?}"));
            }
        }
        if !available.is_empty() {
            out.push(format!("Available  {}",available.join(" · ")));
        }
        if self.details_view {
            for (reason,actions) in unavailable {
                out.push(format!("Unavailable  {} · {reason}",actions.join(", ")));
            }
        } else {
            out.push("F1  Action reasons and sources".into());
        }
        if let Some(capability) = &task.role_new {
            out.push(if task.allows_role_new() {
                "New with role: available (R)".into()
            } else {
                format!(
                    "New with role: unavailable — {}",
                    bounded_evidence(capability.reason.as_deref().filter(|r| !r.trim().is_empty()).unwrap_or("Owner supplied no reason"))
                )
            });
        }
        if let Some(continuation) = &task.continuation {
            out.push(format!(
                "Continuation {}: {} · {}",
                continuation.operation_id,
                if continuation.eligible {
                    "owner permits adoption"
                } else {
                    "unavailable"
                },
                continuation
                    .reason
                    .as_deref()
                    .unwrap_or(&continuation.state)
            ));
        }
        if let Some(prompt) = &task.prompt {
            out.push(format!("Prompt: {prompt}"));
        }
        if let Some(text) = &task.preview {
            out.push(format!("Latest: {text}"));
        }
        if let Some(parent) = &task.parent {
            out.push(format!(
                "Parent: {} ({})",
                parent.session_id,
                task.relation_kind.as_deref().unwrap_or("owner lineage")
            ));
        }
        out.extend(self.detail_observation_rows(!self.details_view));
        let roots_count = self.snapshot.tasks.iter().filter(|t| t.parent.is_none()).count();
        out.push(format!(
            "Scope: {} · {:?}",
            self.snapshot.scope, self.snapshot.freshness
        ));
        out.push(format!(
            "Owner roots: loaded {} / total {} · top {} · child links {}",
            count(self.snapshot.loaded_roots),
            count(self.snapshot.total_roots),
            roots_count,
            self.snapshot.tasks.len().saturating_sub(roots_count),
        ));
        out.push(format!(
            "Open: {}",
            if task.allows(ActionKind::Open) {
                "available"
            } else {
                "observation only"
            }
        ));
        out.into_iter()
            .flat_map(|line| crate::paint::wrap_words(&preview(&line), width.max(1)))
            .collect()
    }
}
pub(crate) fn merge_task(tasks: &mut Vec<Task>, mut task: Task, detail: bool) {
    if let Some(existing) = tasks.iter_mut().find(|t| t.target == task.target) {
        if detail {
            let mut attention = std::mem::take(&mut existing.attention);
            attention.append(&mut task.attention);
            task.attention = attention;
            let mut queued = std::mem::take(&mut existing.queued_admissions);
            queued.append(&mut task.queued_admissions);
            task.queued_admissions = queued;
        }
        *existing = task;
    } else {
        tasks.push(task);
    }
}
fn bounded_evidence(text: &str) -> String {
    let mut chars = text.chars().filter(|ch| !ch.is_control());
    let mut out: String = chars.by_ref().take(400).collect();
    if chars.next().is_some() {
        out.push_str(" … [truncated]");
    }
    out
}
fn role_summary_row(task: &Task) -> Option<String> {
    let role = task.role_observation.as_ref()?;
    Some(format!(
        "Role {} · applied {}",
        role.accepted_role_id,
        if role.applied.is_some() { "worker bound" } else { "unknown" }
    ))
}
fn role_observation_rows(task: &Task) -> Vec<String> {
    let Some(role) = &task.role_observation else {
        return vec![];
    };
    let limits = |stage: &str, limits: &ox_protocol::role_child::NativeChildLimits| {
        let mut rows = vec![
            format!("{stage} thinking: {} · tools: {:?}", limits.thinking, limits.tools),
        ];
        match &limits.selected_tools {
            Some(tools) if tools.is_empty() => rows.push(format!("{stage} tools: none selected")),
            Some(tools) => rows.extend(tools.iter().map(|tool| format!("{stage} tool: {tool}"))),
            None => rows.push(format!("{stage} tools: policy only, no explicit selection")),
        }
        rows
    };
    let mut rows = vec![
        format!("Requested role: {}", role.requested_role_id),
        format!("Accepted role: {}", role.accepted_role_id),
        format!("Role effective digest: {}", role.effective_settings_digest),
        format!(
            "Role admission: {} · sequence {}",
            role.admission.admission_id, role.admission.admission_sequence
        ),
        format!(
            "Role execution: {}",
            role.admission.execution_id.as_deref().unwrap_or("not yet observed")
        ),
    ];
    rows.extend(limits("Accepted", &role.accepted_limits));
    if let Some(applied) = &role.applied {
        rows.push("Applied role: worker bound before model work; provider acceptance is not implied".into());
        rows.push(format!(
            "Applied record: {} · {}",
            applied.evidence.record_sequence, applied.evidence.record_digest
        ));
        rows.extend(limits("Applied", &applied.limits));
    } else {
        rows.push(format!(
            "Applied role: unknown · {}",
            role.unavailable_reason
                .as_deref()
                .unwrap_or("owner supplied no evidence for this admission")
        ));
    }
    rows
}
fn config_role_summary_row(task: &Task) -> Option<String> {
    let role = task.config_role.as_ref()?;
    Some(format!(
        "Role {} · config role · applied {}",
        role.role_id,
        if role.applied.is_some() { "matches" } else { "unknown" }
    ))
}
fn config_role_rows(task: &Task) -> Vec<String> {
    let Some(role) = &task.config_role else {
        return vec![];
    };
    let mut rows = vec![
        format!(
            "Role {} · config role · source {} {}",
            role.role_id,
            bounded_evidence(&role.source),
            short_sha256(&role.source_sha256)
        ),
        format!("Settings digest {}", role.settings_digest),
        format!("Role admission: {}", role.admission_id),
    ];
    if let Some(applied) = &role.applied {
        let record = bounded_evidence(&applied.source);
        let at = if applied.line == 0 { record } else { format!("{record}:{}", applied.line) };
        rows.push(format!("Applied: {at} {} matches", short_sha256(&applied.sha256)));
        rows.extend(applied.observed.iter().map(|line| format!("  {line}")));
    } else {
        rows.push(format!(
            "Applied: unknown — {}",
            bounded_evidence(role.unavailable_reason.as_deref().unwrap_or_default())
        ));
    }
    rows
}
fn short_sha256(digest: &str) -> String {
    digest.chars().take("sha256:".len() + 12).collect()
}

fn detail_progress_rows(task: &Task) -> Vec<String> {
    let Some(progress) = &task.detail_progress else { return vec![]; };
    let mib = |bytes: u64| format!("{:.1} MiB", bytes as f64 / 1_048_576.0);
    let extent = match progress.source_bytes {
        Some(total) => format!("{} of {}", mib(progress.observed_bytes), mib(total)),
        None => format!("{} (source size unknown)", mib(progress.observed_bytes)),
    };
    vec![if progress.more {
        format!("Detail observed: {extent} · + reads the next window")
    } else {
        format!("Detail observed: {extent} · {}", bounded_evidence(progress.reason.as_deref().unwrap_or("no further window")))
    }]
}
fn usage_rows(task: &Task) -> Vec<String> {
    let Some(usage) = &task.usage else {
        return vec!["Usage: unknown (not supplied)".into()];
    };
    vec![
        format!(
            "Tokens {} · in {} / out {}",
            optional(usage.tokens),
            optional(usage.input),
            optional(usage.output)
        ),
        format!(
            "Cache read {} · cache write {} · reasoning {}",
            optional(usage.cache_read),
            optional(usage.cache_write),
            optional(usage.reasoning)
        ),
        format!(
            "Usage source: {}",
            if usage.source.trim().is_empty() {
                "unknown".into()
            } else {
                bounded_evidence(&usage.source)
            }
        ),
        format!(
            "Usage {} · descendants {}",
            if usage.complete {
                "complete"
            } else {
                "partial / completeness unconfirmed"
            },
            usage.includes_descendants.map_or("unknown", |yes| if yes {
                "included"
            } else {
                "excluded"
            })
        ),
        "Categories may overlap; no category or descendant sum computed".into(),
    ]
}
fn model_source_label(task: &Task) -> String {
    match task.model_observation.as_ref() {
        Some(observation) => match observation.source {
            ModelSource::Admission => format!(
                " · accepted for {}",
                observation
                    .admission_id
                    .as_deref()
                    .unwrap_or("unknown admission")
            ),
            ModelSource::SessionPreference => " · stored preference".into(),
            ModelSource::Unavailable => " · accepted configuration unavailable".into(),
        },
        None => String::new(),
    }
}
fn status_label(status: Status) -> &'static str {
    match status {
        Status::NeedsYou => "Needs you",
        Status::Working => "Working",
        Status::Ready => "Ready",
        Status::Inactive => "Inactive",
        Status::Unknown => "Unknown",
    }
}
fn pad_ansi(value: &str, width: usize) -> String {
    let clipped = crate::paint::truncate_cells(value, width);
    let spaces = width.saturating_sub(crate::paint::cells(&clipped));
    format!("{clipped}{}", " ".repeat(spaces))
}

fn status_style(status: Status) -> Style {
    match status {
        Status::NeedsYou => Style::Stopped,
        Status::Working => Style::Accent,
        Status::Ready => Style::Done,
        Status::Inactive | Status::Unknown => Style::Dim,
    }
}

fn status_dot(status: Status) -> &'static str {
    match status {
        Status::NeedsYou => crate::glyphs::pick("●", "●", "!"),
        Status::Working => crate::glyphs::pick("◐", "\u{ea77}", "*"),
        Status::Ready => crate::glyphs::pick("○", "○", "o"),
        Status::Inactive | Status::Unknown => crate::glyphs::pick("·", "·", "."),
    }
}

fn render_filter_tabs(tabs: &[(Filter, &str, usize)], active: Filter, width: usize) -> String {
    let items: Vec<(bool, String, usize)> = tabs.iter().map(|(filter, label, n)| {
        let is_active = *filter == active;
        let text = format!("{label} {n}");
        let rendered = if is_active {
            palette::active_tab(&text)
        } else {
            let style = match filter {
                Filter::NeedsYou if *n > 0 => Style::Stopped,
                Filter::Working if *n > 0 => Style::Accent,
                _ => Style::Dim,
            };
            palette::styled(&format!(" {text} "), style)
        };
        let w = crate::paint::cells(&rendered);
        (is_active, rendered, w)
    }).collect();
    let total_w: usize = items.iter().map(|(_, _, w)| *w).sum::<usize>() + items.len().saturating_sub(1);
    if total_w <= width {
        return items.into_iter().map(|(_, s, _)| s).collect::<Vec<_>>().join(" ");
    }
    let active_idx = items.iter().position(|(a, _, _)| *a).unwrap_or(0);
    let mut start = active_idx;
    let mut end = active_idx + 1;
    let mut used = items[active_idx].2;
    let budget = width.saturating_sub(4);
    loop {
        let mut grew = false;
        if end < items.len() && used + 1 + items[end].2 <= budget {
            used += 1 + items[end].2;
            end += 1;
            grew = true;
        }
        if start > 0 && used + 1 + items[start - 1].2 <= budget {
            used += 1 + items[start - 1].2;
            start -= 1;
            grew = true;
        }
        if !grew { break; }
    }
    let mut out = String::new();
    if start > 0 {
        out.push_str(&palette::styled(&format!("{} ", crate::glyphs::pick("‹", "‹", "<")), Style::Metadata));
    }
    out.push_str(&items[start..end].iter().map(|(_, s, _)| s.as_str()).collect::<Vec<_>>().join(" "));
    if end < items.len() {
        out.push_str(&palette::styled(&format!(" {}", crate::glyphs::pick("›", "›", ">")), Style::Metadata));
    }
    crate::paint::truncate_cells(&out, width)
}

fn styled_columns_header(width: usize) -> String {
    if width < 36 {
        return palette::styled(&pad_ansi("Task", width), Style::Metadata);
    }
    if width < 56 {
        let title_w = width.saturating_sub(12);
        return palette::styled(&format!("{} {}", pad_ansi("Task", title_w), pad_ansi("Status", 11)), Style::Metadata);
    }
    let title_w = width.saturating_sub(23);
    palette::styled(
        &format!("{} {} {}", pad_ansi("Task", title_w), pad_ansi("Status", 11), pad_ansi("Updated", 10)),
        Style::Metadata,
    )
}

#[allow(clippy::too_many_arguments)]
fn styled_task_row(
    task: &Task,
    depth: usize,
    has_children: bool,
    expanded: bool,
    is_last_child: bool,
    hidden: bool,
    status: Status,
    selected: bool,
    width: usize,
) -> String {
    let show_updated = width >= 56;
    let show_status = width >= 36;
    let status_w = if show_status { 11 } else { 0 };
    let updated_w = if show_updated { 10 } else { 0 };
    let title_w = width.saturating_sub(
        if show_updated { status_w + updated_w + 2 } else if show_status { status_w + 1 } else { 0 }
    );
    let cursor_g = if selected { crate::glyphs::pick("›", "›", ">") } else { " " };
    let indent = if depth == 0 {
        String::new()
    } else {
        format!("{}{}", "  ".repeat(depth.saturating_sub(1).min(5)),
            if is_last_child { crate::glyphs::pick("╰ ", "╰ ", "` ") } else { crate::glyphs::pick("├ ", "├ ", "| ") })
    };
    let chevron = if has_children {
        if expanded { crate::glyphs::pick("▾", "▾", "v") } else { crate::glyphs::pick("▸", "▸", ">") }
    } else {
        " "
    };
    let dot = status_dot(status);
    let dot_style = status_style(status);
    let raw_title = format!(
        "{}{}{}",
        if hidden { "[hidden] " } else if task.current { "◉ " } else { "" },
        preview(&task.title),
        if depth == 0 && task.parent.is_some() { " [parent outside]" } else { "" }
    );
    let lead_w = 1 + crate::paint::cells(&indent) + 1 + 1 + 1 + 1;
    let name_room = title_w.saturating_sub(lead_w);
    let clipped_title = crate::paint::truncate_cells(&raw_title, name_room);
    let title_pad = " ".repeat(title_w.saturating_sub(lead_w + crate::paint::cells(&clipped_title)));
    let st_label = status_label(status);
    let st_padded = pad_ansi(st_label, status_w);
    let updated_raw = preview(task.source_updated_at.as_deref().unwrap_or("—"));
    let up_padded = pad_ansi(&updated_raw, updated_w);
    if selected {
        let mut out = format!(
            "{}{}{}{}{}{}",
            palette::on_selection(cursor_g, Style::Accent),
            palette::on_selection(&indent, Style::Border),
            palette::on_selection(&format!("{chevron} "), Style::Dim),
            palette::on_selection(&format!("{dot} "), dot_style),
            palette::styled(&clipped_title, Style::Selected),
            palette::styled(&title_pad, Style::Selected),
        );
        if show_status {
            out.push_str(&palette::styled(" ", Style::Selected));
            out.push_str(&palette::on_selection(&st_padded, dot_style));
        }
        if show_updated {
            out.push_str(&palette::styled(" ", Style::Selected));
            out.push_str(&palette::on_selection(&up_padded, Style::Dim));
        }
        return out;
    }
    let colour = palette::thread_colour(&task.target.session_id);
    let styled_name = if hidden {
        palette::styled(&clipped_title, Style::Dim)
    } else if task.current {
        palette::styled(&clipped_title, Style::Key)
    } else {
        palette::colour_text(&clipped_title, colour)
    };
    let mut out = format!(
        "{cursor_g}{}{}{}{}{title_pad}",
        palette::styled(&indent, Style::Border),
        palette::styled(&format!("{chevron} "), Style::Dim),
        palette::styled(&format!("{dot} "), dot_style),
        styled_name,
    );
    if show_status {
        out.push(' ');
        out.push_str(&palette::styled(&st_padded, dot_style));
    }
    if show_updated {
        out.push(' ');
        out.push_str(&palette::styled(&up_padded, Style::Dim));
    }
    out
}

fn seen(at: Option<u64>) -> String {
    let Some(at) = at else {
        return "unknown".into();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let seconds = now.saturating_sub(at) / 1000;
    if seconds < 1 {
        "now".into()
    } else if seconds < 60 {
        format!("{seconds}s ago")
    } else if seconds < 3600 {
        format!("{}m ago", seconds / 60)
    } else {
        format!("{}h ago", seconds / 3600)
    }
}
fn optional(n: Option<u64>) -> String {
    n.map_or_else(|| "unknown".into(), |n| n.to_string())
}
fn count(n: Option<usize>) -> String {
    n.map_or_else(|| "unknown".into(), |n| n.to_string())
}
fn priority(s: Status) -> u8 {
    match s {
        Status::NeedsYou => 0,
        Status::Working => 1,
        Status::Ready => 2,
        Status::Inactive => 3,
        Status::Unknown => 4,
    }
}
fn effective_status(t: &Task) -> Status {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if t.observed_at_ms
        .is_some_and(|at| now.saturating_sub(at) > 30_000)
    {
        return Status::Unknown;
    }
    if matches!(t.freshness, Freshness::Stale | Freshness::Unknown) {
        return Status::Unknown;
    }
    t.status
}

