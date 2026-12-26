use base64::{engine::general_purpose::STANDARD, Engine};
use lib_presentation::{cards::{PackageRef, Selection, ValidatedPack, CARD_RENDERER_ABI, MAX_DEFINITION_BYTES}, revision};
use lib_presentation_store::card_design::{CardDesignStore, EffectiveDesign, ImportProvenance, SelectionCapture};
pub(crate) use lib_presentation_store::card_design::Preview;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, sync::Arc};

const MAX_CATALOG: usize = 2 * 1024 * 1024;
const MAX_RESPONSE: usize = MAX_DEFINITION_BYTES * 2 + 256 * 1024;
const CARD_DATA_SCHEMA: &str = "monolex.card-design-pack.v1";

#[derive(Clone, Debug)]
pub(crate) struct Capture {
    target: ProfileTarget,
    store: Option<CardDesignStore>,
    selection: Option<SelectionCapture>,
}
impl Capture {
    fn requested(&self) -> Option<&Selection> {
        match &self.selection { Some(selection) => selection.requested.as_ref(), None => Some(&Selection::BuiltinClassic) }
    }
}

#[derive(Clone, Debug)]
struct ProfileTarget {
    resolved: PathBuf,
    anchor: PathBuf,
}
impl ProfileTarget {
    fn observe(profile: &Path) -> Result<(Self, bool), String> {
        let logical = if profile.is_absolute() { profile.to_owned() } else {
            std::env::current_dir().map_err(|error| error.to_string())?.join(profile)
        };
        let mut logical_anchor = logical.clone();
        let mut missing = Vec::new();
        loop {
            match fs::symlink_metadata(&logical_anchor) {
                Ok(_) => break,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let name = logical_anchor.file_name().ok_or("Card design profile has no existing directory owner")?.to_owned();
                    missing.push(name);
                    if !logical_anchor.pop() { return Err("Card design profile has no existing directory owner".into()); }
                }
                Err(error) => return Err(format!("{}: {error}", logical_anchor.display())),
            }
        }
        let anchor = fs::canonicalize(&logical_anchor).map_err(|error| format!("{}: {error}", logical_anchor.display()))?;
        let mut resolved = anchor.clone();
        for name in missing.iter().rev() { resolved.push(name); }
        Ok((Self { resolved, anchor }, missing.is_empty()))
    }

    fn initialize(&self) -> Result<(), String> {
        let suffix = self.resolved.strip_prefix(&self.anchor).map_err(|error| error.to_string())?;
        let mut path = self.anchor.clone();
        for component in suffix.components() {
            path.push(component);
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)] { use std::os::unix::fs::DirBuilderExt; builder.mode(0o700); }
            match builder.create(&path) {
                Ok(()) => {},
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {},
                Err(error) => return Err(format!("{}: {error}", path.display())),
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Choice {
    pub label: String,
    pub availability: String,
    pub identity: String,
    pub detail: String,
    pub requested: bool,
    origin: Origin,
}
#[derive(Clone, Debug)]
enum Origin { Builtin, Cached(PackageRef), Installed { selected: Selected, key: String } }
#[derive(Clone, Debug)]
pub(crate) struct Catalog {
    pub choices: Vec<Choice>,
    pub diagnostic: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Identity { package: String, version: String, build: String, manifest_sha256: String }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Activation { package: String, version: String, build: String, manifest_sha256: String, generation: u64 }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileDescriptor { sha256: String, bytes: u64, media_type: String, role: String }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Descriptor {
    data_version: String, schema_version: String, entrypoint: String,
    archive_sha256: String, files: BTreeMap<String, FileDescriptor>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Selected { identity: Identity, activation: Activation, descriptor: Descriptor }
#[derive(Deserialize)]
struct SupplyCatalog {
    complete: bool, packages: Vec<Selected>, issues: Vec<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
struct Acquisition {
    activation: Activation, descriptor: Descriptor,
    sha256: String, bytes: u64, content_base64: String,
}

pub(crate) fn capture() -> Result<Capture, String> {
    let logical = crate::settings::settings_path();
    let profile = logical.parent().ok_or("Card design profile is unavailable")?;
    capture_at(profile)
}
fn capture_at(profile: &Path) -> Result<Capture, String> {
    let (target, exists) = ProfileTarget::observe(profile)?;
    let store = exists.then(|| CardDesignStore::new(&target.resolved)).transpose().map_err(|error| error.to_string())?;
    let selection = store.as_ref().map(CardDesignStore::capture);
    Ok(Capture { target, store, selection })
}

pub(crate) fn load_committed() -> (Option<Arc<ValidatedPack>>, Option<String>) {
    let captured = match capture() {
        Ok(captured) => captured,
        Err(error) => return (None, Some(error)),
    };
    load_captured(&captured)
}
fn load_captured(captured: &Capture) -> (Option<Arc<ValidatedPack>>, Option<String>) {
    let Some(store) = &captured.store else { return (None, None); };
    let loaded = store.load(|_| None);
    let diagnostic = loaded.diagnostic.map(|error| error.to_string());
    match loaded.effective {
        EffectiveDesign::BuiltinClassic => (None, diagnostic),
        EffectiveDesign::Imported(definition) => (Some(Arc::new(definition.pack().clone())), diagnostic),
    }
}

pub(crate) fn pack(preview: &Preview) -> Option<Arc<ValidatedPack>> {
    preview.definition().map(|definition| Arc::new(definition.pack().clone()))
}

pub(crate) fn active_label(transcript: &crate::paint::Transcript) -> String {
    transcript.card_design().map(|pack| pack.name().to_owned()).unwrap_or_else(|| "02 Classic".into())
}

pub(crate) fn load_catalog(captured: &Capture) -> Catalog {
    catalog_with_supply(captured, manager_catalog())
}
fn catalog_with_supply(captured: &Capture, supply: Result<SupplyCatalog, String>) -> Catalog {
    let mut choices = vec![Choice {
        label: "02 Classic".into(), availability: "Built in".into(), identity: "builtin-classic".into(),
        detail: "02 Classic".into(), requested: matches!(captured.requested(), Some(Selection::BuiltinClassic)), origin: Origin::Builtin,
    }];
    let mut diagnostics = Vec::new();
    if let Some(error) = captured.selection.as_ref().and_then(|selection| selection.diagnostic.as_ref()) { diagnostics.push(error.to_string()); }
    match captured.store.as_ref().map_or_else(|| Ok(Vec::new()), CardDesignStore::cached) {
        Ok(previews) => for preview in previews {
            if let Some(definition) = preview.definition() {
                let reference = definition.reference().clone();
                choices.push(Choice {
                    label: definition.pack().name().to_owned(), availability: "Saved definition".into(),
                    identity: reference.exact_ref_key(), detail: display_identity(&reference), requested: requested(captured, &reference), origin: Origin::Cached(reference),
                });
            }
        },
        Err(error) => diagnostics.push(error.to_string()),
    }
    match supply {
        Ok(supply) => {
            if !supply.complete { diagnostics.push("Installed package inventory is incomplete".into()); }
            if !supply.issues.is_empty() {
                diagnostics.push(format!("{} installed package(s) could not be verified", supply.issues.len()));
            }
            if supply.complete && supply.issues.is_empty() {
                for choice in &mut choices {
                    if let Origin::Cached(reference) = &choice.origin {
                        choice.availability = if supply.packages.iter().any(|row| row.identity.package == reference.package) {
                            "Saved definition · another version may be current".into()
                        } else { "Saved definition · package removed".into() };
                    }
                }
            }
            for selected in supply.packages {
                if !matches!(selected.descriptor.schema_version.as_str(), CARD_DATA_SCHEMA | lib_presentation::cards::CARD_PACK_SCHEMA_V2 | lib_presentation::cards::CARD_PACK_SCHEMA_V3) { continue; }
                let key = selected.descriptor.entrypoint.clone();
                let Some(file) = selected.descriptor.files.get(&key) else {
                    diagnostics.push("A card package has no declared entrypoint".into()); continue;
                };
                if file.bytes > MAX_DEFINITION_BYTES as u64 { diagnostics.push("An installed card definition exceeds the size limit".into()); continue; }
                let reference = match reference(&selected, &key, &file.sha256) {
                    Ok(reference) => reference,
                    Err(error) => { diagnostics.push(error); continue; }
                };
                if let Some(cached) = choices.iter_mut().find(|choice| matches!(&choice.origin, Origin::Cached(old) if old == &reference)) {
                    cached.availability = "Installed · saved definition".into();
                    continue;
                }
                choices.push(Choice {
                    label: selected.identity.package.clone(), availability: "Installed".into(), identity: reference.exact_ref_key(), detail: display_identity(&reference),
                    requested: requested(captured, &reference), origin: Origin::Installed { selected, key },
                });
            }
        }
        Err(error) => diagnostics.push(error),
    }
    Catalog { choices, diagnostic: (!diagnostics.is_empty()).then(|| diagnostics.join("; ")) }
}

pub(crate) fn preview(captured: &Capture, choice: &Choice) -> Result<Preview, String> {
    match &choice.origin {
        Origin::Builtin => Ok(Preview::builtin()),
        Origin::Cached(reference) => captured.store.as_ref().ok_or("Saved card definition profile is unavailable")?
            .preview_cached(reference).map_err(|error| error.to_string()),
        Origin::Installed { selected, key } => {
            let request = serde_json::to_vec(&serde_json::json!({
                "identity": selected.identity, "file_key": key, "max_bytes": MAX_DEFINITION_BYTES,
                "expected_current": selected.activation,
            })).map_err(|error| error.to_string())?;
            let response = manager(&["dataset", "acquire", "--request-stdin", "--json"], Some(&request), MAX_RESPONSE)?;
            let (reference, bytes, provenance) = verify_acquisition(selected, key, &response)?;
            Preview::verified(reference, &bytes, provenance).map_err(|error| error.to_string())
        }
    }
}

pub(crate) fn save(captured: &mut Capture, preview: &Preview) -> Result<Option<String>, String> {
    if captured.store.is_none() {
        captured.target.initialize()?;
        let store = CardDesignStore::new(&captured.target.resolved).map_err(|error| error.to_string())?;
        let selection = store.capture();
        captured.store = Some(store);
        captured.selection = Some(selection);
    }
    let store = captured.store.as_ref().ok_or("Card design profile is unavailable")?;
    match store.save(preview) {
        Ok(result) => {
            captured.selection = Some(result.capture);
            Ok(result.cache_warning.map(|error| error.to_string()))
        }
        Err(error) => {
            captured.selection = Some(store.capture());
            Err(error.to_string())
        }
    }
}

fn requested(captured: &Capture, reference: &PackageRef) -> bool {
    matches!(captured.requested(), Some(Selection::Imported { reference: old }) if old == reference)
}
fn display_identity(reference: &PackageRef) -> String {
    format!("{} {} · {}", reference.package, reference.version, reference.build)
}
fn prefixed(value: &str) -> String {
    format!("sha256:{value}")
}
fn reference(selected: &Selected, key: &str, digest: &str) -> Result<PackageRef, String> {
    let reference = PackageRef {
        package: selected.identity.package.clone(), version: selected.identity.version.clone(), build: selected.identity.build.clone(),
        manifest_digest: prefixed(&selected.identity.manifest_sha256), logical_key: key.into(), definition_digest: prefixed(digest),
        renderer_abi: match selected.descriptor.schema_version.as_str() {
            CARD_DATA_SCHEMA => CARD_RENDERER_ABI,
            lib_presentation::cards::CARD_PACK_SCHEMA_V2 => lib_presentation::cards::CARD_RENDERER_ABI_V2,
            lib_presentation::cards::CARD_PACK_SCHEMA_V3 => lib_presentation::cards::CARD_RENDERER_ABI_V3,
            _ => return Err("Unsupported card package schema".into()),
        }.into(),
    };
    reference.validate().map_err(|error| error.to_string())?;
    Ok(reference)
}
fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8], limit: usize) -> Result<T, String> {
    if bytes.len() > limit { return Err("Package manager response exceeds its size limit".into()); }
    let value = lib_presentation::strict_json::decode(bytes, limit).map_err(|error| error.to_string())?;
    serde_json::from_value(value).map_err(|_| "Package manager returned an unsupported DATA response".into())
}
fn manager_catalog() -> Result<SupplyCatalog, String> {
    let bytes = manager(&["dataset", "list", "--json"], None, MAX_CATALOG)?;
    decode(&bytes, MAX_CATALOG)
}
fn verify_acquisition(selected: &Selected, key: &str, response: &[u8]) -> Result<(PackageRef, Vec<u8>, ImportProvenance), String> {
    let acquired: Acquisition = decode(response, MAX_RESPONSE)?;
    if acquired.bytes > MAX_DEFINITION_BYTES as u64 {
        return Err("Card definition size or digest disagrees with its installed descriptor".into());
    }
    let bytes = STANDARD.decode(acquired.content_base64).map_err(|_| "Card definition encoding is invalid")?;
    if bytes.len() as u64 != acquired.bytes || revision(&bytes) != prefixed(&acquired.sha256) {
        return Err("Card definition bytes failed verification".into());
    }
    let reference = reference(selected, key, &acquired.sha256)?;
    let provenance = ImportProvenance {
        archive_digest: Some(prefixed(&acquired.descriptor.archive_sha256)),
        activation: Some(acquired.activation.generation.to_string()), manager_scope: Some("openclis.dataset-acquisition.v1".into()),
    };
    Ok((reference, bytes, provenance))
}

#[cfg(unix)]
fn manager(args: &[&str], request: Option<&[u8]>, limit: usize) -> Result<Vec<u8>, String> {
    use std::{io::{Read, Write}, os::unix::process::CommandExt, process::{Command, Stdio}, time::{Duration, Instant}};
    let mut child = Command::new("openclis").args(args).stdin(if request.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0).spawn()
        .map_err(|_| "OpenCLIs DATA inventory could not start; saved designs remain available")?;
    let result = (|| {
        if let Some(request) = request {
            let mut input = child.stdin.take().ok_or("Card acquisition input is unavailable")?;
            input.write_all(request).map_err(|_| "Card acquisition request could not be sent")?;
        }
        let mut output = child.stdout.take().ok_or("Card acquisition output is unavailable")?;
        let flags = rustix::fs::fcntl_getfl(&output).map_err(|_| "Card acquisition pipe is unavailable")?;
        rustix::fs::fcntl_setfl(&output, flags | rustix::fs::OFlags::NONBLOCK).map_err(|_| "Card acquisition pipe is unavailable")?;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut bytes = Vec::new();
        let mut eof = false;
        loop {
            let mut buffer = [0; 8192];
            match output.read(&mut buffer) {
                Ok(0) => eof = true,
                Ok(count) => {
                    if bytes.len().saturating_add(count) > limit { return Err("OpenCLIs DATA response exceeds its size limit".into()); }
                    bytes.extend_from_slice(&buffer[..count]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {},
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err("OpenCLIs DATA response could not be read".into()),
            }
            if let Some(status) = child.try_wait().map_err(|_| "OpenCLIs DATA process is unavailable")? {
                if !status.success() { return Err("OpenCLIs DATA query failed; refresh or update OpenCLIs (0.4.63+)".into()); }
                if eof { return Ok(bytes); }
            }
            if Instant::now() >= deadline { return Err("OpenCLIs DATA query timed out".into()); }
            std::thread::sleep(Duration::from_millis(5));
        }
    })();
    if result.is_err() && matches!(child.try_wait(), Ok(None)) {
        let _ = nix::sys::signal::killpg(nix::unistd::Pid::from_raw(child.id() as i32), nix::sys::signal::Signal::SIGKILL);
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}
#[cfg(not(unix))]
fn manager(_: &[&str], _: Option<&[u8]>, _: usize) -> Result<Vec<u8>, String> {
    Err("Installed card package acquisition is unavailable on this platform; saved designs remain available".into())
}

