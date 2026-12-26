use super::Model;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "ox.model-catalog.v2";
pub const LEGACY_SCHEMA: &str = "ox.model-catalog.v1";
pub const APPLIED_SCHEMA: &str = "ox.applied-model-catalog.v1";
pub const MAX_PAYLOAD: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub schema_version: String,
    pub version: String,
    #[serde(default)]
    pub codex_catalog_client_version: Option<String>,
    pub models: Vec<Model>,
}

#[derive(Deserialize, Serialize)]
pub struct AppliedPointer {
    pub schema: String,
    pub version: String,
    pub sha256: String,
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub fn safe_part(value: &str) -> bool {
    !value.is_empty() && !value.contains("..")
        && value.bytes().next().is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub fn catalog_version(value: &str) -> Result<(u32, u32, u32), String> {
    let parts: Vec<_> = value.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|part| part.is_empty() || part.len() > 10
        || (part.len() > 1 && part.starts_with('0'))
        || !part.bytes().all(|byte| byte.is_ascii_digit())) {
        return Err("OX model catalog version must be major.minor.patch".into());
    }
    let numbers = parts.into_iter().map(|part| part.parse::<u32>()
        .map_err(|_| "OX model catalog version component overflow".to_owned()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((numbers[0], numbers[1], numbers[2]))
}

pub fn read_regular(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let mut file = options.open(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file).take(limit as u64 + 1).read_to_end(&mut bytes)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    if bytes.len() > limit { return Err(format!("{} exceeds {limit} bytes", path.display())); }
    Ok(bytes)
}

pub fn read_json<T: for<'de> Deserialize<'de>>(path: &Path, limit: usize) -> Result<(T, Vec<u8>), String> {
    let bytes = read_regular(path, limit)?;
    let value = serde_json::from_slice(&bytes).map_err(|error| format!("invalid {}: {error}", path.display()))?;
    Ok((value, bytes))
}

pub fn parse_catalog(bytes: &[u8]) -> Result<Catalog, String> {
    let catalog: Catalog = serde_json::from_slice(bytes).map_err(|error| format!("invalid OX model catalog JSON: {error}"))?;
    if !safe_part(&catalog.version) {
        return Err("OX model catalog schema or version mismatch".into());
    }
    Ok(catalog)
}

pub fn applied_pointer_path(agent_dir: &Path) -> PathBuf {
    agent_dir.join("model-catalog").join("applied.json")
}

pub fn snapshot_path(agent_dir: &Path, pointer: &AppliedPointer) -> PathBuf {
    agent_dir.join("model-catalog").join("snapshots")
        .join(&pointer.version).join(format!("{}.json", pointer.sha256))
}

pub fn load_applied(agent_dir: &Path) -> Result<Option<(AppliedPointer, Catalog)>, String> {
    let path = applied_pointer_path(agent_dir);
    match fs::symlink_metadata(&path) {
        Ok(_) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("inspect {}: {error}", path.display())),
    }
    let (pointer, _): (AppliedPointer, _) = read_json(&path, 4096)?;
    let bytes = read_regular(&snapshot_path(agent_dir, &pointer), MAX_PAYLOAD)?;
    let catalog = parse_catalog(&bytes)?;
    Ok(Some((pointer, catalog)))
}

pub fn applied_models(agent_dir: &Path) -> Result<Option<Vec<Model>>, String> {
    Ok(load_applied(agent_dir)?.map(|(_, catalog)| catalog.models))
}

