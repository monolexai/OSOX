use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const CARD_SCHEMA: &str = "monolex.card-design-pack.v1";
pub(crate) const CARD_SCHEMA_V2: &str = "monolex.card-design-pack.v2";
pub(crate) const WORKZONE_SCHEMA: &str = "monolex.workzone-pack.v1";
pub(crate) const COMPOSER_SCHEMA: &str = "monolex.composer-pack.v1";
pub(crate) const COMPOSER_SCHEMA_V2: &str = "monolex.composer-pack.v2";
pub(crate) fn is_card_schema(schema:&str)->bool {matches!(schema,CARD_SCHEMA|CARD_SCHEMA_V2)}
fn definition_role(schema:&str)->Option<&'static str> {
    match schema {"ox.editorial.v1"=>Some("editorial-index"),CARD_SCHEMA|CARD_SCHEMA_V2=>Some("card-design"),WORKZONE_SCHEMA=>Some("workzone"),COMPOSER_SCHEMA|COMPOSER_SCHEMA_V2=>Some("composer-design"),_=>None}
}
const MAX_CATALOG: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Identity {
    pub package: String,
    pub version: String,
    pub build: String,
    pub manifest_sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Activation {
    pub package: String,
    pub version: String,
    pub build: String,
    pub manifest_sha256: String,
    pub generation: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileDescriptor {
    pub sha256: String,
    pub bytes: u64,
    pub media_type: String,
    pub role: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Descriptor {
    pub data_version: String,
    pub schema_version: String,
    pub entrypoint: String,
    pub archive_sha256: String,
    pub files: BTreeMap<String, FileDescriptor>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Installed {
    pub identity: Identity,
    pub activation: Activation,
    pub descriptor: Descriptor,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Candidate {
    pub package: String,
    pub version: String,
    pub build: String,
    pub metadata_sha256: String,
    pub description: String,
    pub descriptor: Descriptor,
}
#[derive(Deserialize)]
struct Issue {
    package: String,
    reason: String,
}
#[derive(Deserialize)]
struct InstalledCatalog {
    state_revision: Option<u64>,
    complete: bool,
    packages: Vec<Installed>,
    issues: Vec<Issue>,
}
#[derive(Deserialize)]
struct Candidates {
    complete: bool,
    candidates: Vec<Candidate>,
    issues: Vec<Issue>,
}
#[derive(Clone, Debug)]
pub(crate) struct Inventory {
    pub candidates: Vec<Candidate>,
    pub installed: Vec<Installed>,
    pub notice: String,
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8], limit: usize) -> Result<T, String> {
    let value = lib_presentation::strict_json::decode(bytes, limit).map_err(|e| e.to_string())?;
    serde_json::from_value(value)
        .map_err(|_| "OpenCLIs returned an unsupported DATA response".into())
}
fn label(value: &str, limit: usize) -> bool {
    !value.is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
fn descriptor(value: &Descriptor) -> bool {
    definition_role(&value.schema_version).is_some()
        && label(&value.data_version, 64)
        && label(&value.entrypoint, 96)
        && value.files.get(&value.entrypoint).is_some_and(|f| f.bytes <= 512 * 1024)
}
fn valid_installed(row: &Installed) -> bool {
    let i = &row.identity;
    label(&i.package, 96)
        && label(&i.version, 64)
        && label(&i.build, 96)
        && descriptor(&row.descriptor)
}

pub(crate) fn installed() -> Result<Vec<Installed>, String> {
    let bytes = manager(&["dataset", "list", "--json"], None, MAX_CATALOG, false)?;
    installed_catalog(&bytes)
}
fn installed_catalog(bytes: &[u8]) -> Result<Vec<Installed>, String> {
    let catalog: InstalledCatalog = decode(&bytes, MAX_CATALOG)?;
    let _ = (catalog.state_revision, catalog.complete);
    for issue in &catalog.issues {
        let _ = (&issue.package, &issue.reason);
    }
    Ok(catalog
        .packages
        .into_iter()
        .filter(valid_installed)
        .collect())
}

pub(crate) fn inventory() -> Result<Inventory, String> {
    let bytes = manager(
        &["dataset", "candidates", "--json"],
        None,
        MAX_CATALOG,
        false,
    )?;
    let catalog: Candidates = decode(&bytes, MAX_CATALOG)?;
    let mut invalid = 0;
    let candidates = catalog
        .candidates
        .into_iter()
        .filter(|c| {
            let valid = label(&c.package, 96)
                && label(&c.version, 64)
                && label(&c.build, 96)
                && c.description.len() <= 2048
                && !c.description.chars().any(char::is_control)
                && descriptor(&c.descriptor);
            if !valid {
                invalid += 1;
            }
            valid
        })
        .collect();
    let (installed, local_notice) = match installed() {
        Ok(rows) => (rows, ""),
        Err(_) => (Vec::new(), "Installed package status unavailable. "),
    };
    let notice = format!(
        "{local_notice}{}",
        if !catalog.complete || !catalog.issues.is_empty() || invalid > 0 {
            "Some published packages could not be checked; showing verified entries."
        } else {
            "Installing a pack keeps your current design. Preview and apply separately."
        }
    );
    Ok(Inventory {
        candidates,
        installed,
        notice,
    })
}

pub(crate) fn acquire(selected: &Installed, max_bytes: usize) -> Result<Vec<u8>, String> {
    let key = &selected.descriptor.entrypoint;
    let file = selected
        .descriptor
        .files
        .get(key)
        .ok_or("Missing DATA entrypoint")?;
    if file.bytes > max_bytes as u64 {
        return Err("Presentation definition exceeds its size limit".into());
    }
    let request = serde_json::to_vec(&serde_json::json!({"identity":selected.identity,
        "expected_current":selected.activation,"file_key":key,"max_bytes":max_bytes}))
    .map_err(|e| e.to_string())?;
    let response = manager(
        &["dataset", "acquire", "--request-stdin", "--json"],
        Some(&request),
        max_bytes * 2 + 65536,
        false,
    )?;
    verify_acquisition(selected, max_bytes, &response)
}
fn verify_acquisition(
    selected: &Installed,
    max_bytes: usize,
    response: &[u8],
) -> Result<Vec<u8>, String> {
    #[derive(Deserialize)]
    struct Acquired {
        identity: Identity,
        file_key: String,
        bytes: u64,
        content_base64: String,
        state_revision: u64,
    }
    let got: Acquired = decode(response, max_bytes * 2 + 65536)?;
    if got.identity.package != selected.identity.package
        || got.file_key != selected.descriptor.entrypoint
        || got.bytes > max_bytes as u64
    {
        return Err("Installed pack changed; refresh before importing".into());
    }
    let _ = got.state_revision;
    let bytes = STANDARD
        .decode(got.content_base64)
        .map_err(|_| "Invalid DATA encoding")?;
    Ok(bytes)
}

pub(crate) fn install(candidate: &Candidate) -> Result<Installed, String> {
    let request = serde_json::to_vec(&serde_json::json!({"expected":{
        "package":candidate.package,"version":candidate.version,"build":candidate.build,
        "metadata_sha256":candidate.metadata_sha256}}))
    .map_err(|e| e.to_string())?;
    let response = manager(
        &["dataset", "install", "--request-stdin", "--json"],
        Some(&request),
        65536,
        true,
    )?;
    #[derive(Deserialize)]
    struct Receipt {
        package: String,
        installed: bool,
        selection: Installed,
    }
    let got: Receipt = decode(&response, 65536)?;
    if !got.installed
        || got.package != candidate.package
        || got.selection.identity.package != candidate.package
    {
        return Err(
            "Installation result is uncertain; refresh installed packs before retrying".into(),
        );
    }
    Ok(got.selection)
}

#[cfg(unix)]
fn manager(
    args: &[&str],
    request: Option<&[u8]>,
    limit: usize,
    mutation: bool,
) -> Result<Vec<u8>, String> {
    use std::{
        io::{Read, Write},
        os::unix::process::CommandExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let mut child = Command::new("openclis")
        .args(args)
        .env("OPENCLIS_NONINTERACTIVE", "1")
        .stdin(if request.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|_| "OpenCLIs is unavailable")?;
    let mut output = child.stdout.take().ok_or("OpenCLIs output unavailable")?;
    let result = (|| {
        if let Some(request) = request {
            child
                .stdin
                .take()
                .ok_or("OpenCLIs input unavailable")?
                .write_all(request)
                .map_err(|_| "Could not submit DATA request")?;
        }
        let flags = rustix::fs::fcntl_getfl(&output).map_err(|_| "OpenCLIs pipe unavailable")?;
        rustix::fs::fcntl_setfl(&output, flags | rustix::fs::OFlags::NONBLOCK)
            .map_err(|_| "OpenCLIs pipe unavailable")?;
        let deadline = Instant::now() + Duration::from_secs(if mutation { 600 } else { 60 });
        let mut bytes = Vec::new();
        let mut eof = false;
        loop {
            let mut chunk = [0; 8192];
            match output.read(&mut chunk) {
                Ok(0) => eof = true,
                Ok(n) => {
                    if bytes.len().saturating_add(n) > limit {
                        return Err("OpenCLIs response exceeded its bound".into());
                    }
                    bytes.extend_from_slice(&chunk[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err("OpenCLIs response could not be read".into()),
            }
            if let Some(status) = child
                .try_wait()
                .map_err(|_| "OpenCLIs process unavailable")?
            {
                if !status.success() {
                    return Err(if mutation {
                        "Install did not report success; refresh before retrying"
                    } else {
                        "OpenCLIs DATA query failed; check network and manager version"
                    }
                    .into());
                }
                if eof {
                    return Ok(bytes);
                }
            }
            if Instant::now() >= deadline {
                return Err(if mutation {
                    "Installation is still owned by OpenCLIs; refresh before retrying"
                } else {
                    "OpenCLIs DATA query timed out"
                }
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    if mutation && result.is_err() && matches!(child.try_wait(), Ok(None)) {
        std::thread::spawn(move || {
            if let Ok(flags) = rustix::fs::fcntl_getfl(&output) {
                let _ = rustix::fs::fcntl_setfl(&output, flags & !rustix::fs::OFlags::NONBLOCK);
            }
            let _ = std::io::copy(&mut output, &mut std::io::sink());
            let _ = child.wait();
        });
    } else {
        if result.is_err() && matches!(child.try_wait(), Ok(None)) {
            let _ = nix::sys::signal::killpg(
                nix::unistd::Pid::from_raw(child.id() as i32),
                nix::sys::signal::Signal::SIGKILL,
            );
            let _ = child.kill();
        }
        let _ = child.wait();
    }
    result
}
#[cfg(not(unix))]
fn manager(_: &[&str], _: Option<&[u8]>, _: usize, _: bool) -> Result<Vec<u8>, String> {
    Err(
        "Presentation DATA supply is unavailable on this platform; local designs remain available"
            .into(),
    )
}

