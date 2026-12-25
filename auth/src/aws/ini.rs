use super::{AwsCredentialError, AwsCredentialIo, AwsCredentialPolicy};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(super) type Profile = BTreeMap<String, String>;

#[derive(Default)]
pub(super) struct Profiles {
    sections: BTreeMap<String, Profile>,
}

impl Profiles {
    pub(super) fn load(
        io: &dyn AwsCredentialIo,
        policy: &AwsCredentialPolicy,
    ) -> Result<Self, AwsCredentialError> {
        let credentials_path = configured_path(
            io,
            "AWS_SHARED_CREDENTIALS_FILE",
            ".aws/credentials",
        )?;
        let config_path = configured_path(io, "AWS_CONFIG_FILE", ".aws/config")?;

        let credentials = read_document(io, credentials_path.as_deref(), policy)?;
        let config = read_document(io, config_path.as_deref(), policy)?;
        let mut sections = BTreeMap::<String, Profile>::new();

        if let Some(config) = config {
            for (section, values) in parse_ini(&config, policy)? {
                let canonical = if section == "default" {
                    Some("default".to_string())
                } else {
                    section.strip_prefix("profile ").map(str::to_string)
                };
                if let Some(name) = canonical {
                    sections.entry(name).or_default().extend(values);
                }
            }
        }
        if let Some(credentials) = credentials {
            for (section, values) in parse_ini(&credentials, policy)? {
                sections.entry(section).or_default().extend(values);
            }
        }
        Ok(Self { sections })
    }

    pub(super) fn get(&self, name: &str) -> Option<&Profile> {
        self.sections.get(name)
    }
}

fn configured_path(
    io: &dyn AwsCredentialIo,
    variable: &str,
    default_suffix: &str,
) -> Result<Option<PathBuf>, AwsCredentialError> {
    if let Some(raw) = io.env(variable).filter(|value| !value.is_empty()) {
        validate_path_text(&raw)?;
        return expand_home(io, &raw).map(Some);
    }
    let Some(home) = io.env("HOME").filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    validate_path_text(&home)?;
    Ok(Some(PathBuf::from(home).join(default_suffix)))
}

fn expand_home(
    io: &dyn AwsCredentialIo,
    raw: &str,
) -> Result<PathBuf, AwsCredentialError> {
    if raw == "~" || raw.starts_with("~/") {
        let home = io
            .env("HOME")
            .filter(|value| !value.is_empty())
            .ok_or(AwsCredentialError::invalid("AWS home is unavailable"))?;
        validate_path_text(&home)?;
        return Ok(if raw == "~" {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(&raw[2..])
        });
    }
    Ok(PathBuf::from(raw))
}

fn validate_path_text(raw: &str) -> Result<(), AwsCredentialError> {
    if raw.len() > 4096
        || raw.trim() != raw
        || raw
            .bytes()
            .any(|byte| byte == 0 || byte == b'\n' || byte == b'\r')
    {
        return Err(AwsCredentialError::invalid("invalid AWS credential path"));
    }
    Ok(())
}

fn read_document(
    io: &dyn AwsCredentialIo,
    path: Option<&Path>,
    policy: &AwsCredentialPolicy,
) -> Result<Option<String>, AwsCredentialError> {
    let Some(path) = path else {
        return Ok(None);
    };
    let Some(bytes) = io.read_file(path, policy.max_ini_bytes)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes)
        .map_err(|_| AwsCredentialError::invalid("AWS profile file is not UTF-8"))?;
    Ok(Some(text))
}

fn parse_ini(
    text: &str,
    policy: &AwsCredentialPolicy,
) -> Result<BTreeMap<String, Profile>, AwsCredentialError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut sections = BTreeMap::<String, Profile>::new();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        if raw.len() > policy.max_ini_line_bytes {
            return Err(AwsCredentialError::limited("AWS profile line is too large"));
        }
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            let Some(section) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']'))
            else {
                return Err(AwsCredentialError::invalid("malformed AWS profile section"));
            };
            let section = section.trim();
            if section.is_empty()
                || section.len() > 256
                || section.bytes().any(|byte| byte.is_ascii_control())
            {
                return Err(AwsCredentialError::invalid("invalid AWS profile section"));
            }
            sections.entry(section.to_string()).or_default();
            current = Some(section.to_string());
            continue;
        }

        let Some(section) = current.as_ref() else {
            return Err(AwsCredentialError::invalid(
                "AWS profile property appears before a section",
            ));
        };
        let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(':')) else {
            return Err(AwsCredentialError::invalid("malformed AWS profile property"));
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || value.len() > policy.max_profile_value_bytes
            || value.bytes().any(|byte| byte == 0 || byte == b'\r' || byte == b'\n')
        {
            return Err(AwsCredentialError::invalid("invalid AWS profile property"));
        }
        let values = sections
            .get_mut(section)
            .ok_or(AwsCredentialError::invalid(
                "AWS profile section state is invalid",
            ))?;
        values.insert(key, value.to_string());
    }
    Ok(sections)
}

