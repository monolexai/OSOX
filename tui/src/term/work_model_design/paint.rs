use super::*;
use crate::paint::{cells, safe_row, skip_cells, truncate_cells};
use crate::work::{Input, View};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ZoneGeometry {
    pub draft: Option<Rect>,
    pub draft_start: usize,
    pub identity: Option<Rect>,
    pub name: String,
    pub mode: String,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TreeRow {
    pub anchor: String,
    pub subject: Subject,
    pub parent: Option<model::Container>,
    pub derived: bool,
    pub text: String,
}
#[derive(Clone)]
pub(crate) struct Canvas {
    pub frame: DisplayFrame,
    pub metrics: DisplayMetrics,
    pub rows: Vec<String>,
    pub caret: Option<(usize, usize)>,
    pub zones: BTreeMap<Id, ZoneGeometry>,
    pub tree: Vec<TreeRow>,
}
#[derive(Clone, Debug)]
pub(crate) enum Hit {
    Body(Id, Rect),
    Draft(Id, Rect, usize),
    Identity(Unit),
    Actions(String),
    Divider(model::Divider),
    None,
}
pub(crate) fn contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.cols && y < r.y + r.rows
}
impl Canvas {
    pub(crate) fn hit(&self, x: u16, y: u16) -> Hit {
        for d in self.frame.dividers() {
            if contains(d.rect, x, y) {
                return Hit::Divider(d.clone());
            }
        }
        for (id, c) in self.frame.contexts() {
            if let Some(work) = &c.work {
                if c.identity.is_some_and(|r| contains(r, x, y)) {
                    return Hit::Identity(Unit::Work { id: work.clone() });
                }
                if let Some(zone) = self.zones.get(id) {
                    if let Some(draft) = zone.draft {
                        if contains(draft, x, y) {
                            return Hit::Draft(work.clone(), draft, zone.draft_start);
                        }
                    }
                }
                if self.frame.placements().contains_key(work) && contains(c.body, x, y) {
                    return Hit::Body(work.clone(), c.body);
                }
                if contains(c.workzone, x, y) {
                    return Hit::Actions(c.anchor.clone());
                }
            }
        }
        for c in self.frame.contexts().values() {
            if c.work.is_none() {
                if c.identity.is_some_and(|r| contains(r, x, y)) {
                    return Hit::Identity(Unit::Context {
                        anchor: c.anchor.clone(),
                    });
                }
                if contains(c.workzone, x, y) {
                    return Hit::Actions(c.anchor.clone());
                }
            }
        }
        Hit::None
    }
}
fn zone(
    work: &Work,
    kind: TabKind,
    title: &str,
    width: usize,
    budget: usize,
    status: &str,
    source_state: bool,
    classic: bool,
) -> View {
    use crate::work::zone::{ContextGauge, Footer};

    let raw = kind != TabKind::Conversation || budget < 2;
    let gauge = work.native.context_gauge.as_ref().filter(|_| {
        !raw && crate::settings::workzone_separator() == crate::settings::WorkzoneSeparator::Context
    });
    let title_footer = || Footer { rows: vec![title.to_owned()], ..Default::default() };
    let footer = if (classic || gauge.is_some()) && work.native.footer.len() == 1 {
        Footer { rows: work.native.footer.clone(), ..Default::default() }
    } else {
        title_footer()
    };
    let input = Input {
            separator: (classic && raw && source_state && budget >= 3)
                .then(|| super::super::compose::workzone_separator(width)).flatten(),
            draft: if raw { "" } else { work.editor.as_str() },
            cursor: work.editor.cursor,
            placeholder: Some(status),
            palette: None,
            footer,
            context_gauge: gauge.map(|gauge| ContextGauge {
                usage: gauge.usage,
                footer: if classic { gauge.footer.clone() } else { title_footer() },
            }),
            overlay: None,
            bordered: false,
            runtime_row: true,
            raw,
            marks: &[],
            note: None,
        };
    if source_state && work.native.bound() { work.native.work_view(&input, width, budget) }
    else { work.zone.view(&input, width, budget) }
}
fn put(rows: &mut [String], rect: Rect, line: usize, text: &str) {
    if line >= usize::from(rect.rows) || rect.cols == 0 {
        return;
    }
    let Some(row) = rows.get_mut(usize::from(rect.y) + line) else {
        return;
    };
    let width = usize::from(rect.cols);
    let x = usize::from(rect.x);
    let prefix = truncate_cells(row, x);
    let suffix = skip_cells(row, x + width);
    let clean = truncate_cells(&safe_row(text), width);
    *row = format!(
        "{prefix}{}{}{}{suffix}",
        " ".repeat(x.saturating_sub(cells(&prefix))),
        clean,
        " ".repeat(width.saturating_sub(cells(&clean)))
    );
}
impl Session {
    pub(crate) fn measurements(&self, width: u16) -> DisplayMetrics {
        let sample = usize::from(width.min(24).max(1));
        let mut metrics = DisplayMetrics::default();
        let parent = Work {
            native: Default::default(),
            editor: LineEditor::default(),
            zone: crate::work::Work::default(),
            availability: Availability::Ready,
            generation: 1,
            rows: vec![],
            scroll: 0,
            requested: None,
            confirmed: None,
            resize_operation: None,
            lose_resize_reply: false,
            zone_cap: 2,
        };
        metrics.scope_rows =
            zone(&parent, TabKind::Document, "Scope", sample, 2, "Actions", false, false).height as u16;
        for (id, t) in &self.state.tabs {
            let w = &self.works[id];
            let height = zone(
                w,
                self.kind(id),
                &t.title,
                sample,
                w.zone_cap,
                &super::source_label(self.live.is_some(), w),
                false,
                false,
            )
            .height
            .max(1);
            let height = if self.live.is_some() { (height + 1).min(w.zone_cap).max(1) } else { height };
            metrics.work.insert(
                id.clone(),
                model::WorkMeasure {
                    workzone_rows: height as u16,
                    minimum_workzone_rows: 1,
                    preferred_body_cols: 24,
                    preferred_body_rows: 4,
                },
            );
        }
        metrics
    }
    pub(crate) fn paint(
        &mut self,
        cols: u16,
        rows: u16,
        emit_resize: bool,
    ) -> Result<Canvas, String> {
        let (cols, rows) = (cols.min(500), rows.min(300));
        let metrics = self.measurements(cols);
        if self.candidate.as_ref().is_some_and(|c| {
            c.revision != self.state.revision || c.size != (cols, rows) || c.metrics != metrics
        }) {
            self.cancel("State/measurement changed; preview cancelled");
        }
        let frame = model::project_display_measured(&self.state, cols, rows, &metrics)
            .map_err(|e| e.to_string())?;
        let mut lines = vec![" ".repeat(usize::from(cols)); usize::from(rows)];
        if self.state.surface.active_view.is_none() && rows > 0 && cols > 0 {
            let area = Rect { x: 0, y: rows - 1, cols, rows: 1 };
            put(&mut lines, area, 0, "No view chosen · choose one in the Work layout menu");
        }
        let mut caret = None;
        let mut zones = BTreeMap::new();
        for (id, c) in frame.contexts() {
            let mut draft = None;
            let mut draft_start = 0;
            if let Some(work) = &c.work {
                let w = &self.works[work];
                let kind = self.kind(work);
                for (n, line) in w
                    .rows
                    .iter()
                    .skip(if self.live.is_some() { 0 } else { w.scroll })
                    .take(usize::from(c.body.rows))
                    .enumerate()
                {
                    put(&mut lines, c.body, n, line);
                }
                let folded = self.live.is_some() && self.state.surface.active_view.as_ref()
                    .and_then(|view| self.state.surface.views.get(view)).is_some_and(|surface| surface.zoom.is_some());
                let status = if folded && w.availability.ready() && kind == TabKind::Terminal
                    && self.input_work.as_ref() == Some(work) && !self.raw_hint.is_empty() {
                    match w.native.size_note() {
                        Some(size) => format!("{} · {size}", self.raw_hint),
                        None => self.raw_hint.clone(),
                    }
                } else { super::source_label(self.live.is_some(), w) };
                let rendered = zone(
                    w,
                    kind,
                    &c.name,
                    usize::from(c.workzone.cols),
                    usize::from(c.workzone.rows),
                    &status,
                    true,
                    folded,
                );
                let pad = usize::from(c.workzone.rows).saturating_sub(rendered.height);
                for (n, line) in rendered.rows.iter().enumerate() {
                    let text = if rendered.composer_rows.contains(&n) {
                        super::super::compose::composer_cells(
                            line.text(),
                            usize::from(c.workzone.cols),
                        )
                    } else if rendered.footer_rows.contains(&n) {
                        super::super::compose::footer_cells(line.text())
                    } else {
                        line.text().to_owned()
                    };
                    put(&mut lines, c.workzone, pad + n, &text);
                }
                if rendered.areas.draft.1 > 0
                    && c.workzone.rows >= 2
                    && kind == TabKind::Conversation
                {
                    draft = Some(Rect {
                        x: c.workzone.x,
                        y: c.workzone.y + (pad + rendered.areas.draft.0) as u16,
                        cols: c.workzone.cols,
                        rows: rendered.areas.draft.1 as u16,
                    });
                    let layout =
                        crate::work::draft::layout(w.editor.as_str(), usize::from(c.workzone.cols));
                    draft_start =
                        layout.window(rendered.areas.draft.1, layout.caret(w.editor.cursor));
                }
                if !self.layout_mode
                    && self.input_work.as_ref() == Some(work)
                    && w.availability.takes_keys()
                    && frame.placements().contains_key(work)
                {
                    caret = match kind {
                        TabKind::Conversation => {
                            rendered.cursor.filter(|_| draft.is_some()).map(|at| {
                                (
                                    usize::from(c.workzone.y) + pad + at.row,
                                    usize::from(c.workzone.x) + at.col,
                                )
                            })
                        }
                        TabKind::Terminal if self.live.is_some() => w.native.frame().and_then(|frame| frame.cursor)
                            .filter(|(x, y)| *x < c.body.cols && *y < c.body.rows)
                            .map(|(x, y)| (usize::from(c.body.y + y), usize::from(c.body.x + x))),
                        TabKind::Terminal => Some((usize::from(c.body.y), usize::from(c.body.x))),
                        TabKind::Document => None,
                    };
                }
            } else {
                let empty = Work {
                    native: Default::default(),
                    editor: LineEditor::default(),
                    zone: crate::work::Work::default(),
                    availability: Availability::Ready,
                    generation: 1,
                    rows: vec![],
                    scroll: 0,
                    requested: None,
                    confirmed: None,
                    resize_operation: None,
                    lose_resize_reply: false,
                    zone_cap: 2,
                };
                let hidden_only = self.state.surface.active_view.as_ref().is_some_and(|v| {
                    !frame.selected_tabs().is_empty()
                        && frame
                            .selected_tabs()
                            .iter()
                            .all(|id| self.state.views[v].hidden.contains(id))
                });
                let unavailable = self.live.as_ref().and_then(|live| {
                    let id = match &c.subject {
                        Subject::Project{id}|Subject::Workspace{id}|Subject::Group{id}|Subject::Tab{id}|Subject::View{id}|Subject::Tag{id} => id,
                    };
                    live.unavailable.get(id)
                });
                let status = if let Some(reason) = unavailable {
                    format!("Can't read this session · {reason} · retry")
                } else if frame.root() == Some(id.as_str()) && hidden_only {
                    "Hidden in this view · show a session".into()
                } else if frame.root() == Some(id.as_str()) && frame.selected_tabs().is_empty() {
                    let base = self
                        .state
                        .surface
                        .active_view
                        .as_ref()
                        .and_then(|v| {
                            model::selected_tabs(&self.state, &self.state.views[v].scope).ok()
                        })
                        .unwrap_or_default();
                    if base.is_empty() {
                        "Nothing here yet · link a session or create a group".into()
                    } else {
                        "Nothing matches the filter · clear filters".into()
                    }
                } else if frame.root() == Some(id.as_str()) && self.notice.is_empty() {
                    self.host_hint.clone()
                } else if frame.root() == Some(id.as_str()) {
                    format!("{} · {}", self.notice, self.host_hint)
                } else if matches!(c.role, model::ScopeRole::Derived { .. }) {
                    "Grouped by a rule · edit or remove".into()
                } else if c.body.rows == 0 || frame.selected_tabs().is_empty() {
                    "Nothing here yet · link a session or create a group".into()
                } else {
                    "fold · move · tag".into()
                };
                let rendered = zone(
                    &empty,
                    TabKind::Document,
                    &c.name,
                    usize::from(c.workzone.cols),
                    usize::from(c.workzone.rows),
                    &status,
                    false,
                    false,
                );
                let pad = usize::from(c.workzone.rows).saturating_sub(rendered.height);
                for (n, line) in rendered.rows.iter().enumerate() {
                    put(
                        &mut lines,
                        c.workzone,
                        pad + n,
                        &super::super::compose::footer_cells(line.text()),
                    );
                }
            }
            zones.insert(
                id.clone(),
                ZoneGeometry {
                    draft,
                    draft_start,
                    identity: c.identity,
                    name: truncate_cells(&c.name, usize::from(c.area.cols)),
                    mode: c
                        .work
                        .as_ref()
                        .map(|id| format!("{:?}", self.kind(id)))
                        .unwrap_or_else(|| "Scope".into()),
                },
            );
        }
        for d in frame.dividers() {
            for y in 0..d.rect.rows {
                put(
                    &mut lines,
                    d.rect,
                    usize::from(y),
                    &if d.axis == model::Axis::Horizontal {
                        "│".into()
                    } else {
                        "─".repeat(usize::from(d.rect.cols))
                    },
                );
            }
        }
        let mut tree = Vec::new();
        fn walk(
            n: &model::StructureNode,
            depth: usize,
            collapsed: &BTreeSet<Id>,
            out: &mut Vec<TreeRow>,
        ) {
            let mark = if n.children.is_empty() {
                "·"
            } else if collapsed.contains(&n.anchor) {
                "▸"
            } else {
                "▾"
            };
            out.push(TreeRow {
                anchor: n.anchor.clone(),
                subject: n.subject.clone(),
                parent: n.edge_parent.clone(),
                derived: n.derived,
                text: format!("{}{mark} {}", "  ".repeat(depth), n.title),
            });
            if !collapsed.contains(&n.anchor) {
                for child in &n.children {
                    walk(child, depth + 1, collapsed, out);
                }
            }
        }
        if let Some(root) = frame.sidebar() {
            walk(root, 0, &self.collapsed, &mut tree);
        }
        if let Some(candidate) = &self.candidate {
            let rect = candidate.unit.as_ref().and_then(|unit| match unit {
                Unit::Work { id } => candidate.frame.placements().get(id).map(|p| p.body),
                Unit::Context { anchor } => candidate
                    .frame
                    .contexts()
                    .values()
                    .find(|c| &c.anchor == anchor)
                    .map(|c| c.area),
            });
            if let Some(rect) = rect {
                for y in 0..rect.rows {
                    put(
                        &mut lines,
                        rect,
                        usize::from(y),
                        &format!("\x1b[7m{}\x1b[0m", " ".repeat(usize::from(rect.cols))),
                    );
                }
            }
        }
        if emit_resize {
            self.resize_visible(&frame);
        }
        caret = caret.filter(|(y, x)| *y < usize::from(rows) && *x < usize::from(cols));
        let canvas = Canvas {
            frame,
            metrics,
            rows: lines,
            caret,
            zones,
            tree,
        };
        self.last = Some(canvas.clone());
        Ok(canvas)
    }
    pub(crate) fn input_ready(&self, id: &str) -> bool {
        let Some(canvas) = &self.last else {
            return false;
        };
        let Some(p) = canvas.frame.placements().get(id) else {
            return false;
        };
        let Some(w) = self.works.get(id) else {
            return false;
        };
        if !w.availability.takes_keys() {
            return false;
        }
        match self.kind(id) {
            TabKind::Terminal => p.body.rows > 0 && p.body.cols > 0,
            TabKind::Conversation => canvas
                .zones
                .get(&p.context)
                .is_some_and(|z| z.draft.is_some()),
            TabKind::Document => false,
        }
    }
}
