pub(crate) mod codex;
pub mod load;
pub mod oauth_page;
mod openrouter;
mod xai;
#[cfg(feature="test-support")]
pub use xai::refresh_at as refresh_xai_at;

use crate::env::{env_api_key, env_keys};
use crate::error::Error;
use crate::http::now_ms;
use crate::store::{
    load_credential_at_root, load_credential_snapshot_with_lock, lock_refresh_at_root,
    replace_refreshed_with_lock, runtime_root, save_api_key, save_api_key_row, save_provider,
    OAuthCred, StoredCredential,
};
use crate::types::ModelAuth;
use std::collections::BTreeMap;
use std::path::Path;

pub struct OAuthFlow {
    pub id: &'static str,
    pub store_id: &'static str,
    pub name: &'static str,
    pub how: &'static str,
    pub key_fallback_base: Option<&'static str>,
    pub login: fn() -> Result<OAuthCred, Error>,
    pub refresh: fn(&OAuthCred) -> Result<OAuthCred, Error>,
    pub to_auth: fn(&OAuthCred) -> ModelAuth,
}

fn to_auth_bearer(c: &OAuthCred) -> ModelAuth {
    ModelAuth {
        api_key: Some(c.access.clone()),
        base_url: c.base_url.clone(),
        ..ModelAuth::default()
    }
}

fn xai_refresh(c: &OAuthCred) -> Result<OAuthCred, Error> {
    xai::refresh(&c.refresh)
}

fn codex_to_auth(c: &OAuthCred) -> ModelAuth {
    let mut headers = BTreeMap::new();
    if let Some(id) = c
        .account_id
        .clone()
        .or_else(|| codex::account_id(&c.access))
    {
        headers.insert("chatgpt-account-id".into(), id);
    }
    headers.insert("originator".into(), "ox".into());
    ModelAuth {
        api_key: Some(c.access.clone()),
        headers,
        base_url: Some("https://chatgpt.com/backend-api".into()),
    }
}
fn codex_refresh(c: &OAuthCred) -> Result<OAuthCred, Error> {
    codex::refresh(&c.refresh)
}
fn openrouter_refresh(c: &OAuthCred) -> Result<OAuthCred, Error> {
    openrouter::refresh(&c.refresh)
}

pub static FLOWS: &[OAuthFlow] = &[
    OAuthFlow {
        id: "xai",
        store_id: "xai",
        name: "xAI (Grok or X account)",
        how: "code",
        key_fallback_base: Some("https://api.x.ai/v1"),
        login: xai::login,
        refresh: xai_refresh,
        to_auth: to_auth_bearer,
    },
    OAuthFlow {
        id: "openai-codex",
        store_id: "openai-codex",
        name: "OpenAI Codex (ChatGPT account)",
        how: "browser",
        key_fallback_base: None,
        login: codex::login,
        refresh: codex_refresh,
        to_auth: codex_to_auth,
    },
    OAuthFlow {
        id: "openai-codex-device",
        store_id: "openai-codex",
        name: "OpenAI Codex (ChatGPT account, by code)",
        how: "code",
        key_fallback_base: None,
        login: codex::login_device,
        refresh: codex_refresh,
        to_auth: codex_to_auth,
    },
    OAuthFlow {
        id: "openrouter",
        store_id: "openrouter",
        name: "OpenRouter",
        how: "browser",
        key_fallback_base: None,
        login: openrouter::login,
        refresh: openrouter_refresh,
        to_auth: to_auth_bearer,
    },
];

pub const OAUTH_PROVIDERS: &[&str] = &[
    "xai",
    "openai-codex",
    "openai-codex-device",
    "openrouter",
];

pub fn flow(id: &str) -> Option<&'static OAuthFlow> {
    FLOWS.iter().find(|f| f.id == id)
}

#[must_use]
pub fn stored_label(id: &str) -> String {
    crate::env::company(id).map(|(name, _)| name)
        .or_else(|| account_label(id)).map(str::to_string)
        .or_else(|| crate::servers::server(id).map(|server| server.name))
        .unwrap_or_else(|| id.to_string())
}

fn account_label(id: &str) -> Option<&'static str> {
    FLOWS.iter().find(|flow| flow.store_id == id || flow.id == id).map(|flow| flow.name)
}

pub fn list_stored() -> Result<Vec<LoginRow>, Error> {
    let servers = crate::servers::servers();
    let mut rows: Vec<LoginRow> = crate::store::list_stored_kinds()?
        .into_iter()
        .map(|(id, kind)| {
            let account = (kind == "oauth").then(|| account_label(&id)).flatten();
            let name = account.map_or_else(|| stored_label(&id), str::to_string);
            let how = if servers.iter().any(|server| server.id == id && !server.listed()) { "address" } else { "" };
            LoginRow { id, name, kind, how, ..Default::default() }
        })
        .collect();
    rows.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    Ok(rows)
}

#[must_use]
pub fn labels_for_stored_ids(ids: &[String]) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = ids
        .iter()
        .map(|id| (id.clone(), stored_label(id)))
        .collect();
    rows.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
    rows
}

#[derive(Clone, Debug, Default)]
pub struct LoginRow {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub how: &'static str,
    pub state: &'static str,
    pub variable: String,
    pub page: String,
    pub address: String,
    pub models: String,
    pub server_status: &'static str,
}

impl LoginRow {
    #[must_use]
    pub fn line(&self) -> String {
        let row = format!("{}\t{}\t{}", self.id, self.name, self.kind);
        if !details_wanted() {
            return row;
        }
        format!("{row}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", self.how, self.state, self.variable, self.page, self.address, self.models, self.server_status)
    }
}

fn details_wanted() -> bool {
    std::env::var_os("OX_AUTH_LOGIN_DETAILS").is_some()
}

#[must_use]
pub fn login_provider_rows() -> Vec<LoginRow> {
    let stored = crate::store::list_stored_kinds().unwrap_or_else(|error| {
        eprintln!("Stored credentials could not be listed: {error}");
        Vec::new()
    });
    let mut rows: Vec<LoginRow> = FLOWS
        .iter()
        .map(|flow| LoginRow {
            id: flow.id.into(),
            name: flow.name.into(),
            kind: "oauth",
            how: flow.how,
            state: if stored.iter().any(|(id, kind)| id == flow.id && *kind == "oauth") { "saved" } else { "" },
            ..Default::default()
        })
        .collect();
    for id in crate::env::env_provider_ids() {
        let asks = matches!(*id, "amazon-bedrock" | "google-vertex");
        rows.push(LoginRow {
            id: (*id).into(),
            name: stored_label(id),
            kind: "api_key",
            how: if asks { "terminal" } else { "key" },
            state: if env_api_key(id).is_some() { "environment" }
                else if stored.iter().any(|(stored, kind)| stored == id && *kind == "api_key") { "saved" }
                else { "" },
            variable: env_keys(id).first().copied().unwrap_or_default().into(),
            page: crate::env::company(id).map(|(_, page)| page).unwrap_or_default().into(),
            ..Default::default()
        });
    }
    if details_wanted() { rows.extend(server_rows()); }
    rows.sort_by(|a, b| {
        a.name.to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then(a.kind.cmp(b.kind))
            .then(a.id.cmp(&b.id))
    });
    rows
}

fn server_rows() -> Vec<LoginRow> {
    let saved = crate::servers::servers();
    let observed = crate::servers::observations();
    let mut rows: Vec<LoginRow> = crate::servers::LOCAL.iter()
        .filter(|local| !saved.iter().any(|server| server.id == local.id))
        .map(|local| LoginRow {
            id: local.id.into(),
            name: local.name.into(),
            kind: "server",
            how: "address",
            state: if observed.get(local.id)==Some(&"Running") { "running" } else { "" },
            server_status: observed.get(local.id).copied().unwrap_or(""),
            page: local.start.into(),
            address: local.address(),
            ..Default::default()
        }).collect();
    rows.extend(saved.into_iter().map(|server| LoginRow {
        how: if server.listed() { "key" } else { "address" },
        kind: if server.listed() { "api_key" } else { "server" },
        state: server.state(),
        server_status: crate::servers::local(&server.id).filter(|local|local.address()==server.address)
            .and_then(|local|observed.get(local.id).copied()).unwrap_or(""),
        page: crate::servers::local(&server.id).map(|local| local.start).unwrap_or_default().into(),
        id: server.id,
        name: server.name,
        variable: server.variable,
        address: server.address,
        ..Default::default()
    }));
    rows
}

pub fn login(provider: &str) -> Result<(), Error> {
    login_kind(provider, false)
}

pub fn login_kind(provider: &str, api_key: bool) -> Result<(), Error> {
    let destination = save_login(provider, api_key)?;
    record_login_destination(&destination);
    Ok(())
}

fn record_login_destination(destination: &str) {
    let Some(path) = std::env::var_os("OX_AUTH_LOGIN_RECEIPT") else { return };
    if let Ok(file) = std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        let _ = serde_json::to_writer(file, destination);
    }
}

fn login_destination(root: &Path) -> String {
    let path = root.join("auth.json");
    if crate::keyring_store::selected() {
        format!("native keyring for {}", path.display())
    } else {
        path.display().to_string()
    }
}

fn save_login(provider: &str, api_key: bool) -> Result<String, Error> {
    if provider == "google-vertex" {
        return login_vertex();
    }
    if provider == "amazon-bedrock" {
        return login_bedrock();
    }
    if !api_key {
        if let Some(f) = flow(provider) {
            let cred = (f.login)()?;
            let root = save_provider(f.store_id, &cred)?;
            let destination = login_destination(&root);
            eprintln!("ok stored {destination} ({})", f.store_id);
            return Ok(destination);
        }
    }
    if !env_keys(provider).is_empty() {
        let key = crate::interaction::prompt_secret(&format!("Enter {} API key (hidden):", stored_label(provider)))?;
        let root = save_api_key(provider, &key)?;
        let destination = login_destination(&root);
        eprintln!("ok stored api_key {provider} in {destination}");
        return Ok(destination);
    }
    Err(Error::Usage(format!(
        "no login for {provider}; oauth: {}",
        OAUTH_PROVIDERS.join(", ")
    )))
}

fn login_vertex() -> Result<String, Error> {
    let i = crate::interaction::prompt_select(
        "Select Google Vertex AI authentication method:",
        &[
            "Google Cloud API key",
            "Application Default Credentials",
            "Service account credentials file",
        ],
    )?;
    let root = match i {
        0 => {
            let key = crate::interaction::prompt_secret("Enter Google Cloud API key (hidden):")?;
            save_api_key("google-vertex", &key)?
        }
        1 => {
            eprintln!("Run `gcloud auth application-default login`, then project and location.");
            let mut env = BTreeMap::new();
            env.insert(
                "GOOGLE_CLOUD_PROJECT".into(),
                crate::interaction::prompt_line("Enter Google Cloud project ID:")?,
            );
            env.insert(
                "GOOGLE_CLOUD_LOCATION".into(),
                crate::interaction::prompt_line("Enter Google Cloud location:")?,
            );
            save_api_key_row("google-vertex", None, env)?
        }
        _ => {
            let mut env = BTreeMap::new();
            env.insert(
                "GOOGLE_CLOUD_PROJECT".into(),
                crate::interaction::prompt_line("Enter Google Cloud project ID:")?,
            );
            env.insert(
                "GOOGLE_CLOUD_LOCATION".into(),
                crate::interaction::prompt_line("Enter Google Cloud location:")?,
            );
            env.insert(
                "GOOGLE_APPLICATION_CREDENTIALS".into(),
                crate::interaction::prompt_line("Enter service account credentials file path:")?,
            );
            save_api_key_row("google-vertex", None, env)?
        }
    };
    let destination = login_destination(&root);
    eprintln!("ok stored google-vertex in {destination}");
    Ok(destination)
}

fn login_bedrock() -> Result<String, Error> {
    let i = crate::interaction::prompt_select(
        "Select Amazon Bedrock authentication method:",
        &[
            "Bearer token",
            "AWS profile",
            "Existing AWS credential chain",
        ],
    )?;
    let root = match i {
        0 => {
            let key = crate::interaction::prompt_secret("Enter Amazon Bedrock bearer token (hidden):")?;
            save_api_key("amazon-bedrock", &key)?
        }
        1 => {
            let mut env = BTreeMap::new();
            env.insert(
                "AWS_PROFILE".into(),
                crate::interaction::prompt_line("Enter AWS profile name:")?,
            );
            save_api_key_row("amazon-bedrock", None, env)?
        }
        _ => {
            eprintln!("Using ambient AWS credential chain (env / instance role).");
            save_api_key_row("amazon-bedrock", None, BTreeMap::new())?
        }
    };
    let destination = login_destination(&root);
    eprintln!("ok stored amazon-bedrock in {destination}");
    Ok(destination)
}

pub fn login_device() -> Result<(), Error> {
    login("xai")
}

pub fn bearer() -> Result<String, Error> {
    bearer_for("xai")
}

pub fn to_auth(provider: &str, cred: &OAuthCred) -> ModelAuth {
    flow(provider)
        .map(|f| (f.to_auth)(cred))
        .unwrap_or_else(|| to_auth_bearer(cred))
}

pub fn bearer_for(provider: &str) -> Result<String, Error> {
    if let Some(k) = env_api_key(provider) {
        return Ok(k);
    }
    let root = runtime_root()?;
    let direct = load_credential_at_root(&root, provider)?;
    if let Some(StoredCredential::ApiKey(Some(key))) = direct.as_ref() {
        return Ok(key.clone());
    }
    let store_id = flow(provider).map(|f| f.store_id).unwrap_or(provider);
    let stored = if store_id == provider {
        direct
    } else {
        load_credential_at_root(&root, store_id)?
    };
    let Some(StoredCredential::OAuth(mut cred)) = stored else {
        return Err(Error::Custody(format!(
            "not logged in ({provider}; run login {provider}, or set env key)"
        )));
    };
    if let Some(f) = flow(provider).or_else(|| flow(store_id)) {
        if provider != "openrouter" && now_ms() >= cred.expires {
            let refresh_lock = lock_refresh_at_root(&root, store_id)?;
            let (current, revision) = load_credential_snapshot_with_lock(&refresh_lock, store_id)?.ok_or_else(|| {
                Error::Custody(format!(
                    "not logged in ({provider}; run login {provider}, or set env key)"
                ))
            })?;
            cred = match current {
                StoredCredential::OAuth(credential) => credential,
                StoredCredential::ApiKey(Some(key)) if store_id == provider => return Ok(key),
                StoredCredential::ApiKey(_) => {
                    return Err(Error::Custody(format!(
                        "not logged in ({provider}; run login {provider}, or set env key)"
                    )));
                }
            };
            if now_ms() >= cred.expires {
                let updated = (f.refresh)(&cred)?;
                replace_refreshed_with_lock(&refresh_lock, store_id, &cred, &updated, &revision)?;
                cred = updated;
            }
        }
        if let Some(k) = (f.to_auth)(&cred).api_key {
            return Ok(k);
        }
    }
    Ok(cred.access)
}

