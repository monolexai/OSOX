use crate::dispatch::{same_selection, ticket};
use crate::resolve::{resolve_for_observation_at_root, stored_api_key_request};
use crate::store::{
    delete_provider_with_lock, load_credential_at_root, load_credential_with_lock,
    lock_auth_at_root, runtime_root, save_api_key_with_lock, AuthDirLock, StoredCredential,
};
use crate::{
    AuthDispatchPolicy, AuthDispatchReceipt, AuthDispatchStatus, AuthDispatchTicket, AuthSource,
    CredentialKind, Error, RequestAuth, SecretString,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandbyDispatchTicket {
    pub schema_version: u32,
    pub primary: AuthDispatchTicket,
    pub organization_ref: Option<String>,
    pub selected: AuthDispatchTicket,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedStandbyAuth {
    pub auth: RequestAuth,
    pub ticket: StandbyDispatchTicket,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandbyDispatchReceipt {
    pub schema_version: u32,
    pub primary: AuthDispatchTicket,
    pub organization_ref: Option<String>,
    pub dispatch: AuthDispatchReceipt,
}

impl StandbyDispatchReceipt {
    pub fn ensure_admitted(&self) -> Result<(), Error> {
        self.dispatch.ensure_admitted()
    }
}

pub fn save_standby_api_key(
    primary: &AuthDispatchTicket,
    organization_ref: Option<&str>,
    key: &SecretString,
) -> Result<StandbyDispatchTicket, Error> {
    let root = runtime_root()?;
    let primary_lock = lock_auth_at_root(&root)?;
    check_primary(&root, primary, Some(&primary_lock))?;
    let provider = &primary.observation.provider_id;
    let auth = stored_api_key_request(provider, key.expose().into())?;
    let record_root = companion_root(&root, provider, organization_ref)?;
    let record_lock = lock_companion_for_write(&record_root)?;
    save_api_key_with_lock(&record_lock, provider, Some(key.expose()), BTreeMap::new())?;
    let written = ticket(&record_root, &auth, Some(&record_lock))?;
    Ok(make_ticket(primary, organization_ref, written))
}

pub fn probe_standby_api_key(
    primary: &AuthDispatchTicket,
    organization_ref: Option<&str>,
) -> Result<Option<StandbyDispatchTicket>, Error> {
    let root = runtime_root()?;
    check_primary(&root, primary, None)?;
    probe_record(&root, primary, organization_ref)
}

pub fn default_standby_api_key_available(primary: &AuthDispatchTicket) -> Result<bool, Error> {
    let root = runtime_root()?;
    check_primary(&root, primary, None)?;
    Ok(matches!(probe_record(&root, primary, None), Ok(Some(_))))
}

fn probe_record(
    root: &Path,
    primary: &AuthDispatchTicket,
    organization_ref: Option<&str>,
) -> Result<Option<StandbyDispatchTicket>, Error> {
    crate::resolve::secret_scheme(&primary.observation.provider_id, CredentialKind::ApiKey)?;
    let record_root = record_root(root, primary, organization_ref)?;
    let selected = read_record(&record_root, &primary.observation.provider_id, None)?;
    let Some(selected) = selected else {
        return Ok(None);
    };
    Ok(Some(make_ticket(
        primary,
        organization_ref,
        selected.ticket,
    )))
}

pub fn capture_standby_api_key(
    expected: &StandbyDispatchTicket,
) -> Result<CapturedStandbyAuth, Error> {
    let root = runtime_root()?;
    let primary_lock = lock_auth_at_root(&root)?;
    check_primary(&root, &expected.primary, Some(&primary_lock))?;
    let record_root = record_root(
        &root,
        &expected.primary,
        expected.organization_ref.as_deref(),
    )?;
    let record_lock = lock_auth_at_root(&record_root)?;
    let selected = read_record(
        &record_root,
        &expected.primary.observation.provider_id,
        Some(&record_lock),
    )?
    .ok_or_else(|| Error::Custody("standby record is unavailable".into()))?;
    Ok(CapturedStandbyAuth {
        auth: selected.auth,
        ticket: expected.clone(),
    })
}

pub fn admit_standby_dispatch(captured: &StandbyDispatchTicket) -> StandbyDispatchReceipt {
    let checked = capture_standby_api_key(captured);
    let (status, admitted_observation) = match checked {
        Ok(current) => (
            AuthDispatchStatus::DispatchAdmitted,
            Some(current.ticket.selected.observation),
        ),
        Err(_) => (AuthDispatchStatus::OwnerUnavailable, None),
    };
    StandbyDispatchReceipt {
        schema_version: 1,
        primary: captured.primary.clone(),
        organization_ref: captured.organization_ref.clone(),
        dispatch: AuthDispatchReceipt {
            schema_version: 1,
            policy: AuthDispatchPolicy::SendTime,
            ticket: captured.selected.clone(),
            status,
            admitted_observation,
        },
    }
}

pub fn delete_standby_api_key(
    primary: &AuthDispatchTicket,
    organization_ref: Option<&str>,
) -> Result<bool, Error> {
    let root = runtime_root()?;
    let primary_lock = lock_auth_at_root(&root)?;
    check_primary(&root, primary, Some(&primary_lock))?;
    let provider = &primary.observation.provider_id;
    let current = companion_root(&root, provider, organization_ref)?;
    let legacy = legacy_record_root(&root, primary, organization_ref);
    let mut removed = false;
    for record_root in [current, legacy] {
        if load_credential_at_root(&record_root, provider)?.is_some() {
            let record_lock = lock_auth_at_root(&record_root)?;
            removed |= delete_provider_with_lock(&record_lock, provider)?;
        }
    }
    Ok(removed)
}

fn check_primary(
    root: &Path,
    expected: &AuthDispatchTicket,
    lock: Option<&AuthDirLock>,
) -> Result<(), Error> {
    let current =
        resolve_for_observation_at_root(&expected.observation.provider_id, root, false, lock)?
            .ok_or_else(|| Error::Custody("primary OAuth selection is unavailable".into()))?;
    if current.kind != CredentialKind::OAuth
        || !matches!(current.source, AuthSource::AuthStore { .. })
        || !same_selection(&ticket(root, &current, lock)?, expected)
    {
        return Err(Error::Custody(
            "AccountMismatch: primary OAuth selection changed; no fallback attempted".into(),
        ));
    }
    Ok(())
}

pub(crate) fn record_root(
    root: &Path,
    primary: &AuthDispatchTicket,
    organization: Option<&str>,
) -> Result<PathBuf, Error> {
    locate_companion(root, &primary.observation.provider_id, organization, || {
        Ok(legacy_record_root(root, primary, organization))
    }).map(|(path, _)| path)
}

pub(crate) fn locate_companion(
    root: &Path,
    provider: &str,
    organization: Option<&str>,
    legacy_path: impl FnOnce() -> Result<PathBuf, Error>,
) -> Result<(PathBuf, Option<StoredCredential>), Error> {
    let current = companion_root(root, provider, organization)?;
    if let Some(credential) = load_credential_at_root(&current, provider)? {
        return Ok((current, Some(credential)));
    }
    let legacy = legacy_path()?;
    match load_credential_at_root(&legacy, provider)? {
        Some(credential) => Ok((legacy, Some(credential))),
        None => Ok((current, None)),
    }
}

pub(crate) fn legacy_record_root(root: &Path, primary: &AuthDispatchTicket, organization: Option<&str>) -> PathBuf {
    let mut hash = Sha256::new();
    hash.update(b"ox-auth-standby-api-key-v1\0");
    for value in [primary.observation.provider_id.as_bytes(), primary.observation.owner_scope.as_bytes(),
        primary.owner_revision.as_bytes(), primary.account_ref.as_bytes(), organization.unwrap_or("").as_bytes()] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value);
    }
    root.join("records.v1").join(format!("{:x}", hash.finalize()))
}

pub(crate) fn companion_root(
    root: &Path,
    provider: &str,
    organization: Option<&str>,
) -> Result<PathBuf, Error> {
    if organization.is_some_and(|value| {
        value.is_empty() || value.len() > 128 || value.chars().any(char::is_control)
    }) {
        return Err(Error::Usage(
            "organization reference must contain 1 to 128 bytes without controls".into(),
        ));
    }
    let mut hash = Sha256::new();
    hash.update(b"ox-auth-api-key-organization-v2\0");
    for value in [organization.unwrap_or("").as_bytes()] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value);
    }
    Ok(companion_provider_root(root, provider).join(format!("{:x}", hash.finalize())))
}

fn companion_provider_root(root: &Path, provider: &str) -> PathBuf {
    let provider = Sha256::digest(provider.as_bytes());
    root.join("records.v2").join(format!("{provider:x}")).join("api_key")
}

pub(crate) fn lock_companion_for_write(root: &Path) -> Result<AuthDirLock, Error> {
    match std::fs::symlink_metadata(root) {
        Ok(_) => return lock_auth_at_root(root),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(error.into()),
    }
    lock_auth_at_root(root)
}

pub(crate) fn delete_companions(root: &Path, provider: &str) -> Result<(), Error> {
    let directory = companion_provider_root(root, provider);
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let lock = lock_auth_at_root(&directory.join(name))?;
        delete_provider_with_lock(&lock, provider)?;
    }
    Ok(())
}

fn read_record(
    root: &Path,
    provider: &str,
    lock: Option<&AuthDirLock>,
) -> Result<Option<crate::CapturedRequestAuth>, Error> {
    let credential = match lock {
        Some(lock) => load_credential_with_lock(lock, provider)?,
        None => load_credential_at_root(root, provider)?,
    };
    let Some(StoredCredential::ApiKey(Some(key))) = credential else {
        return Ok(None);
    };
    let auth = stored_api_key_request(provider, key)?;
    let ticket = ticket(root, &auth, lock)?;
    Ok(Some(crate::CapturedRequestAuth { auth, ticket }))
}

fn make_ticket(
    primary: &AuthDispatchTicket,
    organization: Option<&str>,
    selected: AuthDispatchTicket,
) -> StandbyDispatchTicket {
    StandbyDispatchTicket {
        schema_version: 1,
        primary: primary.clone(),
        organization_ref: organization.map(str::to_owned),
        selected,
    }
}

