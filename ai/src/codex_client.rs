use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const MODELS_ENDPOINT: &str = "https://chatgpt.com/backend-api/codex/models";
const RELEASE_ENDPOINT: &str = "https://api.github.com/repos/openai/codex/releases/latest";
const DEADLINE: Duration = Duration::from_secs(4);
const INTERVAL: Duration = Duration::from_secs(60);
const RETRY_INTERVAL: Duration = Duration::from_secs(2);
const MAX_RELEASE_BYTES: u64 = 1024 * 1024;
const HINT_FILE: &str = "codex-compatibility.json";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub version: String,
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

#[derive(Default)]
struct Observation {
    candidate: Option<String>,
    checked: Option<Instant>,
    error: Option<String>,
}

static OBSERVED: OnceLock<Mutex<Observation>> = OnceLock::new();
static FETCHING: Mutex<()> = Mutex::new(());

fn number(value: &str) -> Option<[u32; 3]> {
    if value.len() > 64 { return None; }
    let mut parts = value.split('.');
    let mut result = [0; 3];
    for part in &mut result {
        let text = parts.next()?;
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) { return None; }
        *part = text.parse().ok()?;
    }
    if parts.next().is_some() { None } else { Some(result) }
}

pub fn valid_version(value: &str) -> bool { number(value).is_some() }

pub fn is_older(candidate: &str, floor: &str) -> bool {
    match (number(candidate), number(floor)) {
        (Some(candidate), Some(floor)) => candidate < floor,
        _ => false,
    }
}

fn greatest(a: Option<&str>, b: Option<&str>) -> Option<String> {
    [a, b].into_iter().flatten().filter(|v| valid_version(v))
        .max_by_key(|v| number(v)).map(str::to_owned)
}

fn choose(observed: &Observation, validated: Option<&str>) -> Version {
    let version = greatest(observed.candidate.as_deref(), validated);
    let source = match version.as_deref() {
        None => "unavailable",
        Some(value) if validated == Some(value) => "validated_catalog",
        Some(_) => "official_release",
    };
    Version { version: version.unwrap_or_default(), source, diagnostic: observed.error.clone() }
}

pub fn current(validated: Option<&str>) -> Version {
    choose(&OBSERVED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()), validated)
}

pub fn current_in(agent_dir: &Path, validated: Option<&str>) -> Version {
    current(greatest(validated, remembered(agent_dir).as_deref()).as_deref())
}

pub fn refresh_in(agent_dir: &Path, validated: Option<&str>) -> Version {
    refresh(greatest(validated, remembered(agent_dir).as_deref()).as_deref())
}

pub fn refresh(validated: Option<&str>) -> Version {
    let Ok(_fetching) = FETCHING.try_lock() else { return current(validated); };
    let due = {
        let observed = OBSERVED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        observed.checked.is_none_or(|checked| checked.elapsed() >= if observed.error.is_some() { RETRY_INTERVAL } else { INTERVAL })
    };
    if due {
        let reply = fetch_release();
        let mut observed = OBSERVED.get().expect("initialized observation").lock().unwrap_or_else(|e| e.into_inner());
        observe(&mut observed, reply);
    }
    current(validated)
}

fn observe(observed: &mut Observation, reply: Result<String, String>) {
    observed.checked = Some(Instant::now());
    match reply {
        Ok(candidate) => {
            observed.error = observed.candidate.as_deref().filter(|old| is_older(&candidate, old))
                .map(|_| "Official release metadata moved backwards; retained the newer candidate".into());
            observed.candidate = greatest(observed.candidate.as_deref(), Some(&candidate));
        }
        Err(error) => observed.error = Some(error),
    }
}

fn parse_release(bytes: &[u8]) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Release { tag_name: String, draft: bool, prerelease: bool }
    if bytes.len() as u64 > MAX_RELEASE_BYTES { return Err("Codex release metadata exceeds its size limit".into()); }
    let release: Release = serde_json::from_slice(bytes).map_err(|_| "Invalid Codex release metadata")?;
    let version = release.tag_name.strip_prefix("rust-v").filter(|v| valid_version(v))
        .ok_or("Unsupported Codex release tag")?;
    if release.draft || release.prerelease { return Err("Codex release metadata is not a stable release".into()); }
    Ok(version.to_owned())
}

fn fetch_release() -> Result<String, String> {
    fetch_release_at(RELEASE_ENDPOINT, DEADLINE)
}

fn fetch_release_at(endpoint: &str, deadline: Duration) -> Result<String, String> {
    let builder = ureq::AgentBuilder::new().redirects(0).timeout(deadline)
        .timeout_connect(deadline).timeout_read(deadline).timeout_write(deadline);
    #[cfg(any(target_os = "macos", windows))]
    let builder = builder.tls_connector(std::sync::Arc::new(ureq::native_tls::TlsConnector::new()
        .map_err(|_| "Codex release metadata TLS initialization failed")?));
    let response = builder.build().get(endpoint)
        .set("Accept", "application/vnd.github+json").set("User-Agent", "ox-model-discovery")
        .call().map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("Codex release metadata HTTP {code}"),
            ureq::Error::Transport(error) => format!("Codex release metadata transport failed: {:?}", error.kind()),
        })?;
    if response.status() != 200 { return Err("Unexpected Codex release metadata status".into()); }
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_RELEASE_BYTES + 1).read_to_end(&mut bytes)
        .map_err(|_| "Codex release metadata read failed")?;
    parse_release(&bytes)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hint { schema_version: u32, version: String }

fn open_regular(path: &Path, write: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(write).create(write).truncate(false);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NONBLOCK);
    }
    options.open(path)
}

fn read_hint(agent_dir: &Path) -> std::io::Result<Option<String>> {
    let file = match open_regular(&agent_dir.join(HINT_FILE), false) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    let hint = serde_json::from_slice::<Hint>(&bytes).ok();
    hint.map(|hint| Some(hint.version))
        .ok_or_else(|| std::io::Error::other("Unsupported or corrupt Codex compatibility hint; retained existing data"))
}

pub fn remembered(agent_dir: &Path) -> Option<String> { read_hint(agent_dir).ok().flatten() }

pub fn remember_validated(agent_dir: &Path, version: &str) -> Result<(), String> {
    std::fs::create_dir_all(agent_dir).map_err(|e| e.to_string())?;
    let lock = open_regular(&agent_dir.join("codex-compatibility.lock"), true).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(&Hint { schema_version: 1, version: version.into() }).map_err(|e| e.to_string())?;
    let temporary = agent_dir.join(format!(".codex-compatibility-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)] {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, agent_dir.join(HINT_FILE))
    })();
    if result.is_err() { let _ = std::fs::remove_file(&temporary); }
    result.map_err(|e| e.to_string())
}

