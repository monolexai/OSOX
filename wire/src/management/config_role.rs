use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigRoleObservation {
    pub role_id: String,
    pub source: String,
    pub source_sha256: String,
    pub settings_digest: String,
    pub admission_id: String,
    #[serde(default)]
    pub applied: Option<ConfigRoleEvidence>,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigRoleEvidence {
    pub source: String,
    pub line: u64,
    pub sha256: String,
    #[serde(default)]
    pub observed: Vec<String>,
}
