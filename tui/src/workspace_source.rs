use crate::{sidebar::SidebarSource, terminal_source::{TerminalSource, Wake}};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub key: String,
    pub label: String,
    pub local_roots: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChoiceKind { Select, Expand }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Presence { Online, Offline }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role { #[default] Host, Main, Workspace(String), Project }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub depth: u8,
    pub enabled: bool,
    pub kind: ChoiceKind,
    #[serde(default)]
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence: Option<Presence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineRef>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRef {
    pub key: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub revision: u64,
    pub current: Identity,
    pub choices: Vec<Choice>,
    pub status: String,
}

fn words(value: &str) -> bool {
    !value.chars().any(char::is_control)
}
impl Catalog {
    pub fn choice(&self, id: &str) -> Result<&Choice, String> {
        self.choices.iter().find(|row| row.id == id)
            .ok_or_else(|| "This machine or profile is unavailable".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagCatalog {
    pub revision: u64,
    pub tags: Vec<Tag>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taggable: Vec<String>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub label: String,
    pub members: Vec<TagMember>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Here { Source, Workspace(String) }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagMember {
    pub key: String,
    pub label: String,
    pub machine: MachineRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub here: Option<Here>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagRequest {
    pub revision: u64,
    pub edit: TagEdit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TagEdit {
    Toggle { tag: String, choice: String },
    Create { label: String, choice: String },
    Rename { tag: String, label: String },
    Archive { tag: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub token: u64,
    pub revision: u64,
    pub choice: String,
}
pub struct Bundle {
    pub identity: Identity,
    pub sidebar: Box<dyn SidebarSource>,
    pub terminals: Box<dyn TerminalSource>,
}

pub struct Completion {
    pub request: Request,
    pub result: Result<Option<Bundle>, String>,
}

pub trait Provider: Send {
    fn catalog(&self) -> Catalog;
    fn refresh(&mut self) -> Result<(), String>;
    fn refresh_quiet(&mut self) -> Result<(), String> { self.refresh() }
    fn choose(&mut self, request: Request) -> Result<(), String>;
    fn poll(&mut self) -> Option<Completion>;
    fn cancel(&mut self, request: &Request);
    fn discarded(&mut self, _request: &Request, _bundle: Bundle) {}
    fn adopted(&mut self, request: &Request, previous: Bundle);
    fn set_wake(&mut self, _wake: Wake) {}
    fn tags(&self) -> Option<TagCatalog> { None }
    fn projects(&self) -> Option<TagCatalog> { None }
    fn read_projects(&mut self) {}
    fn tag(&mut self, _request: TagRequest) -> Result<(), String> { Err("Workspace tags are not available".into()) }
    fn sync_row(&self, _projects: bool) -> Option<SyncRow> { None }
    fn sync_tags(&mut self) -> Result<(), String> { Err("Workspace tags are not available".into()) }
    fn sync_projects(&mut self) -> Result<(), String> { Err("Workspace projects are not available".into()) }
    fn move_machine(&mut self, _choice: &str, _up: bool) -> Result<(), String> { Err("Machine ordering is not available".into()) }
    fn link(&self, _session: &crate::sidebar::SessionId, _host_pane: Option<&str>) -> Option<String> { None }
    fn supports_workspaces(&self) -> bool { false }
    fn create_workspace(&mut self, _title: &str, _project_work_key: Option<&str>, _cwd: Option<&str>) -> Result<(), String> {
        Err("Workspace management is not available".into())
    }
    fn rename_workspace(&mut self, _choice: &str, _title: &str) -> Result<(), String> {
        Err("Workspace management is not available".into())
    }
    fn close_workspace(&mut self, _choice: &str) -> Result<(), String> {
        Err("Workspace management is not available".into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncRow {
    pub words: String,
    pub running: bool,
    pub pressable: bool,
}
impl SyncRow {
    pub fn valid(&self) -> bool { words(&self.words) }
}

