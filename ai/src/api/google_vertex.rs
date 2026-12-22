use crate::budget::BudgetRequest;
use crate::error::Error;
use crate::types::{Api, AssistantTurn, ChatMsg, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use monolex_auth::{
    AmbientAuthMaterial, AuthHeader, AuthScheme, RequestAuth, VertexAuthMaterial,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

const PLACEHOLDER_MARKER: &str = "gcp-vertex-credentials";
const ADC_FILE_MAX_BYTES: usize = 1024 * 1024;
const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

pub fn express_url(model: &str) -> String {
    format!("https://aiplatform.googleapis.com/v1/publishers/google/models/{model}:generateContent")
}

pub fn project_url(project: &str, location: &str, model: &str) -> String {
    let host = if location == "global" {
        "https://aiplatform.googleapis.com".to_string()
    } else {
        format!("https://{location}-aiplatform.googleapis.com")
    };
    format!(
        "{host}/v1/projects/{project}/locations/{location}/publishers/google/models/{model}:generateContent"
    )
}

pub fn complete(
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    complete_text(complete_turn(_base, bearer, model, messages)?)
}
fn complete_text(turn: AssistantTurn) -> Result<String, Error> {
    if turn.stop_reason != "stop" {
        return Err(Error::Limited(
            "Vertex text response did not complete".into(),
        ));
    }
    Ok(turn.text)
}
pub fn complete_turn(
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<AssistantTurn, Error> {
    let messages = chat_messages(messages);
    complete_llm_turn(_base, bearer, model, &messages, &[], None)
}
pub fn complete_llm_turn(
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    complete_llm_turn_for(
        "google-vertex",
        _base,
        bearer,
        model,
        messages,
        tools,
        thinking,
    )
}

pub(crate) fn complete_llm_turn_for(
    provider: &str,
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let origin = origin(provider, model)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, None)?;
    complete_body(&origin, bearer, model, &body)
}

pub(crate) fn complete_llm_turn_with_auth(
    provider: &str,
    auth: &RequestAuth,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    if provider != auth.provider_id {
        return Err(Error::Custody(
            "Vertex auth provider does not match the request origin".into(),
        ));
    }
    let origin = origin(provider, model)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, None)?;
    match resolved_vertex_auth(auth)? {
        VertexRequestAuth::ApiKey(key) => post_key(&express_url(model), key, &body, &origin),
        VertexRequestAuth::Adc(material) => {
            let url = project_url(&material.project, &material.location, model);
            post_with_adc_token_for(&url, &body, &origin, || {
                token_from_adc_file(Path::new(&material.credentials_path))
            })
        }
    }
}

fn complete_body(
    origin: &ProviderOrigin,
    bearer: &str,
    model: &str,
    body: &Value,
) -> Result<AssistantTurn, Error> {
    if let Some(key) = real_api_key(bearer) {
        return post_key(&express_url(model), &key, body, origin);
    }
    if let Ok(key) = std::env::var("GOOGLE_CLOUD_API_KEY") {
        if let Some(key) = real_api_key(&key) {
            return post_key(&express_url(model), &key, body, origin);
        }
    }
    let project = env_nonempty("GOOGLE_CLOUD_PROJECT")
        .or_else(|| env_nonempty("GCLOUD_PROJECT"))
        .ok_or_else(|| {
            Error::Usage(
                "Vertex AI needs GOOGLE_CLOUD_PROJECT (or GCLOUD_PROJECT) and GOOGLE_CLOUD_LOCATION, or GOOGLE_CLOUD_API_KEY".into(),
            )
        })?;
    let location = env_nonempty("GOOGLE_CLOUD_LOCATION").ok_or_else(|| {
        Error::Usage("Vertex AI needs GOOGLE_CLOUD_LOCATION or GOOGLE_CLOUD_API_KEY".into())
    })?;
    validate_project_location(&project, &location)?;
    post_with_adc_token_for(
        &project_url(&project, &location, model),
        body,
        origin,
        adc_access_token,
    )
}

fn post_with_adc_token(
    url: &str,
    body: &Value,
    resolve: impl FnOnce() -> Result<String, Error>,
) -> Result<AssistantTurn, Error> {
    let origin = origin("google-vertex", "legacy-adc")?;
    post_with_adc_token_for(url, body, &origin, resolve)
}

fn post_with_adc_token_for(
    url: &str,
    body: &Value,
    origin: &ProviderOrigin,
    resolve: impl FnOnce() -> Result<String, Error>,
) -> Result<AssistantTurn, Error> {
    let token = resolve()?;
    post_bearer(url, &token, body, origin)
}

pub fn express_stream_url(model: &str) -> String {
    format!(
        "https://aiplatform.googleapis.com/v1/publishers/google/models/{model}:streamGenerateContent?alt=sse"
    )
}

pub fn project_stream_url(project: &str, location: &str, model: &str) -> String {
    let u = project_url(project, location, model);
    u.replacen(":generateContent", ":streamGenerateContent?alt=sse", 1)
}

pub fn stream(
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let messages = chat_messages(messages);
    stream_turn(
        _base,
        bearer,
        model,
        &messages,
        &[],
        None,
        None,
        on,
    )
    .map(|_| ())
}

pub fn stream_turn(
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    stream_turn_for(
        "google-vertex",
        _base,
        bearer,
        model,
        messages,
        tools,
        thinking,
        abort,
        on,
    )
}

pub(crate) fn stream_turn_for(
    provider: &str,
    _base: &str,
    bearer: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    let origin = origin(provider, model)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, None)?;
    crate::check_abort(abort)?;
    let request = if let Some(key) = real_api_key(bearer).or_else(|| {
        std::env::var("GOOGLE_CLOUD_API_KEY")
            .ok()
            .and_then(|k| real_api_key(&k))
    }) {
        if !valid_header_value(&key) {
            return Err(Error::Custody("invalid Vertex API key material".into()));
        }
        super::google_generative_ai::stream_agent()
            .post(&express_stream_url(model))
            .set("x-goog-api-key", &key)
    } else {
        let project = env_nonempty("GOOGLE_CLOUD_PROJECT")
            .or_else(|| env_nonempty("GCLOUD_PROJECT"))
            .ok_or_else(|| {
                Error::Usage("Vertex stream needs project+location or API key".into())
            })?;
        let location = env_nonempty("GOOGLE_CLOUD_LOCATION")
            .ok_or_else(|| Error::Usage("Vertex stream needs GOOGLE_CLOUD_LOCATION".into()))?;
        validate_project_location(&project, &location)?;
        crate::check_abort(abort)?;
        let token = adc_access_token()?;
        super::google_generative_ai::stream_agent()
            .post(&project_stream_url(&project, &location, model))
            .set("Authorization", &format!("Bearer {token}"))
    };
    stream_request(request, &body, &origin, abort, on)
}

pub(crate) fn stream_turn_with_auth(
    provider: &str,
    auth: &RequestAuth,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    max_output_tokens: Option<u64>,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    if provider != auth.provider_id {
        return Err(Error::Custody(
            "Vertex auth provider does not match the request origin".into(),
        ));
    }
    let origin = origin(provider, model)?;
    let body = super::google_shared::turn_body(&origin, messages, tools, thinking, max_output_tokens)?;
    crate::check_abort(abort)?;
    let request = match resolved_vertex_auth(auth)? {
        VertexRequestAuth::ApiKey(key) => {
            super::google_generative_ai::stream_agent()
                .post(&express_stream_url(model))
                .set("x-goog-api-key", key)
        }
        VertexRequestAuth::Adc(material) => {
            let url = project_stream_url(&material.project, &material.location, model);
            let token = token_from_adc_file(Path::new(&material.credentials_path))?;
            crate::check_abort(abort)?;
            super::google_generative_ai::stream_agent()
                .post(&url)
                .set("Authorization", &format!("Bearer {token}"))
        }
    };
    stream_request(request, &body, &origin, abort, on)
}

fn stream_request(
    request: ureq::Request,
    body: &Value,
    origin: &ProviderOrigin,
    abort: Option<&AtomicBool>,
    on: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    crate::check_abort(abort)?;
    let response = request
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    super::google_generative_ai::require_content_type(
        &response,
        "text/event-stream",
        "Vertex stream",
    )?;
    super::google_generative_ai::fold_sse_reader(response.into_reader(), origin, abort, on)
}

pub(super) fn fold_stream<L: AsRef<str>>(
    lines: impl IntoIterator<Item = Result<L, Error>>,
    on: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let origin = origin("google-vertex", "legacy-stream")?;
    super::google_generative_ai::fold_stream_lines(lines, &origin, None, on).map(|_| ())
}

fn post_key(
    url: &str,
    key: &str,
    body: &Value,
    origin: &ProviderOrigin,
) -> Result<AssistantTurn, Error> {
    if !valid_header_value(key) {
        return Err(Error::Custody("invalid Vertex API key material".into()));
    }
    let resp = super::google_generative_ai::json_agent()
        .post(url)
        .set("x-goog-api-key", key)
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    parse_turn(resp, origin)
}

fn post_bearer(
    url: &str,
    token: &str,
    body: &Value,
    origin: &ProviderOrigin,
) -> Result<AssistantTurn, Error> {
    if !valid_header_value(token) {
        return Err(Error::Custody(
            "invalid Vertex access-token material".into(),
        ));
    }
    let resp = super::google_generative_ai::json_agent()
        .post(url)
        .set("Authorization", &format!("Bearer {token}"))
        .set("Content-Type", "application/json")
        .send_budgeted_json(body)?;
    parse_turn(resp, origin)
}

fn parse_turn(resp: ureq::Response, origin: &ProviderOrigin) -> Result<AssistantTurn, Error> {
    super::google_generative_ai::require_content_type(
        &resp,
        "application/json",
        "Vertex response",
    )?;
    let v: Value = crate::budget::read_json(resp)?;
    super::google_generative_ai::response_turn_for(origin, &v)
}

fn origin(provider: &str, model: &str) -> Result<ProviderOrigin, Error> {
    if model.is_empty()
        || model.len() > crate::PROVIDER_ORIGIN_MAX_MODEL_BYTES
        || matches!(model, "." | "..")
        || !model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(Error::Usage("invalid Vertex model identifier".into()));
    }
    Ok(ProviderOrigin::new(provider, model, Api::GoogleVertex))
}

fn chat_messages(messages: &[ChatMsg]) -> Vec<LlmMsg> {
    messages
        .iter()
        .map(|message| LlmMsg {
            provider_content: None,
            role: message.role.clone(),
            text: message.text.clone().into(),
            thinking: "".into(),
            tool_call_id: None,
            tool_calls: Vec::new(),
            images: Vec::new(),
            ordered_content: None,
            tool_result_is_error: false,
        })
        .collect()
}

enum VertexRequestAuth<'a> {
    ApiKey(&'a str),
    Adc(&'a VertexAuthMaterial),
}

fn resolved_vertex_auth(auth: &RequestAuth) -> Result<VertexRequestAuth<'_>, Error> {
    if auth.provider_id != "google-vertex" || auth.refresh_required || auth.base_url.is_some() {
        return Err(Error::Custody("invalid resolved Vertex authentication".into()));
    }
    match auth.scheme {
        AuthScheme::Header(AuthHeader::XGoogApiKey) => {
            let key = auth
                .headers
                .get(&AuthHeader::XGoogApiKey)
                .map(|secret| secret.expose())
                .filter(|key| !key.is_empty())
                .ok_or_else(|| Error::Custody("Vertex API key is missing".into()))?;
            if auth.kind != monolex_auth::CredentialKind::ApiKey
                || auth.headers.len() != 1
                || auth.ambient.is_some()
                || auth.secret.as_ref().is_none_or(|secret| secret.expose() != key)
                || !valid_header_value(key)
            {
                return Err(Error::Custody(
                    "invalid resolved Vertex API-key authentication".into(),
                ));
            }
            Ok(VertexRequestAuth::ApiKey(key))
        }
        AuthScheme::GoogleApplicationDefault => {
            let Some(AmbientAuthMaterial::Vertex(material)) = auth.ambient.as_ref() else {
                return Err(Error::Custody("Vertex ADC material is missing".into()));
            };
            if auth.kind != monolex_auth::CredentialKind::Ambient
                || auth.secret.is_some()
                || !auth.headers.is_empty()
                || material.credentials_path.trim().is_empty()
                || !Path::new(&material.credentials_path).is_absolute()
                || material.project.trim().is_empty()
                || material.location.trim().is_empty()
                || material.credentials_source.trim().is_empty()
                || material.project_source.trim().is_empty()
                || material.location_source.trim().is_empty()
                || !valid_project(&material.project)
                || !valid_location(&material.location)
            {
                return Err(Error::Custody("invalid resolved Vertex ADC material".into()));
            }
            Ok(VertexRequestAuth::Adc(material))
        }
        _ => Err(Error::Custody(
            "unsupported resolved Vertex authentication scheme".into(),
        )),
    }
}

fn valid_header_value(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.bytes().any(|byte| byte.is_ascii_control())
}

fn valid_project(value: &str) -> bool {
    value.len() <= 128
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_location(value: &str) -> bool {
    value.len() <= 63
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn validate_project_location(project: &str, location: &str) -> Result<(), Error> {
    if !valid_project(project) || !valid_location(location) {
        return Err(Error::Custody(
            "invalid Vertex project or location material".into(),
        ));
    }
    Ok(())
}

fn real_api_key(k: &str) -> Option<String> {
    let k = k.trim();
    if k.is_empty() || k == PLACEHOLDER_MARKER || is_placeholder(k) {
        None
    } else {
        Some(k.to_string())
    }
}

fn is_placeholder(k: &str) -> bool {
    k.starts_with('<') && k.ends_with('>') && k.len() > 2
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn adc_path() -> PathBuf {
    if let Some(p) = env_nonempty("GOOGLE_APPLICATION_CREDENTIALS") {
        return expand_home(&p);
    }
    expand_home("~/.config/gcloud/application_default_credentials.json")
}

fn expand_home(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest)
    } else if p == "~" {
        PathBuf::from(std::env::var("HOME").unwrap_or_default())
    } else {
        PathBuf::from(p)
    }
}

fn adc_access_token() -> Result<String, Error> {
    let path = adc_path();
    if !path.is_file() {
        return Err(Error::Custody("Vertex ADC file is missing".into()));
    }
    token_from_adc_file(&path)
}

fn token_from_adc_file(path: &Path) -> Result<String, Error> {
    let file = fs::File::open(path)?;
    let v = read_adc_value(file)?;
    match v["type"].as_str() {
        Some("authorized_user") => refresh_authorized_user(&v),
        Some("service_account") => refresh_service_account(&v),
        _ => Err(Error::Custody(
            "Vertex ADC credential type is unsupported".into(),
        )),
    }
}

fn read_adc_value(mut reader: impl Read) -> Result<Value, Error> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take((ADC_FILE_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > ADC_FILE_MAX_BYTES {
        return Err(Error::Limited("Vertex ADC file is too large".into()));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| Error::Custody("Vertex ADC file is malformed".into()))
}

fn refresh_authorized_user(v: &Value) -> Result<String, Error> {
    refresh_authorized_user_at(GOOGLE_OAUTH_TOKEN_URL, v)
}

fn refresh_authorized_user_at(url:&str,v: &Value) -> Result<String, Error> {
    let client_id = v["client_id"]
        .as_str()
        .ok_or_else(|| Error::Custody("ADC client_id missing".into()))?;
    let client_secret = v["client_secret"]
        .as_str()
        .ok_or_else(|| Error::Custody("ADC client_secret missing".into()))?;
    let refresh = v["refresh_token"]
        .as_str()
        .ok_or_else(|| Error::Custody("ADC refresh_token missing".into()))?;
    let body = format!(
        "grant_type=refresh_token&client_id={}&client_secret={}&refresh_token={}",
        urlencoding(client_id),
        urlencoding(client_secret),
        urlencoding(refresh)
    );
    let resp = super::google_generative_ai::json_agent()
        .post(url)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_budgeted_string(&body)?;
    super::google_generative_ai::require_content_type(
        &resp,
        "application/json",
        "Vertex token response",
    )?;
    let tok: Value = crate::budget::read_json(resp)?;
    response_access_token(&tok, "ADC token response has no valid access token")
}

#[derive(Serialize)]
struct SaClaims {
    iss: String,
    sub: String,
    aud: String,
    iat: u64,
    exp: u64,
    scope: String,
}

fn refresh_service_account(v: &Value) -> Result<String, Error> {
    let email = v["client_email"]
        .as_str()
        .ok_or_else(|| Error::Custody("ADC client_email missing".into()))?;
    let pem = v["private_key"]
        .as_str()
        .ok_or_else(|| Error::Custody("ADC private_key missing".into()))?;
    let aud = v["token_uri"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(GOOGLE_OAUTH_TOKEN_URL);
    if aud != GOOGLE_OAUTH_TOKEN_URL {
        return Err(Error::Custody(
            "Vertex service-account token endpoint is not approved".into(),
        ));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let claims = SaClaims {
        iss: email.to_string(),
        sub: email.to_string(),
        aud: aud.to_string(),
        iat: now,
        exp: now + 3600,
        scope: "https://www.googleapis.com/auth/cloud-platform".into(),
    };
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(pem.as_bytes())
        .map_err(|e| Error::Custody(e.to_string()))?;
    let jwt = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
        &claims,
        &key,
    )
    .map_err(|e| Error::Model(e.to_string().into()))?;
    let body = format!(
        "grant_type={}&assertion={}",
        urlencoding("urn:ietf:params:oauth:grant-type:jwt-bearer"),
        urlencoding(&jwt)
    );
    let resp = super::google_generative_ai::json_agent()
        .post(aud)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_budgeted_string(&body)?;
    super::google_generative_ai::require_content_type(
        &resp,
        "application/json",
        "Vertex token response",
    )?;
    let tok: Value = crate::budget::read_json(resp)?;
    response_access_token(
        &tok,
        "Vertex service-account token response has no valid access token",
    )
}

fn response_access_token(value: &Value, missing: &'static str) -> Result<String, Error> {
    value["access_token"]
        .as_str()
        .filter(|token| valid_header_value(token))
        .map(str::to_owned)
        .ok_or_else(|| Error::Model(missing.into()))
}

fn urlencoding(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                o.push(b as char)
            }
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

