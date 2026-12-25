use crate::Error;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthStoreBackend {
    File,
    Keyring,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStoreContext {
    pub version: u32,
    pub backend: AuthStoreBackend,
    pub auth_path: String,
}

pub fn auth_store_context() -> Result<AuthStoreContext, Error> {
    let backend = if crate::keyring_store::selected() {
        AuthStoreBackend::Keyring
    } else {
        AuthStoreBackend::File
    };
    let path = crate::store::auth_path()?;
    let auth_path = path.to_str().ok_or_else(|| Error::Custody("auth store context path must be UTF-8".into()))?.to_owned();
    Ok(AuthStoreContext { version:1, backend, auth_path })
}

