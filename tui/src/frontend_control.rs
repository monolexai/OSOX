use crate::sidebar::{SessionId, ViewMode};
use crate::terminal_source::{CreateContext, CreatePreview, DirectoryChoice, DirectoryOffer, Offer, Wake};
use std::time::Instant;

pub trait FrontendControl: Send {
    fn set_wake(&mut self, wake: Wake);
    fn poll(&mut self) -> Option<FrontendRequest>;
    fn observed(&mut self, state: FrontendState);
    fn complete(&mut self, completion: FrontendCompletion);
    #[cfg(feature = "work-model")]
    fn work_model_observed(&mut self, _frame: serde_json::Value) {}
}

#[derive(Clone, Debug)]
pub struct FrontendRequest {
    pub command_id: String,
    pub expected_revision: u64,
    pub action: FrontendAction,
}

#[derive(Clone, Debug)]
pub enum FrontendAction {
    #[cfg(feature = "work-model-design")]
    OpenWorkModelDesign,
    #[cfg(feature = "work-model-design")]
    WorkModelDesignIntent { intent: serde_json::Value },
    OfferDirectory { choice: DirectoryChoice },
    PrepareDirectoryCreate { offer: String, directory_token: String },
    BeginDirectoryCreate { offer: String, directory_token: String, preview: CreatePreview, policy: DirectoryReviewPolicy },
    SelectSession(SessionId),
    ShowSessions,
    ShowHistory { group_id: String },
    ReadCreateOptions { session: Option<SessionId> },
    PrepareCreate { offer: String, context: Option<CreateContext> },
    BeginCreate { offer: String, context: Option<CreateContext>, preview: Option<CreatePreview> },
    CancelPreparation,
    ConfirmPresentationBinding { pairing_id: String, candidate_label: String, expiry: Instant },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryReviewPolicy { NativeReview, OwnerAuthorizedStartup }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontendState {
    pub revision: u64,
    pub session: Option<SessionId>,
    pub view: ViewMode,
    pub focused: Option<bool>,
    pub focus_generation: u64,
    pub pending: bool,
    pub read_only: bool,
    pub sessions_visible: bool,
    pub history_group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontendCompletion {
    pub command_id: String,
    pub revision: u64,
    pub outcome: FrontendOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontendOutcome {
    DirectoryOffered { offer: DirectoryOffer },
    Applied,
    AwaitingUser,
    Cancelled,
    Prepared { preview: Option<CreatePreview> },
    CreateOptions { offers: Vec<Offer>, context: Option<CreateContext> },
    CreatedNotAdopted { session: SessionId, reason: String },
    Rejected { reason: String },
}

#[derive(Default)]
pub(crate) struct Driver {
    pub control: Option<Box<dyn FrontendControl>>,
    pub state: Option<FrontendState>,
    pub held: std::collections::VecDeque<FrontendRequest>,
    pub pending: Option<Pending>,
    pub prepared: Option<Preparation>,
    pub pairing: Option<Pairing>,
    adopted: bool,
}
pub(crate) struct Preparation {
    pub offer: String,
    pub context: Option<CreateContext>,
    pub preview: Option<CreatePreview>,
    pub directory_token: Option<String>,
}
pub(crate) struct Pending {
    pub command_id: String,
    pub effect: Effect,
}
pub(crate) enum Effect {
    DirectoryOffer { discarded: bool },
    Select(SessionId),
    History { group: String, token: crate::sidebar::PendingToken },
    Create { admitted: bool },
    Options { session: SessionId, discarded: bool },
    Pairing,
}
pub(crate) struct Pairing {
    pub pairing_id: String,
    pub label: String,
    pub expiry: Instant,
    pub revision: u64,
    pub focus_generation: u64,
    pub painted: bool,
}

impl Driver {
    pub fn adopted(&mut self) { self.adopted = true; }
    pub fn observe(&mut self, mut state: FrontendState) {
        let adopted = std::mem::take(&mut self.adopted);
        state.revision = self.state.as_ref().map_or(1, |old| {
            old.revision.saturating_add(u64::from(adopted || old.session != state.session || old.view != state.view))
        });
        state.focus_generation = self.state.as_ref().map_or(u64::from(state.focused.is_some()), |old| {
            old.focus_generation.saturating_add(u64::from(old.focused != state.focused))
        });
        if self.state.as_ref() != Some(&state) {
            self.state = Some(state.clone());
            if let Some(control) = self.control.as_mut() { control.observed(state); }
        }
    }
    pub fn revision(&self) -> u64 { self.state.as_ref().map_or(1, |state| state.revision) }
    pub fn complete(&mut self, command_id: String, outcome: FrontendOutcome) {
        let revision = self.revision();
        if let Some(control) = self.control.as_mut() {
            control.complete(FrontendCompletion { command_id, revision, outcome });
        }
    }
}

