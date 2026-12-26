pub use crate::native_surface::{HistoryText, ReadState as NativeReadState, Scroll, SizeOwnership, SurfaceFrame, SurfaceRows, Update};
pub use crate::runtime_setup;
pub use crate::runtime_setup::*;
pub use canonical_core::observation::{AgentState, AgentWork};
use crate::sidebar::SessionId;
use std::sync::mpsc::Receiver;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalApp {
    pub id: String,
    pub label: String,
    pub state: TerminalAppState,
    pub detail: String,
    pub session: Option<SessionId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalAppState { Checking, Ready, Opening, Running, Closing, Unavailable }
impl TerminalAppState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Checking => "checking", Self::Ready => "ready", Self::Opening => "opening",
            Self::Running => "running", Self::Closing => "closing", Self::Unavailable => "unavailable",
        }
    }
}
impl TerminalApp {
    pub fn validate(&self) -> Result<(), String> {
        let line = |text: &str| !text.chars().any(|c|
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
        if !line(&self.id) || !line(&self.label) || !line(&self.detail)
            || self.session.as_ref().is_some_and(|session| !line(&session.native_id) || !line(&session.flavor)) {
            return Err("Invalid terminal App presentation".into());
        }
        Ok(())
    }
}

const NO_TERMINALS: &str = "this painter has no terminal source";

pub const NO_HISTORY: &str = "this terminal keeps no history";

pub const NO_CONTROL: &str = "this terminal has no control to take or release";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteControl {
    Viewing,
    HeldElsewhere,
    Pending,
    Controlling,
    Unavailable(String),
}

pub trait TerminalSurface: Send {
    fn poll(&self) -> Option<Update>;

    fn input(&self, bytes: Vec<u8>) -> Result<(), String>;

    fn protocol_input(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.input(bytes)
    }

    fn resize(&self, cols: u16, rows: u16) -> Result<u64, String>;

    fn detach(&mut self);

    fn cancel(&mut self);

    fn wakes(&self) -> bool {
        false
    }

    fn scroll(&self, _rows: i32) -> Result<(), String> {
        Err(NO_HISTORY.into())
    }

    fn scroll_to_live(&self) {}

    fn read_history(&self) -> Result<(), String> {
        Err(NO_HISTORY.into())
    }

    fn recover_display(&self) -> Result<(), String> {
        Ok(())
    }

    fn begin_cwd(&self) -> Result<(), String> {
        Err(READS_NO_CWD.into())
    }

    fn poll_cwd(&self) -> Option<Result<std::path::PathBuf, String>> {
        None
    }

    fn control(&self) -> Option<RemoteControl> {
        None
    }

    fn take_control(&self, _takeover: bool) -> Result<(), String> {
        Err(NO_CONTROL.into())
    }

    fn release_control(&self) -> Result<(), String> {
        Err(NO_CONTROL.into())
    }
}

pub const READS_NO_CWD: &str = "this terminal reads no current directory";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalLink {
    pub state: String,
    pub provider: Option<String>,
    pub native_id: Option<String>,
    pub selector: Option<String>,
    pub reason: Option<String>,
}

impl TerminalLink {
    pub(crate) fn has_chat(&self) -> bool {
        self.provider.is_some()
            && match self.state.as_str() {
                "linked" | LINK_RECORDED_HISTORY => true,
                "awaiting" => self.native_id.is_some(),
                _ => false,
            }
    }

    pub(crate) fn has_readable_chat(&self) -> bool {
        self.provider.is_some() && (self.has_chat() || self.native_id.as_ref().is_some_and(|id|!id.is_empty())
            || self.selector.as_ref().is_some_and(|selector|!selector.is_empty()))
    }

    pub(crate) fn opens_chat(&self) -> bool {
        self.has_readable_chat() || self.state == LINK_FIRST_PROMPT
    }

    pub(crate) fn ended(&self) -> bool {
        self.state == LINK_ENDED
    }
}

pub const LINK_ENDED: &str = "ended";
pub const LINK_FIRST_PROMPT: &str = "first-prompt";

pub const LINK_TERMINAL_ONLY: &str = "terminal-only";

pub const LINK_RECORDED_HISTORY: &str = "recorded-history";

pub enum ChatUpdate {
    Link(TerminalLink),
    Loading(String),
    Status(crate::statusline::Snapshot),
    InputSurface { selector: String, observation: canonical_core::terminal::Observation },
    TerminalRequired { selector: String, reason: String, terminal: bool },
    Window(serde_json::Value),
    Page(Result<serde_json::Value, String>),
    Payload(serde_json::Value),
    SelectionDeclined { id: u64 },
    Submitted(Result<(), String>),
    NoTerminal { selector: String, reason: String },
    PromptResult { id: u64, result: Result<(), ChatCommandFailure> },
    Interrupted(Result<(), String>),
    Cancellation { selector: String, operation_id: Option<String>,
        result: Result<canonical_core::session_control::OperationReceipt, ChatCommandFailure> },
    Interactions { connected: bool, pending: Vec<crate::management::Attention> },
    InteractionReceipt { operation_id: String, receipt: crate::management::Receipt },
    Commands { selector: String, catalog: Result<canonical_core::control::Catalog, String> },
    Command { id: u64, selector: String, result: Result<String, ChatCommandFailure> },
    Controls { id: u64, selector: String, catalog: Result<Option<canonical_core::controls::Catalog>, String> },
    Control { id: u64, selector: String, result: Result<canonical_core::controls::Receipt, ChatCommandFailure> },
    SessionControl { selector: String, snapshot: canonical_core::session_control::Snapshot,
        unsupported_requests: Vec<String> },
    SdkSessionControl { association: crate::sdk_output::ControlAssociation,
        snapshot: canonical_core::session_control::Snapshot, unsupported_requests: Vec<String> },
    SdkControls { id: u64, association: crate::sdk_output::ControlAssociation,
        catalog: Result<Option<canonical_core::controls::Catalog>, String> },
    SdkControl { id: u64, association: crate::sdk_output::ControlAssociation,
        result: Result<canonical_core::controls::Receipt, ChatCommandFailure> },
    SdkControlWithdraw { logical_selector: String, source: crate::sdk_output::CanonicalSource },
    ControlOperations { selector: String, operations: Vec<RetainedControlOperation> },
    ControlOperationResolved { selector: String, operation_id: String },
    Operation { selector: String, operation_id: String,
        result: Result<canonical_core::session_control::OperationReceipt, ChatCommandFailure> },
    SubmissionUnconfirmed(String),
    SubmissionRefused { id: u64, reason: String },
    PromptObserved { id: u64, selector: String, block_id: String },
    Live(Option<serde_json::Value>),
    TerminalPreview(Option<serde_json::Value>),
    SdkOutput(crate::sdk_output::Preview),
    SdkCanonicalWindow { association: crate::sdk_output::Association, window: serde_json::Value },
    SdkCanonicalWithdraw { logical_selector: String, source: crate::sdk_output::CanonicalSource },
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetainedControlOperation {
    pub id: String,
    pub phase: canonical_core::session_control::Phase,
    pub detail: String,
    pub request_resolution: Option<canonical_core::session_control::RequestResolution>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptFile {
    pub start: usize,
    pub end: usize,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    End,
    Before,
    After,
    At(String),
}

pub trait ChatSurface: Send {
    fn poll(&mut self) -> Option<ChatUpdate>;

    fn sdk_surface(&self, _logical_selector: &str) -> Option<crate::sidebar::SessionId> { None }

    fn watch_status(&mut self, _session: Option<SessionId>, _cwd: Option<String>) -> Result<(), String> { Ok(()) }

    fn window(&mut self, blocks: u16, audit_blocks: u16) -> Result<(), String>;

    fn page(&mut self, _way: Way) -> Result<bool, String> { Ok(false) }

    fn window_settled(&mut self, _owner_token: &str, _accepted: bool) {}

    fn payload(&mut self, owner_token: String, digest: String, offset: u64, limit: u64) -> Result<(), String>;

    fn submit(&mut self, text: String) -> Result<(), String>;

    fn interrupt(&mut self) -> Result<bool, String> { Ok(false) }
    fn interrupt_reviewed(&mut self,
        _target: canonical_core::session_control::CancelTarget, _options_revision: String) -> Result<bool, String> {
        Err("This source cannot cancel under the reviewed native contract".into())
    }

    fn respond(&mut self, _action: crate::management::Action) -> Result<(), String> {
        Err("This Chat has no native interaction responder".into())
    }
    fn query_response(&mut self,_action:crate::management::Action)->Result<(),String> {
        Err("This Chat cannot query interaction receipts".into())
    }

    fn commands(&mut self) -> Result<bool, String> { Ok(false) }

    fn controls(&mut self, _id: u64) -> Result<bool, String> { Ok(false) }
    fn control(&mut self, _id: u64, _invocation: canonical_core::controls::Invocation) -> Result<(), String> {
        Err("This provider does not offer native controls".into())
    }
    fn sdk_control(&mut self, _id: u64, _association: crate::sdk_output::ControlAssociation,
        _invocation: canonical_core::controls::Invocation) -> Result<(), String> {
        Err("This source does not offer verified SDK controls".into())
    }
    fn query_control(&mut self, _id: u64) -> Result<(), String> {
        Err("This provider cannot query its original control receipt".into())
    }
    fn query_operation(&mut self, _operation_id: String) -> Result<(), String> {
        Err("This source has no retained original operation reference".into())
    }

    fn native_command_fallback(&self) -> bool { false }

    fn model_picker(&self) -> Option<String> { None }

    fn command(&mut self, _id: u64, _line: String) -> Result<(), String> {
        Err("This provider does not offer Chat commands".into())
    }

    fn query_command(&mut self, _id: u64) -> Result<(), String> {
        Err("This provider cannot query command receipts".into())
    }

    fn submit_prompt(&mut self, _id: u64, text: String) -> Result<(), String> { self.submit(text) }

    fn query_prompt_result(&mut self, _id: u64) -> Result<(), String> {
        Err("This source cannot query original prompt results".into())
    }

    fn supports_prompt_selection(&self) -> bool { false }
    fn submit_selected_prompt(&mut self, _id: u64, _text: String, _files: Vec<PromptFile>,
        _selection: crate::prompt_selection::Selection, _association: Option<crate::sdk_output::ControlAssociation>) -> Result<(), String> {
        Err("This source cannot apply model settings with a prompt".into())
    }

    fn submit_prompt_with_files(&mut self, _id: u64, _text: String, _files: Vec<PromptFile>) -> Result<(), String> {
        Err("This source does not support Chat file attachments".into())
    }

    fn close(&mut self);
}

#[derive(Debug)]
pub enum ChatCommandFailure {
    Refused(String),
    Unconfirmed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub label: String,
}

pub use lib_presentation::navigation::Offer as OfferPresentation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferChoice {
    pub name: String,
    pub label: String,
    pub detail: Option<String>,
    pub refused: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OfferChoices {
    pub step: String,
    pub notes: Vec<String>,
    pub choices: Vec<OfferChoice>,
}

pub struct ResumePlacement {
    pub token: String,
    pub title: String,
    pub choices: Vec<OfferChoice>,
}

pub struct UnheldRow {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub can_open: bool,
    pub can_end: bool,
}

pub struct UnheldPage {
    pub rows: Vec<UnheldRow>,
    pub issues: Vec<String>,
    pub complete: bool,
    pub more: bool,
}

pub enum UnheldUpdate {
    Page(UnheldPage),
    ConfirmOpen { key: String, terminal: String, workspace: String },
    Opened(SessionId),
    Notice(String),
}

pub struct PastQuestion {
    pub title: String,
    pub words: String,
    pub answer: Option<String>,
    pub by: Option<String>,
    pub at: chrono::DateTime<chrono::Utc>,
    pub took_ms: i64,
    pub session: Option<SessionId>,
    pub open: Option<String>,
    pub choices: Vec<String>,
}

fn shown(value: &str) -> bool {
    !value.chars().any(|c| c.is_control() || hidden(c))
}

#[must_use]
pub fn hidden(c: char) -> bool {
    matches!(u32::from(c),
        0x00AD | 0x034F | 0x061C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
        | 0x202A..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFF8
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

impl OfferChoice {
    pub fn validate(&self) -> Result<(), String> {
        let optional = |value: &Option<String>| value.as_deref().is_none_or(shown);
        if !shown(&self.name) || !shown(&self.label) {
            return Err("an entry of the offer's step has an empty name or label, one beyond its bound, or control or hidden characters".into());
        }
        if !optional(&self.detail) || !optional(&self.refused) {
            return Err("an entry of the offer's step says its detail or its reason beyond its bound, or with control or hidden characters".into());
        }
        Ok(())
    }
}

impl OfferChoices {
    pub fn validate(&self) -> Result<(), String> {
        if !shown(&self.step) || !self.notes.iter().all(|note| shown(note)) {
            return Err("the offer's step names itself or says its notes beyond their bounds, or with control or hidden characters".into());
        }
        if self.choices.is_empty() {
            return Err(format!("the offer's step holds {} entries", self.choices.len()));
        }
        for choice in &self.choices {
            choice.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateModelChoice {
    pub key: String,
    pub label: String,
    pub thinking: Vec<String>,
    pub default_thinking: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateModelChoices {
    pub token: String,
    pub choices: Vec<CreateModelChoice>,
    pub source: String,
}
impl CreateModelChoices {
    pub fn validate(&self) -> Result<(), String> {
        let text = |value: &str| !value.chars().any(char::is_control);
        if !text(&self.source) { return Err("Invalid create model catalog".into()); }
        for choice in &self.choices {
            if !text(&choice.label)
                || choice.thinking.is_empty()
                || choice.thinking.iter().any(|level| !text(level)) {
                return Err("Invalid create model choice".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePreview {
    pub token: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentSessions {
    pub rows: Vec<RecentSession>,
    pub unavailable: Vec<UnavailableProvider>,
    pub next_cursor: Option<String>,
    pub closed: Vec<RecentSession>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentSession {
    pub session: Option<SessionId>,
    pub source_token: Option<String>,
    pub source_identity: Option<String>,
    pub provider: String,
    pub native_id: String,
    pub short: String,
    pub title: Option<String>,
    pub slug: Option<String>,
    pub cwd: Option<String>,
    pub last_at: Option<chrono::DateTime<chrono::Utc>>,
    pub closed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub capability: Resumability,
    pub resolve_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaidSessions {
    pub rows: Vec<SaidSession>,
    pub before: Option<i64>,
    pub reading: bool,
    pub read_to: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaidSession {
    pub row: RecentSession,
    pub turn: String,
    pub person: bool,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFamily {
    pub anchor: SessionId,
    pub cursor: Option<String>,
    pub rows: Vec<FamilyRow>,
    pub next_cursor: Option<String>,
    pub scanned: u16,
    pub unavailable: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FamilyRelation { Parent, Current, Child }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FamilyRow {
    pub native_id: String,
    pub session: Option<SessionId>,
    pub label: Option<String>,
    pub relation: FamilyRelation,
    pub unavailable: Option<String>,
}

impl RecentSession {
    pub fn resumable(&self) -> Result<&SessionId, &str> {
        let Some(session) = &self.session else {
            return Err(self.resolve_error.as_deref().unwrap_or(UNRESOLVED));
        };
        match &self.capability {
            Resumability::Resumable => Ok(session),
            Resumability::ReadOnly { why } => Err(why),
        }
    }
}

pub const UNRESOLVED: &str = "the host resolved no session for this row";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resumability {
    Resumable,
    ReadOnly { why: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnavailableProvider {
    pub provider: String,
    pub status: String,
}

pub const RECENT_MAX: u16 = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateContext {
    pub target: crate::management::Target,
    pub cwd: std::path::PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryChoice {
    pub canonical_path: std::path::PathBuf,
    pub device: u64,
    pub inode: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryOffer {
    pub token: String,
    pub label: String,
    pub offers: Vec<Offer>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum NewLocationKind {
    Workspace,
    Project,
    Open,
    #[default]
    Recent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewLocation {
    pub label: String,
    pub directory: std::path::PathBuf,
    pub kind: NewLocationKind,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewLocationsStatus {
    Reading,
    Ready,
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewReasoningChoice {
    pub value: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewModelChoice {
    pub model: String,
    pub sdk_provider: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub provider: Option<String>,
    pub reasoning: Vec<NewReasoningChoice>,
}

impl NewModelChoice {
    pub fn selection_value(&self) -> String {
        self.sdk_provider.as_ref().map_or_else(|| self.model.clone(), |provider|
            Self::sdk_selection_value(provider, &self.model))
    }
    pub fn sdk_selection_value(provider: &str, model: &str) -> String {
        serde_json::to_string(&("sdk", provider, model)).expect("string tuple")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSdkModelSelection {
    pub provider: String,
    pub model: String,
    pub reasoning: Option<String>,
    pub source_revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewModelsStatus {
    Reading,
    Ready,
    Unavailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewModels {
    pub status: NewModelsStatus,
    pub choices: Vec<NewModelChoice>,
    pub complete: bool,
    pub source: String,
    pub native_model_input: bool,
    pub sdk_source_revision: Option<String>,
}

impl NewModels {
    pub fn validate_native_model_id(model: &str) -> Result<(), String> {
        if !shown(model) || model.len() > 1024 || model.trim().is_empty() {
            return Err("Enter one printable native model ID (up to 1024 bytes)".into());
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        let optional = |value: &Option<String>| value.as_deref().is_none_or(shown);
        if !shown(&self.source) {
            return Err("Model catalog exceeds its display bounds".into());
        }
        if let NewModelsStatus::Unavailable(why) = &self.status {
            if !shown(why) { return Err("Model catalog failure is not displayable".into()); }
        }
        for choice in &self.choices {
            if !shown(&choice.model) || !shown(&choice.title)
                || !optional(&choice.description) || !optional(&choice.provider)
                || !optional(&choice.sdk_provider) {
                return Err("Model choices must have bounded unique launch values".into());
            }
            if choice.reasoning.iter().any(|item| !shown(&item.value) || !shown(&item.title)) {
                return Err("Model effort choices must have bounded unique launch values".into());
            }
        }
        Ok(())
    }

    pub fn offered(&self, model: &str) -> Option<&NewModelChoice> {
        self.choices.iter().find(|choice| choice.selection_value() == model)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSessionOptions {
    pub token: String,
    pub directory: std::path::PathBuf,
    pub workspace_label: Option<String>,
    pub locations: Vec<NewLocation>,
    pub locations_status: NewLocationsStatus,
    pub prompts: Option<OfferChoices>,
    pub modes: Option<OfferChoices>,
    pub models: Option<NewModels>,
    pub prompt_modes: Option<Vec<String>>,
}

impl NewSessionOptions {
    pub fn validate(&self) -> Result<(), String> {
        let path = |path: &std::path::Path| -> Result<(), String> {
            if !shown(&path.to_string_lossy()) {
                return Err("New directory must be a printable absolute path".into());
            }
            Ok(())
        };
        path(&self.directory)?;
        if !self.workspace_label.as_deref().is_none_or(shown) {
            return Err("Workspace label is not displayable".into());
        }
        for location in &self.locations {
            path(&location.directory)?;
            if !shown(&location.label) || !location.detail.as_deref().is_none_or(shown) {
                return Err("New locations must have printable labels and unique paths".into());
            }
        }
        if let NewLocationsStatus::Unavailable(why) = &self.locations_status {
            if !shown(why) {
                return Err("New location failure is not displayable".into());
            }
        }
        if let Some(choices) = &self.prompts { choices.validate()?; }
        if let Some(choices) = &self.modes { choices.validate()?; }
        if let Some(models) = &self.models { models.validate()?; }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSessionSelection {
    pub token: String,
    pub prompt: Option<String>,
    pub mode: Option<String>,
    pub model: Option<String>,
    pub reasoning: Option<String>,
    pub sdk_model: Option<NewSdkModelSelection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundSetting {
    pub provider: String,
    pub label: String,
    pub automatic: bool,
    pub help: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramGrants {
    pub full_disk_access: bool,
    pub screen_recording: bool,
    pub accessibility: bool,
    pub bundle: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OfferReadiness {
    #[default]
    Ready,
    Loading,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeDisplay {
    pub id: String,
    pub label: String,
    pub mark: String,
    pub chip: u8,
    pub flavors: Vec<String>,
    pub lists_recent: bool,
    pub resumable: bool,
    pub aliases: Vec<String>,
    pub first_party: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedOpen { Bound, Stored }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequest { pub generation: u64, pub session: SessionId }
pub type OpenCompletion = (OpenRequest, Result<PreparedOpen, String>);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimePluginCatalog {
    pub revision: u64,
    pub scope: String,
    pub busy: bool,
    pub notice: String,
    pub plugins: Vec<RuntimePlugin>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimePlugin {
    pub key: String,
    pub label: String,
    pub version: Option<String>,
    pub state: String,
    pub help: String,
    pub actions: Vec<RuntimePluginAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePluginAction {
    pub key: String,
    pub label: String,
    pub help: String,
    pub input: Option<RuntimePluginInput>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePluginInput {
    pub value: String,
    pub hint: String,
    pub max_bytes: usize,
    pub choices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimePluginRequest {
    pub plugin: String,
    pub action: String,
    pub revision: u64,
    pub value: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeManageList {
    pub revision: String,
    pub machine: String,
    pub local: bool,
    pub busy: bool,
    pub notice: String,
    pub rows: Vec<RuntimeManageRow>,
    pub review: Option<RuntimeManageReview>,
    pub open: Option<SessionId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeManageRow {
    pub key: String,
    pub label: String,
    pub state: String,
    pub lines: Vec<String>,
    pub offers: Vec<String>,
    pub step: bool,
    pub actions: Vec<RuntimeManageAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeManageAction {
    pub label: String,
    pub act: RuntimeManageAct,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeManageAct {
    Start { offer: String },
    AdapterDetails { plugin: String },
    SignIn { runtime: String },
    Plan { installer: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeManageReview {
    pub runtime: String,
    pub installer: String,
    pub title: String,
    pub state: String,
    pub reason: String,
    pub rows: Vec<(String, String)>,
    pub notes: Vec<String>,
    pub ready: bool,
    pub retry: bool,
    pub source_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeManageRequest {
    Refresh { fresh: bool },
    Plan { runtime: String, installer: String },
    Install { runtime: String, installer: String, cols: u16, rows: u16 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpeningView {
    #[default]
    None,
    Pending,
    Runtimes,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseEffect {
    #[default]
    Terminate,
    Detach,
    StopSession,
}

impl CloseEffect {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Terminate => "Close terminal",
            Self::Detach => "Close conversation view",
            Self::StopSession => "Close session",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

pub struct RemoteOxTransport {
    pub hello: serde_json::Value,
    pub writer: Box<dyn std::io::Write + Send>,
    pub events: Receiver<Result<serde_json::Value, String>>,
}

pub trait TerminalSource: Send {
    fn lists_every_root(&self) -> bool { true }

    fn shows_unheld_menu(&self) -> bool { false }

    fn list_unheld(&mut self, _next: bool) -> Result<(), String> {
        Err("This workspace cannot list terminals without a tab.".into())
    }

    fn review_unheld_open(&mut self, _key: &str) -> Result<(), String> {
        Err("This workspace cannot open this terminal in a tab.".into())
    }

    fn open_unheld(&mut self, _key: &str) -> Result<(), String> {
        Err("This workspace cannot open this terminal in a tab.".into())
    }

    fn end_unheld(&mut self, _key: &str) -> Result<(), String> {
        Err("This workspace cannot end this terminal.".into())
    }

    fn unheld_checks(&self) -> Vec<Offer> { Vec::new() }

    fn check_unheld(&mut self, _operation: &str) -> Result<(), String> {
        Err("This workspace cannot check the result.".into())
    }

    fn poll_unheld(&mut self) -> Option<Result<UnheldUpdate, String>> { None }

    fn keeps_questions(&self) -> bool { false }

    fn read_questions(&mut self) -> Result<(), String> {
        Err("This workspace keeps no questions.".into())
    }

    fn poll_questions(&mut self) -> Option<Result<Vec<PastQuestion>, String>> { None }

    fn answer_question(&mut self, _question: &str, _answer: Option<&str>) -> Result<(), String> {
        Err("This workspace keeps no questions.".into())
    }

    fn poll_answered(&mut self) -> Option<Result<String, String>> { None }

    fn looking(&mut self, _session: Option<&SessionId>) {}

    fn reviews_resume(&self, _session: &SessionId) -> bool { false }

    fn continues(&self, _session: &SessionId) -> bool { false }

    fn review_continue(&mut self, _session: &SessionId) -> Result<(), String> {
        Err("This workspace cannot copy a conversation into another harness.".into())
    }

    fn review_resume(&mut self, _session: &SessionId, _destination: Option<&str>)
        -> Result<(), String> { Ok(()) }

    fn poll_resume_review(&mut self) -> Option<ResumePlacement> { None }

    fn resume_review_changed(&mut self, _session: &SessionId) -> bool { false }

    fn begin_reviewed_resume(&mut self, session: &SessionId, _review: &str, _choice: &str, cols: u16, rows: u16)
        -> Result<(), String> { self.begin_resume(session, cols, rows) }

    fn poll_release_offer(&mut self) -> Option<Offer> { None }

    fn answer_release(&mut self, _offer: &str, _release: bool) -> Result<(), String> { Ok(()) }

    fn keeps_closing_view(&self) -> bool { false }

    fn poll_terminal_notice(&mut self) -> Option<(Option<SessionId>, String)> { None }

    fn completion_notice(&self, _session: &SessionId) -> Option<String> { None }

    fn state_words(&self, _state: &NativeReadState, _time: &str) -> Option<String> { None }
    fn apps(&self) -> Vec<TerminalApp> { Vec::new() }
    fn begin_app(&mut self, _id: &str, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("This terminal source does not expose Apps".into())
    }
    fn begin_app_close(&mut self, _id: &str) -> Result<(), String> {
        Err("This terminal source does not expose App close".into())
    }
    fn take_ui_extension_host(&mut self) -> Option<Box<dyn crate::ui_extensions::UiExtensionHost>> { None }
    fn take_workspace_sources(&mut self) -> Option<Box<dyn crate::workspace_source::Provider>> { None }
    #[cfg(feature = "work-model")]
    fn take_work_model(&mut self) -> Option<Box<dyn crate::work_model_source::Provider>> { None }
    fn workspace_switch_ready(&self) -> bool { true }
    fn local_files(&self) -> bool { true }
    fn runtime_setup(&self) -> Option<RuntimeSetupCatalog> { None }
    fn begin_runtime_setup(&mut self, _request: RuntimeSetupRequest) -> Result<(), String> {
        Err("This product does not expose native runtime setup".into())
    }
    fn poll_runtime_setup(&mut self) -> Option<RuntimeSetupCatalog> { None }
    fn begin_runtime_setup_secret(&mut self, _submission: RuntimeSetupSecretSubmission) -> Result<(), String> {
        Err("Protected runtime input is unavailable; use an offered native surface".into())
    }
    fn runtime_plugins(&self) -> Option<RuntimePluginCatalog> { None }
    fn begin_runtime_plugins_refresh(&mut self) -> Result<(), String> {
        Err("This product does not manage runtime plugins".into())
    }
    fn begin_runtime_plugin_action(&mut self, _request: RuntimePluginRequest) -> Result<(), String> {
        Err("This product does not manage runtime plugins".into())
    }
    fn poll_runtime_plugins(&mut self) -> Option<RuntimePluginCatalog> { None }
    fn runtime_manage(&self) -> Option<RuntimeManageList> { None }
    fn begin_runtime_manage(&mut self, _request: RuntimeManageRequest) -> Result<(), String> {
        Err("This product does not list runtimes".into())
    }
    fn poll_runtime_manage(&mut self) -> Option<RuntimeManageList> { None }
    fn opening_view(&mut self) -> OpeningView { OpeningView::None }
    fn opening_view_shown(&mut self) {}
    fn prepare_open(&mut self, _request: &OpenRequest) -> Result<Option<PreparedOpen>, String> { Ok(Some(PreparedOpen::Bound)) }
    fn poll_prepared_open(&mut self) -> Option<OpenCompletion> { None }
    fn cancel_prepare_open(&mut self) {}
    fn restore_ready(&self, _session: &SessionId) -> bool { true }

    fn program_grants(&self) -> bool { false }
    fn read_program_grants(&mut self, _ask: Option<&str>) -> Result<Option<ProgramGrants>, String> {
        Err("This workspace does not read what macOS lets its terminals do".into())
    }
    fn background_settings(&self) -> Vec<BackgroundSetting> { vec![] }
    fn set_background_automatic(&mut self, _provider: &str, _automatic: bool) -> Result<(), String> {
        Err("This source does not configure terminal backgrounds".into())
    }
    fn begin_directory_offer(&mut self, _choice: &DirectoryChoice) -> Result<(), String> {
        Err("This owner does not offer fresh directories".into())
    }
    fn poll_directory_offer(&mut self) -> Option<Result<DirectoryOffer, String>> { None }
    fn directory_offers(&self, _token: &str) -> Vec<Offer> { vec![] }
    fn preview_directory_create(&mut self, _offer: &str, _token: &str) -> Result<CreatePreview, String> {
        Err("This owner does not prepare directory creation".into())
    }
    fn owns(&self, session: &SessionId) -> bool;

    fn runs(&self, session: &SessionId) -> bool {
        self.owns(session)
    }

    fn has_native(&self, _session: &SessionId) -> bool { true }

    fn can_observe_native(&self, session: &SessionId) -> bool { self.has_native(session) }

    fn manages(&self, session: &SessionId) -> bool {
        self.owns(session)
    }

    fn close_effect(&self, _session: &SessionId) -> CloseEffect { CloseEffect::Terminate }

    fn host_pane(&self, _session: &SessionId) -> Option<String> { None }

    fn open(&mut self, session: &SessionId, cols: u16, rows: u16) -> Result<Box<dyn TerminalSurface>, String>;
    fn split_terminal(&mut self, _session: &SessionId, _axis: SplitAxis, _cols: u16, _rows: u16)
        -> Result<Receiver<Result<SessionId, String>>, String> {
        Err("Splitting a terminal is unavailable from this source.".into())
    }

    fn chat(&mut self, session: &SessionId) -> Result<Box<dyn ChatSurface>, String>;

    fn open_ox_remote(&mut self, _session: &SessionId) -> Option<Receiver<Result<RemoteOxTransport, String>>> {
        None
    }

    fn activity_chat(&mut self, _session: &SessionId) -> Result<Box<dyn ChatSurface>, String> {
        Err("activity observation unavailable".into())
    }

    fn offers(&self) -> Vec<Offer> {
        Vec::new()
    }

    fn read_offers(&mut self) {}

    fn offer_requires_choices(&self, _offer: &str) -> bool { false }

    fn offers_readiness(&self) -> OfferReadiness { OfferReadiness::Ready }

    fn offer_provider(&self, _offer: &str) -> Option<String> {
        None
    }

    fn offer_presentation(&self, _offer: &str) -> Option<OfferPresentation> { None }

    fn offer_bracket(&self, _offer: &str) -> Option<String> {
        None
    }

    fn offer_for_runtime(&self, _runtime: &crate::sidebar::RuntimeKey) -> Option<String> {
        None
    }

    fn short_offers(&self) -> Vec<String> {
        Vec::new()
    }

    fn runtime_display(&self) -> Vec<RuntimeDisplay> {
        Vec::new()
    }

    fn offer_unavailable(&self, _offer: &str) -> Option<String> {
        None
    }

    fn preview_create(&mut self, _offer: &str, _context: Option<&CreateContext>) -> Result<Option<CreatePreview>, String> {
        Ok(None)
    }

    fn cancel_create_preparation(&mut self, _preview: &CreatePreview) {}

    fn has_create_models(&self, _preview: &CreatePreview) -> bool { false }
    fn begin_create_models(&mut self, _preview: &CreatePreview) -> Result<bool, String> { Ok(false) }
    fn poll_create_models(&mut self, _preview: &CreatePreview) -> Option<Result<CreateModelChoices, String>> { None }
    fn cancel_create_models(&mut self, _preview: &CreatePreview) {}
    fn select_create_model(&mut self, _preview: &CreatePreview, _catalog: &str,
        _key: Option<&str>, _thinking: Option<&str>) -> Result<CreatePreview, String> {
        Err("This source accepts no per-launch model intent".into())
    }

    fn begin_create_reviewed(&mut self, _offer: &str, _context: Option<&CreateContext>, _preview: &CreatePreview, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("this terminal source accepts no reviewed create requests".into())
    }

    fn place_new(&mut self, _workspace: Option<&str>) {}

    fn begin_create(&mut self, _offer: &str, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("this terminal source starts no new terminals".into())
    }

    fn begin_new_session_options(&mut self, _offer: &str, _directory: Option<&std::path::Path>) -> Result<bool, String> {
        Ok(false)
    }

    fn poll_new_session_options(&mut self) -> Option<Result<NewSessionOptions, String>> { None }

    fn cancel_new_session_options(&mut self) {}

    fn begin_new_session(&mut self, _offer: &str, _selection: &NewSessionSelection, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("This source accepts no prepared New session".into())
    }

    fn read_new_session_prompt(&self, _offer: &str, _prompt: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn begin_start_prompt_choices(&mut self, _offer: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn begin_offer_choices(&mut self, _offer: &str) -> Result<bool, String> {
        Ok(false)
    }

    fn poll_offer_choices(&mut self) -> Option<Result<OfferChoices, String>> {
        None
    }

    fn begin_command(&mut self, _command: &str, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("this terminal source opens no terminal for a command".into())
    }

    fn begin_open_port(&mut self, _machine: &str, _port: u16, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("this terminal source opens no port".into())
    }

    fn can_create_in(&self, _context: &CreateContext) -> bool {
        false
    }

    fn offers_in(&self, context: &CreateContext) -> Vec<Offer> {
        if !self.can_create_in(context) { return Vec::new(); }
        vec![self.offers().into_iter().find(|offer| offer.name == "shell")
            .unwrap_or_else(|| Offer { name: "shell".into(), label: "Shell".into() })]
    }

    fn begin_create_context(&mut self, _session: &SessionId) -> Result<(), String> {
        Err("this terminal source cannot project a contextual New request".into())
    }

    fn poll_create_context(&mut self) -> Option<Result<CreateContext, String>> { None }

    fn begin_create_in(&mut self, _offer: &str, _context: &CreateContext, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("this terminal source cannot create in the selected task context".into())
    }

    fn poll_created(&mut self) -> Option<Result<SessionId, String>> {
        None
    }

    fn poll_continued(&mut self) -> Option<(SessionId, SessionId)> {
        None
    }

    fn stored_chat(&mut self, _session: &SessionId) -> Result<Box<dyn ChatSurface>, String> {
        Err(STORES_NONE.into())
    }

    fn stored_chat_with_source(&mut self, session: &SessionId, source_token: Option<&str>, source_identity: Option<&str>) -> Result<Box<dyn ChatSurface>, String> {
        if source_token.is_some() || source_identity.is_some() { return Err("This source cannot open an exact inventory row".into()); }
        self.stored_chat(session)
    }

    fn begin_resume(&mut self, _session: &SessionId, _cols: u16, _rows: u16) -> Result<(), String> {
        Err(RESUMES_NONE.into())
    }

    fn resume_destinations(&self) -> Result<Option<Vec<Offer>>, String> {
        Ok(None)
    }

    fn begin_resume_in(&mut self, _session: &SessionId, _destination: &str, _cols: u16, _rows: u16) -> Result<(), String> {
        Err("this terminal source has no explicit Resume destinations".into())
    }

    fn begin_conversation(&mut self, _session: &SessionId,
        _turn: Option<&canonical_core::record::CanonicalRecordIdV1>, _body: bool) -> Result<(), String> {
        Err(READS_NO_CONVERSATIONS.into())
    }

    fn poll_conversation(&mut self) -> Option<Result<String, String>> {
        None
    }

    fn begin_output(&mut self, _session: &SessionId) -> Result<(), String> {
        Err(READS_NO_OUTPUT.into())
    }

    fn poll_output(&mut self) -> Option<Result<String, String>> {
        None
    }

    fn lists_recent(&self) -> bool {
        false
    }

    fn begin_recent(&mut self, _limit: u16, _provider: Option<&str>) -> Result<(), String> {
        Err(LISTS_NO_SESSIONS.into())
    }

    fn begin_recent_with_updates(&mut self, limit: u16, provider: Option<&str>, _request_id: u64) -> Result<(), String> {
        self.begin_recent(limit, provider)
    }

    fn begin_recent_after(&mut self, limit: u16, provider: Option<&str>, _cursor: &str) -> Result<(), String> {
        self.begin_recent(limit, provider)
    }

    fn begin_recent_search(&mut self, limit: u16, provider: Option<&str>, _text: &str, _cursor: Option<&str>) -> Result<(), String> {
        self.begin_recent(limit, provider)
    }

    fn poll_recent(&mut self) -> Option<Result<RecentSessions, String>> {
        None
    }

    fn begin_said(&mut self, _limit: u16, _provider: Option<&str>, _text: &str, _before: Option<i64>) -> Result<(), String> {
        Err(LISTS_NO_SESSIONS.into())
    }

    fn poll_said(&mut self) -> Option<Result<SaidSessions, String>> {
        None
    }

    fn poll_recent_update(&mut self, _request_id: u64) -> Option<Vec<RecentSession>> { None }

    fn recent_updates_pending(&self, _request_id: u64) -> bool { false }

    fn cancel_recent_updates(&mut self, _request_id: u64) {}

    fn supports_family(&self, _session: &SessionId) -> bool { false }
    fn begin_family(&mut self, _session: &SessionId, _cursor: Option<&str>) -> Result<(), String> {
        Err("This host does not read native session families".into())
    }
    fn poll_family(&mut self) -> Option<Result<SessionFamily, String>> { None }

    fn close(&mut self, _session: &SessionId) -> Result<(), String> {
        Err(CLOSES_NONE.into())
    }

    fn poll_closed(&mut self) -> Option<(SessionId, Result<(), String>)> {
        None
    }

    fn set_wake(&mut self, _wake: Wake) {}
}

pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;

pub const CLOSES_NONE: &str = "this terminal source closes no terminals";

pub const STORES_NONE: &str = "this terminal source keeps no stored sessions";

pub const RESUMES_NONE: &str = "this terminal source resumes no sessions";

pub const READS_NO_CONVERSATIONS: &str = "this terminal source reads no conversations";

pub const READS_NO_OUTPUT: &str = "this terminal source reads no terminal's output";

pub const LISTS_NO_SESSIONS: &str = "this terminal source lists no recent sessions";

pub struct NoTerminals;

impl TerminalSource for NoTerminals {
    fn owns(&self, _session: &SessionId) -> bool {
        false
    }

    fn open(&mut self, _session: &SessionId, _cols: u16, _rows: u16) -> Result<Box<dyn TerminalSurface>, String> {
        Err(NO_TERMINALS.into())
    }

    fn chat(&mut self, _session: &SessionId) -> Result<Box<dyn ChatSurface>, String> {
        Err(NO_TERMINALS.into())
    }

    fn take_ui_extension_host(&mut self) -> Option<Box<dyn crate::ui_extensions::UiExtensionHost>> {
        let home = ox_protocol::paths::home_directory()?;
        let executable = std::env::var_os("OPENCLIS_BIN").map_or_else(
            || home.join(".openclis/bin").join(format!("openclis{}", std::env::consts::EXE_SUFFIX)),
            std::path::PathBuf::from,
        );
        if !executable.is_file() {
            return None;
        }
        Some(Box::new(crate::ui_package_host::Host::new(move || {
            Ok(crate::ui_package_host::Places {
                executable: executable.clone(),
                home: std::env::var_os("OPENCLIS_HOME").map_or_else(|| home.join(".openclis"), std::path::PathBuf::from),
                journal: ox_protocol::paths::ox_root(&home).join("ui-package-host"),
            })
        })))
    }
}

