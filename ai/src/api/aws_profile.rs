use crate::error::Error;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwsKeys {
    pub access: String,
    pub secret: String,
    pub token: Option<String>,
    pub region: Option<String>,
}

pub fn keys_from_env_or_profile() -> Result<AwsKeys, Error> {
    if let (Some(access), Some(secret)) = (
        env_nonempty("AWS_ACCESS_KEY_ID"),
        env_nonempty("AWS_SECRET_ACCESS_KEY"),
    ) {
        return Ok(AwsKeys {
            access,
            secret,
            token: env_nonempty("AWS_SESSION_TOKEN"),
            region: env_nonempty("AWS_REGION").or_else(|| env_nonempty("AWS_DEFAULT_REGION")),
        });
    }
    let profile = env_nonempty("AWS_PROFILE").unwrap_or_else(|| "default".into());
    load_profile(&profile)
}

pub fn load_profile(name: &str) -> Result<AwsKeys, Error> {
    let creds = parse_ini(&read_optional(&aws_path("credentials"))?);
    let cfg = parse_ini(&read_optional(&aws_path("config"))?);
    let cred_sec = creds.get(name).ok_or_else(|| {
        Error::Usage(format!(
            "AWS profile [{name}] missing in ~/.aws/credentials"
        ))
    })?;
    let access = cred_sec
        .get("aws_access_key_id")
        .cloned()
        .ok_or_else(|| Error::Usage(format!("profile {name} missing aws_access_key_id")))?;
    let secret = cred_sec
        .get("aws_secret_access_key")
        .cloned()
        .ok_or_else(|| Error::Usage(format!("profile {name} missing aws_secret_access_key")))?;
    let token = cred_sec.get("aws_session_token").cloned();
    let cfg_name = if name == "default" {
        "default".to_string()
    } else {
        format!("profile {name}")
    };
    let region = cred_sec
        .get("region")
        .cloned()
        .or_else(|| cfg.get(&cfg_name).and_then(|s| s.get("region")).cloned())
        .or_else(|| env_nonempty("AWS_REGION"))
        .or_else(|| env_nonempty("AWS_DEFAULT_REGION"));
    Ok(AwsKeys {
        access,
        secret,
        token,
        region,
    })
}

pub fn parse_ini(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut cur = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            cur = sec.trim().to_string();
            out.entry(cur.clone()).or_default();
            continue;
        }
        if cur.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        out.entry(cur.clone())
            .or_default()
            .insert(k.trim().to_string(), v.trim().to_string());
    }
    out
}

fn aws_path(file: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".aws").join(file)
}

fn read_optional(p: &PathBuf) -> Result<String, Error> {
    if !p.is_file() {
        return Ok(String::new());
    }
    Ok(fs::read_to_string(p)?)
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

