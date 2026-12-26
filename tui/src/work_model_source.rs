use crate::{sidebar::{SessionId, SidebarSource}, terminal_source::{TerminalSource, Wake}};
use monolex_model_core::{Command, Id, State};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use monolex_model_core as model;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub work: Id,
    pub source: String,
    pub incarnation: String,
    pub session: SessionId,
    pub stored: bool,
    pub stored_source: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub generation: u64,
    pub observation: String,
    pub state: State,
    pub bindings: BTreeMap<Id, Binding>,
    pub unavailable: BTreeMap<Id, String>,
    pub work_modes: BTreeMap<Id, model::TabKind>,
    pub enabled: bool,
    pub notice: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rows: BTreeMap<Id, SessionId>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub followed: BTreeSet<Id>,
}

pub struct Ports {
    pub source: Box<dyn SidebarSource>,
    pub terminals: Box<dyn TerminalSource>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: String,
    pub observation: String,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceChange {
    pub id: String,
    pub observation: String,
    pub state: model::SurfaceState,
    pub enabled: bool,
    pub work_modes: BTreeMap<Id, model::TabKind>,
}
pub enum Outcome {
    Recorded { snapshot: Option<Snapshot>, warning: Option<String> },
    Refused { reason: String },
    Indeterminate { original: String, reason: String },
}
pub enum Update {
    Snapshot(Snapshot),
    Originals(BTreeMap<String,String>),
    Opened { request: String, binding: Binding, result: Result<Ports, String> },
    Changed { request: String, outcome: Outcome },
    Notice(String),
}

pub trait Provider: Send {
    fn set_wake(&mut self, wake: Wake);
    fn refresh(&mut self) -> Result<(), String>;
    fn poll(&mut self) -> Option<Update>;
    fn open(&mut self, request: String, binding: Binding) -> Result<(), String>;
    fn change(&mut self, request: Change) -> Result<(), String>;
    fn surface(&mut self, request: SurfaceChange) -> Result<(), String>;
    fn observe_operation(&mut self, request: String, original: String) -> Result<(), String>;
}

#[must_use]
pub fn classic_layout() -> bool {
    crate::settings::classic_layout()
}
