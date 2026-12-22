use crate::error::Error;
use crate::store::{
    delete_provider, list_stored_kinds, load_credential, save_provider, OAuthCred,
    StoredCredential,
};
use crate::types::{Credential, CredentialInfo};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub trait CredentialStore {
    fn read(&self, provider_id: &str) -> Result<Option<Credential>, Error>;
    fn list(&self) -> Result<Vec<CredentialInfo>, Error>;
    fn write_oauth(&self, provider_id: &str, cred: &OAuthCred) -> Result<(), Error>;
    fn delete(&self, provider_id: &str) -> Result<(), Error>;
}

#[derive(Default)]
pub struct InMemoryCredentialStore {
    inner: Mutex<BTreeMap<String, Credential>>,
}

impl InMemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CredentialStore for InMemoryCredentialStore {
    fn read(&self, provider_id: &str) -> Result<Option<Credential>, Error> {
        Ok(self.inner.lock().unwrap().get(provider_id).cloned())
    }

    fn list(&self) -> Result<Vec<CredentialInfo>, Error> {
        Ok(self
            .inner
            .lock()
            .unwrap()
            .iter()
            .map(|(id, c)| CredentialInfo {
                provider_id: id.clone(),
                kind: c.kind().into(),
            })
            .collect())
    }

    fn write_oauth(&self, provider_id: &str, cred: &OAuthCred) -> Result<(), Error> {
        self.inner
            .lock()
            .unwrap()
            .insert(provider_id.to_string(), Credential::OAuth(cred.clone()));
        Ok(())
    }

    fn delete(&self, provider_id: &str) -> Result<(), Error> {
        self.inner.lock().unwrap().remove(provider_id);
        Ok(())
    }
}

pub struct FileCredentialStore;

impl CredentialStore for FileCredentialStore {
    fn read(&self, provider_id: &str) -> Result<Option<Credential>, Error> {
        Ok(match load_credential(provider_id)? {
            Some(StoredCredential::OAuth(credential)) => Some(Credential::OAuth(credential)),
            Some(StoredCredential::ApiKey(Some(key))) => Some(Credential::ApiKey { key }),
            Some(StoredCredential::ApiKey(None)) | None => None,
        })
    }

    fn list(&self) -> Result<Vec<CredentialInfo>, Error> {
        Ok(list_stored_kinds()?
            .into_iter()
            .map(|(provider_id, kind)| CredentialInfo {
                provider_id,
                kind: kind.into(),
            })
            .collect())
    }

    fn write_oauth(&self, provider_id: &str, cred: &OAuthCred) -> Result<(), Error> {
        save_provider(provider_id, cred).map(drop)
    }

    fn delete(&self, provider_id: &str) -> Result<(), Error> {
        delete_provider(provider_id)?;
        Ok(())
    }
}

