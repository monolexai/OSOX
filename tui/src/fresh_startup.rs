use serde::Deserialize;
use std::path::{Path, PathBuf};

pub(crate) const FLAG: &str = "--fresh-root-descriptor";
const MAX_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Descriptor {
    schema: String,
    operation_id: String,
    request_digest: String,
    flavor: String,
    expected_cwd: PathBuf,
    settings: Settings,
    publication_path: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    provider: String,
    model: String,
    thinking: serde_json::Value,
    agent_dir: PathBuf,
    auth_dir: PathBuf,
    session_dir: PathBuf,
}
#[derive(Clone, Debug)]
pub(crate) struct Launch {
    path: PathBuf,
    descriptor: Descriptor,
}
fn clean(value: &str) -> bool {
    !value.chars().any(char::is_control)
}
impl Descriptor {
    fn validate(&self) -> Result<(), String> {
        if !clean(&self.operation_id) {
            return Err("Invalid fresh startup operation identity".into());
        }
        Ok(())
    }
}
impl Launch {
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        let bytes = private_bytes(path)?;
        let descriptor: Descriptor = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid fresh startup descriptor: {error}"))?;
        descriptor.validate()?;
        Ok(Self {
            path: path.to_owned(),
            descriptor,
        })
    }
    pub(crate) fn runtime_args(&self) -> Vec<String> {
        vec![FLAG.into(), self.path.to_string_lossy().into_owned()]
    }
    pub(crate) fn operation_id(&self) -> &str {
        &self.descriptor.operation_id
    }
}

#[cfg(unix)]
fn private_bytes(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let fd = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::CLOEXEC
            | rustix::fs::OFlags::NONBLOCK,
        rustix::fs::Mode::empty(),
    )
    .map_err(|error| format!("Open private startup descriptor: {error}"))?;
    let mut file = std::fs::File::from(fd);
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}
#[cfg(not(unix))]
fn private_bytes(_: &Path) -> Result<Vec<u8>, String> {
    Err("Explicit keyed fresh startup requires Unix owner preparation; unsupported on this platform".into())
}

pub(crate) fn take_flag(args: &[String]) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut path = None;
    let mut rest = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == FLAG {
            index += 1;
            let value = args
                .get(index)
                .filter(|value| !value.starts_with('-'))
                .ok_or("Fresh startup descriptor path missing")?;
            path = Some(PathBuf::from(value));
        } else {
            rest.push(args[index].clone());
        }
        index += 1;
    }
    Ok((path, rest))
}
