use crate::store::OAuthCred;
use std::collections::BTreeMap;
use std::fmt;

const MAX_AUTH_BASE_URL_BYTES: usize = 4096;

#[derive(Clone, Default)]
pub struct ModelAuth {
    pub api_key: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub base_url: Option<String>,
}

impl fmt::Debug for ModelAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelAuth")
            .field("api_key", &self.api_key.as_ref().map(|_| "[REDACTED]"))
            .field("header_names", &self.headers.keys().collect::<Vec<_>>())
            .field("base_url", &self.base_url)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialKind {
    ApiKey,
    OAuth,
    Ambient,
}

impl CredentialKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::OAuth => "oauth",
            Self::Ambient => "ambient",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AuthHeader {
    Authorization,
    ApiKey,
    XApiKey,
    XGoogApiKey,
    ChatgptAccountId,
    Originator,
}

impl AuthHeader {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Authorization => "authorization",
            Self::ApiKey => "api-key",
            Self::XApiKey => "x-api-key",
            Self::XGoogApiKey => "x-goog-api-key",
            Self::ChatgptAccountId => "chatgpt-account-id",
            Self::Originator => "originator",
        }
    }

    #[must_use]
    pub fn from_allowlisted(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "authorization" => Some(Self::Authorization),
            "api-key" => Some(Self::ApiKey),
            "x-api-key" => Some(Self::XApiKey),
            "x-goog-api-key" => Some(Self::XGoogApiKey),
            "chatgpt-account-id" => Some(Self::ChatgptAccountId),
            "originator" => Some(Self::Originator),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthScheme {
    Bearer,
    Header(AuthHeader),
    GoogleApplicationDefault,
    AwsSigV4,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedBaseUrl(String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidBaseUrl;

impl fmt::Display for InvalidBaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid provider base URL")
    }
}

impl std::error::Error for InvalidBaseUrl {}

impl ValidatedBaseUrl {
    pub fn parse(raw: &str) -> Result<Self, InvalidBaseUrl> {
        if raw.len() > MAX_AUTH_BASE_URL_BYTES
            || raw.trim() != raw
            || raw.bytes().any(|byte| byte.is_ascii_control() || byte == b' ' || byte == b'\\')
            || raw.contains('?')
            || raw.contains('#')
            || raw.contains('%')
        {
            return Err(InvalidBaseUrl);
        }
        let rest = raw.strip_prefix("https://").ok_or(InvalidBaseUrl)?;
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if authority.is_empty() || authority.contains('@') {
            return Err(InvalidBaseUrl);
        }
        let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
            let close = bracketed.find(']').ok_or(InvalidBaseUrl)?;
            let host = &bracketed[..close];
            let suffix = &bracketed[close + 1..];
            if host.is_empty()
                || !host
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
            {
                return Err(InvalidBaseUrl);
            }
            let port = if suffix.is_empty() {
                None
            } else {
                Some(suffix.strip_prefix(':').ok_or(InvalidBaseUrl)?)
            };
            (host, port)
        } else {
            let mut parts = authority.split(':');
            let host = parts.next().ok_or(InvalidBaseUrl)?;
            let port = parts.next();
            if parts.next().is_some() {
                return Err(InvalidBaseUrl);
            }
            if host.is_empty()
                || host.split('.').any(|label| {
                    label.is_empty()
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                })
            {
                return Err(InvalidBaseUrl);
            }
            (host, port)
        };
        if host.is_empty()
            || port.is_some_and(|value| {
                value.is_empty()
                    || value.parse::<u16>().ok().filter(|port| *port != 0).is_none()
            })
            || path.split('/').any(|segment| segment == "." || segment == "..")
        {
            return Err(InvalidBaseUrl);
        }
        Ok(Self(raw.trim_end_matches('/').to_string()))
    }

    pub(crate) fn saved(address: &str) -> Self {
        Self(address.to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Debug for ValidatedBaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ValidatedBaseUrl").field(&self.0).finish()
    }
}

impl fmt::Display for ValidatedBaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct VertexAuthMaterial {
    pub credentials_path: String,
    pub credentials_source: String,
    pub project: String,
    pub project_source: String,
    pub location: String,
    pub location_source: String,
}

impl fmt::Debug for VertexAuthMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VertexAuthMaterial")
            .field("credentials_path", &"[REDACTED_PATH]")
            .field("credentials_source", &self.credentials_source)
            .field("project", &"[REDACTED]")
            .field("project_source", &self.project_source)
            .field("location", &self.location)
            .field("location_source", &self.location_source)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum BedrockAuthMaterial {
    DefaultChain {
        region: Option<String>,
    },
    Environment {
        access_key_id: SecretString,
        secret_access_key: SecretString,
        session_token: Option<SecretString>,
        region: Option<String>,
    },
    Profile {
        profile: String,
        region: Option<String>,
    },
    WebIdentity {
        token_file: String,
        role_arn: String,
        role_session_name: Option<String>,
        region: Option<String>,
    },
    ContainerRelative {
        uri: String,
        authorization_token: Option<SecretString>,
        authorization_token_file: Option<String>,
        region: Option<String>,
    },
    ContainerFull {
        uri: String,
        authorization_token: Option<SecretString>,
        authorization_token_file: Option<String>,
        region: Option<String>,
    },
}

impl fmt::Debug for BedrockAuthMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DefaultChain { region } => f
                .debug_struct("DefaultChain")
                .field("region", region)
                .finish(),
            Self::Environment {
                access_key_id,
                secret_access_key,
                session_token,
                region,
            } => f
                .debug_struct("Environment")
                .field("access_key_id", access_key_id)
                .field("secret_access_key", secret_access_key)
                .field("session_token", session_token)
                .field("region", region)
                .finish(),
            Self::Profile { profile, region } => f
                .debug_struct("Profile")
                .field("profile", profile)
                .field("region", region)
                .finish(),
            Self::WebIdentity {
                role_session_name,
                region,
                ..
            } => f
                .debug_struct("WebIdentity")
                .field("token_file", &"[REDACTED_PATH]")
                .field("role_arn", &"[REDACTED]")
                .field(
                    "role_session_name",
                    &role_session_name.as_ref().map(|_| "[REDACTED]"),
                )
                .field("region", region)
                .finish(),
            Self::ContainerRelative {
                authorization_token,
                authorization_token_file,
                region,
                ..
            } => f
                .debug_struct("ContainerRelative")
                .field("uri", &"[REDACTED_URI]")
                .field("authorization_token", authorization_token)
                .field(
                    "authorization_token_file",
                    &authorization_token_file.as_ref().map(|_| "[REDACTED_PATH]"),
                )
                .field("region", region)
                .finish(),
            Self::ContainerFull {
                authorization_token,
                authorization_token_file,
                region,
                ..
            } => f
                .debug_struct("ContainerFull")
                .field("uri", &"[REDACTED_URI]")
                .field("authorization_token", authorization_token)
                .field(
                    "authorization_token_file",
                    &authorization_token_file.as_ref().map(|_| "[REDACTED_PATH]"),
                )
                .field("region", region)
                .finish(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AmbientAuthMaterial {
    Vertex(VertexAuthMaterial),
    Bedrock(BedrockAuthMaterial),
}

#[derive(Clone, PartialEq, Eq)]
pub enum AuthSource {
    ProcessEnvironment { names: Vec<String> },
    AuthStore {
        provider_id: String,
        fields: Vec<String>,
    },
    DefaultCredential { name: String },
    Composite(Vec<AuthSource>),
    Named(SecretString),
}

impl AuthSource {
    #[must_use]
    pub fn process_environment<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::ProcessEnvironment {
            names: names.into_iter().map(Into::into).collect(),
        }
    }

    #[must_use]
    pub fn auth_store<I, S>(provider_id: impl Into<String>, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::AuthStore {
            provider_id: provider_id.into(),
            fields: fields.into_iter().map(Into::into).collect(),
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::ProcessEnvironment { names } => names.join("+"),
            Self::AuthStore {
                provider_id,
                fields,
            } if fields.len() == 1 && fields.first().is_some_and(|field| field == "oauth") => {
                format!("stored oauth:{provider_id}")
            }
            Self::AuthStore { fields, .. }
                if fields.len() == 1 && fields.first().is_some_and(|field| field == "key") =>
            {
                "stored credential".into()
            }
            Self::AuthStore { fields, .. } => format!("stored {}", fields.join("+")),
            Self::DefaultCredential { name } => name.clone(),
            Self::Composite(parts) => parts
                .iter()
                .map(Self::label)
                .collect::<Vec<_>>()
                .join("+"),
            Self::Named(name) => name.expose().into(),
        }
    }
}

impl fmt::Debug for AuthSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProcessEnvironment { names } => f
                .debug_struct("ProcessEnvironment")
                .field("names", names)
                .finish(),
            Self::AuthStore {
                provider_id,
                fields,
            } => f
                .debug_struct("AuthStore")
                .field("provider_id", provider_id)
                .field("fields", fields)
                .finish(),
            Self::DefaultCredential { name } => f
                .debug_struct("DefaultCredential")
                .field("name", name)
                .finish(),
            Self::Composite(parts) => f.debug_tuple("Composite").field(parts).finish(),
            Self::Named(_) => f.write_str("Named([REDACTED])"),
        }
    }
}

impl From<String> for AuthSource {
    fn from(value: String) -> Self {
        Self::Named(SecretString::new(value))
    }
}

impl From<&str> for AuthSource {
    fn from(value: &str) -> Self {
        Self::Named(SecretString::new(value))
    }
}

impl fmt::Display for AuthSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(_) => f.write_str("[REDACTED]"),
            _ => f.write_str(&self.label()),
        }
    }
}

impl PartialEq<&str> for AuthSource {
    fn eq(&self, other: &&str) -> bool {
        self.label() == *other
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestAuth {
    pub provider_id: String,
    pub source: AuthSource,
    pub kind: CredentialKind,
    pub scheme: AuthScheme,
    pub secret: Option<SecretString>,
    pub headers: BTreeMap<AuthHeader, SecretString>,
    pub base_url: Option<ValidatedBaseUrl>,
    pub ambient: Option<AmbientAuthMaterial>,
    pub refresh_required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingKind {
    AccountIncluded,
    Metered,
    Unknown,
}

impl BillingKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AccountIncluded => "subscription",
            Self::Metered => "metered",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthPresentation {
    pub credential: &'static str,
    pub billing: BillingKind,
    pub authority: &'static str,
}

impl RequestAuth {
    #[must_use]
    pub fn refused(&self) -> String {
        match &self.source {
            AuthSource::ProcessEnvironment { .. } => format!("{} did not accept the key in {}", self.provider_id, self.source.label()),
            _ => format!("{0} did not accept the sign-in: /login {0}", self.provider_id),
        }
    }

    #[must_use]
    pub fn presentation(&self) -> AuthPresentation {
        let stored_codex = matches!(&self.source,
            AuthSource::AuthStore { provider_id, fields }
                if provider_id == "openai-codex" && fields.len() == 1 && fields[0] == "oauth");
        if self.kind == CredentialKind::OAuth
            && matches!(self.provider_id.as_str(), "openai-codex" | "openai-codex-device")
            && stored_codex && self.scheme == AuthScheme::Bearer
            && self.base_url.as_ref().map(ValidatedBaseUrl::as_str) == Some("https://chatgpt.com/backend-api")
            && self.secret.as_ref().is_some_and(|secret| !secret.is_empty())
            && self.headers.contains_key(&AuthHeader::Authorization)
            && self.headers.get(&AuthHeader::ChatgptAccountId).is_some_and(|id| !id.is_empty())
        {
            return AuthPresentation { credential: "subscription", billing: BillingKind::AccountIncluded,
                authority: "codex-chatgpt-account-route-v1" };
        }
        if self.kind == CredentialKind::ApiKey && self.secret.is_none() {
            return AuthPresentation { credential: "own server", billing: BillingKind::Unknown, authority: "server-without-key" };
        }
        if self.kind == CredentialKind::ApiKey
            || (self.kind == CredentialKind::OAuth && self.provider_id == "openrouter")
        {
            let credential = if matches!(&self.source, AuthSource::ProcessEnvironment { .. }) {
                "environment"
            } else { "api_key" };
            return AuthPresentation { credential, billing: BillingKind::Metered,
                authority: "provider-api-key-route-v1" };
        }
        AuthPresentation {
            credential: if self.kind == CredentialKind::Ambient { "environment" } else { "oauth" },
            billing: BillingKind::Unknown, authority: "billing-not-reported",
        }
    }

    #[must_use]
    pub fn exposed_headers(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.expose()))
    }

    #[must_use]
    pub fn headers_for_redirect_disabled_transport(
        &self,
    ) -> impl Iterator<Item = (&'static str, &str)> {
        self.exposed_headers()
    }
}

#[derive(Clone)]
pub enum Credential {
    ApiKey { key: String },
    OAuth(OAuthCred),
}

impl Credential {
    pub fn kind(&self) -> &'static str {
        match self {
            Credential::ApiKey { .. } => "api_key",
            Credential::OAuth(_) => "oauth",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CredentialInfo {
    pub provider_id: String,
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct AuthResult {
    pub auth: ModelAuth,
    pub source: String,
}

pub struct AuthContext;

impl AuthContext {
    pub fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|s| !s.trim().is_empty())
    }

    pub fn file_exists(&self, path: &str) -> bool {
        let p = if let Some(rest) = path.strip_prefix('~') {
            let home = std::env::var("HOME").unwrap_or_default();
            format!("{home}{rest}")
        } else {
            path.to_string()
        };
        std::path::Path::new(&p).is_file()
    }

    pub fn canonical_file_path(&self, path: &str) -> Option<String> {
        let expanded = if let Some(rest) = path.strip_prefix("~/") {
            std::path::PathBuf::from(std::env::var_os("HOME")?).join(rest)
        } else {
            let path = std::path::PathBuf::from(path);
            path.is_absolute().then_some(path)?
        };
        let canonical = std::fs::canonicalize(expanded).ok()?;
        canonical
            .is_file()
            .then(|| canonical.to_str().map(str::to_string))
            .flatten()
    }
}

pub fn default_provider_auth_context() -> AuthContext {
    AuthContext
}

