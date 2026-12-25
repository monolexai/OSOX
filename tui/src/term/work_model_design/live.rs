use super::*;
use crate::work_model_source::{Binding, Change, Outcome, Snapshot, SurfaceChange};
use sha2::{Digest, Sha256};

pub(crate) enum PendingWrite { Graph(Change), Surface(SurfaceChange) }
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DesiredSurface {
    pub state: model::SurfaceState,
    pub enabled: bool,
    pub work_modes: BTreeMap<Id, TabKind>,
}
pub(crate) struct Live {
    generation: u64,
    observed_digest: String,
    pub observation: String,
    pub bindings: BTreeMap<Id, Binding>,
    pub rows: BTreeMap<Id, crate::sidebar::SessionId>,
    pub followed: std::collections::BTreeSet<Id>,
    pub unavailable: BTreeMap<Id, String>,
    pub opening: BTreeMap<Id, (String, Binding)>,
    pub work_modes: BTreeMap<Id, TabKind>,
    pub desired: Option<DesiredSurface>,
    graph: Option<(Change, bool)>,
    surface: Option<(SurfaceChange, bool)>,
    pub uncertain: BTreeMap<String, String>,
    pub operation_reads: BTreeMap<String, String>,
    pub refresh_requested: bool,
    surface_refused: bool,
}
fn snapshot_digest(snapshot: &Snapshot) -> Result<String, String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(snapshot).map_err(|e| e.to_string())?)))
}

pub(super) fn surface_command(command: &Command) -> bool {
    matches!(command, Command::ViewActivate{..}|Command::ViewFocus{..}|Command::ViewZoom{..}
        |Command::ViewFold{..}|Command::ViewFoldOccurrence{..})
}
impl Live {
    pub(in crate::term) fn display_changed(&mut self, state: model::SurfaceState, enabled: bool) {
        self.desired = Some(DesiredSurface { state, enabled, work_modes: self.work_modes.clone() });
    }
    pub(super) fn retry_surface(&mut self) -> Result<(), String> {
        if self.surface.is_some() { return Err("Observe the original Surface operation before another save".into()); }
        self.surface_refused = false; Ok(())
    }
    pub(super) fn queue_graph(&mut self, commands: &[Command]) -> Result<(), String> {
        if self.graph.is_some() {
            return Err("The previous structure operation is still being observed; navigation and input remain available".into());
        }
        let request = Change { id: uuid::Uuid::new_v4().simple().to_string(), observation: self.observation.clone(), commands: commands.to_vec() };
        self.graph = Some((request, false));
        Ok(())
    }
    pub fn take_writes(&mut self) -> Vec<PendingWrite> {
        let mut out = Vec::new();
        if let Some((request, sent)) = &mut self.graph {
            if !*sent { *sent = true; out.push(PendingWrite::Graph(request.clone())); }
        }
        if self.surface.is_none() && !self.surface_refused {
            if let Some(desired) = &self.desired {
                self.surface = Some((SurfaceChange { id: uuid::Uuid::new_v4().simple().to_string(),
                    observation: self.observation.clone(), state: desired.state.clone(), enabled: desired.enabled,
                    work_modes: desired.work_modes.clone() }, false));
            }
        }
        if let Some((request, sent)) = &mut self.surface {
            if !*sent { *sent = true; out.push(PendingWrite::Surface(request.clone())); }
        }
        out
    }
}

impl Session {
    pub fn from_snapshot(snapshot: Snapshot) -> Result<Self, String> {
        let live = Live { generation: snapshot.generation, observed_digest: snapshot_digest(&snapshot)?,
            observation: snapshot.observation, bindings: snapshot.bindings, rows: snapshot.rows, followed: snapshot.followed,
            unavailable: snapshot.unavailable, work_modes: snapshot.work_modes,
            opening: BTreeMap::new(), desired: None, graph: None, surface: None,
            uncertain: BTreeMap::new(), operation_reads: BTreeMap::new(), refresh_requested: false, surface_refused: false };
        let mut session = Self::from_state(snapshot.state, Some(live));
        session.enabled = snapshot.enabled;
        session.note(snapshot.notice);
        session.annotate_sources();
        Ok(session)
    }
    fn annotate_sources(&mut self) {
        let Some(live) = self.live.as_ref() else { return; };
        for (id, work) in &mut self.works {
            if work.native.bound() { continue; }
            if let Some(reason) = live.unavailable.get(id) {
                work.availability = Availability::Unreachable { reason: reason.clone() };
            } else if !live.bindings.contains_key(id) {
                work.availability = Availability::Unreachable { reason: "Original Work binding is unavailable".into() };
            }
        }
    }
    pub fn observe(&mut self, snapshot: Snapshot) -> Result<(), String> {
        let Some(live) = self.live.as_mut() else { return Err("A native observation cannot replace the inert fixture".into()); };
        if snapshot.generation < live.generation { return Ok(()); }
        let digest = snapshot_digest(&snapshot)?;
        if snapshot.generation == live.generation && digest == live.observed_digest {
            return Ok(());
        }
        live.generation = snapshot.generation; live.observed_digest = digest;
        let mut state = snapshot.state;
        let mut enabled = snapshot.enabled;
        if let Some(desired) = &live.desired {
            let mut candidate = state.clone(); candidate.surface = desired.state.clone();
            if model::validate(&candidate).is_ok() { state = candidate; enabled = desired.enabled; }
        } else {
            live.work_modes = snapshot.work_modes;
        }
        live.observation = snapshot.observation;
        live.bindings.retain(|id, _| state.tabs.contains_key(id));
        live.bindings.extend(snapshot.bindings);
        live.rows = snapshot.rows;
        live.followed = snapshot.followed;
        live.unavailable = snapshot.unavailable;
        self.state = state; self.enabled = enabled;
        self.works.retain(|id, work| self.state.tabs.contains_key(id) || !work.editor.is_empty() || !work.native.can_replace());
        self.reconcile(); self.annotate_sources();
        if self.candidate.is_some() || self.gesture.is_some() {
            self.cancel("The sessions changed; the layout preview was cancelled");
        } else {
            self.epoch = self.epoch.saturating_add(1);
        }
        if !snapshot.notice.is_empty() { self.note(snapshot.notice); }
        Ok(())
    }
    pub fn completed(&mut self, request: &str, outcome: Outcome) -> Result<(), String> {
        let Some(live) = self.live.as_mut() else { return Err("No product owns this operation".into()); };
        let graph = live.graph.as_ref().is_some_and(|(pending, _)| pending.id == request);
        let surface = live.surface.as_ref().filter(|(pending, _)| pending.id == request).map(|(p, _)| p.clone());
        if !graph && surface.is_none() && !live.uncertain.contains_key(request) {
            return Err("Work-model reply belongs to another original operation".into());
        }
        match outcome {
            Outcome::Recorded { snapshot, warning } => {
                live.uncertain.remove(request);
                if graph { live.graph = None; }
                if let Some(saved) = surface {
                    live.surface = None;
                    if live.desired.as_ref() == Some(&DesiredSurface { state: saved.state, enabled: saved.enabled, work_modes: saved.work_modes }) { live.desired = None; }
                    live.surface_refused = false;
                }
                let quiet = snapshot.as_ref().is_none_or(|snapshot| snapshot.notice.is_empty());
                if let Some(snapshot) = snapshot { self.observe(snapshot)?; }
                if let Some(warning) = warning { self.note(warning); }
                else if graph && quiet { self.note("Layout saved"); }
            }
            Outcome::Refused { reason } => {
                if graph { live.graph = None; }
                if surface.is_some() { live.surface = None; live.surface_refused = true; }
                if reason.contains("work_model_layout_unchanged") { self.note("That is already the layout; nothing changed"); }
                else { self.note(format!("Not saved: {reason}. Current display and original Work are retained")); }
            }
            Outcome::Indeterminate { original, reason } => {
                live.uncertain.insert(request.to_owned(), original);
                self.note(format!("Original operation remains unconfirmed: {reason}; no replay"));
            }
        }
        Ok(())
    }
}
