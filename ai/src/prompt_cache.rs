use crate::{Api, ProviderOrigin};
#[cfg(feature = "async-transport")]
use monolex_auth::RequestAuth;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Warming {
    #[default]
    Off,
    Active,
    Until(u64),
}

impl Warming {
    pub fn requested(mode: &str, until_ms: Option<u64>) -> Self {
        match mode {
            "active" => Self::Active,
            "until" => until_ms
                .filter(|until| *until > now_ms())
                .map_or(Self::Off, Self::Until),
            _ => Self::Off,
        }
    }

    pub fn permits(self, busy: bool, delay: Duration) -> bool {
        match self {
            Self::Off => false,
            Self::Active => busy,
            Self::Until(end) => {
                now_ms().saturating_add(delay.as_millis().min(u128::from(u64::MAX)) as u64) < end
            }
        }
    }

    pub fn observation(self) -> Value {
        match self {
            Self::Off => json!({"mode":"off"}),
            Self::Active => json!({"mode":"active"}),
            Self::Until(end) if end > now_ms() => json!({"mode":"until","untilMs":end}),
            Self::Until(_) => json!({"mode":"off"}),
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

pub const REFRESH_OUTPUT_TOKENS: u32 = 16;

pub fn refresh_delay(
    provider: &str,
    model: &str,
    raw: &Value,
    usage: &Value,
    metered: bool,
    thinking: Option<&str>,
) -> Option<Duration> {
    if !metered || thinking.is_some_and(|effort| !matches!(effort, "" | "off" | "none")) {
        return None;
    }
    let model = crate::providers::catalog::catalog_model(provider, model).ok()??;
    if !matches!(model.api, Api::AnthropicMessages | Api::OpenaiResponses) {
        return None;
    }
    let reused = usage["cacheRead"]
        .as_u64()?
        .checked_add(usage["cacheWrite"].as_u64()?)?;
    let cold = usage["input"].as_u64()?;
    if reused == 0 {
        return None;
    }
    let written = raw.pointer("/input_tokens_details/cache_write_tokens_details");
    let ttl = model
        .prompt_cache
        .as_ref()
        .and_then(|cache| cache.short)
        .or_else(|| {
            if model.api == Api::AnthropicMessages {
                Some(300)
            } else if written
                .and_then(|v| v["ttl_30m_tokens"].as_u64())
                .unwrap_or(0)
                > 0
            {
                Some(1800)
            } else if written
                .and_then(|v| v["ttl_12h_tokens"].as_u64())
                .unwrap_or(0)
                > 0
            {
                Some(43200)
            } else {
                None
            }
        })?;
    let input = cold.checked_add(reused)?;
    let tier = model
        .cost
        .tiers
        .iter()
        .flatten()
        .filter(|tier| input > tier.input_tokens_above)
        .max_by_key(|tier| tier.input_tokens_above);
    let (full, cached, output) = match tier {
        Some(tier) => (&tier.input, &tier.cache_read, &tier.output),
        None => (
            &model.cost.input,
            &model.cost.cache_read,
            &model.cost.output,
        ),
    };
    let (full, cached, output) = (full.as_f64()?, cached.as_f64()?, output.as_f64()?);
    let saved = reused as f64 * (full - cached);
    let refresh =
        reused as f64 * cached + cold as f64 * full + f64::from(REFRESH_OUTPUT_TOKENS) * output;
    (ttl > 0 && full > 0.0 && cached >= 0.0 && output >= 0.0 && saved > refresh)
        .then(|| Duration::from_millis(ttl.saturating_mul(800)))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InheritedCacheRoute {
    id: String,
    origin: ProviderOrigin,
    endpoint: String,
    account_ref: String,
}

impl InheritedCacheRoute {
    pub fn from_header(header: &Value) -> Option<Self> {
        let native_id = header.get("id")?.as_str()?;
        serde_json::from_value(header.get("inheritedCacheRoutes")?.get(native_id)?.clone()).ok()
    }

    pub fn capture(header: &Value, provider: &str, model: &str) -> Option<Self> {
        Self::capture_at(header, provider, model, None)
    }

    pub fn capture_at(
        header: &Value,
        provider: &str,
        model: &str,
        dispatched: Option<&Self>,
    ) -> Option<Self> {
        let prior = Self::from_header(header);
        let binding = dispatched.or(prior.as_ref());
        let api = match provider {
            "openai-codex" => Api::OpenaiCodexResponses,
            "openrouter" => Api::OpenaiCompletions,
            "xai" | "openai" => binding.filter(|route| route.origin.provider == provider && route.origin.model == model)
                .map(|route| route.origin.api).or_else(|| crate::resolve_api(provider, model).ok())?,
            _ => return None,
        };
        let native_id = header.get("id")?.as_str()?;
        let observed = monolex_auth::probe_observed_for_request(provider).ok()??;
        let origin = ProviderOrigin::new(provider, model, api);
        let base = observed.auth.base_url.as_ref().map(|base| base.as_str())
            .or_else(|| crate::get(provider)?.base_url)?;
        let endpoint = endpoint_ref(&origin, base)?;
        let account_ref = observed.observation.account_ref;
        let id = match binding {
            Some(route)
                if route.origin == origin
                    && route.endpoint == endpoint
                    && route.account_ref == account_ref =>
            {
                route.id.clone()
            }
            Some(_) => return None,
            None => native_id.to_owned(),
        };
        Some(Self {
            id,
            origin,
            endpoint,
            account_ref,
        })
    }

    pub fn write_header(header: &mut Value, route: Option<&Self>) {
        let Some(fields) = header.as_object_mut() else {
            return;
        };
        fields.remove("inheritedCacheRoutes");
        if let (Some(id), Some(route)) = (fields.get("id").and_then(Value::as_str), route) {
            let routes = json!({(id): route});
            fields.insert("inheritedCacheRoutes".to_owned(), routes);
        }
    }
}

fn endpoint_ref(origin: &ProviderOrigin, base: &str) -> Option<String> {
    let url = match (origin.provider.as_str(), origin.api) {
        (_, Api::OpenaiCodexResponses) => crate::api::openai_codex_responses::responses_url(base),
        ("xai" | "openai", Api::OpenaiResponses) => crate::api::openai_responses::responses_url(base),
        ("xai" | "openai" | "openrouter", Api::OpenaiCompletions) => crate::api::openai_completions::chat_completions_url(base),
        _ => return None,
    };
    Some(format!("{:x}", Sha256::digest(url.as_bytes())))
}

#[cfg(feature = "async-transport")]
pub(crate) struct CacheRouting {
    pub thread_id: String,
    pub cache_key: String,
    binding: Option<InheritedCacheRoute>,
    pub credential_revision: Option<String>,
}

#[cfg(feature = "async-transport")]
impl CacheRouting {
    pub(crate) fn receipt(&self, transport: &str, incremental: bool) -> Value {
        json!({"threadId":self.thread_id,"cacheKey":self.cache_key,"transport":transport,"incremental":incremental,"binding":self.binding})
    }

    pub fn resolve(
        native_id: Option<&str>,
        inherited: Option<&InheritedCacheRoute>,
        origin: &ProviderOrigin,
        base: &str,
        auth: &RequestAuth,
    ) -> Option<Self> {
        let native_id = native_id.filter(|id| !id.is_empty())?;
        let endpoint = endpoint_ref(origin, base)?;
        let observed = monolex_auth::request_observation(auth);
        let key = inherited
            .filter(|route| {
                route.origin == *origin
                    && route.endpoint == endpoint
                    && observed
                        .as_ref()
                        .is_some_and(|selected| selected.account_ref == route.account_ref)
            })
            .map_or(native_id, |route| route.id.as_str());
        let header_id = |id: &str| {
            if id.bytes().all(|b| b.is_ascii_graphic()) {
                id.to_owned()
            } else {
                format!("{:x}", Sha256::digest(id.as_bytes()))
            }
        };
        Some(Self {
            thread_id: header_id(native_id),
            cache_key: if key.len() > 64 {
                format!("{:x}", Sha256::digest(key.as_bytes()))
            } else {
                header_id(key)
            },
            binding: observed.as_ref().map(|selected| InheritedCacheRoute {
                id: key.into(),
                origin: origin.clone(),
                endpoint,
                account_ref: selected.account_ref.clone(),
            }),
            credential_revision: observed.map(|selected| selected.revision),
        })
    }
}
