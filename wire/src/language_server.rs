use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Action {
    Status { #[serde(default, skip_serializing_if = "Option::is_none")] operation_id: Option<String> },
    Start { server_id: String, operation_id: String },
    Stop { server_id: String, epoch: String },
}

impl Action {
    pub fn validate(&self) -> Result<(), &'static str> {
        let id = |value: &str, maximum: usize| !value.is_empty() && value.len() <= maximum
            && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte));
        match self {
            Self::Status { operation_id } if operation_id.as_ref().is_none_or(|value| !value.is_empty() && value.len() <= 128) => Ok(()),
            Self::Start { server_id, operation_id } if id(server_id, 64) && !operation_id.is_empty() && operation_id.len() <= 128 => Ok(()),
            Self::Stop { server_id, epoch } if id(server_id, 64) && !epoch.is_empty() && epoch.len() <= 128 => Ok(()),
            _ => Err("invalid language-server control identity"),
        }
    }
}
