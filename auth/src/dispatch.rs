use crate::observation::{observe, AuthObservation};
use crate::resolve::resolve_for_observation_at_root;
use crate::store::{lock_auth_at_root, owner_revision_at_root, owner_revision_with_lock, runtime_root, AuthDirLock};
use crate::{AuthHeader, AuthScheme, AuthSource, CredentialKind, Error, RequestAuth};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthDispatchPolicy {
    #[default]
    CaptureTime,
    SendTime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthDispatchTicket {
    pub schema_version: u32,
    pub observation: AuthObservation,
    pub owner_revision: String,
    pub account_ref: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedRequestAuth {
    pub auth: RequestAuth,
    pub ticket: AuthDispatchTicket,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthDispatchStatus {
    DispatchPrepared,
    DispatchAdmitted,
    OwnerChanged,
    OwnerUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthDispatchReceipt {
    pub schema_version: u32,
    pub policy: AuthDispatchPolicy,
    pub ticket: AuthDispatchTicket,
    pub status: AuthDispatchStatus,
    pub admitted_observation: Option<AuthObservation>,
}

impl AuthDispatchReceipt {
    pub fn ensure_admitted(&self) -> Result<(), Error> {
        match self.status {
            AuthDispatchStatus::DispatchAdmitted => Ok(()),
            AuthDispatchStatus::DispatchPrepared => Err(Error::Custody("auth dispatch is prepared but not admitted".into())),
            AuthDispatchStatus::OwnerChanged => Err(Error::Custody("AuthOwnerChanged: captured request was not dispatch-admitted; resolve the current owner".into())),
            AuthDispatchStatus::OwnerUnavailable => Err(Error::Custody("AuthOwnerUnavailable: dispatch admission failed; no fallback was attempted".into())),
        }
    }
}

pub fn resolve_for_dispatch(provider: &str) -> Result<Option<CapturedRequestAuth>, Error> {
    let root = runtime_root()?;
    let Some(auth) = crate::resolve::resolve_for_dispatch_at_root(provider, &root, true, None)? else { return Ok(None); };
    if auth.scheme == AuthScheme::AwsSigV4 {
        let ticket = ticket(&root, &auth, None)?;
        return Ok(Some(CapturedRequestAuth { auth, ticket }));
    }
    let lock = lock_auth_at_root(&root)?;
    let ticket = ticket(&root, &auth, Some(&lock))?;
    Ok(Some(CapturedRequestAuth { auth, ticket }))
}

pub fn probe_dispatch_ticket(provider: &str) -> Result<Option<AuthDispatchTicket>, Error> {
    if provider == "amazon-bedrock" {
        return Ok(resolve_for_dispatch(provider)?.map(|captured| captured.ticket));
    }
    let root = runtime_root()?;
    let Some(auth) = resolve_for_observation_at_root(provider, &root, false, None)? else { return Ok(None); };
    let captured = ticket(&root, &auth, None)?;
    Ok(Some(captured))
}

pub fn admit_dispatch(captured: &AuthDispatchTicket, policy: AuthDispatchPolicy) -> AuthDispatchReceipt {
    let checked = if policy == AuthDispatchPolicy::CaptureTime {
        Ok(Some(captured.observation.clone()))
    } else {
        current_selection(captured)
    };
    let (status, admitted_observation) = match checked {
        Ok(Some(current)) => (AuthDispatchStatus::DispatchAdmitted, Some(current)),
        Ok(None) => (AuthDispatchStatus::OwnerChanged, None),
        Err(_) => (AuthDispatchStatus::OwnerUnavailable, None),
    };
    AuthDispatchReceipt { schema_version: 1, policy, ticket: captured.clone(), status, admitted_observation }
}

fn current_selection(captured: &AuthDispatchTicket) -> Result<Option<AuthObservation>, Error> {
    if captured.observation.provider_id == "amazon-bedrock" {
        return Ok(resolve_for_dispatch("amazon-bedrock")?.map(|current| current.ticket.observation));
    }
    let root = runtime_root()?;
    let lock = lock_auth_at_root(&root)?;
    let Some(auth) = resolve_for_observation_at_root(&captured.observation.provider_id, &root, false, Some(&lock))?
        else { return Ok(None); };
    let current = ticket(&root, &auth, Some(&lock))?;
    Ok(Some(current.observation))
}

pub(crate) fn same_selection(current: &AuthDispatchTicket, captured: &AuthDispatchTicket) -> bool {
    current.observation.provider_id == captured.observation.provider_id
        && current.observation.owner_scope == captured.observation.owner_scope
        && current.owner_revision == captured.owner_revision
        && current.account_ref == captured.account_ref
}

pub(crate) fn ticket(root: &Path, auth: &RequestAuth, lock: Option<&AuthDirLock>) -> Result<AuthDispatchTicket, Error> {
    let observation = observe(root, auth)?;
    if auth.scheme == AuthScheme::AwsSigV4 {
        let owner_revision = observation.revision.clone();
        return Ok(ticket_from_revision(observation, auth, owner_revision));
    }
    let owner_revision = match &auth.source {
        AuthSource::AuthStore { provider_id, .. } => match lock {
            Some(lock) => owner_revision_with_lock(lock, provider_id)?,
            None => owner_revision_at_root(root, provider_id)?,
        }.ok_or_else(|| Error::Custody("auth selection revision is missing".into()))?,
        AuthSource::ProcessEnvironment { .. } => observation.revision.clone(),
        _ => return Err(Error::Custody("auth owner does not support dispatch tickets".into())),
    };
    Ok(ticket_from_revision(observation, auth, owner_revision))
}

pub(crate) fn ticket_from_revision(observation: AuthObservation, auth: &RequestAuth, owner_revision: String) -> AuthDispatchTicket {
    let account_ref = if auth.kind == CredentialKind::OAuth
        && !auth.headers.contains_key(&AuthHeader::ChatgptAccountId)
        && matches!(auth.source, AuthSource::AuthStore { .. }) {
        let mut hash = Sha256::new();
        hash.update(b"ox-auth-selection-account-v1\0");
        hash.update(observation.owner_scope.as_bytes());
        hash.update(owner_revision.as_bytes());
        format!("{:x}", hash.finalize())
    } else { observation.account_ref.clone() };
    AuthDispatchTicket { schema_version: 1, observation, owner_revision, account_ref }
}

