use crate::role_child::{NativeChildLimits, NativeRoleAdmission, NativeRoleEvidence};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleObservation {
    pub requested_role_id: String,
    pub accepted_role_id: String,
    pub effective_settings_digest: String,
    pub admission: NativeRoleAdmission,
    pub accepted_limits: NativeChildLimits,
    #[serde(default)]
    pub applied: Option<AppliedRoleObservation>,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedRoleObservation {
    pub evidence: NativeRoleEvidence,
    pub limits: NativeChildLimits,
}

