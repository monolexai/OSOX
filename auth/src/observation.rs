use crate::resolve::resolve_for_observation_at_root;
use crate::store::runtime_root;
use crate::{AmbientAuthMaterial, AuthHeader, AuthScheme, AuthSource, BedrockAuthMaterial, CredentialKind, Error, RequestAuth};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthObservation {
    pub provider_id: String,
    pub owner_scope: String,
    pub account_ref: String,
    pub revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedRequestAuth {
    pub auth: RequestAuth,
    pub observation: AuthObservation,
}

pub fn resolve_observed_for_request(
    provider_id: &str,
) -> Result<Option<ObservedRequestAuth>, Error> {
    let root = runtime_root()?;
    resolve_for_observation_at_root(provider_id, &root, true, None)?
        .map(|auth| {
            let observation = observe(&root, &auth)?;
            Ok(ObservedRequestAuth { auth, observation })
        })
        .transpose()
}

pub fn probe_auth_observation(provider_id: &str) -> Result<Option<AuthObservation>, Error> {
    probe_at_root(provider_id, &runtime_root()?)
}

pub fn request_observation(auth: &RequestAuth) -> Option<AuthObservation> {
    observe(&runtime_root().ok()?, auth).ok()
}

pub fn probe_observed_for_request(provider_id: &str) -> Result<Option<ObservedRequestAuth>, Error> {
    let root = runtime_root()?;
    resolve_for_observation_at_root(provider_id, &root, false, None)?
        .map(|auth| {
            let observation = observe(&root, &auth)?;
            Ok(ObservedRequestAuth { auth, observation })
        })
        .transpose()
}

fn probe_at_root(
    provider_id: &str,
    root: &Path,
) -> Result<Option<AuthObservation>, Error> {
    resolve_for_observation_at_root(provider_id, root, false, None)?
        .as_ref()
        .map(|auth| observe(root, auth))
        .transpose()
}

pub(crate) fn observe(root: &Path, auth: &RequestAuth) -> Result<AuthObservation, Error> {
    if auth.scheme == AuthScheme::AwsSigV4 {
        return observe_bedrock(root, auth);
    }
    let secret = auth.secret.as_ref().map(|secret| secret.expose())
        .or_else(|| auth.base_url.as_ref().map(|address| address.as_str()))
        .ok_or_else(|| Error::Custody("auth observation requires auth-owned request material".into()))?;
    if auth.ambient.is_some() || auth.kind == CredentialKind::Ambient {
        return Err(Error::Custody(
            "auth observation does not cover ambient credential owners".into(),
        ));
    }

    let owner_scope = owner_scope(root, auth);

    let mut account = Hasher::new("ox-auth-account-v1");
    account.field("owner", owner_scope.as_bytes());
    match auth.headers.get(&AuthHeader::ChatgptAccountId) {
        Some(id)
            if auth.kind == CredentialKind::OAuth
                && matches!(
                    auth.provider_id.as_str(),
                    "openai-codex" | "openai-codex-device"
                ) =>
        {
            account.field("codex-account", id.expose().as_bytes());
        }
        _ => account.field("credential", secret.as_bytes()),
    }
    let account_ref = account.finish();

    let mut revision = Hasher::new("ox-auth-request-v1");
    revision.field("owner", owner_scope.as_bytes());
    revision.field("account", account_ref.as_bytes());
    match auth.scheme {
        AuthScheme::Bearer => revision.field("scheme", b"bearer"),
        AuthScheme::Header(header) => {
            revision.field("scheme", b"header");
            revision.field("header", header.as_str().as_bytes());
        }
        AuthScheme::GoogleApplicationDefault | AuthScheme::AwsSigV4 => {
            return Err(Error::Custody(
                "auth observation does not cover ambient credential owners".into(),
            ));
        }
    }
    revision.field("secret", secret.as_bytes());
    for (name, value) in &auth.headers {
        revision.field("header-name", name.as_str().as_bytes());
        revision.field("header-value", value.expose().as_bytes());
    }
    if let Some(base_url) = &auth.base_url {
        revision.field("base-url", base_url.as_str().as_bytes());
    }
    Ok(AuthObservation {
        provider_id: auth.provider_id.clone(),
        owner_scope,
        account_ref,
        revision: revision.finish(),
    })
}

fn observe_bedrock(root: &Path, auth: &RequestAuth) -> Result<AuthObservation, Error> {
    let Some(AmbientAuthMaterial::Bedrock(BedrockAuthMaterial::Environment {
        access_key_id, secret_access_key, session_token, region,
    })) = &auth.ambient else {
        return Err(Error::Custody("AWS credentials have not been resolved for signing".into()));
    };
    let owner_scope = owner_scope(root, auth);
    let mut account = Hasher::new("ox-auth-aws-signing-key-v1");
    account.field("owner", owner_scope.as_bytes());
    account.field("access-key-id", access_key_id.expose().as_bytes());
    let account_ref = account.finish();

    let mut revision = Hasher::new("ox-auth-aws-request-v1");
    revision.field("account", account_ref.as_bytes());
    revision.field("secret-access-key", secret_access_key.expose().as_bytes());
    if let Some(token) = session_token {
        revision.field("session-token", token.expose().as_bytes());
    }
    if let Some(region) = region {
        revision.field("region", region.as_bytes());
    }
    Ok(AuthObservation {
        provider_id: auth.provider_id.clone(),
        owner_scope,
        account_ref,
        revision: revision.finish(),
    })
}

fn owner_scope(root: &Path, auth: &RequestAuth) -> String {
    let mut owner = Hasher::new("ox-auth-owner-v1");
    owner.field("root", root.as_os_str().as_encoded_bytes());
    owner.field("provider", auth.provider_id.as_bytes());
    owner.field("kind", auth.kind.as_str().as_bytes());
    if crate::keyring_store::selected() { owner.field("backend", b"keyring-v1"); }
    hash_source(&mut owner, &auth.source);
    owner.finish()
}

fn hash_source(hash: &mut Hasher, source: &AuthSource) {
    match source {
        AuthSource::ProcessEnvironment { names } => {
            hash.field("source", b"process-environment");
            for name in names {
                hash.field("name", name.as_bytes());
            }
        }
        AuthSource::AuthStore {
            provider_id,
            fields,
        } => {
            hash.field("source", b"auth-store");
            hash.field("store-id", provider_id.as_bytes());
            for field in fields {
                hash.field("field", field.as_bytes());
            }
        }
        AuthSource::DefaultCredential { name } => {
            hash.field("source", b"default-credential");
            hash.field("name", name.as_bytes());
        }
        AuthSource::Composite(sources) => {
            hash.field("source", b"composite");
            for source in sources {
                hash_source(hash, source);
            }
        }
        AuthSource::Named(name) => {
            hash.field("source", b"named");
            hash.field("name", name.expose().as_bytes());
        }
    }
    hash.field("source-end", b"");
}

struct Hasher(Sha256);

impl Hasher {
    fn new(domain: &str) -> Self {
        let mut hash = Self(Sha256::new());
        hash.field("domain", domain.as_bytes());
        hash
    }

    fn field(&mut self, name: &str, value: &[u8]) {
        self.0.update((name.len() as u64).to_be_bytes());
        self.0.update(name.as_bytes());
        self.0.update((value.len() as u64).to_be_bytes());
        self.0.update(value);
    }

    fn finish(self) -> String {
        format!("{:x}", self.0.finalize())
    }
}

