use super::Model;
use crate::models::ModelInfo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    pub provider: String,
    pub auth_owner_scope: String,
    pub account_ref: String,
    pub endpoint: String,
    pub client_version: String,
}

impl Scope {
    pub fn capture(observation: &ox_auth::AuthObservation, client_version: String) -> Result<Self, String> {
        Ok(Self {
            provider: observation.provider_id.clone(),
            auth_owner_scope: observation.owner_scope.clone(),
            account_ref: observation.account_ref.clone(),
            endpoint: endpoint(&observation.provider_id)?,
            client_version,
        })
    }

    pub fn matches_auth(&self, observation: &ox_auth::AuthObservation) -> bool {
        self.provider == observation.provider_id
            && self.auth_owner_scope == observation.owner_scope
            && self.account_ref == observation.account_ref
            && endpoint(&self.provider).is_ok_and(|endpoint| endpoint == self.endpoint)
    }

    fn same_authority(&self, other: &Self) -> bool {
        self.provider == other.provider && self.auth_owner_scope == other.auth_owner_scope
            && self.account_ref == other.account_ref && self.endpoint == other.endpoint
    }
}

pub fn endpoint(provider: &str) -> Result<String, String> {
    match provider {
        "openai-codex" => Ok(crate::codex_client::MODELS_ENDPOINT.into()),
        "xai" => Ok("https://api.x.ai/v1/language-models".into()),
        "openrouter" => Ok("https://openrouter.ai/api/v1/models/user".into()),
        _ => super::listing::address(provider).or_else(|| ox_auth::server(provider).map(|server| super::server::list(&server)))
            .ok_or_else(|| format!("{provider} has no list of models to read")),
    }
}

pub fn client_version(provider: &str, agent_dir: &Path) -> Result<String, String> {
    if provider == "openai-codex" { Ok(codex_client_version(agent_dir, false)?.version) } else { Ok("v1".into()) }
}

pub fn codex_client_version(agent_dir: &Path, refresh: bool) -> Result<crate::codex_client::Version, String> {
    let validated = validated_codex_version(agent_dir);
    Ok(if refresh { crate::codex_client::refresh_in(agent_dir, validated.as_deref()) }
        else { crate::codex_client::current_in(agent_dir, validated.as_deref()) })
}

pub fn filename(provider: &str) -> String {
    if provider == "openai-codex" { "codex-models.json".into() } else { format!("{provider}-models.json") }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    schema_version: u32,
    scope: Scope,
    auth_observation_revision: String,
    fetched_at: u64,
    generation: String,
    payload_sha256: String,
    models: Vec<Model>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    facts: Vec<ModelInfo>,
}

pub struct Loaded {
    pub models: Option<Vec<Model>>,
    pub descriptions: Vec<Model>,
    pub diagnostic: Option<String>,
}

pub fn facts(provider: &str, id: &str) -> Option<ModelInfo> {
    static READ: Mutex<BTreeMap<PathBuf, (SystemTime, Arc<Vec<ModelInfo>>)>> = Mutex::new(BTreeMap::new());
    let path = ox_protocol::paths::agent_dir()?.join(filename(provider));
    let written = std::fs::metadata(&path).ok()?.modified().ok()?;
    let read = READ.lock().unwrap_or_else(|error| error.into_inner()).get(&path).filter(|(at, _)| *at == written).map(|(_, facts)| facts.clone());
    let facts = match read {
        Some(facts) => facts,
        None => {
            let facts = Arc::new(serde_json::from_slice::<Envelope>(&super::read_catalog(&path).ok()?).ok()?.facts);
            READ.lock().unwrap_or_else(|error| error.into_inner()).insert(path, (written, facts.clone()));
            facts
        }
    };
    facts.iter().find(|entry| entry.id == id).cloned()
}

pub fn validated_codex_version(agent_dir: &Path) -> Option<String> {
    let bytes = super::read_catalog(&agent_dir.join("codex-models.json")).ok()?;
    let cache: Envelope = serde_json::from_slice(&bytes).ok()?;
    let observation = ox_auth::probe_auth_observation("openai-codex").ok()??;
    if !cache.scope.matches_auth(&observation) { return None; }
    load(&bytes, "openai-codex", Some(&cache.scope)).ok()?.models?;
    Some(cache.scope.client_version)
}

fn ignored(provider: &str, reason: &str, mut descriptions: Vec<Model>) -> Loaded {
    for model in &mut descriptions { model.catalog_unverified = true; }
    Loaded { models: None, descriptions,
        diagnostic: Some(format!("{provider} model cache ignored: {reason}; run ox-runtime models-refresh {provider} to revalidate")) }
}

pub fn load(bytes: &[u8], provider: &str, expected: Option<&Scope>) -> Result<Loaded, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "invalid authenticated model cache")?;
    if value.is_array() {
        let descriptions = serde_json::from_value::<Vec<Model>>(value).map_err(|_| "invalid legacy model cache")?;
        return Ok(ignored(provider, "legacy unscoped snapshot", usable(provider, descriptions)));
    }
    let cache: Envelope = serde_json::from_value(value).map_err(|_| "invalid authenticated model cache envelope")?;
    let mut models = usable(provider, cache.models);
    for model in &mut models { model.catalog_scope = Some(cache.scope.clone()); }
    if !expected.is_some_and(|expected| cache.scope.same_authority(expected)) {
        return Ok(ignored(provider, "stale account, owner or origin scope", models));
    }
    Ok(Loaded { models: Some(models), descriptions: Vec::new(), diagnostic: None })
}

pub fn fresh(bytes: &[u8], expected: &Scope, now_ms: u64, max_age_ms: u64) -> bool {
    let Ok(loaded) = load(bytes, &expected.provider, Some(expected)) else { return false };
    if loaded.models.is_none() { return false; }
    let Ok(cache) = serde_json::from_slice::<Envelope>(bytes) else { return false };
    cache.scope == *expected && now_ms >= cache.fetched_at
        && now_ms - cache.fetched_at < max_age_ms
}

fn usable(provider: &str, mut models: Vec<Model>) -> Vec<Model> {
    let mut ids = std::collections::HashSet::new();
    models.retain(|model| model.provider == provider && model.id.len() <= 256
        && !model.id.chars().any(|ch| ch.is_whitespace() || ch.is_control()) && ids.insert(model.id.clone()));
    models
}

fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn payload_digest(models: &[Model]) -> Result<String, String> {
    serde_json::to_vec(models).map(|bytes| digest(&bytes)).map_err(|_| "model cache encoding failed".into())
}

pub struct Publication {
    path: PathBuf,
    observation: ox_auth::AuthObservation,
    scope: Scope,
}

impl Publication {
    pub fn capture(agent_dir: &Path, observation: ox_auth::AuthObservation) -> Result<Self, String> {
        let scope = Scope::capture(&observation, client_version(&observation.provider_id, agent_dir)?)?;
        let path = agent_dir.join(filename(&scope.provider));
        Ok(Self { path, observation, scope })
    }

    pub fn scope(&self) -> &Scope { &self.scope }

    pub fn publish(self, models: Vec<Model>, facts: Vec<ModelInfo>) -> Result<usize, String> {
        use std::io::Write;
        let models = usable(&self.scope.provider, models);
        let count = models.len();
        let bytes = serde_json::to_vec(&Envelope {
            schema_version: SCHEMA_VERSION,
            payload_sha256: payload_digest(&models)?,
            scope: self.scope.clone(),
            auth_observation_revision: self.observation.revision.clone(),
            fetched_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| "model cache clock precedes Unix epoch")?.as_millis().try_into()
                .map_err(|_| "model cache clock overflow")?,
            generation: uuid::Uuid::new_v4().to_string(),
            models,
            facts,
        }).map_err(|_| "model cache encoding failed")?;
        let dir = self.path.parent().ok_or("model cache has no directory")?;
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let temporary = dir.join(format!(".models-{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)
                .map_err(|error| error.to_string())?;
            file.write_all(&bytes).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
            let lock_path = self.path.with_extension("publish.lock");
            let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
                .open(lock_path).map_err(|error| error.to_string())?;
            lock.lock().map_err(|error| error.to_string())?;
            if self.scope.provider == "openai-codex" {
                crate::codex_client::remember_validated(dir, &self.scope.client_version)?;
            }
            std::fs::rename(&temporary, &self.path).map_err(|error| error.to_string())
        })();
        if result.is_err() { let _ = std::fs::remove_file(&temporary); }
        result?;
        Ok(count)
    }
}

