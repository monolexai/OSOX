use serde::{Deserialize, Serialize};

pub const MAX_PROMPT_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PromptAccessRequest {
    SendPrompt { prompt: PromptSubmission, #[serde(default)] mode: PromptMode },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum PromptMode { #[default] Prompt, Steer }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptStatus { Accepted, Queued, Rejected, Unknown }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptReceipt {
    pub message_id: String,
    pub session_id: String,
    pub status: PromptStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl PromptReceipt {
    pub fn for_prompt(prompt: &PromptSubmission, status: PromptStatus, error: Option<&str>) -> Self {
        Self { message_id: prompt.origin.message_id.clone(), session_id: prompt.origin.session_id.clone(),
            status, operation_id: None, error: error.map(str::to_owned) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SenderKind {
    Human,
    Agent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptOrigin {
    pub message_id: String,
    pub sender_kind: SenderKind,
    pub sender_id: String,
    pub session_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptSubmission {
    pub origin: PromptOrigin,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptValidationError {
    InvalidMessageId,
    InvalidSenderId,
    InvalidSessionId,
    WrongSession,
    EmptyText,
}

impl PromptSubmission {
    pub fn validate(&self, expected_session: &str) -> Result<(), PromptValidationError> {
        if self.origin.session_id != expected_session {
            return Err(PromptValidationError::WrongSession);
        }
        Ok(())
    }
}

