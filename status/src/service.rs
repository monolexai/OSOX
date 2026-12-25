use crate::{Decision, Error, Observation};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 32_768;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request { pub version: u32, pub id: u64, pub operation: Operation }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Operation { Probe, Test, Classify { observation: Observation }, Difficulty { prompt: String }, Models }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialSource { Missing, Stored, Environment, #[default] Unavailable }

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialStatus {
    pub source: CredentialSource,
    pub stored: Option<bool>,
    pub binding: Option<String>,
}

impl CredentialStatus {
    pub fn label(&self) -> &'static str {
        match self.source {
            CredentialSource::Missing => "Not configured",
            CredentialSource::Stored => "Configured",
            CredentialSource::Environment => "Environment",
            CredentialSource::Unavailable => "Locked / unavailable",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub credential: CredentialStatus,
    pub result: Result<Option<Decision>, Error>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub difficulty: Option<crate::difficulty::Decision>,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub models: Option<Vec<String>>,
}
