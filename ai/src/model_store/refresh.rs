use super::{cache, curated_in, Model};
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const MAX_BODY: usize = 2 * 1024 * 1024;

pub fn prepare(provider: &str, agent_dir: &Path) -> Result<(ox_auth::RequestAuth, cache::Publication), String> {
    let observed = ox_auth::resolve_observed_for_request(provider)
        .map_err(|error| error.to_string())?.ok_or("model catalog requires provider credentials")?;
    if observed.auth.refresh_required || observed.auth.ambient.is_some()
        || (provider == "openai-codex" && (observed.auth.kind != ox_auth::CredentialKind::OAuth
            || observed.auth.base_url.as_ref().map(|base| base.as_str()) != Some("https://chatgpt.com/backend-api"))) {
        return Err("model catalog authentication does not match the provider route".into());
    }
    if provider == "openai-codex" { cache::codex_client_version(agent_dir, true)?; }
    let publication = cache::Publication::capture(agent_dir, observed.observation)?;
    Ok((observed.auth, publication))
}

pub fn due(provider: &str, agent_dir: &Path, max_age_ms: u64) -> Result<bool, String> {
    let Some(observation) = ox_auth::probe_auth_observation(provider).map_err(|error| error.to_string())? else { return Ok(false) };
    let scope = cache::Scope::capture(&observation, cache::client_version(provider, agent_dir)?)?;
    let path = agent_dir.join(cache::filename(provider));
    let now: u64 = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "model catalog clock precedes Unix epoch")?.as_millis().try_into().map_err(|_| "model catalog clock overflow")?;
    Ok(!super::read_catalog(&path).ok()
        .is_some_and(|bytes| cache::fresh(&bytes, &scope, now, max_age_ms)))
}

pub fn fetch(provider: &str, agent_dir: &Path) -> Result<usize, String> {
    match provider {
        "openai-codex" => codex(agent_dir),
        "xai" => xai(agent_dir),
        "openrouter" => {
            let (auth, publication) = prepare(provider, agent_dir)?;
            let value = get(request(&auth, &publication.scope().endpoint)?, &auth)?;
            publication.publish(parse_openrouter(&value)?, Vec::new())
        }
        _ => {
            let (auth, publication) = prepare(provider, agent_dir)?;
            let (models, facts) = match ox_auth::server(provider) {
                Some(server) => super::server::read(&server, &auth, agent_dir).map_err(|error| error.to_string())?,
                None => super::listing::read(provider, &get(request(&auth, &publication.scope().endpoint)?, &auth)?)?,
            };
            publication.publish(models, facts)
        }
    }
}

pub fn signed_in() -> Vec<String> {
    crate::providers::catalog::catalog_providers().into_iter().map(str::to_owned).chain(ox_auth::servers().into_iter().map(|server| server.id))
        .filter(|provider| cache::endpoint(provider).is_ok()
            && ox_auth::probe_auth_observation(provider).is_ok_and(|observation| observation.is_some())).collect()
}

fn codex(agent_dir: &Path) -> Result<usize, String> {
    let (auth, publication) = prepare("openai-codex", agent_dir)?;
    let request = request(&auth, &publication.scope().endpoint)?
        .query("client_version", &publication.scope().client_version);
    let value = get(request, &auth)?;
    let models = parse_codex(&value)?;
    publication.publish(models, Vec::new())
}

fn xai(agent_dir: &Path) -> Result<usize, String> {
    let (auth, publication) = prepare("xai", agent_dir)?;
    let value = get(request(&auth, &publication.scope().endpoint)?, &auth)?;
    let models = parse_xai(&value, &curated_in(agent_dir))?;
    publication.publish(models, Vec::new())
}

pub fn parse_openrouter(value: &Value) -> Result<Vec<Model>, String> {
    use crate::models::ThinkingLevel;
    let rows = value["data"].as_array().ok_or("OpenRouter catalog lacks data")?;
    let mut models = Vec::new();
    for row in rows {
        let Some(id) = row["id"].as_str() else { continue };
        let text_io = ["input_modalities", "output_modalities"].iter().all(|field|
            row["architecture"][*field].as_array().is_none_or(|modes| modes.iter().any(|mode| mode == "text")));
        if !text_io || id.ends_with(":batch") { continue; }
        let caps = &row["reasoning"];
        let declared = caps["supported_efforts"].as_array();
        let can_reason = caps.is_object() || row["supported_parameters"].as_array()
            .is_some_and(|values| values.iter().any(|v| v == "reasoning" || v == "reasoning_effort"));
        let mut levels = vec!["default".to_owned()];
        if can_reason {
            for level in ThinkingLevel::ALL {
                let wire = if level == ThinkingLevel::Off { "none" } else { level.as_str() };
                if level == ThinkingLevel::Off && caps["mandatory"] == true { continue; }
                if declared.is_none_or(|values| values.iter().any(|v| v == wire)) {
                    levels.push(level.as_str().into());
                }
            }
        }
        let default = if caps["default_enabled"] == false { "off" }
            else { caps["default_effort"].as_str().unwrap_or("default") };
        let default = if default == "none" { "off" } else { default };
        let default = levels.iter().find(|l| l.as_str() == default).cloned().unwrap_or_else(|| "default".into());
        models.push(Model { provider:"openrouter".into(), id:id.into(), name:row["name"].as_str().unwrap_or(id).into(),
            thinking_levels:levels, default_thinking:default,
            context_window:row["context_length"].as_u64().and_then(|v| u32::try_from(v).ok()),
            supports_reasoning_effort_updates:crate::api::openrouter::inline_effort(id), multi_agent_reasoning_effort:None,
            input_limits:None, catalog_scope:None, catalog_unverified:false, window_source:None, public_catalog:false,
            default_model:(id == "openrouter/auto").then_some(true), promotes_to:None });
    }
    Ok(models)
}

fn request(auth: &ox_auth::RequestAuth, endpoint: &str) -> Result<ureq::Request, String> {
    asking(auth, "GET", endpoint)
}

pub(super) fn asking(auth: &ox_auth::RequestAuth, method: &str, endpoint: &str) -> Result<ureq::Request, String> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout(Duration::from_secs(15)).redirects(0).build();
    let mut request = agent.request(method, endpoint);
    for (name, value) in auth.headers_for_redirect_disabled_transport() {
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
            || !value.bytes().all(|byte| byte == b'\t' || (b' '..=b'~').contains(&byte)) {
            return Err("invalid catalog auth header".into());
        }
        request = request.set(name, value);
    }
    if auth.provider_id == "openai-codex" {
        request = request.set("user-agent", concat!("ox/", env!("CARGO_PKG_VERSION")))
            .set("openai-beta", "responses=experimental");
    }
    if auth.provider_id == "anthropic" { request = request.set("anthropic-version", "2023-06-01"); }
    if let Some(key) = crate::api::anthropic_messages::key_header(auth) { request = request.set("x-api-key", key); }
    Ok(request)
}

fn get(request: ureq::Request, auth: &ox_auth::RequestAuth) -> Result<Value, String> {
    let provider = auth.provider_id.as_str();
    let response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => return Err({
            let said = response.into_string().unwrap_or_default();
            if crate::errors::refuses_key(status, &said) { auth.refused() }
            else { match crate::errors::words(&said, auth.secret.as_ref().map(|key| key.expose())) {
                Some(words) => format!("{provider} model catalog HTTP {}: “{words}”", status_text(status)),
                None => format!("{provider} model catalog HTTP {}", status_text(status)),
            } }
        }),
        Err(ureq::Error::Transport(_)) => return Err(format!("{provider} model catalog request failed")),
    };
    if !(200..300).contains(&response.status()) {
        return Err(format!("{provider} model catalog HTTP {}", status_text(response.status())));
    }
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut bytes)
        .map_err(|_| format!("{provider} model catalog body failed"))?;
    if bytes.len() > MAX_BODY { return Err(format!("{provider} model catalog exceeds 2 MiB")); }
    serde_json::from_slice(&bytes).map_err(|_| format!("{provider} model catalog is not JSON"))
}

fn status_text(status: u16) -> String {
    let reason = match status {
        100 => "Continue", 101 => "Switching Protocols", 102 => "Processing", 103 => "Early Hints",
        300 => "Multiple Choices", 301 => "Moved Permanently", 302 => "Found", 303 => "See Other",
        304 => "Not Modified", 305 => "Use Proxy", 307 => "Temporary Redirect", 308 => "Permanent Redirect",
        400 => "Bad Request", 401 => "Unauthorized", 402 => "Payment Required", 403 => "Forbidden",
        404 => "Not Found", 405 => "Method Not Allowed", 406 => "Not Acceptable",
        407 => "Proxy Authentication Required", 408 => "Request Timeout", 409 => "Conflict", 410 => "Gone",
        411 => "Length Required", 412 => "Precondition Failed", 413 => "Payload Too Large", 414 => "URI Too Long",
        415 => "Unsupported Media Type", 416 => "Range Not Satisfiable", 417 => "Expectation Failed",
        418 => "I'm a teapot", 421 => "Misdirected Request", 422 => "Unprocessable Entity", 423 => "Locked",
        424 => "Failed Dependency", 425 => "Too Early", 426 => "Upgrade Required", 428 => "Precondition Required",
        429 => "Too Many Requests", 431 => "Request Header Fields Too Large", 451 => "Unavailable For Legal Reasons",
        500 => "Internal Server Error", 501 => "Not Implemented", 502 => "Bad Gateway", 503 => "Service Unavailable",
        504 => "Gateway Timeout", 505 => "HTTP Version Not Supported", 506 => "Variant Also Negotiates",
        507 => "Insufficient Storage", 508 => "Loop Detected", 510 => "Not Extended",
        511 => "Network Authentication Required",
        _ => "<unknown status code>",
    };
    format!("{status} {reason}")
}

pub fn parse_xai(value: &Value, curated: &[Model]) -> Result<Vec<Model>, String> {
    let rows = value["models"].as_array().ok_or("xAI catalog lacks models array")?;
    let bundled = curated;
    let mut models = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for row in rows {
        let input_text = text_modality(row, "input_modalities")?;
        let output_text = text_modality(row, "output_modalities")?;
        if !input_text || !output_text { continue; }
        let id = row["id"].as_str().ok_or("xAI model lacks ID")?;
        validate_xai_id(id)?;
        let aliases = match row.get("aliases") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(values)) => values.iter().map(|value| value.as_str().ok_or("invalid xAI model alias")).collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err("invalid xAI model aliases".into()),
        };
        let context_window = match row.get("context_length") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let context = value.as_u64().and_then(|value| u32::try_from(value).ok()).filter(|value| *value > 0)
                    .ok_or("invalid xAI model context length")?;
                Some(context)
            }
        };
        let capabilities = xai_reasoning(row)?;
        let canonical = bundled.iter().find(|model| model.provider == "xai" && model.id == id);
        for candidate in std::iter::once(id).chain(aliases.into_iter()) {
            validate_xai_id(candidate)?;
            if !ids.insert(candidate.to_owned()) { return Err("duplicate xAI model ID or alias".into()); }
            let model = if let Some(known) = bundled.iter().find(|model| model.provider == "xai" && model.id == candidate) {
                known.clone()
            } else if let Some(known) = canonical {
                let mut alias = known.clone();
                alias.id = candidate.into();
                alias.name = candidate.into();
                alias
            } else {
                let (thinking_levels, default_thinking) = capabilities.clone()
                    .unwrap_or_else(|| (vec!["off".into()], "off".into()));
                Model {
                    provider: "xai".into(), id: candidate.into(), name: candidate.into(),
                    thinking_levels, default_thinking, context_window,
                    supports_reasoning_effort_updates: false, multi_agent_reasoning_effort: None,
                    input_limits: None,
                    catalog_scope: None,
                    catalog_unverified: false,
                    window_source: None, public_catalog: false,
                    default_model: None, promotes_to: None,
                }
            };
            models.push(model);
        }
    }
    models.sort_by_key(|model| bundled.iter().position(|known| known.provider == "xai" && known.id == model.id).unwrap_or(usize::MAX));
    Ok(models)
}

fn validate_xai_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 256 || id.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("invalid xAI model ID or alias".into());
    }
    Ok(())
}

fn text_modality(row: &Value, field: &str) -> Result<bool, String> {
    let values = row[field].as_array().ok_or("xAI model lacks modalities")?;
    let modalities = values.iter().map(|value| value.as_str().ok_or("invalid xAI model modality"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(modalities.contains(&"text"))
}

fn xai_reasoning(row: &Value) -> Result<Option<(Vec<String>, String)>, String> {
    let Some(capabilities) = row.get("capabilities").filter(|value| !value.is_null()) else { return Ok(None); };
    let capabilities = capabilities.as_object().ok_or("invalid xAI model capabilities")?;
    let levels = capabilities.get("reasoning_effort");
    let default = capabilities.get("default_reasoning_effort");
    match (levels, default) {
        (None, None) => Ok(None),
        (Some(Value::Array(levels)), Some(Value::String(default))) => {
            let mut result = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for level in levels {
                let level = level.as_str().ok_or("invalid xAI reasoning effort")?;
                if !seen.insert(level) {
                    return Err("invalid xAI reasoning effort".into());
                }
                if matches!(level, "off" | "low" | "medium" | "high" | "xhigh") {
                    result.push(level.into());
                }
            }
            if !seen.contains(default.as_str()) {
                return Err("invalid xAI default reasoning effort".into());
            }
            if result.iter().any(|level| level == default) {
                Ok(Some((result, default.clone())))
            } else {
                Ok(None)
            }
        }
        _ => Err("incomplete xAI reasoning capabilities".into()),
    }
}

pub fn parse_codex(value: &Value) -> Result<Vec<Model>, String> {
    let rows = value["models"].as_array().ok_or("Codex catalog lacks models array")?;
    let mut models = Vec::new();
    for row in rows {
        if row["visibility"] == "hide" { continue; }
        let id = row["slug"].as_str().ok_or("Codex model lacks slug")?;
        let model = Model {
            provider: "openai-codex".into(), id: id.into(),
            name: row["display_name"].as_str().unwrap_or(id).into(),
            thinking_levels: row["supported_reasoning_levels"].as_array().ok_or("Codex model lacks reasoning levels")?
                .iter().map(|level| level["effort"].as_str().map(str::to_owned).ok_or("invalid reasoning effort".to_owned())).collect::<Result<_,_>>()?,
            default_thinking: row["default_reasoning_level"].as_str().ok_or("Codex model lacks default reasoning")?.into(),
            supports_reasoning_effort_updates: row["supports_reasoning_effort_updates"].as_bool().unwrap_or(false),
            multi_agent_reasoning_effort: row["multi_agent_reasoning_effort"].as_str().map(str::to_owned),
            context_window: row["context_window"].as_u64().map(|value| u32::try_from(value).map_err(|_| "context window overflow")).transpose()?,
            input_limits: None,
            catalog_scope: None,
            catalog_unverified: false,
            window_source: None, public_catalog: false,
            default_model: None, promotes_to: None,
        };
        if models.iter().any(|previous: &Model| previous.id == model.id) { return Err("duplicate Codex model ID".into()); }
        models.push(model);
    }
    Ok(models)
}

