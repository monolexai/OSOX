use super::editor::LineEditor;
use model::{Command, DisplayFrame, DisplayMetrics, Id, Rect, State, Subject, TabKind};
use monolex_model_core as model;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
mod input;
mod live;
pub(super) use live::{Live, PendingWrite};
pub(super) mod paint;
pub(super) use paint::{Canvas, TreeRow};

const EFFECT_LIMIT: usize = 4096;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Availability {
    Ready,
    Partial {
        reason: String,
    },
    Stale {
        reason: String,
    },
    Opening,
    Empty {
        reason: String,
    },
    Closing {
        reason: String,
    },
    Unreachable {
        reason: String,
    },
    Ended {
        departure: String,
    },
}
impl Availability {
    fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
    pub(crate) fn takes_keys(&self) -> bool {
        matches!(self, Self::Ready | Self::Partial { .. })
    }
    fn takes_size(&self) -> bool {
        matches!(self, Self::Ready | Self::Partial { .. })
    }
    fn label(&self) -> String {
        match self {
            Self::Ready => "Inert source · no native connection".into(),
            Self::Partial { reason } => format!("Partially readable: {reason}"),
            Self::Stale { reason } => format!("Stale: {reason} · last frame shown"),
            Self::Opening => "Opening: waiting for the original start to finish".into(),
            Self::Empty { reason } => format!("Empty: {reason}"),
            Self::Closing { reason } => format!("Closing: {reason}"),
            Self::Unreachable { reason } => format!("Unreachable: {reason} · retry same source"),
            Self::Ended { departure } => format!("Ended: {departure}"),
        }
    }
}
fn source_label(live: bool, w: &Work) -> String {
    let state = if live && w.availability.ready() { "Live".to_owned() } else { w.availability.label() };
    match w.native.size_note() {
        Some(size) if live => format!("{state} · {size}"),
        _ => state,
    }
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Effect {
    pub sequence: u64,
    pub kind: String,
    pub work: Option<Id>,
    pub source: Option<model::WorkspaceSource>,
    pub generation: Option<u64>,
    pub detail: Value,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Operation {
    pub id: String,
    pub work: Option<Id>,
    pub kind: String,
    pub result: Value,
    pub observed: bool,
}
pub(super) struct Work {
    pub native: super::controller::work_context::NativeContext,
    pub editor: LineEditor,
    pub zone: crate::work::Work,
    pub availability: Availability,
    pub generation: u64,
    pub rows: Vec<String>,
    pub scroll: usize,
    pub requested: Option<(u16, u16)>,
    pub confirmed: Option<(u16, u16)>,
    pub resize_operation: Option<String>,
    pub lose_resize_reply: bool,
    pub zone_cap: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Unit {
    Work { id: Id },
    Context { anchor: Id },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Edge {
    Right,
    Below,
    Left,
    Above,
}
impl Edge {
    fn axis(self) -> model::Axis {
        if matches!(self, Self::Left | Self::Right) {
            model::Axis::Horizontal
        } else {
            model::Axis::Vertical
        }
    }
    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Above)
    }
    fn next(self, reverse: bool) -> Self {
        let all = [Self::Right, Self::Below, Self::Left, Self::Above];
        let i = all.iter().position(|e| *e == self).unwrap();
        all[(i + if reverse { 3 } else { 1 }) % 4]
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Intent {
    Apply { commands: Vec<Command> },
    Focus {
        work: Id,
    },
    Layout,
    Move {
        unit: Unit,
        target: Id,
        edge: Edge,
    },
    Commit,
    Cancel,
    Zoom {
        work: Option<Id>,
    },
    Availability {
        work: Id,
        value: Availability,
    },
    Recover {
        work: Id,
    },
    LoseResizeReply {
        work: Id,
    },
    ObserveOperation {
        operation: String,
    },
    ApplyLostReply {
        commands: Vec<Command>,
    },
    Draft {
        work: Id,
        text: String,
    },
    ZoneBudget {
        work: Id,
        rows: usize,
    },
    Toggle,
    RefreshSources,
    RetrySurface,
    Reset {
        case: String,
    },
    Restore {
        snapshot: String,
    },
}
#[derive(Clone)]
pub(super) struct Candidate {
    pub revision: u64,
    pub size: (u16, u16),
    pub metrics: DisplayMetrics,
    pub commands: Vec<Command>,
    pub state: State,
    pub frame: DisplayFrame,
    pub unit: Option<Unit>,
    pub target: Option<Id>,
    pub edge: Edge,
}
#[derive(Clone)]
pub(super) enum Gesture {
    Program {
        work: Id,
        generation: u64,
        body: Rect,
    },
    Placement {
        unit: Unit,
        moved: bool,
    },
    Divider {
        path: Vec<usize>,
        area: Rect,
        axis: model::Axis,
    },
}
pub(super) struct Session {
    pub live: Option<Live>,
    pub state: State,
    pub works: BTreeMap<Id, Work>,
    pub enabled: bool,
    pub layout_mode: bool,
    pub navigation: Option<Id>,
    pub input_work: Option<Id>,
    pub awaiting_input: Option<Id>,
    pub candidate: Option<Candidate>,
    pub gesture: Option<Gesture>,
    pub discard_pointer: bool,
    pub held_keys: BTreeMap<String, (Id, u64)>,
    pub collapsed: BTreeSet<Id>,
    pub notice: String,
    pub host_hint: String,
    pub raw_hint: String,
    pub effects: Vec<Effect>,
    pub discarded_observations: u64,
    pub operations: BTreeMap<String, Operation>,
    pub last: Option<Canvas>,
    pub epoch: u64,
    serial: u64,
}
impl Session {
    pub fn new() -> Result<Self, String> {
        let commands: Vec<Command> =
            serde_json::from_str(include_str!("work_model_design/work-model-v3.json"))
                .map_err(|e| e.to_string())?;
        let state = model::apply(&State::default(), &commands)
            .map_err(|e| e.to_string())?
            .state;
        Ok(Self::from_state(state, None))
    }
    fn from_state(state: State, live: Option<Live>) -> Self {
        let focus = state.surface.active_view.as_ref().and_then(|id| state.view_surface(id).focus);
        let inert = live.is_none();
        let mut s = Self {
            state,
            live,
            works: BTreeMap::new(),
            enabled: true,
            layout_mode: false,
            navigation: focus.clone(),
            input_work: focus,
            awaiting_input: None,
            candidate: None,
            gesture: None,
            discard_pointer: false,
            held_keys: BTreeMap::new(),
            collapsed: BTreeSet::new(),
            notice: if inert { "Work-model design · synthetic sources".into() } else { "Reading original Work sources".into() },
            host_hint: String::new(),
            raw_hint: String::new(),
            effects: vec![],
            discarded_observations: 0,
            operations: BTreeMap::new(),
            last: None,
            epoch: 1,
            serial: 0,
        };
        s.reconcile();
        s
    }
    pub(super) fn view(&self) -> Result<Id, String> {
        self.state
            .surface
            .active_view
            .clone()
            .ok_or_else(|| "Select a View".into())
    }
    pub(super) fn kind(&self, work: &str) -> TabKind {
        let kind = self.state.tabs[work].kind;
        if self.live.is_some() { self.works[work].native.kind(kind) } else { kind }
    }
    fn reconcile(&mut self) {
        let inert = self.live.is_none();
        for (id, tab) in &self.state.tabs {
            self.works.entry(id.clone()).or_insert_with(||Work{native:Default::default(),editor:LineEditor::default(),zone:crate::work::Work::default(),
                availability:if inert {Availability::Ready}else{Availability::Unreachable{reason:"Waiting for its original source".into()}},generation:1,
                rows:if inert {vec![format!("{} · synthetic {:?}",tab.title,tab.kind),"한글 e\u{301} 👩‍💻 · retained source".into(),"\x1b[32mANSI\x1b[0m \x1b]8;;https://example.invalid/design\x1b\\link\x1b]8;;\x1b\\".into()]}else{vec![]},scroll:0,requested:None,confirmed:None,resize_operation:None,lose_resize_reply:false,zone_cap:6});
        }
        if self
            .input_work
            .as_ref()
            .is_some_and(|id| !self.state.tabs.contains_key(id))
        {
            self.input_work = None;
        }
    }
    pub(super) fn note(&mut self, text: impl Into<String>) {
        self.notice = text.into();
        self.epoch = self.epoch.saturating_add(1);
    }
    fn effect(&mut self, kind: &str, work: Option<&str>, detail: Value) {
        self.serial = self.serial.saturating_add(1);
        let source = work
            .and_then(|id| self.state.tabs.get(id))
            .and_then(|t| self.state.workspaces.get(&t.workspace))
            .map(|w| w.source.clone());
        let generation = work.and_then(|id| self.works.get(id)).map(|w| w.generation);
        if self.effects.len() < EFFECT_LIMIT {
            self.effects.push(Effect {
                sequence: self.serial,
                kind: kind.into(),
                work: work.map(str::to_owned),
                source,
                generation,
                detail,
            });
        } else {
            self.discarded_observations += 1;
        }
    }
    pub fn apply(&mut self, commands: &[Command]) -> Result<(), String> {
        let next = model::apply(&self.state, commands)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        if let Some(live) = self.live.as_mut() {
            if !commands.iter().all(live::surface_command) {
                live.queue_graph(commands)?;
                self.cancel("Waiting for the original structure owner; other Work remains available");
                return Ok(());
            }
            live.display_changed(next.state.surface.clone(), self.enabled);
        }
        if next.state.revision != self.state.revision {
            self.cancel("Model changed; previous placement gesture cancelled");
        }
        self.state = next.state;
        self.reconcile();
        self.candidate = None;
        let focused = self
            .state
            .surface
            .active_view
            .as_ref()
            .and_then(|v| self.state.view_surface(v).focus);
        if self
            .input_work
            .as_ref()
            .is_some_and(|w| Some(w) != focused.as_ref())
        {
            self.input_work = None;
        }
        if self.live.is_some() {
            self.note("");
        } else {
            self.note(format!(
                "Model revision {} · original sources retained",
                self.state.revision
            ));
        }
        Ok(())
    }
    pub(crate) fn work_label(&self, id: &str) -> String {
        let Some(tab) = self.state.tabs.get(id) else { return id.to_owned(); };
        if self.state.tabs.values().filter(|other| other.title == tab.title).count() < 2 {
            return tab.title.clone();
        }
        let key = self.live.as_ref().and_then(|live| live.rows.get(id)).map_or(id, |row| row.native_id.as_str());
        let kept: Vec<char> = key.chars().filter(char::is_ascii_alphanumeric).collect();
        format!("{} {}", tab.title, kept[kept.len().saturating_sub(4)..].iter().collect::<String>())
    }
    pub fn focus(&mut self, id: &str) -> Result<(), String> {
        let previous = self.input_work.clone();
        let view = self.view()?;
        let folded = self.state.surface.views.get(&view).is_some_and(|surface| surface.zoom.is_some());
        let chosen = if folded {
            Command::ViewZoom { view, tab: Some(id.into()) }
        } else {
            Command::ViewFocus { view, tab: id.into() }
        };
        self.apply(&[chosen])?;
        self.navigation = Some(id.into());
        self.layout_mode = false;
        let work = self.works.get(id).ok_or("Work is absent")?;
        let keyed = self.kind(id) != TabKind::Document;
        self.input_work = (work.availability.takes_keys() && keyed).then(|| id.into());
        self.awaiting_input = (self.live.is_some() && keyed && self.input_work.is_none()
            && !matches!(work.availability, Availability::Ended { .. }))
            .then(|| id.into());
        if self.live.is_some() && previous != self.input_work {
            if let Some(work) = previous.as_ref().and_then(|id| self.works.get(id)) { work.native.focus(false); }
            if let Some(work) = self.input_work.as_ref().and_then(|id| self.works.get(id)) { work.native.focus(true); }
        }
        let name = if self.live.is_some() { self.work_label(id) } else { id.to_owned() };
        let said = if self.input_work.is_some() {
            if self.live.is_some() { format!("{name} · keys go to this session") } else { format!("Selected {name} · inert input") }
        } else if self.live.is_some() {
            format!("{name} · shown, it is not taking keys")
        } else {
            format!("Selected {name} · host navigation")
        };
        self.note(said);
        Ok(())
    }
    pub fn intent(&mut self, intent: Intent) -> Result<(), String> {
        if self.live.is_some() && matches!(&intent, Intent::Availability{..}|Intent::LoseResizeReply{..}
            |Intent::ApplyLostReply{..}|Intent::Reset{..}|Intent::Restore{..}) {
            return Err("Synthetic source controls belong to the isolated design fixture".into());
        }
        match intent {
            Intent::Apply { commands } => self.apply(&commands),
            Intent::Focus { work } => self.focus(&work),
            Intent::Layout => {
                self.layout_mode = true;
                self.navigation = self
                    .state
                    .surface
                    .active_view
                    .as_ref()
                    .and_then(|v| self.state.view_surface(v).focus);
                self.note(
                    "Layout: arrows select · m move · r resize · Enter commit · Esc/Ctrl+C cancel",
                );
                Ok(())
            }
            Intent::Move { unit, target, edge } => {
                self.layout_mode = true;
                self.preview_move(unit, &target, edge)
            }
            Intent::Commit => self.commit(),
            Intent::Cancel => {
                self.cancel("Preview cancelled");
                Ok(())
            }
            Intent::Zoom { work } => {
                let view = self.view()?;
                self.apply(&[Command::ViewZoom { view, tab: work }])
            }
            Intent::Availability { work, value } => {
                let w = self.works.get_mut(&work).ok_or("Work is absent")?;
                w.availability = value;
                if !w.availability.takes_keys() && self.input_work.as_ref() == Some(&work) {
                    self.input_work = None;
                }
                self.effect(
                    "read_state",
                    Some(&work),
                    json!({"availability":self.works[&work].availability}),
                );
                self.note("Source state changed; last frame and original address retained");
                Ok(())
            }
            Intent::Recover { work } => {
                let w = self.works.get_mut(&work).ok_or("Work is absent")?;
                if let Some(live) = self.live.as_mut() {
                    if !w.native.bound() { live.refresh_requested = true; }
                    else { w.native.recover_read()?; }
                    self.note("Reading the same original source again; availability follows its actual reply");
                    return Ok(());
                }
                if matches!(w.availability, Availability::Ended { .. }) {
                    return Err(
                        "Positive departure is retained; read retry cannot create a replacement"
                            .into(),
                    );
                }
                w.availability = Availability::Ready;
                self.effect("read_retry",Some(&work),json!({"same_source":true,"create":false,"resume":false,"attach":false,"replayed_input":false}));
                self.note("Same-source read recovered; choose the Work explicitly for input");
                Ok(())
            }
            Intent::LoseResizeReply { work } => {
                self.works
                    .get_mut(&work)
                    .ok_or("Work is absent")?
                    .lose_resize_reply = true;
                self.note("Next resize reply will be unconfirmed");
                Ok(())
            }
            Intent::ObserveOperation { operation } => {
                if let Some(live) = self.live.as_mut() {
                    let original = live.uncertain.get(&operation).ok_or("No original unconfirmed operation has this identity")?.clone();
                    live.operation_reads.insert(operation, original);
                    self.note("Observing the original operation; no mutation is repeated");
                    Ok(())
                } else { self.observe_operation(&operation) }
            },
            Intent::ApplyLostReply { commands } => {
                self.apply(&commands)?;
                let id = format!("model-op-{}", self.serial + 1);
                self.operations.insert(
                    id.clone(),
                    Operation {
                        id: id.clone(),
                        work: None,
                        kind: "model_apply".into(),
                        result: json!({"revision":self.state.revision}),
                        observed: false,
                    },
                );
                self.effect("model_apply_unconfirmed", None, json!({"operation":id}));
                self.note(format!("Response lost · inspect original {id}; no replay"));
                Ok(())
            }
            Intent::Draft { work, text } => {
                self.works
                    .get_mut(&work)
                    .ok_or("Work is absent")?
                    .editor
                    .set(text);
                self.note("Draft changed explicitly");
                Ok(())
            }
            Intent::ZoneBudget { work, rows } => {
                self.works.get_mut(&work).ok_or("Work is absent")?.zone_cap = rows;
                self.cancel("Workzone measurement changed");
                Ok(())
            }
            Intent::Toggle => {
                self.enabled = !self.enabled;
                if let Some(live) = self.live.as_mut() { live.display_changed(self.state.surface.clone(), self.enabled); }
                self.cancel("Display toggled; graph and per-Work drafts retained");
                Ok(())
            }
            Intent::RefreshSources => {
                self.live.as_mut().ok_or("The fixture has no product source")?.refresh_requested = true;
                self.note("Refreshing original source observations"); Ok(())
            }
            Intent::RetrySurface => {
                self.live.as_mut().ok_or("The fixture has no Surface owner")?.retry_surface()?;
                self.note("Reviewing the retained display state against the original Surface owner"); Ok(())
            }
            Intent::Reset { case } => self.reset_case(&case),
            Intent::Restore { snapshot } => self.restore(&snapshot),
        }
    }
    pub fn cancel(&mut self, reason: &str) {
        self.candidate = None;
        if !matches!(self.gesture, Some(Gesture::Program { .. })) {
            self.discard_pointer |= self.gesture.is_some();
            self.gesture = None;
        }
        self.note(reason);
    }
    pub fn preview(
        &mut self,
        commands: Vec<Command>,
        unit: Option<Unit>,
        target: Option<Id>,
        edge: Edge,
    ) -> Result<(), String> {
        let canvas = self.last.as_ref().ok_or("Paint the current frame first")?;
        let size = (canvas.frame.canvas().cols, canvas.frame.canvas().rows);
        let metrics = canvas.metrics.clone();
        let result = model::apply(&self.state, &commands)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        let frame = model::project_display_measured(&result.state, size.0, size.1, &metrics)
            .map_err(|e| e.to_string())?;
        self.candidate = Some(Candidate {
            revision: self.state.revision,
            size,
            metrics,
            commands,
            state: result.state,
            frame,
            unit,
            target,
            edge,
        });
        self.note("Candidate from the core · Enter/release commits · Escape cancels");
        Ok(())
    }
    pub fn preview_move(&mut self, unit: Unit, target: &str, edge: Edge) -> Result<(), String> {
        let view = self.view()?;
        let command = match &unit {
            Unit::Work { id } => Command::LayoutSplit {
                view,
                tab: id.clone(),
                beside: target.into(),
                axis: edge.axis(),
                ratio_millis: 500,
                before: edge.before(),
            },
            Unit::Context { anchor } => Command::LayoutMoveContext {
                view,
                anchor: anchor.clone(),
                beside: target.into(),
                axis: edge.axis(),
                ratio_millis: 500,
                before: edge.before(),
            },
        };
        self.preview(vec![command], Some(unit), Some(target.into()), edge)
    }
    pub fn commit(&mut self) -> Result<(), String> {
        let c = self.candidate.take().ok_or("No candidate is selected")?;
        let next = model::apply(&self.state, &c.commands).map_err(|e| e.to_string())?;
        if self.live.is_some() {
            return self.apply(&c.commands);
        }
        self.state = next.state;
        self.reconcile();
        self.gesture = None;
        self.effect(
            "placement_committed",
            None,
            json!({"revision":self.state.revision,"candidate_equal":true}),
        );
        self.note("Committed the displayed candidate; source/membership preserved");
        Ok(())
    }
    fn observe_operation(&mut self, id: &str) -> Result<(), String> {
        let op = self
            .operations
            .get_mut(id)
            .ok_or("Original operation is absent")?;
        op.observed = true;
        let value = op.clone();
        if let Some(work) = &value.work {
            if let Some(w) = self.works.get_mut(work) {
                if w.resize_operation.as_deref() == Some(id) {
                    w.confirmed = value.result["size"].as_array().and_then(|s| {
                        Some((s.first()?.as_u64()? as u16, s.get(1)?.as_u64()? as u16))
                    });
                }
            }
        }
        self.effect(
            "operation_readback",
            value.work.as_deref(),
            json!({"operation":id,"original_result":value.result,"redispatched":false}),
        );
        self.note(format!("Read original operation {id}"));
        Ok(())
    }
    fn resize_visible(&mut self, frame: &DisplayFrame) {
        for (id, p) in frame.placements() {
            if self.kind(id) != TabKind::Terminal {
                continue;
            }
            let Some(w) = self.works.get_mut(id) else {
                continue;
            };
            let size = (p.body.cols, p.body.rows);
            if !w.availability.takes_size() || w.requested == Some(size) || size.0 == 0 || size.1 == 0 {
                continue;
            }
            w.requested = Some(size);
            if self.live.is_some() {
                w.confirmed = None;
                w.resize_operation = None;
                if let Err(reason) = w.native.resize(size.0, size.1) {
                    self.notice = format!("Resize unconfirmed for {id}: {reason}; inspect the original source");
                }
                continue;
            }
            let operation = format!("resize-op-{}", self.serial + 1);
            let lost = std::mem::take(&mut w.lose_resize_reply);
            w.resize_operation = Some(operation.clone());
            if !lost {
                w.confirmed = Some(size);
            }
            self.operations.insert(
                operation.clone(),
                Operation {
                    id: operation.clone(),
                    work: Some(id.clone()),
                    kind: "resize".into(),
                    result: json!({"size":size}),
                    observed: !lost,
                },
            );
            self.effect(
                "resize_requested",
                Some(id),
                json!({"operation":operation,"size":size,"confirmed":!lost,"synthetic":true}),
            );
        }
    }
    pub fn report(&self) -> Value {
        json!({"schema":"ox.work-model-design.v1","state":self.state,"enabled":self.enabled,"layout_mode":self.layout_mode,"navigation":self.navigation,"input_work":self.input_work.as_ref().filter(|id|self.enabled&&!self.layout_mode&&self.input_ready(id)),"return_input_work":self.input_work,
            "notice":self.notice,"epoch":self.epoch,"frame":self.last.as_ref().map(|c|&c.frame),"cells":self.last.as_ref().map(|c|&c.rows),"caret":self.last.as_ref().and_then(|c|c.caret),
            "workzones":self.last.as_ref().map(|c|&c.zones),"metrics":self.last.as_ref().map(|c|&c.metrics),"candidate":self.candidate.as_ref().map(|c|json!({"frame":c.frame,"state":c.state,"commands":c.commands})),
            "works":self.works.iter().map(|(id,w)|(id,json!({"draft":w.editor.as_str(),"cursor":w.editor.cursor,"availability":w.availability,"generation":w.generation,"requested":w.requested,"confirmed":w.confirmed,"resize_operation":w.resize_operation,"last_rows":w.rows}))).collect::<BTreeMap<_,_>>(),
            "effects":self.effects,"discarded_observations":self.discarded_observations,"operations":self.operations,"native_effects":false})
    }
    fn reset_case(&mut self, case: &str) -> Result<(), String> {
        let mut next = Self::new()?;
        if case == "nested" {
            let mut commands = Vec::new();
            for n in 0..6 {
                commands.push(Command::GroupCreate {
                    id: format!("n{n}"),
                    name: format!("단계 {n} 界"),
                });
            }
            for n in 0..5 {
                commands.push(Command::GroupAdd {
                    group: format!("n{n}"),
                    member: model::Member::Group {
                        id: format!("n{}", n + 1),
                    },
                    at: None,
                });
            }
            commands.push(Command::GroupAdd {
                group: "n5".into(),
                member: model::Member::Tab { id: "b".into() },
                at: None,
            });
            commands.push(Command::ViewScope {
                view: "main".into(),
                scope: model::Selection::Group { id: "n0".into() },
            });
            commands.push(Command::ViewFocus {
                view: "main".into(),
                tab: "b".into(),
            });
            next.apply(&commands)?;
            next.input_work = Some("b".into());
        } else if case == "empty" {
            next.apply(
                &[
                    Command::GroupCreate {
                        id: "empty".into(),
                        name: "Empty Group".into(),
                    },
                    Command::ViewScope {
                        view: "main".into(),
                        scope: model::Selection::Group { id: "empty".into() },
                    },
                ],
            )?;
        }
        *self = next;
        Ok(())
    }
}

pub(crate) fn replay(intents: Vec<Intent>, cols: u16, rows: u16) -> Result<Value, String> {
    let mut s = Session::new()?;
    s.paint(cols, rows, true)?;
    let mut snapshots = Vec::new();
    for intent in intents {
        let result = s.intent(intent).err();
        s.paint(cols, rows, true)?;
        snapshots.push(json!({"refused":result,"report":s.report()}));
    }
    Ok(
        json!({"schema":"ox.work-model-design-replay.v1","snapshots":snapshots,"final":s.report(),"snapshot":s.snapshot(),"native_effects":false}),
    )
}

#[derive(Serialize, Deserialize)]
struct KeptWork {
    draft: String,
    cursor: usize,
    rows: Vec<String>,
    generation: u64,
    zone_cap: usize,
}
#[derive(Serialize, Deserialize)]
struct KeptDesign {
    schema: String,
    model: String,
    works: BTreeMap<Id, KeptWork>,
}
impl Session {
    pub(super) fn snapshot(&self) -> String {
        serde_json::to_string(&KeptDesign {
            schema: "ox.work-model-design.snapshot.v1".into(),
            model: serde_json::to_string(&self.state).expect("model JSON"),
            works: self
                .works
                .iter()
                .filter(|(id, _)| self.state.tabs.contains_key(*id))
                .map(|(id, w)| {
                    (
                        id.clone(),
                        KeptWork {
                            draft: w.editor.as_str().into(),
                            cursor: w.editor.cursor,
                            rows: w.rows.clone(),
                            generation: w.generation,
                            zone_cap: w.zone_cap,
                        },
                    )
                })
                .collect(),
        })
        .expect("fixture JSON")
    }
    fn restore(&mut self, snapshot: &str) -> Result<(), String> {
        let kept: KeptDesign = serde_json::from_str(snapshot).map_err(|e| e.to_string())?;
        let state = model::decode_snapshot(kept.model.as_bytes()).map_err(|e| e.to_string())?;
        let mut next = Self::new()?;
        next.state = state;
        next.works.clear();
        next.reconcile();
        next.input_work = None;
        for (id, k) in kept.works {
            let Some(w) = next.works.get_mut(&id) else { continue; };
            w.editor.set(k.draft);
            let layout = crate::work::draft::layout(w.editor.as_str(), 80);
            let caret = layout.caret(k.cursor);
            w.editor.cursor = layout.index_at(caret.row, caret.col);
            w.rows = k.rows;
            w.generation = k.generation;
            w.zone_cap = k.zone_cap;
        }
        for w in next.works.values_mut() {
            w.availability = Availability::Unreachable {
                reason: "source not observed after restart".into(),
            };
        }
        next.note("Restored original graph/drafts; reads remain unobserved and input stays with host navigation");
        *self = next;
        Ok(())
    }
}
