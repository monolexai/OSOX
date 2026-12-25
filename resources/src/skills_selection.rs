use crate::Config;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::PathBuf,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Selection {
    pub all_off: bool,
    pub disabled: Vec<String>,
    pub stacks: Vec<String>,
}

fn path(config: &Config) -> PathBuf {
    config.agent_dir.join("skill-settings.json")
}

impl Selection {
    pub fn load(config: &Config) -> Self {
        crate::read(&path(config))
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn lists(&self, name: &str, stacked: bool) -> bool {
        (!self.all_off || stacked) && !self.disabled.iter().any(|disabled| disabled == name)
    }

    pub fn save(&self, config: &Config) -> Result<(), String> {
        fs::create_dir_all(&config.agent_dir).map_err(|e| e.to_string())?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        let temporary = config
            .agent_dir
            .join(format!(".skill-settings-{}.tmp", uuid::Uuid::new_v4()));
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
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            fs::rename(&temporary, path(config)).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            File::open(&config.agent_dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|e| e.to_string())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}
