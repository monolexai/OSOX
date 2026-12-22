use crate::Error;
use sha2::{Digest, Sha256};
use std::path::Path;

const SERVICE: &str = "org.monolex.ox.auth.v1";

#[cfg(windows)]
mod windows;

pub(crate) fn selected() -> bool {
    match std::env::var("OX_AUTH_BACKEND") {
        Ok(value) if value == "keyring" => true,
        _ => false,
    }
}

fn account(root: &Path) -> String {
    let mut hash = Sha256::new();
    hash.update(b"ox-auth-keyring-owner-v1\0");
    hash.update(root.as_os_str().as_encoded_bytes());
    format!("{:x}", hash.finalize())
}

trait SecretStore {
    fn read(&self) -> Result<Option<Vec<u8>>, Error>;
    fn write(&self, bytes: &[u8]) -> Result<(), Error>;
    fn delete(&self) -> Result<(), Error>;
}

struct Native(keyring::Entry);

impl SecretStore for Native {
    fn read(&self) -> Result<Option<Vec<u8>>, Error> {
        match self.0.get_secret() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(Error::Custody("keyring auth read failed; no fallback was attempted".into())),
        }
    }

    fn write(&self, bytes: &[u8]) -> Result<(), Error> {
        self.0.set_secret(bytes).map_err(|_| Error::Custody(
            "keyring auth update failed; publication is uncertain; re-resolve before retry".into(),
        ))
    }

    fn delete(&self) -> Result<(), Error> {
        match self.0.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(Error::Custody("keyring auth delete failed; publication is uncertain; re-resolve before retry".into())),
        }
    }
}

fn entry(account_id: &str) -> Result<Native, Error> {
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    return Err(Error::Custody("native keyring auth is unavailable on this platform".into()));
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    keyring::Entry::new(SERVICE, account_id).map(Native)
        .map_err(|_| Error::Custody("keyring auth entry could not be opened".into()))
}

#[cfg(windows)]
pub(crate) use windows::{read, replace};

#[cfg(not(windows))]
pub(crate) fn read(root: &Path) -> Result<Option<Vec<u8>>, Error> {
    entry(&account(root))?.read()
}

#[cfg(not(windows))]
pub(crate) fn replace(root: &Path, updated: Option<&[u8]>) -> Result<(), Error> {
    replace_in(&entry(&account(root))?, updated)
}

#[cfg(not(windows))]
fn replace_in(store: &dyn SecretStore, updated: Option<&[u8]>) -> Result<(), Error> {
    match updated {
        Some(bytes) => store.write(bytes)?,
        None => store.delete()?,
    }
    Ok(())
}

