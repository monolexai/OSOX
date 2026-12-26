use serde::{Deserialize, Serialize};

pub const OPERATION_NEW: &str = "new";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub locked_fields: Vec<String>,
    #[serde(default)]
    pub defaults: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RolePreview {
    pub role_id: String,
    pub accepted_role_id: String,
    pub operation: String,
    pub effective_settings_digest: String,
    #[serde(default)]
    pub settings: Vec<String>,
    pub selection: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleAdmission {
    pub operation: String,
    pub effective_settings_digest: String,
    pub selection: serde_json::Value,
}

impl RolePreview {
    pub fn admission(&self) -> RoleAdmission {
        RoleAdmission {
            operation: self.operation.clone(),
            effective_settings_digest: self.effective_settings_digest.clone(),
            selection: self.selection.clone(),
        }
    }
}

