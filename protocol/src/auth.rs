use crate::ai::{ProviderEnv, ProviderHeaders};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::{Debug, Formatter};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum AuthType {
    #[serde(rename = "api_key")]
    ApiKey,
    #[serde(rename = "oauth")]
    OAuth,
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelAuth {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headers: Option<ProviderHeaders>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

impl Debug for ModelAuth {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        let header_names: Vec<&str> = self
            .headers
            .as_ref()
            .into_iter()
            .flat_map(|headers| headers.keys().map(String::as_str))
            .collect();
        formatter
            .debug_struct("ModelAuth")
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("header_names", &header_names)
            .field("base_url", &self.base_url)
            .finish()
    }
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Credential {
    #[serde(rename = "api_key")]
    ApiKey {
        #[serde(skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        env: Option<ProviderEnv>,
    },
    #[serde(rename = "oauth")]
    OAuth {
        refresh: String,
        access: String,
        expires: u64,
        #[serde(flatten)]
        extra: BTreeMap<String, Value>,
    },
}

impl Debug for Credential {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ApiKey { key, env } => {
                let env_names: Vec<&str> = env
                    .as_ref()
                    .into_iter()
                    .flat_map(|values| values.keys().map(String::as_str))
                    .collect();
                formatter
                    .debug_struct("ApiKeyCredential")
                    .field("key", &key.as_ref().map(|_| "[REDACTED]"))
                    .field("env_names", &env_names)
                    .finish()
            }
            Self::OAuth { expires, extra, .. } => formatter
                .debug_struct("OAuthCredential")
                .field("access", &"[REDACTED]")
                .field("refresh", &"[REDACTED]")
                .field("expires", expires)
                .field("extra_names", &extra.keys().collect::<Vec<_>>())
                .finish(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialInfo {
    pub provider_id: String,
    #[serde(rename = "type")]
    pub kind: AuthType,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub struct AuthResult {
    pub auth: ModelAuth,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<ProviderEnv>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Debug for AuthResult {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        let env_names: Vec<&str> = self
            .env
            .as_ref()
            .into_iter()
            .flat_map(|values| values.keys().map(String::as_str))
            .collect();
        formatter
            .debug_struct("AuthResult")
            .field("auth", &self.auth)
            .field("env_names", &env_names)
            .field("source", &self.source)
            .finish()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthSelectOption {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthPrompt {
    Text {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
    Secret {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
    Select {
        message: String,
        options: Vec<AuthSelectOption>,
    },
    ManualCode {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthInfoLink {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthEvent {
    Info {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        links: Option<Vec<AuthInfoLink>>,
    },
    AuthUrl {
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
    },
    DeviceCode {
        #[serde(rename = "userCode")]
        user_code: String,
        #[serde(rename = "verificationUri")]
        verification_uri: String,
        #[serde(rename = "intervalSeconds", skip_serializing_if = "Option::is_none")]
        interval_seconds: Option<u64>,
        #[serde(rename = "expiresInSeconds", skip_serializing_if = "Option::is_none")]
        expires_in_seconds: Option<u64>,
    },
    Progress {
        message: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum AuthPromptRecordType {
    #[serde(rename = "auth_prompt")]
    AuthPrompt,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AuthPromptRecord {
    #[serde(rename = "type")]
    pub kind: AuthPromptRecordType,
    pub id: String,
    pub provider: String,
    pub prompt: AuthPrompt,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum AuthEventRecordType {
    #[serde(rename = "auth_event")]
    AuthEvent,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AuthEventRecord {
    #[serde(rename = "type")]
    pub kind: AuthEventRecordType,
    pub provider: String,
    pub event: AuthEvent,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum AuthResponseType {
    #[serde(rename = "auth_response")]
    AuthResponse,
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub struct AuthResponse {
    #[serde(rename = "type")]
    pub kind: AuthResponseType,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
}

impl Debug for AuthResponse {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthResponse")
            .field("id", &self.id)
            .field("value", &self.value.as_ref().map(|_| "[REDACTED]"))
            .field("cancelled", &self.cancelled)
            .finish()
    }
}
