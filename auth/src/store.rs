use crate::error::Error;
use base64::Engine as _;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
#[cfg(unix)]
use std::ffi::{CStr, CString};
use std::fs;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;

const RECOVERY_ROW: &str = "ox-auth-recovery";

fn configured_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
}

pub(crate) fn runtime_root() -> Result<PathBuf, Error> {
    if let Some(root) = configured_path("OX_AUTH_DIR") {
        return Ok(root);
    }
    if let Some(root) = configured_path("OX_HOME") {
        return Ok(root.join("auth"));
    }
    let home = std::env::var_os("HOME").filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .ok_or_else(|| Error::Custody("HOME or USERPROFILE required".into()))?;
    Ok(PathBuf::from(home)
    .join(".ox")
    .join("auth"))
}

pub fn auth_path() -> Result<PathBuf, Error> {
    Ok(runtime_root()?.join("auth.json"))
}

pub fn storage_description() -> Result<String, Error> {
    if crate::keyring_store::selected() { Ok("native keyring (scoped to the selected auth owner)".into()) }
    else { Ok(auth_path()?.display().to_string()) }
}

pub(crate) struct AuthDirLock {
    _file: fs::File,
    root: PathBuf,
    #[cfg(unix)]
    directory: fs::File,
    #[cfg(windows)]
    directory: windows::SecureAuthDir,
}

impl AuthDirLock {
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
}

pub(crate) fn lock_auth() -> Result<AuthDirLock, Error> {
    lock_file_at_root(runtime_root()?, "auth.store.lock")
}

pub(crate) fn lock_refresh() -> Result<AuthDirLock, Error> {
    lock_file_at_root(runtime_root()?, "auth.refresh.lock")
}

pub(crate) fn lock_refresh_at_root(
    root: &Path,
    provider_id: &str,
) -> Result<AuthDirLock, Error> {
    let digest = Sha256::digest(provider_id.as_bytes());
    let mut suffix = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut suffix, "{byte:02x}")
            .map_err(|_| Error::Custody("could not name provider refresh lock".into()))?;
    }
    lock_file_at_root(
        root.to_path_buf(),
        &format!("auth.refresh.{suffix}.lock"),
    )
}

pub(crate) fn lock_auth_at_root(root: &Path) -> Result<AuthDirLock, Error> {
    lock_file_at_root(root.to_path_buf(), "auth.store.lock")
}

fn lock_file_at_root(root: PathBuf, name: &str) -> Result<AuthDirLock, Error> {
    #[cfg(unix)]
    {
        let directory = open_secure_directory(&root, true)?.ok_or_else(|| {
            Error::Custody("auth directory could not be created securely".into())
        })?;
        return lock_file_in_open_directory(root, directory, name);
    }
    #[cfg(windows)]
    {
        let directory = windows::SecureAuthDir::open(&root, true)?.ok_or_else(|| {
            Error::Custody("auth directory could not be created securely".into())
        })?;
        return lock_file_in_windows_directory(root, directory, name);
    }
    #[cfg(not(any(unix, windows)))]
    {
        ensure_private_dir(&root)?;
        let file = open_private_lock_file(&root.join(name))?;
        return wait_for_lock(file, root);
    }
}

#[cfg(windows)]
fn lock_file_in_windows_directory(
    root: PathBuf,
    directory: windows::SecureAuthDir,
    name: &str,
) -> Result<AuthDirLock, Error> {
    let file = directory.open_lock(name)?;
    file.lock()?;
    Ok(AuthDirLock {
        _file: file,
        root,
        directory,
    })
}

#[cfg(unix)]
fn lock_file_in_open_directory(
    root: PathBuf,
    directory: fs::File,
    name: &str,
) -> Result<AuthDirLock, Error> {
    let lock_name = relative_name(name)?;
    let file = open_private_lock_at(&directory, &lock_name)?;
    file.lock()?;
    Ok(AuthDirLock {
        _file: file,
        root,
        directory,
    })
}

#[cfg(unix)]
fn lock_auth_in_directory(owner: &AuthDirLock) -> Result<AuthDirLock, Error> {
    lock_file_in_open_directory(
        owner.root.clone(),
        owner.directory.try_clone()?,
        "auth.store.lock",
    )
}

#[cfg(windows)]
fn lock_auth_in_directory(owner: &AuthDirLock) -> Result<AuthDirLock, Error> {
    lock_file_in_windows_directory(
        owner.root.clone(),
        owner.directory.try_clone()?,
        "auth.store.lock",
    )
}

#[cfg(not(any(unix, windows)))]
fn lock_auth_in_directory(owner: &AuthDirLock) -> Result<AuthDirLock, Error> {
    lock_auth_at_root(owner.root())
}

#[cfg(not(any(unix, windows)))]
fn wait_for_lock(file: fs::File, root: PathBuf) -> Result<AuthDirLock, Error> {
    file.lock()?;
    Ok(AuthDirLock { _file: file, root })
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct OAuthCred {
    #[serde(rename = "type")]
    pub kind: String,
    pub access: String,
    #[serde(default)]
    pub refresh: String,
    pub expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "accountId")]
    pub account_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "enterpriseUrl"
    )]
    pub enterprise_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "baseUrl")]
    pub base_url: Option<String>,
}

impl OAuthCred {
    pub fn oauth(access: String, refresh: String, expires: u64) -> Self {
        Self {
            kind: "oauth".into(),
            access,
            refresh,
            expires,
            account_id: None,
            enterprise_url: None,
            base_url: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(tag = "type")]
enum StoredRow {
    #[serde(rename = "oauth")]
    OAuth {
        access: String,
        #[serde(default)]
        refresh: String,
        expires: u64,
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "accountId")]
        account_id: Option<String>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            rename = "enterpriseUrl"
        )]
        enterprise_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "baseUrl")]
        base_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "ownerRevision")]
        owner_revision: Option<String>,
    },
    #[serde(rename = "api_key")]
    ApiKey {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "UniqueEnvMap::is_empty")]
        env: UniqueEnvMap,
        #[serde(default, skip_serializing_if = "Option::is_none", rename = "ownerRevision")]
        owner_revision: Option<String>,
    },
}

#[derive(Clone, Default, Serialize)]
#[serde(transparent)]
struct UniqueEnvMap(BTreeMap<String, String>);

impl UniqueEnvMap {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'de> Deserialize<'de> for UniqueEnvMap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct UniqueEnvVisitor;

        impl<'de> Visitor<'de> for UniqueEnvVisitor {
            type Value = UniqueEnvMap;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object containing uniquely named environment values")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut values = BTreeMap::new();
                while let Some(name) = map.next_key::<String>()? {
                    values.insert(name, map.next_value::<String>()?);
                }
                Ok(UniqueEnvMap(values))
            }
        }

        deserializer.deserialize_map(UniqueEnvVisitor)
    }
}

impl StoredRow {
    fn from_oauth(cred: &OAuthCred) -> Self {
        Self::OAuth {
            access: cred.access.clone(),
            refresh: cred.refresh.clone(),
            expires: cred.expires,
            account_id: cred.account_id.clone(),
            enterprise_url: cred.enterprise_url.clone(),
            base_url: cred.base_url.clone(),
            owner_revision: None,
        }
    }

    fn oauth(&self) -> Option<OAuthCred> {
        match self {
            StoredRow::OAuth {
                access,
                refresh,
                expires,
                account_id,
                enterprise_url,
                base_url,
                ..
            } => Some(OAuthCred {
                kind: "oauth".into(),
                access: access.clone(),
                refresh: refresh.clone(),
                expires: *expires,
                account_id: account_id.clone(),
                enterprise_url: enterprise_url.clone(),
                base_url: base_url.clone(),
            }),
            StoredRow::ApiKey { .. } => None,
        }
    }

    fn api_key(&self) -> Option<Option<String>> {
        match self {
            StoredRow::ApiKey { key, .. } => Some(
                key.as_ref()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
            ),
            StoredRow::OAuth { .. } => None,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            StoredRow::OAuth { .. } => "oauth",
            StoredRow::ApiKey { .. } => "api_key",
        }
    }

    fn owner_revision(&self) -> Result<String, Error> {
        let revision = match self {
            Self::OAuth { owner_revision, .. } | Self::ApiKey { owner_revision, .. } => owner_revision,
        };
        if let Some(revision) = revision { return Ok(revision.clone()); }
        let mut hash = Sha256::new();
        hash.update(b"ox-auth-legacy-selection-v1\0");
        hash.update(serde_json::to_vec(self)?);
        Ok(format!("{:x}", hash.finalize()))
    }

    fn set_owner_revision(&mut self, revision: String) {
        match self {
            Self::OAuth { owner_revision, .. } | Self::ApiKey { owner_revision, .. } => *owner_revision = Some(revision),
        }
    }
}

#[derive(Default)]
struct AuthFile {
    providers: BTreeMap<String, StoredRow>,
    other: BTreeMap<String, serde_json::Value>,
    damaged: Option<String>,
}

impl AuthFile {
    fn is_empty(&self) -> bool {
        self.providers.is_empty() && self.other.is_empty()
    }
}

impl<'de> Deserialize<'de> for AuthFile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AuthFileVisitor;

        impl<'de> Visitor<'de> for AuthFileVisitor {
            type Value = AuthFile;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object containing uniquely named credential providers")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut file = AuthFile::default();
                while let Some(provider_id) = map.next_key::<String>()? {
                    let value = map.next_value::<serde_json::Value>()?;
                    match StoredRow::deserialize(&value) {
                        Ok(row) => {
                            file.providers.insert(provider_id, row);
                        }
                        Err(_) => {
                            file.other.insert(provider_id, value);
                        }
                    }
                }
                Ok(file)
            }
        }

        deserializer.deserialize_map(AuthFileVisitor)
    }
}

fn decode_auth_file(raw: &[u8]) -> AuthFile {
    serde_json::from_slice(raw).unwrap_or_else(|error| AuthFile {
        providers: BTreeMap::new(),
        other: BTreeMap::from([(
            RECOVERY_ROW.into(),
            serde_json::json!({"base64": base64::engine::general_purpose::STANDARD.encode(raw)}),
        )]),
        damaged: Some(error.to_string()),
    })
}

#[cfg(unix)]
fn load_file_in_directory(directory: &fs::File) -> Result<AuthFile, Error> {
    load_file_in_directory_using(directory, decode_opened_auth_file)
}

#[cfg(unix)]
fn load_file_in_directory_using(
    directory: &fs::File,
    mut decode: impl FnMut(&fs::File) -> Result<AuthFile, Error>,
) -> Result<AuthFile, Error> {
    let name = relative_name("auth.json")?;
    let Some(file) = open_existing_file_at(directory, &name)? else {
        return Ok(AuthFile::default());
    };
    decode(&file)
}

#[cfg(windows)]
fn load_file_in_windows_directory(
    directory: &windows::SecureAuthDir,
) -> Result<AuthFile, Error> {
    let Some(file) = directory.open_existing(
        "auth.json",
        windows::EntryAccess::Read,
    )? else {
        return Ok(AuthFile::default());
    };
    decode_opened_auth_file(&file)
}

fn load_file_at(path: &Path) -> Result<AuthFile, Error> {
    #[cfg(unix)]
    {
        let parent = path.parent().ok_or_else(|| {
            Error::Custody("auth store path has no absolute parent directory".into())
        })?;
        let Some(directory) = open_secure_directory(parent, false)? else {
            return Ok(AuthFile::default());
        };
        return load_file_in_directory(&directory);
    }

    #[cfg(windows)]
    {
        let parent = path.parent().ok_or_else(|| {
            Error::Custody("auth store path has no absolute parent directory".into())
        })?;
        let Some(directory) = windows::SecureAuthDir::open(parent, false)? else {
            return Ok(AuthFile::default());
        };
        return load_file_in_windows_directory(&directory);
    }

    #[cfg(not(any(unix, windows)))]
    {
    let parent = path.parent().ok_or_else(|| {
        Error::Custody("auth store path has no absolute parent directory".into())
    })?;
    match fs::metadata(parent) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AuthFile::default());
        }
        Err(error) => return Err(error.into()),
    }
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AuthFile::default());
        }
        Err(error) => return Err(error.into()),
    }
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AuthFile::default());
        }
        Err(error) => return Err(error.into()),
    };
    decode_opened_auth_file(&file)
    }
}

fn decode_opened_auth_file(file: &fs::File) -> Result<AuthFile, Error> {
    let mut raw = Vec::new();
    let mut reader = file;
    reader.read_to_end(&mut raw)?;
    Ok(decode_auth_file(&raw))
}

fn load_file() -> Result<AuthFile, Error> {
    load_file_from_root(&runtime_root()?)
}

fn load_file_from_root(root: &Path) -> Result<AuthFile, Error> {
    if crate::keyring_store::selected() { return load_keyring(root); }
    load_file_at(&root.join("auth.json"))
}

fn load_file_with_lock(lock: &AuthDirLock) -> Result<AuthFile, Error> {
    if crate::keyring_store::selected() {
        return load_keyring(lock.root());
    }
    #[cfg(unix)]
    {
        return load_file_in_directory(&lock.directory);
    }
    #[cfg(windows)]
    {
        return load_file_in_windows_directory(&lock.directory);
    }
    #[cfg(not(any(unix, windows)))]
    {
        load_file_from_root(lock.root())
    }
}

#[cfg(not(any(unix, windows)))]
fn store_file_exists_at_root(root: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(root.join("auth.json")) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn store_file_exists_with_lock(lock: &AuthDirLock) -> Result<bool, Error> {
    if crate::keyring_store::selected() { return Ok(crate::keyring_store::read(lock.root())?.is_some()); }
    #[cfg(unix)]
    {
        return Ok(
            open_existing_file_at(&lock.directory, &relative_name("auth.json")?)?.is_some(),
        );
    }
    #[cfg(windows)]
    {
        return Ok(lock
            .directory
            .open_existing(
                "auth.json",
                windows::EntryAccess::Read,
            )?
            .is_some());
    }
    #[cfg(not(any(unix, windows)))]
    {
        store_file_exists_at_root(lock.root())
    }
}

fn encode_auth_file(file: &AuthFile) -> Result<Vec<u8>, Error> {
    let mut rows = file.other.clone().into_iter().collect::<serde_json::Map<String, serde_json::Value>>();
    for (provider_id, row) in &file.providers {
        rows.insert(provider_id.clone(), serde_json::to_value(row)?);
    }
    let mut raw = serde_json::to_vec_pretty(&rows)?;
    raw.push(b'\n');
    Ok(raw)
}

#[cfg(not(any(unix, windows)))]
fn write_file_at_root(root: &Path, file: &AuthFile) -> Result<(), Error> {
    let raw = encode_auth_file(file)?;
    ensure_private_dir(&root)?;
    let p = root.join("auth.json");
    if file.is_empty() {
        match fs::symlink_metadata(&p) {
            Ok(_) => {
                fs::remove_file(&p)?;
                sync_directory(&root)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        return Ok(());
    }
    let tmp = root.join(format!("auth-{}.tmp", crate::pkce::random_hex(16)?));
    let _cleanup = Temporary(tmp.clone());
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)] options.mode(0o600);
        let mut f = options.open(&tmp)?;
        set_created_mode(&tmp, 0o600)?;
        f.write_all(&raw)?;
        f.sync_all()?;
    }
    replace_auth_file(&tmp, &p)?;
    sync_directory(&root)?;
    Ok(())
}

#[cfg(windows)]
fn write_file_in_windows_directory(
    directory: &windows::SecureAuthDir,
    file: &AuthFile,
    raw: &[u8],
) -> Result<(), Error> {
    let existing = directory.open_existing(
        "auth.json",
        windows::EntryAccess::ReadDelete,
    )?;
    if file.is_empty() {
        if let Some(existing) = existing {
            directory.remove_file(&existing)?;
        }
        return Ok(());
    }
    drop(existing);

    let temp_name = format!("auth-{}.tmp", crate::pkce::random_hex(16)?);
    let mut temporary = directory.create_temp(&temp_name)?;
    temporary.write_all(raw)?;
    temporary.sync_all()?;
    directory.atomic_install(&mut temporary, "auth.json")
}

#[cfg(unix)]
fn write_file_in_directory(
    directory: &fs::File,
    file: &AuthFile,
    raw: &[u8],
) -> Result<(), Error> {
    let auth_name = relative_name("auth.json")?;
    let existing = open_existing_file_at(directory, &auth_name)?;
    if file.is_empty() {
        if existing.is_some() {
            unlink_file_at(directory, &auth_name)?;
            directory.sync_all()?;
        }
        return Ok(());
    }

    let temp_name = relative_name(&format!(
        "auth-{}.tmp",
        crate::pkce::random_hex(16)?
    ))?;
    let mut temporary = create_private_file_at(directory, &temp_name)?;
    let mut cleanup = TemporaryAt::new(directory, temp_name.clone());
    temporary.write_all(raw)?;
    temporary.sync_all()?;
    rename_file_at(directory, &temp_name, &auth_name)?;
    cleanup.disarm();
    directory.sync_all()?;
    Ok(())
}

fn write_file_with_lock(lock: &AuthDirLock, file: &AuthFile) -> Result<(), Error> {
    if crate::keyring_store::selected() {
        let raw = if file.is_empty() { None } else { Some(encode_auth_file(file)?) };
        return crate::keyring_store::replace(lock.root(), raw.as_deref());
    }
    #[cfg(unix)]
    {
        let raw = encode_auth_file(file)?;
        return write_file_in_directory(&lock.directory, file, &raw);
    }
    #[cfg(windows)]
    {
        let raw = encode_auth_file(file)?;
        return write_file_in_windows_directory(&lock.directory, file, &raw);
    }
    #[cfg(not(any(unix, windows)))]
    {
        write_file_at_root(lock.root(), file)
    }
}

fn load_keyring(root: &Path) -> Result<AuthFile, Error> {
    let Some(raw) = crate::keyring_store::read(root)? else { return Ok(AuthFile::default()); };
    Ok(decode_auth_file(&raw))
}

pub(crate) enum StoredCredential {
    OAuth(OAuthCred),
    ApiKey(Option<String>),
}

pub(crate) fn load_credential(id: &str) -> Result<Option<StoredCredential>, Error> {
    load_credential_at_root(&runtime_root()?, id)
}

pub(crate) fn load_credential_at_root(
    root: &Path,
    id: &str,
) -> Result<Option<StoredCredential>, Error> {
    Ok(match load_file_from_root(root)?.providers.get(id) {
        Some(row @ StoredRow::OAuth { .. }) => {
            Some(StoredCredential::OAuth(row.oauth().expect("matched OAuth row")))
        }
        Some(row @ StoredRow::ApiKey { .. }) => {
            Some(StoredCredential::ApiKey(row.api_key().flatten()))
        }
        None => None,
    })
}

pub(crate) fn load_credential_with_lock(
    lock: &AuthDirLock,
    id: &str,
) -> Result<Option<StoredCredential>, Error> {
    Ok(load_credential_snapshot_with_lock(lock, id)?.map(|(credential, _)| credential))
}

pub(crate) fn load_credential_snapshot_with_lock(
    lock: &AuthDirLock, id: &str,
) -> Result<Option<(StoredCredential, String)>, Error> {
    Ok(match load_file_with_lock(lock)?.providers.get(id) {
        Some(row @ StoredRow::OAuth { .. }) => {
            Some((StoredCredential::OAuth(row.oauth().expect("matched OAuth row")), row.owner_revision()?))
        }
        Some(row @ StoredRow::ApiKey { .. }) => {
            Some((StoredCredential::ApiKey(row.api_key().flatten()), row.owner_revision()?))
        }
        None => None,
    })
}

pub(crate) fn owner_revision_with_lock(lock: &AuthDirLock, id: &str) -> Result<Option<String>, Error> {
    load_file_with_lock(lock)?.providers.get(id).map(StoredRow::owner_revision).transpose()
}

pub(crate) fn owner_revision_at_root(root: &Path, id: &str) -> Result<Option<String>, Error> {
    load_file_from_root(root)?.providers.get(id).map(StoredRow::owner_revision).transpose()
}

pub(crate) fn load_provider(id: &str) -> Result<Option<OAuthCred>, Error> {
    Ok(load_file()?.providers.get(id).and_then(StoredRow::oauth))
}

pub(crate) fn load_api_key(id: &str) -> Result<Option<String>, Error> {
    Ok(load_file()?
        .providers
        .get(id)
        .and_then(StoredRow::api_key)
        .flatten())
}

pub fn load_stored_env(id: &str) -> Result<BTreeMap<String, String>, Error> {
    load_stored_env_at_root(&runtime_root()?, id)
}

pub(crate) fn load_stored_env_at_root(
    root: &Path,
    id: &str,
) -> Result<BTreeMap<String, String>, Error> {
    Ok(load_api_key_settings(root, id, None)?.map_or_else(BTreeMap::new, |settings| settings.env))
}

#[derive(Default)]
pub(crate) struct ApiKeySettings {
    pub key: Option<String>,
    pub env: BTreeMap<String, String>,
}

pub(crate) fn stored_servers(root: &Path) -> Result<Vec<(String, BTreeMap<String, String>)>, Error> {
    Ok(load_file_from_root(root)?.providers.into_iter().filter_map(|(id, row)| match row {
        StoredRow::ApiKey { env, .. } if env.0.contains_key(crate::servers::ADDRESS) => Some((id, env.0)),
        _ => None,
    }).collect())
}

pub(crate) fn load_api_key_settings(
    root: &Path,
    id: &str,
    lock: Option<&AuthDirLock>,
) -> Result<Option<ApiKeySettings>, Error> {
    let file = match lock {
        Some(lock) => load_file_with_lock(lock)?,
        None => load_file_from_root(root)?,
    };
    Ok(match file.providers.get(id) {
        Some(StoredRow::ApiKey { key, env, .. }) => Some(ApiKeySettings { key: key.clone(), env: env.0.clone() }),
        _ => None,
    })
}

pub(crate) fn save_api_key(id: &str, key: &str) -> Result<PathBuf, Error> {
    save_api_key_row(id, Some(key), BTreeMap::new())
}

pub fn import_api_key_file(id: &str, path: &Path) -> Result<bool, Error> {
    use std::io::Read;
    if crate::env::env_keys(id).is_empty() { return Err(Error::Usage("Unknown API-key provider".into())); }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let mut source = options.open(path).map_err(|_| Error::Custody("Cannot open legacy key file".into()))?;
    let metadata = source.metadata()?;
    if metadata.len() > 8192 { return Err(Error::Custody("Legacy key must be a bounded regular file".into())); }
    let mut key = String::new();
    Read::by_ref(&mut source).take(8193).read_to_string(&mut key).map_err(|_| Error::Custody("Cannot read legacy key".into()))?;
    let key = key.trim();
    if key.is_empty() || key.len() > 8192 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Custody("Invalid legacy key format".into()));
    }
    let lock = lock_auth()?;
    let mut file = load_file_with_lock(&lock)?;
    if matches!(file.providers.get(id), Some(StoredRow::ApiKey { key: Some(existing), .. }) if existing == key) {
        return Ok(false);
    }
    let row = StoredRow::ApiKey { key: Some(key.into()), env: UniqueEnvMap::default(), owner_revision: Some(crate::pkce::random_hex(32)?) };
    file.providers.insert(id.into(), row);
    write_file_with_lock(&lock, &file)?;
    Ok(true)
}

pub(crate) fn save_api_key_row(
    id: &str,
    key: Option<&str>,
    env: BTreeMap<String, String>,
) -> Result<PathBuf, Error> {
    let lock = lock_auth()?;
    let companion;
    let target = if crate::flow(id).is_some() && matches!(load_credential_with_lock(&lock, id)?, Some(StoredCredential::OAuth(_))) {
        if key.is_none() || !env.is_empty() {
            return Err(Error::Custody("OAuth companion requires one explicit API key without ambient configuration".into()));
        }
        crate::resolve::stored_api_key_request(id, key.unwrap().into())?;
        let root = crate::standby::companion_root(lock.root(), id, None)?;
        companion = crate::standby::lock_companion_for_write(&root)?;
        &companion
    } else {
        &lock
    };
    save_api_key_with_lock(target, id, key, env)?;
    Ok(target.root().to_owned())
}

pub(crate) fn save_api_key_with_lock(
    lock: &AuthDirLock,
    id: &str,
    key: Option<&str>,
    env: BTreeMap<String, String>,
) -> Result<(), Error> {
    let row = StoredRow::ApiKey {
        key: key.map(str::to_string).filter(|s| !s.is_empty()),
        env: UniqueEnvMap(env),
        owner_revision: Some(crate::pkce::random_hex(32)?),
    };
    let mut file = load_file_with_lock(lock)?;
    file.providers.insert(id.to_string(), row);
    write_file_with_lock(lock, &file)
}

pub(crate) fn list_stored_kinds() -> Result<Vec<(String, &'static str)>, Error> {
    let root = runtime_root()?;
    let mut rows = Vec::new();
    let file = load_file_from_root(&root)?;
    if let Some(error) = file.damaged {
        return Err(Error::Io(format!("{} was not read: {error}", root.join("auth.json").display())));
    }
    for (id, row) in file.providers {
        rows.push((id.clone(), row.kind()));
        if let Some(credential) = row.oauth() {
            let companion = crate::standby::locate_companion(&root, &id, None, || {
                let auth = crate::resolve::request_from_oauth(&id, &id, &credential, false)?;
                let observation = crate::observation::observe(&root, &auth)?;
                let primary = crate::dispatch::ticket_from_revision(observation, &auth, row.owner_revision()?);
                Ok(crate::standby::legacy_record_root(&root, &primary, None))
            });
            if matches!(companion, Ok((_, Some(StoredCredential::ApiKey(Some(_)))))) {
                rows.push((id, "api_key"));
            }
        }
    }
    Ok(rows)
}

pub(crate) fn save_provider(id: &str, cred: &OAuthCred) -> Result<PathBuf, Error> {
    let mut row = StoredRow::from_oauth(cred);
    row.set_owner_revision(crate::pkce::random_hex(32)?);
    let refresh_lock = lock_refresh_at_root(&runtime_root()?, id)?;
    let lock = lock_auth_in_directory(&refresh_lock)?;
    let mut file = load_file_with_lock(&lock)?;
    if let Some(StoredRow::ApiKey { key, env, .. }) = file.providers.get(id) {
        if key.is_none() || !env.0.is_empty() {
            return Err(Error::Custody("cannot replace ambient configuration with OAuth".into()));
        }
        crate::resolve::stored_api_key_request(id, key.clone().unwrap())?;
        let root = crate::standby::companion_root(lock.root(), id, None)?;
        let companion = crate::standby::lock_companion_for_write(&root)?;
        save_api_key_with_lock(&companion, id, key.as_deref(), BTreeMap::new())?;
    }
    file.providers.insert(id.to_string(), row);
    write_file_with_lock(&lock, &file)?;
    Ok(lock.root().to_owned())
}

pub(crate) fn delete_provider(id: &str) -> Result<bool, Error> {
    let root = runtime_root()?;
    delete_provider_at_root(&root, id)
}

fn delete_provider_at_root(root: &Path, id: &str) -> Result<bool, Error> {
    let refresh_lock = lock_refresh_at_root(root, id)?;
    let lock = lock_auth_in_directory(&refresh_lock)?;
    crate::standby::delete_companions(root, id)?;
    delete_provider_with_lock(&lock, id)
}

pub(crate) fn delete_provider_with_lock(lock: &AuthDirLock, id: &str) -> Result<bool, Error> {
    let mut file = load_file_with_lock(lock)?;
    let existed = file.providers.remove(id).is_some() | file.other.remove(id).is_some();
    write_file_with_lock(lock, &file)?;
    Ok(existed)
}

pub fn logout() -> Result<(), Error> {
    let root = runtime_root()?;
    let store_ids: BTreeSet<_> = crate::oauth::FLOWS.iter().map(|flow| flow.store_id).collect();
    let mut refresh_locks = Vec::new();
    for id in store_ids {
        refresh_locks.push(lock_refresh_at_root(&root, id)?);
    }
    let lock = lock_auth_at_root(&root)?;
    let mut file = load_file_with_lock(&lock)?;
    if file.providers.is_empty() && !store_file_exists_with_lock(&lock)? {
        #[cfg(windows)]
        if crate::keyring_store::selected() {
            crate::keyring_store::replace(lock.root(), None)?;
        }
        eprintln!("ok already logged out");
        return Ok(());
    }
    for id in file.providers.keys() {
        crate::standby::delete_companions(lock.root(), id)?;
    }
    file.providers.clear();
    file.other.remove(RECOVERY_ROW);
    write_file_with_lock(&lock, &file)?;
    eprintln!("ok removed {}", storage_description()?);
    Ok(())
}

pub fn logout_provider(id: &str) -> Result<(), Error> {
    let root = runtime_root()?;
    if delete_provider_at_root(&root, id)? {
        eprintln!("ok removed {id} from {}", storage_description()?);
    } else {
        eprintln!("ok already logged out ({id})");
    }
    Ok(())
}

pub fn logout_provider_kind(
    id: &str,
    kind: crate::CredentialKind,
    organization: Option<&str>,
) -> Result<bool, Error> {
    if !matches!(kind, crate::CredentialKind::OAuth | crate::CredentialKind::ApiKey) {
        return Err(Error::Usage("logout kind must be oauth or api_key".into()));
    }
    if kind == crate::CredentialKind::OAuth && organization.is_some() {
        return Err(Error::Usage("OAuth logout has no organization selector; --org selects an API-key record".into()));
    }
    let root = runtime_root()?;
    let companion = crate::standby::companion_root(&root, id, organization)?;
    let _refresh_lock = if kind == crate::CredentialKind::OAuth {
        Some(lock_refresh_at_root(&root, id)?)
    } else {
        None
    };
    let lock = lock_auth_at_root(&root)?;
    let mut file = load_file_with_lock(&lock)?;
    let primary = match file.providers.get(id).and_then(StoredRow::oauth) {
        Some(credential) => {
            let auth = crate::resolve::request_from_oauth(id, id, &credential, false)?;
            Some(crate::dispatch::ticket(&root, &auth, Some(&lock))?)
        },
        None => None,
    };
    if kind == crate::CredentialKind::ApiKey {
        let mut removed = delete_companion_if_present(&companion, id)?;
        if let Some(primary) = &primary {
            let legacy = crate::standby::legacy_record_root(&root, primary, organization);
            removed |= delete_companion_if_present(&legacy, id)?;
        } else if organization.is_none()
            && matches!(file.providers.get(id), Some(StoredRow::ApiKey { .. })) {
            removed |= delete_provider_with_lock(&lock, id)?;
        }
        return Ok(removed);
    }
    let Some(primary) = primary else { return Ok(false); };
    let selected = crate::standby::record_root(&root, &primary, None)?;
    if load_credential_at_root(&selected, id)?.is_some() {
        let companion_lock = lock_auth_at_root(&selected)?;
        let source = load_file_with_lock(&companion_lock)?;
        if let Some(mut key_row) = source.providers.get(id).cloned() {
            key_row.set_owner_revision(crate::pkce::random_hex(32)?);
            file.providers.insert(id.into(), key_row);
            write_file_with_lock(&lock, &file)?;
            delete_provider_with_lock(&companion_lock, id)?;
            drop(companion_lock);
            delete_companion_if_present(&companion, id)?;
            let legacy = crate::standby::legacy_record_root(&root, &primary, None);
            delete_companion_if_present(&legacy, id)?;
            return Ok(true);
        }
    }
    delete_provider_with_lock(&lock, id)
}

fn delete_companion_if_present(root: &Path, id: &str) -> Result<bool, Error> {
    if load_credential_at_root(root, id)?.is_none() { return Ok(false); }
    let lock = lock_auth_at_root(root)?;
    delete_provider_with_lock(&lock, id)
}

pub(crate) fn replace_refreshed_with_lock(
    refresh_lock: &AuthDirLock,
    id: &str,
    previous: &OAuthCred,
    updated: &OAuthCred,
    expected_revision: &str,
) -> Result<(), Error> {
    let lock = lock_auth_in_directory(refresh_lock)?;
    replace_refreshed_with_auth_lock(&lock, id, previous, updated, expected_revision)
}

fn replace_refreshed_with_auth_lock(
    lock: &AuthDirLock,
    id: &str,
    previous: &OAuthCred,
    updated: &OAuthCred,
    expected_revision: &str,
) -> Result<(), Error> {
    let mut updated_row = StoredRow::from_oauth(updated);
    let mut file = load_file_with_lock(lock)?;
    if previous.account_id != updated.account_id {
        return Err(Error::Custody(format!("The {id} account changed during refresh. Run /login {id} in OX to sign in again, then retry your request.")));
    }
    updated_row.set_owner_revision(expected_revision.into());
    file.providers.insert(id.into(), updated_row);
    write_file_with_lock(lock, &file)
}

#[cfg(unix)]
fn relative_name(name: &str) -> Result<CString, Error> {
    relative_os_name(std::ffi::OsStr::new(name))
}

#[cfg(unix)]
fn relative_os_name(name: &std::ffi::OsStr) -> Result<CString, Error> {
    CString::new(name.as_bytes())
        .map_err(|_| Error::Custody("auth store entry name contains a NUL byte".into()))
}

#[cfg(unix)]
fn open_at(
    directory: &fs::File,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::c_uint,
) -> Result<fs::File, std::io::Error> {
    let descriptor = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags,
            mode,
        )
    };
    if descriptor < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { fs::File::from_raw_fd(descriptor) })
    }
}

#[cfg(unix)]
fn map_no_follow_error(error: std::io::Error, object: &str) -> Error {
    if error
        .raw_os_error()
        .is_some_and(|code| code == libc::ELOOP || code == libc::ENOTDIR)
    {
        Error::Custody(format!(
            "auth {object} contains a symlink or non-directory component"
        ))
    } else {
        error.into()
    }
}

#[cfg(unix)]
fn open_secure_directory(path: &Path, create: bool) -> Result<Option<fs::File>, Error> {
    let mut suffix = vec![path.file_name().ok_or_else(|| {
        Error::Custody("auth directory has no final path component".into())
    })?
    .to_os_string()];
    let mut candidate = path.parent().ok_or_else(|| {
        Error::Custody("auth directory has no trusted parent".into())
    })?;
    let canonical_ancestor = loop {
        match fs::canonicalize(candidate) {
            Ok(canonical) => break canonical,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                suffix.push(
                    candidate
                        .file_name()
                        .ok_or_else(|| {
                            Error::Custody("auth directory has no existing ancestor".into())
                        })?
                        .to_os_string(),
                );
                candidate = candidate.parent().ok_or_else(|| {
                    Error::Custody("auth directory has no existing ancestor".into())
                })?;
            }
            Err(error) => return Err(error.into()),
        }
    };
    let mut current = fs::File::open(&canonical_ancestor)?;

    for component in suffix.iter().rev() {
        let name = relative_os_name(component)?;
        let flags = libc::O_RDONLY
            | libc::O_DIRECTORY
            | libc::O_CLOEXEC;
        let mut created = false;
        let next = match open_at(&current, &name, flags, 0) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
                let result = unsafe { libc::mkdirat(current.as_raw_fd(), name.as_ptr(), 0o700) };
                if result == 0 {
                    created = true;
                } else {
                    let error = std::io::Error::last_os_error();
                    if error.kind() != std::io::ErrorKind::AlreadyExists {
                        return Err(map_no_follow_error(error, "directory path"));
                    }
                }
                open_at(&current, &name, flags, 0)
                    .map_err(|error| map_no_follow_error(error, "directory path"))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(map_no_follow_error(error, "directory path")),
        };
        if created {
            next.sync_all()?;
            current.sync_all()?;
        }
        current = next;
    }
    Ok(Some(current))
}

#[cfg(unix)]
fn open_existing_file_at(
    directory: &fs::File,
    name: &CStr,
) -> Result<Option<fs::File>, Error> {
    let flags =
        libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC;
    match open_at(directory, name, flags, 0) {
        Ok(file) => {
            Ok(Some(file))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(map_no_follow_error(error, "store entry")),
    }
}

#[cfg(unix)]
fn open_private_lock_at(directory: &fs::File, name: &CStr) -> Result<fs::File, Error> {
    let create_flags = libc::O_RDWR
        | libc::O_CREAT
        | libc::O_EXCL
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC;
    let (file, created) = match open_at(directory, name, create_flags, 0o600) {
        Ok(file) => (file, true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let flags =
                libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC;
            (
                open_at(directory, name, flags, 0)
                    .map_err(|error| map_no_follow_error(error, "lock entry"))?,
                false,
            )
        }
        Err(error) => return Err(map_no_follow_error(error, "lock entry")),
    };
    if created {
        set_opened_mode(&file, 0o600)?;
        file.sync_all()?;
        directory.sync_all()?;
    }
    Ok(file)
}

#[cfg(unix)]
fn create_private_file_at(directory: &fs::File, name: &CStr) -> Result<fs::File, Error> {
    let flags = libc::O_WRONLY
        | libc::O_CREAT
        | libc::O_EXCL
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC;
    let file = open_at(directory, name, flags, 0o600)
        .map_err(|error| map_no_follow_error(error, "temporary entry"))?;
    if let Err(error) = set_opened_mode(&file, 0o600)
    {
        unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) };
        return Err(error);
    }
    Ok(file)
}

#[cfg(unix)]
fn rename_file_at(
    directory: &fs::File,
    from: &CStr,
    to: &CStr,
) -> Result<(), Error> {
    let result = unsafe {
        libc::renameat(
            directory.as_raw_fd(),
            from.as_ptr(),
            directory.as_raw_fd(),
            to.as_ptr(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

#[cfg(unix)]
fn unlink_file_at(
    directory: &fs::File,
    name: &CStr,
) -> Result<(), Error> {
    let result = unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

#[cfg(unix)]
struct TemporaryAt<'a> {
    directory: &'a fs::File,
    name: CString,
    armed: bool,
}

#[cfg(unix)]
impl<'a> TemporaryAt<'a> {
    fn new(
        directory: &'a fs::File,
        name: CString,
    ) -> Self {
        Self {
            directory,
            name,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(unix)]
impl Drop for TemporaryAt<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        unsafe { libc::unlinkat(self.directory.as_raw_fd(), self.name.as_ptr(), 0) };
    }
}

#[cfg(unix)]
fn set_opened_mode(file: &fs::File, mode: u32) -> Result<(), Error> {
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn ensure_private_dir(path: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        open_secure_directory(path, true)?.ok_or_else(|| {
            Error::Custody("auth directory could not be created securely".into())
        })?;
        return Ok(());
    }

    #[cfg(windows)]
    {
        windows::SecureAuthDir::open(path, true)?.ok_or_else(|| {
            Error::Custody("auth directory could not be created securely".into())
        })?;
        return Ok(());
    }

    #[cfg(not(any(unix, windows)))]
    {
    let mut missing = Vec::new();
    let mut cursor = path;
    loop {
        match fs::metadata(cursor) {
            Ok(_) => {
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(cursor.to_path_buf());
                cursor = cursor.parent().ok_or_else(|| {
                    Error::Custody("auth directory has no existing absolute parent".into())
                })?;
            }
            Err(error) => return Err(error.into()),
        }
    }

    for directory in missing.iter().rev() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        match builder.create(directory) {
            Ok(()) => set_created_mode(directory, 0o700)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
fn open_private_lock_file(path: &Path) -> Result<fs::File, Error> {
    let mut create = fs::OpenOptions::new();
    create.read(true).write(true).create_new(true);
    #[cfg(unix)]
    create.mode(0o600);
    let (file, created) = match create.open(path) {
        Ok(file) => (file, true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let file = fs::OpenOptions::new().read(true).write(true).open(path)?;
            (file, false)
        }
        Err(error) => return Err(error.into()),
    };
    if created {
        set_created_mode(path, 0o600)?;
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn set_created_mode(path: &Path, mode: u32) -> Result<(), Error> {
    #[cfg(unix)]
    {
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(mode);
        fs::set_permissions(path, permissions)?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn replace_auth_file(from: &Path, to: &Path) -> Result<(), Error> {
    fs::rename(from, to)?;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn sync_directory(path: &Path) -> Result<(), Error> {
    let _ = path;
    Ok(())
}

#[cfg(not(any(unix, windows)))]
struct Temporary(PathBuf);
#[cfg(not(any(unix, windows)))]
impl Drop for Temporary {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}
