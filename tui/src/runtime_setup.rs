use crate::sidebar::SessionId;

pub mod private_input;
pub use private_input::SecretBuffer;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeSetupCatalog {
    pub revision: u64,
    pub scope: String,
    pub busy: bool,
    pub notice: String,
    pub runtimes: Vec<RuntimeSetupRuntime>,
    pub panel: Option<RuntimeSetupPanel>,
    pub recent_operations: Vec<RuntimeSetupOperation>,
    pub recent_cursor: Option<String>,
    pub operation: Option<RuntimeSetupOperation>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeSetupRuntime {
    pub key: String,
    pub label: String,
    pub state: String,
    pub help: String,
    pub offers: Vec<String>,
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupBinding {
    pub id: String,
    pub epoch: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeSetupRole {
    Authenticate,
    AccountStatus,
    SignOut,
    CredentialEdit,
    Providers,
    NativeConfiguration,
    Diagnostics,
    Handoff,
    Connection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupPanel {
    pub binding: RuntimeSetupBinding,
    pub revision: String,
    pub runtime: String,
    pub label: String,
    pub scope: String,
    pub notice: String,
    pub busy: bool,
    pub protected_input: bool,
    pub rows: Vec<RuntimeSetupRow>,
    pub sections: Vec<RuntimeSetupSection>,
    pub actions: Vec<RuntimeSetupAction>,
    pub operation: Option<RuntimeSetupOperation>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeSetupRow {
    pub label: String,
    pub state: String,
    pub help: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupSection {
    pub key: String,
    pub label: String,
    pub role: Option<RuntimeSetupRole>,
    pub rows: Vec<RuntimeSetupRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupAction {
    pub key: String,
    pub label: String,
    pub help: String,
    pub role: RuntimeSetupRole,
    pub unavailable_reason: Option<String>,
    pub input: RuntimeSetupInput,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeSetupInput {
    None,
    Fields {
        fields: Vec<RuntimeSetupField>,
    },
    Secret {
        hint: String,
        max_bytes: usize,
    },
    Compound {
        fields: Vec<RuntimeSetupField>,
        hint: String,
        max_bytes: usize,
    },
    Unsupported {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupField {
    pub key: String,
    pub label: String,
    pub hint: String,
    pub value: RuntimeSetupValue,
    pub mode: RuntimeSetupFieldMode,
    pub choices: Vec<RuntimeSetupChoice>,
    pub max_bytes: usize,
    pub list: Option<RuntimeSetupList>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeSetupFieldMode {
    Argument,
    Patch { present: bool, allow_unset: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupList {
    pub item: RuntimeSetupValue,
    pub min_items: usize,
    pub max_items: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupChoice {
    pub key: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeSetupValue {
    Text(String),
    Boolean(bool),
    Integer(i64),
    Decimal(String),
    Choice(String),
    List(Vec<RuntimeSetupValue>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeSetupFieldValue {
    pub field: String,
    pub value: Option<RuntimeSetupValue>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeSetupOperation {
    pub id: String,
    pub label: String,
    pub state: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeSetupRequest {
    Open {
        runtime: Option<String>,
        selected: Option<SessionId>,
        role: Option<RuntimeSetupRole>,
    },
    Refresh {
        binding: Option<RuntimeSetupBinding>,
    },
    Invoke {
        binding: RuntimeSetupBinding,
        revision: String,
        action: String,
        values: Vec<RuntimeSetupFieldValue>,
    },
    QueryOperation { id: String },
    MoreOperations { cursor: String },
    Detach {
        binding: Option<RuntimeSetupBinding>,
    },
}

pub struct RuntimeSetupSecretSubmission {
    pub binding: RuntimeSetupBinding,
    pub revision: String,
    pub action: String,
    pub values: Vec<RuntimeSetupFieldValue>,
    pub secret: SecretBuffer,
}

pub const PRIVATE_INTERACTION_DISPLAY: bool = false;
