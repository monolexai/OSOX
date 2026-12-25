use serde_json::{Map, Value};
use std::{fs::{self, File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf}};

const ENGINE_LIMIT: usize = 64 * 1024;
const DISPLAY_LIMIT: usize = 512 * 1024;

pub fn load(agent_dir: &Path, display_path: &Path) -> Value {
    with_legacy_levels(engine(agent_dir).unwrap_or_else(|_| Value::Object(Map::new())), display_path)
}

pub fn problem(agent_dir: &Path) -> Option<String> {
    engine(agent_dir).err()
}

fn engine(agent_dir: &Path) -> Result<Value, String> {
    let path = agent_dir.join("engine-settings.json");
    read(&path, ENGINE_LIMIT).and_then(|raw| {
        let value: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}")).map_err(|error| error.to_string())?;
        if !value.is_object() { return Err("expected an object of settings".into()); }
        Ok(value)
    }).map_err(|error| format!("{} was not read: {error}", path.display()))
}

fn with_legacy_levels(mut value: Value, display_path: &Path) -> Value {
    if value.get("modelThinkingLevels").is_none() {
        if let Ok(Some(raw)) = read(display_path, DISPLAY_LIMIT) {
            if let Ok(legacy) = serde_json::from_str::<Value>(&raw) {
                if let Some(levels) = legacy.get("modelThinkingLevels").filter(|v| v.is_object()) {
                    value["modelThinkingLevels"] = levels.clone();
                }
            }
        }
    }
    value
}

pub fn visible(value: &Value) -> Value {
    let mut result = Map::new();
    for key in ["defaultProvider", "defaultModel", "defaultThinkingLevel", "modelThinkingLevels", "modelRoles",
        "fallbackChains", "nextMessagePrediction", "transport", "httpIdleTimeoutMs", "providerMaxOutputTokens", "skillPaths", "templatePaths",
        "autoRetryEnabled", "autoCompactionEnabled", "compaction", "steeringMode", "followUpMode", "accountPolicy", "authDispatchPolicy"] {
        if let Some(value) = value.get(key) { result.insert(key.into(), value.clone()); }
    }
    Value::Object(result)
}

pub fn save(agent_dir: &Path, display_path: &Path, updates: Map<String, Value>) -> Result<Value, String> {
    fs::create_dir_all(agent_dir).map_err(|error| error.to_string())?;
    let lease = OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(agent_dir.join("engine-settings.lock")).map_err(|error| error.to_string())?;
    lease.lock().map_err(|error| error.to_string())?;
    let mut value = with_legacy_levels(engine(agent_dir)?, display_path);
    value.as_object_mut().unwrap().extend(updates);
    let bytes = serde_json::to_vec_pretty(&value).map_err(|error| error.to_string())?;
    if bytes.len() > ENGINE_LIMIT { return Err("engine settings exceed 64 KiB".into()); }
    let temporary = agent_dir.join(format!(".engine-settings-{}.tmp", uuid::Uuid::new_v4()));
    let _cleanup = Temporary(temporary.clone());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary).map_err(|error| error.to_string())?;
    file.write_all(&bytes).and_then(|()| file.write_all(b"\n")).and_then(|()| file.sync_all())
        .map_err(|error| error.to_string())?;
    fs::rename(&temporary, agent_dir.join("engine-settings.json")).map_err(|error| error.to_string())?;
    #[cfg(unix)] File::open(agent_dir).and_then(|file| file.sync_all()).map_err(|error| error.to_string())?;
    Ok(value)
}

pub fn default_pair(saved: &Value) -> Option<(String, String)> {
    let provider = saved.get("defaultProvider")?.as_str().filter(|value| !value.is_empty())?;
    let model = saved.get("defaultModel")?.as_str().filter(|value| !value.is_empty())?;
    Some((provider.to_owned(), model.to_owned()))
}

pub fn default_thinking(saved: &Value) -> Option<String> {
    saved.get("defaultThinkingLevel")?.as_str().filter(|value| !value.is_empty()).map(str::to_owned)
}

pub fn output_limit(saved: &Value, provider: &str, requested: Option<u32>) -> Option<u32> {
    let configured = saved["providerMaxOutputTokens"].get(provider).and_then(Value::as_u64)
        .and_then(|limit| u32::try_from(limit).ok()).filter(|limit| *limit > 0);
    configured.into_iter().chain(requested).min()
}

pub fn model_thinking(saved: &Value, provider: &str, model: &str) -> Option<Value> {
    saved.get("modelThinkingLevels")?.get(format!("{provider}/{model}")).filter(|value| !value.is_null()).cloned()
}

fn read(path: &Path, limit: usize) -> Result<Option<String>, String> {
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Ok(None),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !file.metadata().map_err(|error| error.to_string())?.is_file() { return Ok(None); }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() > limit { return Err(format!("larger than {} KiB", limit / 1024)); }
    let text = String::from_utf8(bytes).map_err(|_| "not UTF-8 text")?;
    Ok(Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned()))
}

struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
}

