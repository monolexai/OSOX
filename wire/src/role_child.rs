use serde::{Deserialize, Serialize};

pub const JOURNAL_APPLIED_SCHEMA: &str = "ox.role-applied-observation.v1";
pub const NATIVE_APPLIED_SCHEMA: &str = "ox.role-applied-native-observation.v1";
pub const NATIVE_LIMITS_SCHEMA: &str = "ox.native-child-limits.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleToolPolicy { None, ReadOnly, Inherit }

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NativeChildLimits {
    pub schema: String,
    pub max_turns: u32,
    pub request_bytes: u64,
    pub response_bytes: u64,
    pub http_requests: u32,
    pub http_elapsed_ms: u64,
    pub thinking: String,
    pub tools: RoleToolPolicy,
    pub selected_tools: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RoleAppliedSource {
    Journal(JournalRoleEvidence),
    Native(NativeRoleEvidence),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct JournalRoleEvidence {
    pub journal: String,
    pub record_sequence: u64,
    pub record_digest: String,
    pub frontier_sequence: u64,
    pub frontier_digest: String,
    pub journal_bytes: u64,
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NativeRoleAdmission {
    pub session_id: String,
    pub admission_id: String,
    pub admission_sequence: u64,
    pub execution_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum NativeRoleEvidenceKind {
    #[serde(rename = "native_durable_receipt_v1")]
    DurableReceiptV1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum NativeRoleAppliedStage {
    #[serde(rename = "worker_bound_before_model")]
    WorkerBoundBeforeModel,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct NativeRoleEvidence {
    pub kind: NativeRoleEvidenceKind,
    pub session_id: String,
    pub admission_id: String,
    pub admission_sequence: u64,
    pub execution_id: String,
    pub record_sequence: u64,
    pub record_digest: String,
    pub stage: NativeRoleAppliedStage,
}

