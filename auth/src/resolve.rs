use crate::env::env_api_key_with_source;
use crate::error::Error;
use crate::http::now_ms;
use crate::oauth::{flow, to_auth};
use crate::store::{
    load_api_key_settings, load_credential_at_root, load_credential_with_lock, load_credential_snapshot_with_lock, load_stored_env_at_root,
    lock_refresh_at_root, replace_refreshed_with_lock, runtime_root, AuthDirLock, StoredCredential,
};
use crate::types::{
    default_provider_auth_context, AmbientAuthMaterial, AuthHeader, AuthResult, AuthScheme,
    AuthSource, BedrockAuthMaterial, CredentialKind, ModelAuth, RequestAuth, SecretString,
    ValidatedBaseUrl, VertexAuthMaterial,
};
use std::collections::BTreeMap;

const MAX_AUTH_HEADER_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResolveMode {
    Request,
    Probe,
}

#[must_use]
pub fn sign_in_needed(provider_id: &str) -> String {
    format!("No sign-in for {provider_id}. Sign in with /login {provider_id}")
}

pub fn resolve_for_request(provider_id: &str) -> Result<Option<RequestAuth>, Error> {
    resolve(provider_id, ResolveMode::Request)
}

pub fn probe_for_request(provider_id: &str) -> Result<Option<RequestAuth>, Error> {
    resolve(provider_id, ResolveMode::Probe)
}

pub fn probe_provider_auth(provider_id: &str) -> Result<Option<RequestAuth>, Error> {
    probe_for_request(provider_id)
}

pub fn resolve_provider_auth(provider_id: &str) -> Result<Option<AuthResult>, Error> {
    resolve_for_request(provider_id).map(|result| result.map(into_legacy_result))
}

fn resolve(provider_id: &str, mode: ResolveMode) -> Result<Option<RequestAuth>, Error> {
    if provider_id == "amazon-bedrock" {
        return bedrock_request(&runtime_root()?, mode, None);
    }
    if let Some(request) = environment_request(provider_id)? {
        return Ok(Some(request));
    }
    let root = runtime_root()?;
    resolve_at_root(provider_id, mode, &root, None)
}

fn environment_request(provider_id: &str) -> Result<Option<RequestAuth>, Error> {
    if let Some((name, value)) = env_api_key_with_source(provider_id) {
        return secret_request(
            provider_id,
            AuthSource::process_environment([name]),
            CredentialKind::ApiKey,
            value,
            None,
            BTreeMap::new(),
            false,
        )
        .map(Some);
    }
    Ok(None)
}

pub(crate) fn resolve_for_observation_at_root(
    provider_id: &str,
    root: &std::path::Path,
    refresh: bool,
    lock: Option<&AuthDirLock>,
) -> Result<Option<RequestAuth>, Error> {
    resolve_for_dispatch_at_root(provider_id, root, refresh, lock)
}

pub(crate) fn resolve_for_dispatch_at_root(
    provider_id: &str,
    root: &std::path::Path,
    refresh: bool,
    lock: Option<&AuthDirLock>,
) -> Result<Option<RequestAuth>, Error> {
    let mode = if refresh {
        ResolveMode::Request
    } else {
        ResolveMode::Probe
    };
    if provider_id == "amazon-bedrock" {
        return bedrock_request(root, mode, lock);
    }
    if let Some(request) = environment_request(provider_id)? {
        return Ok(Some(request));
    }
    resolve_at_root(provider_id, mode, root, lock)
}

fn resolve_at_root(
    provider_id: &str,
    mode: ResolveMode,
    root: &std::path::Path,
    lock: Option<&AuthDirLock>,
) -> Result<Option<RequestAuth>, Error> {
    if provider_id == "google-vertex" {
        if let Some(result) = vertex_adc(root)? {
            return Ok(Some(result));
        }
    }
    stored_request(provider_id, mode, root, lock)
}

fn materialize_bedrock_request(mut request: RequestAuth) -> Result<RequestAuth, Error> {
    if request.scheme == AuthScheme::Bearer {
        return Ok(request);
    }
    let Some(AmbientAuthMaterial::Bedrock(descriptor)) = request.ambient.take() else {
        return Err(Error::Custody("Bedrock credential descriptor is missing".into()));
    };
    let credentials = crate::aws::materialize(&descriptor).map_err(Error::from)?;
    let mechanism = match credentials.source {
        crate::aws::AwsCredentialSource::Environment => "AWS environment",
        crate::aws::AwsCredentialSource::Profile => "AWS profile",
        crate::aws::AwsCredentialSource::CredentialProcess => "AWS credential process",
        crate::aws::AwsCredentialSource::Sso => "AWS IAM Identity Center",
        crate::aws::AwsCredentialSource::WebIdentity => "AWS web identity",
        crate::aws::AwsCredentialSource::AssumeRole => "AWS assume role",
        crate::aws::AwsCredentialSource::EcsRelative => "AWS ECS relative endpoint",
        crate::aws::AwsCredentialSource::EcsFull => "AWS ECS full endpoint",
        crate::aws::AwsCredentialSource::ImdsV2 => "AWS IMDSv2",
    };
    request.source = AuthSource::Composite(vec![
        request.source,
        AuthSource::DefaultCredential {
            name: mechanism.into(),
        },
    ]);
    request.ambient = Some(AmbientAuthMaterial::Bedrock(
        BedrockAuthMaterial::Environment {
            access_key_id: credentials.access_key_id,
            secret_access_key: credentials.secret_access_key,
            session_token: credentials.session_token,
            region: credentials.region,
        },
    ));
    Ok(request)
}

fn stored_request(
    provider_id: &str,
    mode: ResolveMode,
    root: &std::path::Path,
    lock: Option<&AuthDirLock>,
) -> Result<Option<RequestAuth>, Error> {
    if !crate::servers::known(provider_id) {
        if let Some(request) = crate::servers::request(provider_id, root, lock)? { return Ok(Some(request)); }
    }
    let store_id = flow(provider_id)
        .map(|candidate| candidate.store_id)
        .unwrap_or(provider_id);
    let load = |id: &str| match lock {
        Some(lock) => load_credential_with_lock(lock, id),
        None => load_credential_at_root(root, id),
    };
    let direct = load(provider_id)?;
    if let Some(StoredCredential::ApiKey(Some(value))) = direct.as_ref() {
        return stored_api_key_request(provider_id, value.clone()).map(Some);
    }
    let stored = if store_id == provider_id {
        direct
    } else {
        load(store_id)?
    };
    let Some(StoredCredential::OAuth(credential)) = stored else {
        return Ok(None);
    };
    match mode {
        ResolveMode::Probe => {
            let refresh_required = oauth_refresh_required(provider_id, store_id, &credential);
            request_from_oauth(provider_id, store_id, &credential, refresh_required).map(Some)
        }
        ResolveMode::Request => {
            if oauth_refresh_required(provider_id, store_id, &credential) {
                let refresh_lock = lock_refresh_at_root(root, store_id)?;
                let Some((current, revision)) = load_credential_snapshot_with_lock(&refresh_lock, store_id)? else {
                    return Ok(None);
                };
                let StoredCredential::OAuth(credential) = current else {
                    return Ok(None);
                };
                if !oauth_refresh_required(provider_id, store_id, &credential) {
                    return request_from_oauth(provider_id, store_id, &credential, false).map(Some);
                }
                let candidate = flow(provider_id)
                    .or_else(|| flow(store_id))
                    .ok_or_else(|| Error::Custody("credential has no refresh flow".into()))?;
                let refreshed = (candidate.refresh)(&credential).map_err(|error| match error {
                    Error::Deny(answer) => Error::Custody(format!(
                        "The {provider_id} sign-in has ended ({answer}). Sign in again with /login {provider_id}")),
                    other => other,
                })?;
                let request = request_from_oauth(provider_id, store_id, &refreshed, false)?;
                replace_refreshed_with_lock(&refresh_lock, store_id, &credential, &refreshed, &revision)?;
                return Ok(Some(request));
            }
            request_from_oauth(provider_id, store_id, &credential, false).map(Some)
        }
    }
}

pub(crate) fn stored_api_key_request(provider_id: &str, value: String) -> Result<RequestAuth, Error> {
    secret_request(
        provider_id,
        AuthSource::auth_store(provider_id, ["key"]),
        CredentialKind::ApiKey,
        value,
        None,
        BTreeMap::new(),
        false,
    )
}

fn oauth_refresh_required(
    provider_id: &str,
    store_id: &str,
    credential: &crate::store::OAuthCred,
) -> bool {
    provider_id != "openrouter"
        && flow(provider_id).or_else(|| flow(store_id)).is_some()
        && now_ms() >= credential.expires
}

pub(crate) fn request_from_oauth(
    provider_id: &str,
    store_id: &str,
    credential: &crate::store::OAuthCred,
    refresh_required: bool,
) -> Result<RequestAuth, Error> {
    secret_scheme(provider_id, CredentialKind::OAuth)?;
    if !matches!(provider_id, "openai-codex" | "openai-codex-device") && credential.base_url.is_some() {
        return Err(Error::Custody(
            "provider credential must not select a request base URL".into(),
        ));
    }
    let mut auth = to_auth(provider_id, credential);
    let secret = auth
        .api_key
        .take()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            (!credential.access.trim().is_empty()).then(|| credential.access.clone())
        })
        .ok_or_else(|| Error::Custody("OAuth credential has no usable access token".into()))?;
    secret_request(
        provider_id,
        AuthSource::auth_store(store_id, ["oauth"]),
        CredentialKind::OAuth,
        secret,
        auth.base_url.take(),
        auth.headers,
        refresh_required,
    )
}

fn secret_request(
    provider_id: &str,
    source: AuthSource,
    kind: CredentialKind,
    value: String,
    base_url: Option<String>,
    supplemental_headers: BTreeMap<String, String>,
    refresh_required: bool,
) -> Result<RequestAuth, Error> {
    if !valid_header_value(&value) {
        return Err(Error::Custody("credential is empty or invalid".into()));
    }
    let scheme = secret_scheme(provider_id, kind)?;
    let secret = SecretString::new(value);
    let mut headers = allowlisted_headers(supplemental_headers)?;
    let (header, header_value) = match scheme {
        AuthScheme::Bearer => (
            AuthHeader::Authorization,
            SecretString::new(format!("Bearer {}", secret.expose())),
        ),
        AuthScheme::Header(header) => (header, secret.clone()),
        AuthScheme::GoogleApplicationDefault | AuthScheme::AwsSigV4 => {
            return Err(Error::Custody("invalid secret authentication scheme".into()));
        }
    };
    if !valid_header_value(header_value.expose()) {
        return Err(Error::Custody(
            "credential header exceeds its size or syntax limit".into(),
        ));
    }
    if headers.insert(header, header_value).is_some() {
        return Err(Error::Custody(
            "duplicate credential header in authentication material".into(),
        ));
    }
    let base_url = base_url
        .map(|value| {
            ValidatedBaseUrl::parse(&value)
                .map_err(|_| Error::Custody("invalid provider base URL".into()))
        })
        .transpose()?;
    Ok(RequestAuth {
        provider_id: provider_id.into(),
        source,
        kind,
        scheme,
        secret: Some(secret),
        headers,
        base_url,
        ambient: None,
        refresh_required,
    })
}

pub(crate) fn secret_scheme(provider_id: &str, kind: CredentialKind) -> Result<AuthScheme, Error> {
    match kind {
        CredentialKind::OAuth if flow(provider_id).is_none() => {
            return Err(Error::Custody(if crate::env::env_keys(provider_id).is_empty() {
                format!("{provider_id} has no sign-in in OX")
            } else {
                format!("{provider_id} takes an API key, not an account: /login {provider_id}")
            }));
        }
        CredentialKind::ApiKey
            if matches!(provider_id, "openai-codex" | "openai-codex-device")
                || crate::env::env_keys(provider_id).is_empty() =>
        {
            return Err(Error::Custody(
                "provider does not accept API-key credentials".into(),
            ));
        }
        CredentialKind::Ambient => {
            return Err(Error::Custody(
                "ambient credentials cannot be encoded as a secret header".into(),
            ));
        }
        CredentialKind::ApiKey | CredentialKind::OAuth => {}
    }
    Ok(match provider_id {
        "anthropic" if kind == CredentialKind::ApiKey => {
            AuthScheme::Header(AuthHeader::XApiKey)
        }
        "google" | "google-vertex" => AuthScheme::Header(AuthHeader::XGoogApiKey),
        "azure-openai-responses" => AuthScheme::Header(AuthHeader::ApiKey),
        _ => AuthScheme::Bearer,
    })
}

fn allowlisted_headers(
    headers: BTreeMap<String, String>,
) -> Result<BTreeMap<AuthHeader, SecretString>, Error> {
    let mut allowed = BTreeMap::new();
    for (name, value) in headers {
        let header = AuthHeader::from_allowlisted(&name)
            .ok_or_else(|| Error::Custody("unsupported authentication header".into()))?;
        if !valid_header_value(&value)
            || allowed
                .insert(header, SecretString::new(value))
                .is_some()
        {
            return Err(Error::Custody(
                "invalid authentication header material".into(),
            ));
        }
    }
    Ok(allowed)
}

pub(crate) fn valid_header_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_AUTH_HEADER_BYTES
        && value.trim() == value
        && !value.bytes().any(|byte| byte.is_ascii_control())
}

fn vertex_adc(root: &std::path::Path) -> Result<Option<RequestAuth>, Error> {
    let stored = load_stored_env_at_root(root, "google-vertex")?;
    let context = default_provider_auth_context();
    vertex_adc_with(
        &stored,
        &|name| context.env(name),
        &|path| context.canonical_file_path(path),
    )
}

fn vertex_adc_with(
    stored: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
    canonical_file: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<RequestAuth>, Error> {
    let credentials = selected(
        stored,
        "google-vertex",
        "GOOGLE_APPLICATION_CREDENTIALS",
        env,
    )
    .or_else(|| {
        let path = "~/.config/gcloud/application_default_credentials.json";
        Some(Selected {
            value: path.into(),
            source: AuthSource::DefaultCredential {
                name: "gcloud application default credentials".into(),
            },
        })
    });
    let Some(credentials) = credentials else {
        return Ok(None);
    };
    let Some(credentials_path) = canonical_file(&credentials.value) else {
        return Ok(None);
    };
    if !valid_vertex_credentials_path(&credentials_path) {
        return Err(Error::Custody("invalid Vertex credentials path".into()));
    }
    let Some(project) = selected_first(
        stored,
        "google-vertex",
        &["GOOGLE_CLOUD_PROJECT", "GCLOUD_PROJECT"],
        env,
    )
    else {
        return Ok(None);
    };
    let Some(location) = selected(
        stored,
        "google-vertex",
        "GOOGLE_CLOUD_LOCATION",
        env,
    ) else {
        return Ok(None);
    };
    validate_vertex_project(&project.value)?;
    validate_vertex_location(&location.value)?;
    let source = AuthSource::Composite(vec![
        credentials.source.clone(),
        project.source.clone(),
        location.source.clone(),
    ]);
    Ok(Some(RequestAuth {
        provider_id: "google-vertex".into(),
        source,
        kind: CredentialKind::Ambient,
        scheme: AuthScheme::GoogleApplicationDefault,
        secret: None,
        headers: BTreeMap::new(),
        base_url: None,
        ambient: Some(AmbientAuthMaterial::Vertex(VertexAuthMaterial {
            credentials_path,
            credentials_source: credentials.source.label(),
            project: project.value,
            project_source: project.source.label(),
            location: location.value,
            location_source: location.source.label(),
        })),
        refresh_required: false,
    }))
}

fn valid_vertex_credentials_path(value: &str) -> bool {
    use std::path::{Component, Path};
    if value.trim() != value || value.bytes().any(|byte| byte.is_ascii_control()) {
        return false;
    }
    let lexical = Path::new(value);
    if !lexical.is_absolute() {
        return false;
    }
    !lexical
        .components()
        .any(|component| matches!(component, Component::CurDir | Component::ParentDir))
}

fn validate_vertex_project(value: &str) -> Result<(), Error> {
    if !value.is_empty()
        && value.len() <= 128
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        Ok(())
    } else {
        Err(Error::Custody("invalid Vertex project".into()))
    }
}

fn validate_vertex_location(value: &str) -> Result<(), Error> {
    if !value.is_empty()
        && value.len() <= 63
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        Ok(())
    } else {
        Err(Error::Custody("invalid Vertex location".into()))
    }
}

fn bedrock_request(
    root: &std::path::Path,
    mode: ResolveMode,
    lock: Option<&AuthDirLock>,
) -> Result<Option<RequestAuth>, Error> {
    let provider = "amazon-bedrock";
    let stored = match load_api_key_settings(root, provider, lock) {
        Ok(stored) => stored,
        Err(error) => return environment_request(provider)?.ok_or(error).map(Some),
    };
    let empty = BTreeMap::new();
    let settings = stored.as_ref().map_or(&empty, |settings| &settings.env);
    let context = default_provider_auth_context();
    let env = |name: &str| context.env(name);
    let selected = if let Some(profile) =
        selected(settings, provider, "AWS_PROFILE", &|_| None)
    {
        Some(bedrock_profile(profile, settings, &env)?)
    } else if let Some(request) = environment_request(provider)? {
        Some(request)
    } else if let Some(key) = stored.as_ref().and_then(|settings| settings.key.as_ref()) {
        Some(stored_api_key_request(provider, key.clone())?)
    } else if let Some(request) = bedrock_ambient_with(settings, &env)? {
        Some(request)
    } else if stored.is_some() {
        let region_source = selected_first(settings, provider, &["AWS_REGION", "AWS_DEFAULT_REGION"], &env);
        let region = region_source.as_ref().map(|selected| validate_region(selected.value.clone())).transpose()?;
        Some(ambient_request(
            provider,
            composite_source(AuthSource::auth_store(provider, ["ambient"]), region_source.as_ref()),
            AuthScheme::AwsSigV4,
            AmbientAuthMaterial::Bedrock(BedrockAuthMaterial::DefaultChain { region }),
        ))
    } else {
        None
    };
    match mode {
        ResolveMode::Request => selected.map(materialize_bedrock_request).transpose(),
        ResolveMode::Probe => Ok(selected),
    }
}

fn bedrock_profile(
    profile: Selected,
    stored: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<RequestAuth, Error> {
    if !valid_plain_material(&profile.value) {
        return Err(Error::Custody("invalid AWS profile name".into()));
    }
    let provider = "amazon-bedrock";
    let region_source = selected_first(stored, provider, &["AWS_REGION", "AWS_DEFAULT_REGION"], env);
    let region = region_source.as_ref().map(|selected| validate_region(selected.value.clone())).transpose()?;
    Ok(ambient_request(
        provider,
        composite_source(profile.source, region_source.as_ref()),
        AuthScheme::AwsSigV4,
        AmbientAuthMaterial::Bedrock(BedrockAuthMaterial::Profile { profile: profile.value, region }),
    ))
}

fn bedrock_ambient_with(
    stored: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<RequestAuth>, Error> {
    if let Some(token) = selected(
        stored,
        "amazon-bedrock",
        "AWS_BEARER_TOKEN_BEDROCK",
        env,
    ) {
        return secret_request(
            "amazon-bedrock",
            token.source,
            CredentialKind::ApiKey,
            token.value,
            None,
            BTreeMap::new(),
            false,
        )
        .map(Some);
    }
    if let Some(profile) = selected(stored, "amazon-bedrock", "AWS_PROFILE", env) {
        return bedrock_profile(profile, stored, env).map(Some);
    }
    let region_source = selected_first(
        stored,
        "amazon-bedrock",
        &["AWS_REGION", "AWS_DEFAULT_REGION"],
        env,
    );
    let region = region_source
        .as_ref()
        .map(|value| validate_region(value.value.clone()))
        .transpose()?;
    if let Some((access, secret, session_token, source)) = static_aws_credentials(stored, env)? {
        return Ok(Some(ambient_request(
            "amazon-bedrock",
            composite_source(source, region_source.as_ref()),
            AuthScheme::AwsSigV4,
            AmbientAuthMaterial::Bedrock(BedrockAuthMaterial::Environment {
                access_key_id: access,
                secret_access_key: secret,
                session_token,
                region,
            }),
        )));
    }
    if let Some((token_file, role_arn, role_session_name, source)) =
        web_identity_source(stored, env)?
    {
        return Ok(Some(ambient_request(
            "amazon-bedrock",
            composite_source(source, region_source.as_ref()),
            AuthScheme::AwsSigV4,
            AmbientAuthMaterial::Bedrock(BedrockAuthMaterial::WebIdentity {
                token_file,
                role_arn,
                role_session_name,
                region,
            }),
        )));
    }
    if let Some((source, container)) = container_source(stored, env)? {
        let source = composite_source(source, region_source.as_ref());
        let material = match container {
            ContainerSource::Relative {
                uri,
                authorization_token,
                authorization_token_file,
            } => BedrockAuthMaterial::ContainerRelative {
                uri,
                authorization_token,
                authorization_token_file,
                region,
            },
            ContainerSource::Full {
                uri,
                authorization_token,
                authorization_token_file,
            } => BedrockAuthMaterial::ContainerFull {
                uri,
                authorization_token,
                authorization_token_file,
                region,
            },
        };
        return Ok(Some(ambient_request(
            "amazon-bedrock",
            source,
            AuthScheme::AwsSigV4,
            AmbientAuthMaterial::Bedrock(material),
        )));
    }
    Ok(None)
}

fn static_aws_credentials(
    stored: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<(SecretString, SecretString, Option<SecretString>, AuthSource)>, Error> {
    let stored_access = stored
        .get("AWS_ACCESS_KEY_ID")
        .filter(|value| !value.trim().is_empty());
    let stored_secret = stored
        .get("AWS_SECRET_ACCESS_KEY")
        .filter(|value| !value.trim().is_empty());
    let stored_session_present = stored
        .get("AWS_SESSION_TOKEN")
        .is_some_and(|value| !value.trim().is_empty());
    if stored_access.is_some() || stored_secret.is_some() || stored_session_present {
        let (Some(access), Some(secret)) = (stored_access, stored_secret) else {
            return Err(Error::Custody(
                "incomplete stored AWS environment credentials".into(),
            ));
        };
        if !valid_header_value(access) || !valid_header_value(secret) {
            return Err(Error::Custody("invalid stored AWS credentials".into()));
        }
        let session = stored
            .get("AWS_SESSION_TOKEN")
            .filter(|value| !value.trim().is_empty())
            .map(|value| {
                valid_header_value(value)
                    .then(|| SecretString::new(value.clone()))
                    .ok_or_else(|| Error::Custody("invalid stored AWS session token".into()))
            })
            .transpose()?;
        let mut fields = vec!["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"];
        if session.is_some() {
            fields.push("AWS_SESSION_TOKEN");
        }
        return Ok(Some((
            SecretString::new(access.clone()),
            SecretString::new(secret.clone()),
            session,
            AuthSource::auth_store("amazon-bedrock", fields),
        )));
    }
    let access = env("AWS_ACCESS_KEY_ID").filter(|value| !value.trim().is_empty());
    let secret = env("AWS_SECRET_ACCESS_KEY").filter(|value| !value.trim().is_empty());
    if access.is_none() && secret.is_none() {
        return Ok(None);
    }
    let (Some(access), Some(secret)) = (access, secret) else {
        return Err(Error::Custody(
            "incomplete AWS environment credentials".into(),
        ));
    };
    if !valid_header_value(&access) || !valid_header_value(&secret) {
        return Err(Error::Custody("invalid AWS environment credentials".into()));
    }
    let session = env("AWS_SESSION_TOKEN")
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            valid_header_value(&value)
                .then(|| SecretString::new(value))
                .ok_or_else(|| Error::Custody("invalid AWS session token".into()))
        })
        .transpose()?;
    let mut names = vec!["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"];
    if session.is_some() {
        names.push("AWS_SESSION_TOKEN");
    }
    Ok(Some((
        SecretString::new(access),
        SecretString::new(secret),
        session,
        AuthSource::process_environment(names),
    )))
}

fn web_identity_source(
    stored: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<(String, String, Option<String>, AuthSource)>, Error> {
    const NAMES: &[&str] = &[
        "AWS_WEB_IDENTITY_TOKEN_FILE",
        "AWS_ROLE_ARN",
        "AWS_ROLE_SESSION_NAME",
    ];
    let stored_any = NAMES.iter().any(|name| stored_value(stored, name).is_some());
    let process = NAMES
        .iter()
        .map(|name| (*name, env_value(env, name)))
        .collect::<Vec<_>>();
    let process_any = process.iter().any(|(_, value)| value.is_some());
    if stored_any && process_any {
        return Err(Error::Custody(
            "AWS web identity fields span stored and process sources".into(),
        ));
    }
    if !stored_any && !process_any {
        return Ok(None);
    }
    let from_store = stored_any;
    let value = |name: &str| {
        if from_store {
            stored_value(stored, name)
        } else {
            process
                .iter()
                .find(|(candidate, _)| *candidate == name)
                .and_then(|(_, value)| value.clone())
        }
    };
    let token_file = value("AWS_WEB_IDENTITY_TOKEN_FILE");
    let role_arn = value("AWS_ROLE_ARN");
    let (Some(token_file), Some(role_arn)) = (token_file, role_arn) else {
        return Err(Error::Custody(
            "incomplete AWS web identity credentials".into(),
        ));
    };
    let role_session_name = value("AWS_ROLE_SESSION_NAME");
    if !valid_plain_material(&token_file)
        || !valid_plain_material(&role_arn)
        || role_session_name
            .as_deref()
            .is_some_and(|name| !valid_plain_material(name))
    {
        return Err(Error::Custody("invalid AWS web identity material".into()));
    }
    let mut names = vec!["AWS_WEB_IDENTITY_TOKEN_FILE", "AWS_ROLE_ARN"];
    if role_session_name.is_some() {
        names.push("AWS_ROLE_SESSION_NAME");
    }
    let source = if from_store {
        AuthSource::auth_store("amazon-bedrock", names)
    } else {
        AuthSource::process_environment(names)
    };
    Ok(Some((token_file, role_arn, role_session_name, source)))
}

enum ContainerSource {
    Relative {
        uri: String,
        authorization_token: Option<SecretString>,
        authorization_token_file: Option<String>,
    },
    Full {
        uri: String,
        authorization_token: Option<SecretString>,
        authorization_token_file: Option<String>,
    },
}

fn container_source(
    stored: &BTreeMap<String, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<(AuthSource, ContainerSource)>, Error> {
    const NAMES: &[&str] = &[
        "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
        "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        "AWS_CONTAINER_AUTHORIZATION_TOKEN",
        "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    ];
    let stored_any = NAMES.iter().any(|name| stored_value(stored, name).is_some());
    let process = NAMES
        .iter()
        .map(|name| (*name, env_value(env, name)))
        .collect::<Vec<_>>();
    let process_any = process.iter().any(|(_, value)| value.is_some());
    if stored_any && process_any {
        return Err(Error::Custody(
            "AWS container credential fields span stored and process sources".into(),
        ));
    }
    if !stored_any && !process_any {
        return Ok(None);
    }
    let from_store = stored_any;
    let value = |name: &str| {
        if from_store {
            stored_value(stored, name)
        } else {
            process
                .iter()
                .find(|(candidate, _)| *candidate == name)
                .and_then(|(_, value)| value.clone())
        }
    };
    let relative = value("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI");
    let full = value("AWS_CONTAINER_CREDENTIALS_FULL_URI");
    if relative.is_some() == full.is_some() {
        return Err(Error::Custody(
            "AWS container credentials require exactly one endpoint".into(),
        ));
    }
    let token = value("AWS_CONTAINER_AUTHORIZATION_TOKEN");
    let token_file = value("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE");
    if token.is_some() && token_file.is_some() {
        return Err(Error::Custody(
            "ambiguous AWS container authorization token sources".into(),
        ));
    }
    if token
        .as_deref()
        .is_some_and(|value| !valid_header_value(value))
        || token_file
            .as_deref()
            .is_some_and(|value| !valid_plain_material(value))
    {
        return Err(Error::Custody(
            "invalid AWS container authorization material".into(),
        ));
    }
    let mut names = Vec::new();
    let descriptor = if let Some(uri) = relative {
        if !valid_container_relative_uri(&uri) {
            return Err(Error::Custody(
                "invalid AWS container credentials relative URI".into(),
            ));
        }
        names.push("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI");
        ContainerSource::Relative {
            uri,
            authorization_token: token.map(SecretString::new),
            authorization_token_file: token_file.clone(),
        }
    } else {
        let uri = full.expect("exactly one container endpoint");
        if !valid_container_full_uri(&uri) {
            return Err(Error::Custody(
                "invalid AWS container credentials full URI".into(),
            ));
        }
        names.push("AWS_CONTAINER_CREDENTIALS_FULL_URI");
        ContainerSource::Full {
            uri,
            authorization_token: token.map(SecretString::new),
            authorization_token_file: token_file.clone(),
        }
    };
    if token_file.is_some() {
        names.push("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE");
    } else if descriptor_has_token(&descriptor) {
        names.push("AWS_CONTAINER_AUTHORIZATION_TOKEN");
    }
    let source = if from_store {
        AuthSource::auth_store("amazon-bedrock", names)
    } else {
        AuthSource::process_environment(names)
    };
    Ok(Some((source, descriptor)))
}

fn descriptor_has_token(descriptor: &ContainerSource) -> bool {
    match descriptor {
        ContainerSource::Relative {
            authorization_token,
            ..
        }
        | ContainerSource::Full {
            authorization_token,
            ..
        } => authorization_token.is_some(),
    }
}

fn stored_value(stored: &BTreeMap<String, String>, name: &str) -> Option<String> {
    stored
        .get(name)
        .cloned()
        .filter(|value| !value.trim().is_empty())
}

fn env_value(env: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    env(name).filter(|value| !value.trim().is_empty())
}

fn valid_container_relative_uri(value: &str) -> bool {
    value.starts_with('/')
        && !value.contains("//")
        && !value.contains('?')
        && !value.contains('#')
        && !value.contains('%')
        && !value
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ' || byte == b'\\')
        && !value
            .split('/')
            .any(|segment| segment == "." || segment == "..")
}

fn validate_region(region: String) -> Result<String, Error> {
    if !region.is_empty()
        && region.len() <= 32
        && region
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        Ok(region)
    } else {
        Err(Error::Custody("invalid AWS region".into()))
    }
}

fn valid_plain_material(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !value.bytes().any(|byte| byte.is_ascii_control())
}

fn valid_container_full_uri(value: &str) -> bool {
    if value.contains('@') || value.contains('?') || value.contains('#') {
        return false;
    }
    if value.starts_with("https://") {
        return ValidatedBaseUrl::parse(value).is_ok();
    }
    let Some(rest) = value.strip_prefix("http://") else {
        return false;
    };
    if ValidatedBaseUrl::parse(&format!("https://{rest}")).is_err() {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed
            .split_once(']')
            .map(|(host, _)| format!("[{host}]"))
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    matches!(
        host.as_str(),
        "localhost" | "[::1]" | "[fd00:ec2::23]" | "169.254.170.2" | "169.254.170.23"
    ) || canonical_loopback_ipv4(&host)
}

fn canonical_loopback_ipv4(host: &str) -> bool {
    let octets = host.split('.').collect::<Vec<_>>();
    octets.len() == 4
        && octets[0] == "127"
        && octets.iter().all(|octet| {
            octet
                .parse::<u8>()
                .ok()
                .is_some_and(|value| value.to_string() == *octet)
        })
}

fn ambient_request(
    provider_id: &str,
    source: AuthSource,
    scheme: AuthScheme,
    material: AmbientAuthMaterial,
) -> RequestAuth {
    RequestAuth {
        provider_id: provider_id.into(),
        source,
        kind: CredentialKind::Ambient,
        scheme,
        secret: None,
        headers: BTreeMap::new(),
        base_url: None,
        ambient: Some(material),
        refresh_required: false,
    }
}

#[derive(Clone)]
struct Selected {
    value: String,
    source: AuthSource,
}

fn selected(
    stored: &BTreeMap<String, String>,
    stored_provider_id: &str,
    name: &'static str,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Selected> {
    stored
        .get(name)
        .cloned()
        .filter(|value| !value.trim().is_empty())
        .map(|value| Selected {
            value,
            source: AuthSource::auth_store(stored_provider_id, [name]),
        })
        .or_else(|| {
            env(name)
                .filter(|value| !value.trim().is_empty())
                .map(|value| Selected {
                    value,
                    source: AuthSource::process_environment([name]),
                })
        })
}

fn selected_first(
    stored: &BTreeMap<String, String>,
    stored_provider_id: &str,
    names: &[&'static str],
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Selected> {
    names
        .iter()
        .find_map(|name| selected(stored, stored_provider_id, name, env))
}

fn composite_source(primary: AuthSource, extra: Option<&Selected>) -> AuthSource {
    match extra {
        Some(extra) => AuthSource::Composite(vec![primary, extra.source.clone()]),
        None => primary,
    }
}

fn into_legacy_result(request: RequestAuth) -> AuthResult {
    let source = match &request.ambient {
        Some(AmbientAuthMaterial::Vertex(_)) => "ADC".into(),
        Some(AmbientAuthMaterial::Bedrock(_)) => "AWS".into(),
        None
            if request.kind == CredentialKind::OAuth
                && matches!(&request.source, AuthSource::AuthStore { .. }) =>
        {
            "oauth".into()
        }
        None => request.source.label(),
    };
    let credential_header = match request.scheme {
        AuthScheme::Bearer => Some(AuthHeader::Authorization),
        AuthScheme::Header(header) => Some(header),
        AuthScheme::GoogleApplicationDefault | AuthScheme::AwsSigV4 => None,
    };
    let headers = request
        .headers
        .into_iter()
        .filter(|(name, _)| Some(*name) != credential_header)
        .map(|(name, value)| (name.as_str().into(), value.into_inner()))
        .collect();
    let api_key = request
        .secret
        .map(SecretString::into_inner)
        .or_else(|| request.ambient.is_some().then(|| "<authenticated>".into()));
    AuthResult {
        auth: ModelAuth {
            api_key,
            headers,
            base_url: request.base_url.map(ValidatedBaseUrl::into_string),
        },
        source,
    }
}

