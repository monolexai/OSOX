use lib_presentation::workzone::{self, LayoutMode, LayoutSpec, PackRef, Selection, WorkzonePack};
use lib_presentation_store::{JsonStore, Observation};
use std::{collections::BTreeMap, fs::File, io::Read, path::{Path, PathBuf}};

const IMPORT_SCHEMA: &str = "monolex.workzone-imports.v1";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ImportedPack {
    package: String,
    version: String,
    build: String,
    manifest_sha256: String,
    definition_sha256: String,
    definition: String,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Imports {
    schema: String,
    packs: Vec<ImportedPack>,
}

#[derive(Clone, Debug)]
pub struct RegisteredPack {
    pub pack: WorkzonePack,
    pub reference: PackRef,
    pub source: String,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    logical_settings: PathBuf,
    binding: Option<ProfileBinding>,
    store: JsonStore,
    observed: Option<Observation>,
    requested: Option<String>,
    choices: Vec<RegisteredPack>,
    effective: WorkzonePack,
    diagnostics: Vec<String>,
}

impl Snapshot {
    pub fn builtin_default() -> Self {
        let choices = builtin_choices();
        Self { logical_settings: PathBuf::new(), binding: None, store: JsonStore::new(PathBuf::new()), observed: None,
            requested: None, effective: choices[0].pack.clone(), choices, diagnostics: Vec::new() }
    }
    pub fn effective(&self) -> &WorkzonePack { &self.effective }
    pub fn layout(&self, mode: LayoutMode) -> &LayoutSpec { self.effective.layout(mode) }
    pub fn default_mode(&self) -> LayoutMode { self.effective.default_mode }
    pub fn choices(&self) -> &[RegisteredPack] { &self.choices }
    pub fn requested(&self) -> Option<&str> { self.requested.as_deref() }
    pub fn diagnostics(&self) -> &[String] { &self.diagnostics }
    pub fn writable(&self) -> bool { self.observed.is_some() }
    pub fn selection_path(&self) -> &Path { self.store.path() }
    pub fn revision(&self) -> Option<&str> { self.observed.as_ref().map(|observed| observed.revision.as_str()) }

    pub fn preview(&self, reference: &PackRef) -> Result<Self, String> {
        let choice = self.choices.iter().find(|choice| &choice.reference == reference)
            .ok_or("Workzone preview is no longer in the captured inventory")?;
        let mut preview = self.clone();
        preview.effective = choice.pack.clone();
        Ok(preview)
    }

    pub(crate) fn import(&self, installed: &crate::data_packs::Installed) -> Result<Self, String> {
        let bytes = crate::data_packs::acquire(installed, workzone::MAX_PACK_BYTES)?;
        let record = ImportedPack {
            package: installed.identity.package.clone(), version: installed.identity.version.clone(),
            build: installed.identity.build.clone(), manifest_sha256: installed.identity.manifest_sha256.clone(),
            definition_sha256: lib_presentation::revision(&bytes),
            definition: String::from_utf8(bytes).map_err(|_| "Workzone definition must be UTF-8")?,
        };
        self.import_record(record)
    }

    fn import_record(&self, record: ImportedPack) -> Result<Self, String> {
        validate_import(&record)?;
        let binding = self.binding.as_ref().ok_or("Workzone profile was not captured")?;
        let store = JsonStore::new(binding.physical_parent.join("workzone-imports.json"));
        let observed = read_document(store.path(), lib_presentation::MAX_DOCUMENT_BYTES)?;
        let mut imports = match &observed.document {
            Some(value) => decode_imports(value)?,
            None => Imports { schema: IMPORT_SCHEMA.into(), packs: Vec::new() },
        };
        if imports.packs.iter().any(|prior| prior.definition_sha256 == record.definition_sha256
            && prior.package == record.package && prior.version == record.version
            && prior.build == record.build && prior.manifest_sha256 == record.manifest_sha256) {
            return Ok(capture_at(self.logical_settings.clone()));
        }
        imports.packs.push(record);
        let proposed = serde_json::to_value(imports).map_err(|error| error.to_string())?;
        store.commit_atomic(&observed, &proposed, &[""]).map_err(|error| error.to_string())?;
        Ok(capture_at(self.logical_settings.clone()))
    }

    pub fn save(&self, reference: &PackRef) -> Result<Self, String> {
        let observed = self.observed.as_ref().ok_or("Workzone selection is using a read fallback; repair and reload it before saving")?;
        let selection = Selection::new(reference);
        let proposed = serde_json::to_value(selection).map_err(|error| error.to_string())?;
        self.store.commit(observed, &proposed).map_err(|error| error.to_string())?;
        Ok(capture_at(self.logical_settings.clone()))
    }
}

pub fn capture() -> Snapshot { capture_at(crate::settings::settings_path()) }

pub fn capture_at(logical_settings: PathBuf) -> Snapshot {
    let mut snapshot = Snapshot::builtin_default();
    snapshot.logical_settings = logical_settings.clone();
    let binding = match ProfileBinding::capture(&logical_settings) {
        Ok(binding) => binding,
        Err(error) => { snapshot.diagnostics.push(error); return snapshot; }
    };
    snapshot.store = JsonStore::new(binding.physical_parent.join("workzone-selection.json"));
    let directory = binding.physical_parent.join("workzone-packs");
    snapshot.binding = Some(binding);
    register_local(&directory, &mut snapshot.choices, &mut snapshot.diagnostics);
    register_imported(&snapshot.binding.as_ref().expect("captured binding").physical_parent.join("workzone-imports.json"),
        &mut snapshot.choices, &mut snapshot.diagnostics);
    match read_observation(snapshot.store.path()) {
        Ok(observed) => {
            match observed.document.as_ref() {
                None => snapshot.observed = Some(observed),
                Some(value) => {
                    snapshot.requested = value.get("selected").and_then(serde_json::Value::as_str).map(str::to_owned);
                    snapshot.observed = Some(observed);
                }
            }
        }
        Err(error) => snapshot.diagnostics.push(format!("{error}; Studio fallback, original selection retained")),
    }
    if let Some(requested) = &snapshot.requested {
        match snapshot.choices.iter().find(|choice| choice.reference.to_string() == *requested) {
            Some(choice) if snapshot.writable() => snapshot.effective = choice.pack.clone(),
            _ if snapshot.writable() => snapshot.diagnostics.push(format!(
                "Requested workzone pack {requested} is unavailable or changed; Studio fallback, requested identity retained")),
            _ => {}
        }
    }
    snapshot
}

#[derive(Clone, Debug)]
pub(crate) struct ProfileBinding {
    pub(crate) physical_parent: PathBuf,
}
impl ProfileBinding {
    pub(crate) fn capture(settings: &Path) -> Result<Self, String> {
        let parent = settings.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut ancestor = if parent.is_absolute() { parent.to_path_buf() }
            else { std::env::current_dir().map_err(|error| error.to_string())?.join(parent) };
        let mut missing = Vec::new();
        let anchor = loop {
            match ancestor.canonicalize() {
                Ok(path) => break path,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let name = ancestor.file_name().ok_or("Cannot bind workzone profile parent")?.to_os_string();
                    missing.push(name);
                    if !ancestor.pop() { return Err("Cannot bind workzone profile ancestor".into()); }
                }
                Err(error) => return Err(format!("{}: bind workzone profile: {error}", ancestor.display())),
            }
        };
        let mut physical_parent = anchor;
        for name in missing.into_iter().rev() { physical_parent.push(name); }
        Ok(Self { physical_parent })
    }
}

fn builtin_choices() -> Vec<RegisteredPack> {
    workzone::builtins().into_iter().map(|pack| RegisteredPack {
        reference: pack.reference(), pack, source: "Built-in".into(),
    }).collect()
}
fn read_observation(path: &Path) -> Result<Observation, String> {
    read_document(path, workzone::MAX_SELECTION_BYTES)
}
pub(crate) fn read_document(path: &Path, limit: usize) -> Result<Observation, String> {
    let Some(bytes) = read_regular(path, limit)? else {
        return Ok(Observation { revision: lib_presentation::revision(&[0]), document: None });
    };
    let value = lib_presentation::strict_json::decode(&bytes, limit)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut identity = vec![1]; identity.extend_from_slice(&bytes);
    Ok(Observation { revision: lib_presentation::revision(&identity), document: Some(value) })
}

fn validate_import(record: &ImportedPack) -> Result<WorkzonePack, String> {
    let pack = WorkzonePack::decode(record.definition.as_bytes()).map_err(|error| error.to_string())?;
    Ok(pack)
}
fn decode_imports(value: &serde_json::Value) -> Result<Imports, String> {
    let imports: Imports = serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    Ok(imports)
}
fn register_imported(path: &Path, choices: &mut Vec<RegisteredPack>, diagnostics: &mut Vec<String>) {
    let result = read_document(path, lib_presentation::MAX_DOCUMENT_BYTES).and_then(|observed| {
        observed.document.as_ref().map(decode_imports).transpose()
    });
    match result {
        Ok(Some(imports)) => for record in imports.packs {
            let pack = match WorkzonePack::decode(record.definition.as_bytes()) {
                Ok(pack) => pack,
                Err(error) => { diagnostics.push(format!("{}: {error}", path.display())); continue; }
            };
            let reference = pack.reference();
            if choices.iter().any(|choice| choice.reference == reference) { continue; }
            choices.push(RegisteredPack { pack, reference, source: format!(
                "OpenCLIs {}@{} · build {} · source {}", record.package, record.version,
                record.build, record.definition_sha256.get(..19).unwrap_or(&record.definition_sha256)) });
        },
        Ok(None) => {},
        Err(error) => diagnostics.push(format!("{}: {error}; imported layouts unavailable, original retained", path.display())),
    }
}

fn register_local(directory: &Path, choices: &mut Vec<RegisteredPack>, diagnostics: &mut Vec<String>) {
    let candidates = match directory_files(directory) {
        Ok(files) => files,
        Err(error) => { diagnostics.push(error); return; }
    };
    let mut local: BTreeMap<(String, String), RegisteredPack> = BTreeMap::new();
    for (path, bytes) in candidates {
        let result = bytes.and_then(|bytes| {
            WorkzonePack::decode(&bytes).map_err(|error| error.to_string())
        });
        match result {
            Ok(pack) => {
                let key = (pack.id.clone(), pack.version.clone());
                let reference = pack.reference();
                local.entry(key).or_insert(RegisteredPack { pack, reference, source: path.display().to_string() });
            }
            Err(error) => diagnostics.push(format!("{}: {error}", path.display())),
        }
    }
    choices.extend(local.into_iter().map(|(_, value)| value));
}

type Candidate = (PathBuf, Result<Vec<u8>, String>);

#[cfg(unix)]
fn directory_files(path: &Path) -> Result<Vec<Candidate>, String> {
    use std::os::unix::ffi::OsStringExt;
    let flags = rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC
        | rustix::fs::OFlags::NONBLOCK;
    let directory = match rustix::fs::open(path, flags | rustix::fs::OFlags::DIRECTORY, rustix::fs::Mode::empty()) {
        Ok(file) => File::from(file),
        Err(rustix::io::Errno::NOENT) => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: open workzone pack directory: {error}", path.display())),
    };
    let entries = rustix::fs::Dir::read_from(&directory)
        .map_err(|error| format!("{}: read workzone pack directory: {error}", path.display()))?;
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", path.display()))?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." { continue; }
        if name.ends_with(b".json") {
            names.push(std::ffi::OsString::from_vec(name.to_vec()));
        }
    }
    names.sort();
    Ok(names.into_iter().map(|name| {
        let full = path.join(&name);
        let bytes = rustix::fs::openat(&directory, name.as_os_str(), flags, rustix::fs::Mode::empty())
            .map(File::from).map_err(|error| format!("open regular pack: {error}"))
            .and_then(|file| read_file(file, workzone::MAX_PACK_BYTES));
        (full, bytes)
    }).collect())
}

#[cfg(not(unix))]
fn directory_files(path: &Path) -> Result<Vec<Candidate>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    let mut files = Vec::new();
    for entry in std::fs::read_dir(path).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().is_some_and(|extension| extension == "json") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files.into_iter().map(|path| {
        let bytes = read_regular(&path, workzone::MAX_PACK_BYTES).and_then(|bytes| bytes.ok_or("pack disappeared".into()));
        (path, bytes)
    }).collect())
}

fn read_regular(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    #[cfg(unix)]
    let opened = rustix::fs::open(path, rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC
        | rustix::fs::OFlags::NONBLOCK, rustix::fs::Mode::empty())
        .map(File::from).map_err(std::io::Error::from);
    #[cfg(not(unix))]
    let opened = File::open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    read_file(file, limit).map(Some).map_err(|error| format!("{}: {error}", path.display()))
}
fn read_file(mut file: File, limit: usize) -> Result<Vec<u8>, String> {
    let before = file.metadata().map_err(|error| error.to_string())?;
    if before.len() > limit as u64 { return Err(format!("file exceeds {limit} bytes")); }
    let mut bytes = Vec::new();
    (&mut file).take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err(format!("file exceeds {limit} bytes"));
    }
    Ok(bytes)
}

