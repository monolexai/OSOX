use super::Config;
use serde_json::{json, Map, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
};

fn default_decision(config: &Config) -> Result<bool, String> {
    let Some(text) = super::read(&config.display_settings_path())? else {
        return Ok(false);
    };
    let value: Value = serde_json::from_str(&text).map_err(|_| "invalid settings JSON")?;
    let settings = value.as_object().ok_or("settings must be an object")?;
    Ok(matches!(
        settings.get("defaultProjectTrust").and_then(Value::as_str),
        Some("always")
    ))
}

pub fn entries(config: &Config) -> Result<Map<String, Value>, String> {
    let Some(text) = super::read(&config.agent_dir.join("trust.json"))? else {
        return Ok(Map::new());
    };
    let value: Value = serde_json::from_str(&text).map_err(|_| "invalid trust store JSON")?;
    let entries = value.as_object().ok_or("trust store must be an object")?;
    Ok(entries.clone())
}

pub fn decision(cwd: &Path, config: &Config) -> Result<bool, String> {
    let entries = entries(config)?;
    let cwd = cwd.canonicalize().map_err(|e| e.to_string())?;
    for path in cwd.ancestors() {
        if let Some(value) = entries
            .get(path.to_string_lossy().as_ref())
            .and_then(Value::as_bool)
        {
            return Ok(value);
        }
    }
    default_decision(config)
}

pub fn set(cwd: &Path, config: &Config, choice: &str) -> Result<Value, String> {
    if !matches!(choice, "trust" | "trust-parent" | "untrust") {
        return Err("invalid trust choice".into());
    }
    let cwd = cwd.canonicalize().map_err(|e| e.to_string())?;
    let target = if choice == "trust-parent" {
        cwd.parent().ok_or("cwd has no parent")?
    } else {
        &cwd
    };
    fs::create_dir_all(&config.agent_dir).map_err(|e| e.to_string())?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(config.agent_dir.join("trust.lock"))
        .map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|_| "trust store is busy; retry the operation")?;
    let mut data = entries(config)?;
    if choice == "trust-parent" {
        data.remove(cwd.to_string_lossy().as_ref());
    }
    data.insert(
        target.to_string_lossy().into_owned(),
        json!(choice != "untrust"),
    );
    let bytes = serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?;
    let path = config.agent_dir.join("trust.json");
    let temporary = config
        .agent_dir
        .join(format!(".trust-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temporary, &path).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        File::open(&config.agent_dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(json!({"trusted":choice != "untrust","savedPath":target,"cwd":cwd,"trustFile":path}))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

