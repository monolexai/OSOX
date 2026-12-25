use std::{ffi::OsStr, path::{Path, PathBuf}};

pub const RUNTIME_SOCKET_DIR_ENV: &str = "OX_RUNTIME_SOCKET_DIR";

pub fn configured_runtime_sockets(home: &Path) -> PathBuf {
    runtime_directory(&ox_root(home), std::env::var_os(RUNTIME_SOCKET_DIR_ENV).as_deref())
}

pub fn configured_runtime_socket(home: &Path, root_name: &str) -> Result<PathBuf, String> {
    checked_socket(&configured_runtime_sockets(home), root_name)
}

fn runtime_directory(data_root: &Path, configured: Option<&OsStr>) -> PathBuf {
    configured.map_or_else(|| data_root.join("runtime/sockets"), PathBuf::from)
}

#[cfg(all(unix, any(target_os = "linux", target_os = "android")))]
const SOCKET_PATH_BYTES: usize = 107;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
const SOCKET_PATH_BYTES: usize = 103;

fn checked_socket(directory: &Path, root_name: &str) -> Result<PathBuf, String> {
    let path = directory.join(format!("{root_name}.sock"));
    #[cfg(unix)]
    if path.as_os_str().as_encoded_bytes().len() > SOCKET_PATH_BYTES {
        return Err(format!("runtime socket path exceeds the native Unix pathname budget; select a shorter private {RUNTIME_SOCKET_DIR_ENV}"));
    }
    Ok(path)
}

#[must_use]
pub fn home_directory() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

#[must_use]
pub fn sessions_root(home: &Path, agent_dir: Option<&Path>) -> PathBuf {
    agent_dir.map_or_else(
        || ox_root(home).join("sessions"),
        |dir| dir.join("sessions"),
    )
}

#[must_use]
pub fn ox_root(home:&Path)->PathBuf {
    std::env::var_os("OX_HOME").filter(|value|!value.is_empty()).map(PathBuf::from).unwrap_or_else(||home.join(".ox"))
}

#[must_use]
pub fn host_root(home: &Path) -> PathBuf {
    let named = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if let Some(root) = named("OXV1_HOST_ROOT").or_else(|| named("OX_HOST_ROOT")) {
        return root;
    }
    let usual = home.join(".ox");
    ["OX_CODING_AGENT_SESSION_DIR", "OX_CODING_AGENT_DIR", "OX_HOME"]
        .into_iter()
        .filter_map(|name| std::path::absolute(named(name)?).ok())
        .find(|place| *place != usual && *place != usual.join("sessions"))
        .map_or_else(|| store(home), |place| place.join("host"))
}

fn store(home: &Path) -> PathBuf {
    let (first, later) = (home.join(".oxv1/host"), home.join(".ox/host"));
    if !first.is_dir() && later.is_dir() { later } else { first }
}

#[must_use]
pub fn agent_dir()->Option<PathBuf> {
    match std::env::var_os("OX_CODING_AGENT_DIR").filter(|value|!value.is_empty()) {
        Some(path)=>std::env::current_dir().ok().map(|cwd|cwd.join(path)),
        None=>home_directory().map(|home|ox_root(&home)),
    }
}

#[must_use]
pub fn auth_root(home:&Path)->PathBuf {
    std::env::var_os("OX_AUTH_DIR").filter(|value|!value.is_empty()).map(PathBuf::from).unwrap_or_else(||ox_root(home).join("auth"))
}

#[must_use]
pub fn runtime_sockets(home: &Path) -> PathBuf {
    ox_root(home).join("runtime").join("sockets")
}

#[must_use]
pub fn runtime_socket(home: &Path, root_name: &str) -> PathBuf {
    runtime_sockets(home).join(format!("{root_name}.sock"))
}

#[must_use]
pub fn encoded_cwd(cwd: &Path) -> String {
    let raw = cwd.to_string_lossy();
    let safe = raw
        .trim_start_matches(['/', '\\'])
        .replace(['/', '\\', ':'], "-");
    format!("--{safe}--")
}

