mod ini;
mod system;

use crate::error::Error;
use crate::types::{BedrockAuthMaterial, SecretString};
use ini::{Profile, Profiles};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use url::{Host, Url};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwsCredentialErrorKind {
    Invalid,
    Unavailable,
    Expired,
    Limited,
    Io,
    Http,
    Process,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwsCredentialError {
    kind: AwsCredentialErrorKind,
    message: &'static str,
}

impl AwsCredentialError {
    const fn new(kind: AwsCredentialErrorKind, message: &'static str) -> Self {
        Self { kind, message }
    }

    const fn invalid(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Invalid, message)
    }

    const fn unavailable(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Unavailable, message)
    }

    const fn expired(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Expired, message)
    }

    const fn limited(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Limited, message)
    }

    const fn io(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Io, message)
    }

    const fn http(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Http, message)
    }

    const fn process(message: &'static str) -> Self {
        Self::new(AwsCredentialErrorKind::Process, message)
    }

    #[must_use]
    pub const fn kind(self) -> AwsCredentialErrorKind {
        self.kind
    }
}

impl fmt::Display for AwsCredentialError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for AwsCredentialError {}

impl From<AwsCredentialError> for Error {
    fn from(error: AwsCredentialError) -> Self {
        match error.kind {
            AwsCredentialErrorKind::Limited => Self::Limited(error.to_string()),
            AwsCredentialErrorKind::Io => Self::Io(error.to_string()),
            AwsCredentialErrorKind::Http | AwsCredentialErrorKind::Process => {
                Self::Model(error.to_string())
            }
            AwsCredentialErrorKind::Invalid
            | AwsCredentialErrorKind::Unavailable
            | AwsCredentialErrorKind::Expired => Self::Custody(error.to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwsCredentialSource {
    Environment,
    Profile,
    CredentialProcess,
    Sso,
    WebIdentity,
    AssumeRole,
    EcsRelative,
    EcsFull,
    ImdsV2,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AwsCredentials {
    pub access_key_id: SecretString,
    pub secret_access_key: SecretString,
    pub session_token: Option<SecretString>,
    pub expires_at_unix_seconds: Option<i64>,
    pub region: Option<String>,
    pub source: AwsCredentialSource,
}

impl fmt::Debug for AwsCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsCredentials")
            .field("access_key_id", &"[REDACTED]")
            .field("secret_access_key", &"[REDACTED]")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at_unix_seconds", &self.expires_at_unix_seconds)
            .field("region", &self.region)
            .field("source", &self.source)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AwsCredentialPolicy {
    pub(crate) refresh_before: Duration,
    pub(crate) io_timeout: Duration,
    pub(crate) process_timeout: Duration,
    pub(crate) max_ini_bytes: usize,
    pub(crate) max_ini_line_bytes: usize,
    pub(crate) max_profile_value_bytes: usize,
    pub(crate) max_token_file_bytes: usize,
    pub(crate) max_process_output_bytes: usize,
    pub(crate) max_http_response_bytes: usize,
    pub(crate) max_role_depth: usize,
}

impl Default for AwsCredentialPolicy {
    fn default() -> Self {
        Self {
            refresh_before: Duration::from_secs(5 * 60),
            io_timeout: Duration::from_secs(5),
            process_timeout: Duration::from_secs(5),
            max_ini_bytes: 1024 * 1024,
            max_ini_line_bytes: 16 * 1024,
            max_profile_value_bytes: 64 * 1024,
            max_token_file_bytes: 64 * 1024,
            max_process_output_bytes: 64 * 1024,
            max_http_response_bytes: 1024 * 1024,
            max_role_depth: 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AwsHttpMethod {
    Get,
    Put,
    Post,
}

impl AwsHttpMethod {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Put => "PUT",
            Self::Post => "POST",
        }
    }
}

pub(crate) struct AwsHttpRequest {
    pub(crate) method: AwsHttpMethod,
    pub(crate) uri: String,
    pub(crate) headers: Vec<(String, SecretString)>,
    pub(crate) body: Option<SecretString>,
    pub(crate) timeout: Duration,
    pub(crate) max_response_bytes: usize,
    pub(crate) use_environment_proxy: bool,
}

impl fmt::Debug for AwsHttpRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsHttpRequest")
            .field("method", &self.method)
            .field("uri", &redacted_uri(&self.uri))
            .field(
                "header_names",
                &self.headers.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("body", &self.body.as_ref().map(|_| "[REDACTED]"))
            .field("timeout", &self.timeout)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("use_environment_proxy", &self.use_environment_proxy)
            .finish()
    }
}

pub(crate) struct AwsHttpResponse {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
}

impl fmt::Debug for AwsHttpResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsHttpResponse")
            .field("status", &self.status)
            .field("body", &"[REDACTED]")
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

pub(crate) struct AwsProcessRequest {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) timeout: Duration,
    pub(crate) max_output_bytes: usize,
}

impl fmt::Debug for AwsProcessRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsProcessRequest")
            .field("program", &"[REDACTED_PATH]")
            .field("arg_count", &self.args.len())
            .field("timeout", &self.timeout)
            .field("max_output_bytes", &self.max_output_bytes)
            .finish()
    }
}

pub(crate) struct AwsProcessOutput {
    pub(crate) exit_code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) truncated: bool,
}

impl fmt::Debug for AwsProcessOutput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AwsProcessOutput")
            .field("exit_code", &self.exit_code)
            .field("stdout", &"[REDACTED]")
            .field("stdout_bytes", &self.stdout.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

pub(crate) trait AwsCredentialIo {
    fn env(&self, name: &str) -> Option<String>;

    fn read_file(
        &self,
        path: &Path,
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>, AwsCredentialError>;

    fn http(&self, request: &AwsHttpRequest) -> Result<AwsHttpResponse, AwsCredentialError>;

    fn run_process(
        &self,
        request: &AwsProcessRequest,
    ) -> Result<AwsProcessOutput, AwsCredentialError>;

    fn now_unix_seconds(&self) -> i64;
}

pub fn materialize(material: &BedrockAuthMaterial) -> Result<AwsCredentials, AwsCredentialError> {
    materialize_with(
        material,
        &system::SystemAwsCredentialIo,
        &AwsCredentialPolicy::default(),
    )
}

pub(crate) fn materialize_with(
    material: &BedrockAuthMaterial,
    io: &dyn AwsCredentialIo,
    policy: &AwsCredentialPolicy,
) -> Result<AwsCredentials, AwsCredentialError> {
    Resolver {
        io,
        policy,
        profiles: None,
    }
    .materialize(material)
}

struct Resolver<'a> {
    io: &'a dyn AwsCredentialIo,
    policy: &'a AwsCredentialPolicy,
    profiles: Option<Profiles>,
}

impl Resolver<'_> {
    fn materialize(
        &mut self,
        material: &BedrockAuthMaterial,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        match material {
            BedrockAuthMaterial::Environment {
                access_key_id,
                secret_access_key,
                session_token,
                region,
            } => credentials_from_secrets(
                access_key_id.clone(),
                secret_access_key.clone(),
                session_token.clone(),
                None,
                validate_optional_region(region.clone())?,
                AwsCredentialSource::Environment,
                self.io.now_unix_seconds(),
                self.policy,
            ),
            BedrockAuthMaterial::Profile { profile, region } => {
                let mut stack = Vec::new();
                self.resolve_profile(profile, region.clone(), true, &mut stack)?
                    .ok_or(AwsCredentialError::unavailable(
                        "AWS profile has no credential source",
                    ))
            }
            BedrockAuthMaterial::WebIdentity {
                token_file,
                role_arn,
                role_session_name,
                region,
            } => self.web_identity(
                token_file,
                role_arn,
                role_session_name.as_deref(),
                validate_optional_region(region.clone())?,
            ),
            BedrockAuthMaterial::ContainerRelative {
                uri,
                authorization_token,
                authorization_token_file,
                region,
            } => {
                let uri = validate_relative_container_uri(uri)?;
                let token = self.container_token(
                    authorization_token.as_ref(),
                    authorization_token_file.as_deref(),
                )?;
                self.container(
                    &format!("http://169.254.170.2{uri}"),
                    token,
                    validate_optional_region(region.clone())?,
                    AwsCredentialSource::EcsRelative,
                )
            }
            BedrockAuthMaterial::ContainerFull {
                uri,
                authorization_token,
                authorization_token_file,
                region,
            } => {
                validate_full_container_uri(uri)?;
                let token = self.container_token(
                    authorization_token.as_ref(),
                    authorization_token_file.as_deref(),
                )?;
                self.container(
                    uri,
                    token,
                    validate_optional_region(region.clone())?,
                    AwsCredentialSource::EcsFull,
                )
            }
            BedrockAuthMaterial::DefaultChain { region } => {
                self.default_chain(validate_optional_region(region.clone())?)
            }
        }
    }

    fn default_chain(
        &mut self,
        selected_region: Option<String>,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        let selected_region = validate_optional_region(
            selected_region
                .or_else(|| self.env_nonempty("AWS_REGION"))
                .or_else(|| self.env_nonempty("AWS_DEFAULT_REGION")),
        )?;
        if let Some(profile) = self
            .env_nonempty("AWS_PROFILE")
            .or_else(|| self.env_nonempty("AWS_DEFAULT_PROFILE"))
        {
            let mut stack = Vec::new();
            return self
                .resolve_profile(&profile, selected_region, true, &mut stack)?
                .ok_or(AwsCredentialError::unavailable(
                    "AWS profile has no credential source",
                ));
        }
        if let Some(credentials) = self.environment_credentials(selected_region.clone())? {
            return Ok(credentials);
        }

        let default_region = self
            .profiles()?
            .get("default")
            .and_then(|profile| profile.get("region"))
            .cloned();
        let profile_region = selected_region.clone().or(default_region);
        let mut stack = Vec::new();
        if let Some(credentials) =
            self.resolve_profile("default", profile_region.clone(), false, &mut stack)?
        {
            return Ok(credentials);
        }

        let token_file = self.env_nonempty("AWS_WEB_IDENTITY_TOKEN_FILE");
        let role_arn = self.env_nonempty("AWS_ROLE_ARN");
        if token_file.is_some() || role_arn.is_some() {
            let (Some(token_file), Some(role_arn)) = (token_file, role_arn) else {
                return Err(AwsCredentialError::invalid(
                    "incomplete AWS web identity environment",
                ));
            };
            return self.web_identity(
                &token_file,
                &role_arn,
                self.env_nonempty("AWS_ROLE_SESSION_NAME").as_deref(),
                profile_region,
            );
        }

        if let Some(relative) = self.env_nonempty("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI") {
            let relative = validate_relative_container_uri(&relative)?;
            let token = self.container_token_from_environment()?;
            return self.container(
                &format!("http://169.254.170.2{relative}"),
                token,
                profile_region,
                AwsCredentialSource::EcsRelative,
            );
        }
        if let Some(full) = self.env_nonempty("AWS_CONTAINER_CREDENTIALS_FULL_URI") {
            validate_full_container_uri(&full)?;
            let token = self.container_token_from_environment()?;
            return self.container(
                &full,
                token,
                profile_region,
                AwsCredentialSource::EcsFull,
            );
        }
        self.imds(profile_region)
    }

    fn profiles(&mut self) -> Result<&Profiles, AwsCredentialError> {
        if self.profiles.is_none() {
            self.profiles = Some(Profiles::load(self.io, self.policy)?);
        }
        self.profiles
            .as_ref()
            .ok_or(AwsCredentialError::io("AWS profile state was not initialized"))
    }

    fn resolve_profile(
        &mut self,
        name: &str,
        region_override: Option<String>,
        required: bool,
        stack: &mut Vec<String>,
    ) -> Result<Option<AwsCredentials>, AwsCredentialError> {
        if stack.len() >= self.policy.max_role_depth {
            return Err(AwsCredentialError::limited(
                "AWS profile role depth exceeded",
            ));
        }
        if stack.iter().any(|entry| entry == name) {
            return Err(AwsCredentialError::invalid("AWS profile role cycle"));
        }
        let Some(profile) = self.profiles()?.get(name).cloned() else {
            return if required {
                Err(AwsCredentialError::unavailable("AWS profile was not found"))
            } else {
                Ok(None)
            };
        };
        let region = validate_optional_region(
            region_override.or_else(|| profile.get("region").cloned()),
        )?;
        validate_profile_shape(&profile)?;

        stack.push(name.to_string());
        let resolved = self.resolve_profile_value(name, &profile, region, stack);
        stack.pop();
        resolved
    }

    fn resolve_profile_value(
        &mut self,
        name: &str,
        profile: &Profile,
        region: Option<String>,
        stack: &mut Vec<String>,
    ) -> Result<Option<AwsCredentials>, AwsCredentialError> {
        let static_present = has_any(
            profile,
            &[
                "aws_access_key_id",
                "aws_secret_access_key",
                "aws_session_token",
            ],
        );
        if static_present {
            let access = required_profile_value(profile, "aws_access_key_id")?;
            let secret = required_profile_value(profile, "aws_secret_access_key")?;
            let session = profile.get("aws_session_token").cloned();
            return credentials_from_strings(
                access,
                secret,
                session,
                None,
                region,
                AwsCredentialSource::Profile,
                self.io.now_unix_seconds(),
                self.policy,
            )
            .map(Some);
        }

        if let Some(command) = profile.get("credential_process") {
            return self.credential_process(command, region).map(Some);
        }

        let role = profile.get("role_arn");
        let web_token = profile.get("web_identity_token_file");
        if role.is_some() || web_token.is_some() {
            if let Some(web_token) = web_token {
                let role = role.ok_or(AwsCredentialError::invalid(
                    "AWS web identity profile is missing role_arn",
                ))?;
                return self
                    .web_identity(
                        web_token,
                        role,
                        profile.get("role_session_name").map(String::as_str),
                        region,
                    )
                    .map(Some);
            }
            let role = role.ok_or(AwsCredentialError::invalid(
                "AWS role profile is missing role_arn",
            ))?;
            validate_role_arn(role)?;
            let source_profile = profile.get("source_profile").map(String::as_str);
            let credential_source = profile.get("credential_source").map(String::as_str);
            let base = match (source_profile, credential_source) {
                (Some(source), None) => {
                    self.resolve_profile(source, None, true, stack)?
                        .ok_or(AwsCredentialError::unavailable(
                            "AWS source profile has no credentials",
                        ))?
                }
                (None, Some("Environment")) => self
                    .environment_credentials(None)?
                    .ok_or(AwsCredentialError::unavailable(
                        "AWS Environment credential_source is unavailable",
                    ))?,
                (None, Some("EcsContainer")) => self.container_from_environment(None)?,
                (None, Some("Ec2InstanceMetadata")) => self.imds(None)?,
                (None, Some(_)) => {
                    return Err(AwsCredentialError::invalid(
                        "unsupported AWS credential_source",
                    ))
                }
                _ => {
                    return Err(AwsCredentialError::invalid(
                        "AWS role profile needs one credential source",
                    ))
                }
            };
            return self
                .assume_role(
                    role,
                    profile.get("role_session_name").map(String::as_str),
                    profile.get("external_id").map(String::as_str),
                    &base,
                    region,
                )
                .map(Some);
        }

        if profile.keys().any(|key| key.starts_with("sso_")) {
            return self
                .process_credentials(
                    "aws",
                    vec!["configure".into(), "export-credentials".into(), format!("--profile={name}"),
                        "--format".into(), "process".into(), "--no-cli-pager".into()],
                    region,
                    AwsCredentialSource::Sso,
                )
                .map(Some);
        }
        if has_any(profile, &["source_profile", "credential_source"]) {
            return Err(AwsCredentialError::unavailable(
                "AWS profile credential method is unsupported",
            ));
        }
        Ok(None)
    }

    fn environment_credentials(
        &self,
        region: Option<String>,
    ) -> Result<Option<AwsCredentials>, AwsCredentialError> {
        let access = self.env_nonempty("AWS_ACCESS_KEY_ID");
        let secret = self.env_nonempty("AWS_SECRET_ACCESS_KEY");
        let session = self.env_nonempty("AWS_SESSION_TOKEN");
        if access.is_none() && secret.is_none() && session.is_none() {
            return Ok(None);
        }
        let (Some(access), Some(secret)) = (access, secret) else {
            return Err(AwsCredentialError::invalid(
                "incomplete AWS environment credentials",
            ));
        };
        credentials_from_strings(
            access,
            secret,
            session,
            None,
            region,
            AwsCredentialSource::Environment,
            self.io.now_unix_seconds(),
            self.policy,
        )
        .map(Some)
    }

    fn credential_process(
        &self,
        command: &str,
        region: Option<String>,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        let words = parse_process_command(command)?;
        let (program, args) = words
            .split_first()
            .ok_or(AwsCredentialError::invalid("empty AWS credential_process"))?;
        self.process_credentials(program, args.to_vec(), region, AwsCredentialSource::CredentialProcess)
    }

    fn process_credentials(
        &self,
        program: &str,
        args: Vec<String>,
        region: Option<String>,
        source: AwsCredentialSource,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        let request = AwsProcessRequest {
            program: program.into(),
            args,
            timeout: self.policy.process_timeout,
            max_output_bytes: self.policy.max_process_output_bytes,
        };
        let output = self.io.run_process(&request)?;
        if output.truncated || output.stdout.len() > self.policy.max_process_output_bytes {
            return Err(AwsCredentialError::limited(
                "AWS credential_process output is too large",
            ));
        }
        if output.exit_code != Some(0) {
            return Err(AwsCredentialError::process(
                "AWS credential_process exited unsuccessfully",
            ));
        }
        let parsed: ProcessCredentials = serde_json::from_slice(&output.stdout)
            .map_err(|_| AwsCredentialError::invalid("invalid AWS credential_process JSON"))?;
        credentials_from_strings(
            parsed.access_key_id,
            parsed.secret_access_key,
            parsed.session_token,
            parse_expiration(parsed.expiration.as_deref())?,
            region,
            source,
            self.io.now_unix_seconds(),
            self.policy,
        )
    }

    fn web_identity(
        &self,
        token_file: &str,
        role_arn: &str,
        role_session_name: Option<&str>,
        region: Option<String>,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        validate_role_arn(role_arn)?;
        let session_name = role_session_name
            .map(str::to_string)
            .unwrap_or_else(|| format!("ox-{}", self.io.now_unix_seconds().max(0)));
        validate_role_session_name(&session_name)?;
        let endpoint = sts_endpoint(region.as_deref(), role_arn)?;
        let token = self.read_secret_file(token_file)?;
        let fields = [
            ("Action", "AssumeRoleWithWebIdentity"),
            ("RoleArn", role_arn),
            ("RoleSessionName", session_name.as_str()),
            ("Version", "2011-06-15"),
            ("WebIdentityToken", token.expose()),
        ];
        let body = form_body(&fields);
        let response = self.io.http(&AwsHttpRequest {
            method: AwsHttpMethod::Post,
            uri: endpoint.uri,
            headers: vec![secret_header(
                "Content-Type",
                "application/x-www-form-urlencoded",
            )],
            body: Some(SecretString::new(body)),
            timeout: self.policy.io_timeout,
            max_response_bytes: self.policy.max_http_response_bytes,
            use_environment_proxy: true,
        })?;
        parse_sts_response(
            response,
            region,
            AwsCredentialSource::WebIdentity,
            self.io.now_unix_seconds(),
            self.policy,
        )
    }

    fn assume_role(
        &self,
        role_arn: &str,
        role_session_name: Option<&str>,
        external_id: Option<&str>,
        base: &AwsCredentials,
        region: Option<String>,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        validate_role_arn(role_arn)?;
        let session_name = role_session_name
            .map(str::to_string)
            .unwrap_or_else(|| format!("ox-{}", self.io.now_unix_seconds().max(0)));
        validate_role_session_name(&session_name)?;
        if external_id.is_some_and(|value| !valid_plain(value, 1224)) {
            return Err(AwsCredentialError::invalid("invalid AWS external_id"));
        }
        let endpoint = sts_endpoint(region.as_deref(), role_arn)?;
        let mut fields = vec![
            ("Action", "AssumeRole"),
            ("RoleArn", role_arn),
            ("RoleSessionName", session_name.as_str()),
            ("Version", "2011-06-15"),
        ];
        if let Some(external_id) = external_id {
            fields.push(("ExternalId", external_id));
        }
        fields.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let body = form_body(&fields);
        let headers = sigv4_headers(
            &endpoint,
            &body,
            base,
            self.io.now_unix_seconds(),
        )?;
        let response = self.io.http(&AwsHttpRequest {
            method: AwsHttpMethod::Post,
            uri: endpoint.uri,
            headers,
            body: Some(SecretString::new(body)),
            timeout: self.policy.io_timeout,
            max_response_bytes: self.policy.max_http_response_bytes,
            use_environment_proxy: true,
        })?;
        parse_sts_response(
            response,
            region,
            AwsCredentialSource::AssumeRole,
            self.io.now_unix_seconds(),
            self.policy,
        )
    }

    fn container_from_environment(
        &self,
        region: Option<String>,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        if let Some(relative) = self.env_nonempty("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI") {
            let relative = validate_relative_container_uri(&relative)?;
            return self.container(
                &format!("http://169.254.170.2{relative}"),
                self.container_token_from_environment()?,
                region,
                AwsCredentialSource::EcsRelative,
            );
        }
        if let Some(full) = self.env_nonempty("AWS_CONTAINER_CREDENTIALS_FULL_URI") {
            validate_full_container_uri(&full)?;
            return self.container(
                &full,
                self.container_token_from_environment()?,
                region,
                AwsCredentialSource::EcsFull,
            );
        }
        Err(AwsCredentialError::unavailable(
            "AWS container credential source is unavailable",
        ))
    }

    fn container_token_from_environment(&self) -> Result<Option<SecretString>, AwsCredentialError> {
        let token = self
            .env_nonempty("AWS_CONTAINER_AUTHORIZATION_TOKEN")
            .map(SecretString::new);
        let token_file = self.env_nonempty("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE");
        self.container_token(token.as_ref(), token_file.as_deref())
    }

    fn container_token(
        &self,
        token: Option<&SecretString>,
        token_file: Option<&str>,
    ) -> Result<Option<SecretString>, AwsCredentialError> {
        if token.is_some() && token_file.is_some() {
            return Err(AwsCredentialError::invalid(
                "ambiguous AWS container authorization token",
            ));
        }
        if let Some(token) = token {
            validate_secret(token.expose(), "invalid AWS container authorization token")?;
            return Ok(Some(token.clone()));
        }
        token_file.map(|path| self.read_secret_file(path)).transpose()
    }

    fn container(
        &self,
        uri: &str,
        authorization: Option<SecretString>,
        region: Option<String>,
        source: AwsCredentialSource,
    ) -> Result<AwsCredentials, AwsCredentialError> {
        validate_full_container_uri(uri)?;
        let mut headers = Vec::new();
        if let Some(authorization) = authorization {
            headers.push(("Authorization".to_string(), authorization));
        }
        let response = self.io.http(&AwsHttpRequest {
            method: AwsHttpMethod::Get,
            uri: uri.to_string(),
            headers,
            body: None,
            timeout: self.policy.io_timeout,
            max_response_bytes: self.policy.max_http_response_bytes,
            use_environment_proxy: uri.starts_with("https://"),
        })?;
        parse_json_response(
            response,
            region,
            source,
            self.io.now_unix_seconds(),
            self.policy,
            true,
        )
    }

    fn imds(&self, region: Option<String>) -> Result<AwsCredentials, AwsCredentialError> {
        if let Some(disabled) = self.env_nonempty("AWS_EC2_METADATA_DISABLED") {
            if disabled.eq_ignore_ascii_case("true") {
                return Err(AwsCredentialError::unavailable("AWS IMDS is disabled"));
            }
        }
        let base = "http://169.254.169.254";
        let token_response = self.io.http(&AwsHttpRequest {
            method: AwsHttpMethod::Put,
            uri: format!("{base}/latest/api/token"),
            headers: vec![secret_header(
                "X-aws-ec2-metadata-token-ttl-seconds",
                "21600",
            )],
            body: None,
            timeout: self.policy.io_timeout,
            max_response_bytes: self.policy.max_token_file_bytes,
            use_environment_proxy: false,
        })?;
        let token = response_secret(
            token_response,
            self.policy.max_token_file_bytes,
            "AWS IMDSv2 token request failed",
        )?;
        let role_response = self.io.http(&AwsHttpRequest {
            method: AwsHttpMethod::Get,
            uri: format!("{base}/latest/meta-data/iam/security-credentials/"),
            headers: vec![("X-aws-ec2-metadata-token".to_string(), token.clone())],
            body: None,
            timeout: self.policy.io_timeout,
            max_response_bytes: 4096,
            use_environment_proxy: false,
        })?;
        let role = response_plain(role_response, 4096, "AWS IMDS role request failed")?;
        if role.is_empty()
            || role.len() > 128
            || !role.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'=' | b',' | b'.' | b'@' | b'_' | b'-')
            })
        {
            return Err(AwsCredentialError::invalid("invalid AWS IMDS role name"));
        }
        let credentials_response = self.io.http(&AwsHttpRequest {
            method: AwsHttpMethod::Get,
            uri: format!("{base}/latest/meta-data/iam/security-credentials/{role}"),
            headers: vec![("X-aws-ec2-metadata-token".to_string(), token)],
            body: None,
            timeout: self.policy.io_timeout,
            max_response_bytes: self.policy.max_http_response_bytes,
            use_environment_proxy: false,
        })?;
        parse_json_response(
            credentials_response,
            region,
            AwsCredentialSource::ImdsV2,
            self.io.now_unix_seconds(),
            self.policy,
            true,
        )
    }

    fn read_secret_file(&self, raw_path: &str) -> Result<SecretString, AwsCredentialError> {
        let path = expand_secret_path(self.io, raw_path)?;
        let bytes = self
            .io
            .read_file(&path, self.policy.max_token_file_bytes)?
            .ok_or(AwsCredentialError::unavailable(
                "AWS credential token file was not found",
            ))?;
        if bytes.len() > self.policy.max_token_file_bytes {
            return Err(AwsCredentialError::limited(
                "AWS credential token file is too large",
            ));
        }
        let value = String::from_utf8(bytes)
            .map_err(|_| AwsCredentialError::invalid("AWS credential token is not UTF-8"))?;
        let value = value.trim().to_string();
        validate_secret(&value, "invalid AWS credential token")?;
        Ok(SecretString::new(value))
    }

    fn env_nonempty(&self, name: &str) -> Option<String> {
        self.io.env(name).filter(|value| !value.is_empty())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ProcessCredentials {
    access_key_id: String,
    secret_access_key: String,
    #[serde(default)]
    session_token: Option<String>,
    #[serde(default)]
    expiration: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ServiceCredentials {
    access_key_id: String,
    secret_access_key: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    expiration: Option<String>,
    #[serde(default)]
    code: Option<String>,
}

fn parse_json_response(
    response: AwsHttpResponse,
    region: Option<String>,
    source: AwsCredentialSource,
    now: i64,
    policy: &AwsCredentialPolicy,
    expiration_required: bool,
) -> Result<AwsCredentials, AwsCredentialError> {
    if response.status != 200 {
        return Err(AwsCredentialError::http(
            "AWS credential endpoint returned an error",
        ));
    }
    if response.body.len() > policy.max_http_response_bytes {
        return Err(AwsCredentialError::limited(
            "AWS credential response is too large",
        ));
    }
    let parsed: ServiceCredentials = serde_json::from_slice(&response.body)
        .map_err(|_| AwsCredentialError::invalid("invalid AWS credential response JSON"))?;
    if parsed
        .code
        .as_deref()
        .is_some_and(|code| code != "Success")
    {
        return Err(AwsCredentialError::http(
            "AWS credential endpoint reported failure",
        ));
    }
    let expiration = parse_expiration(parsed.expiration.as_deref())?;
    if expiration_required && expiration.is_none() {
        return Err(AwsCredentialError::invalid(
            "AWS credential response omitted expiration",
        ));
    }
    credentials_from_strings(
        parsed.access_key_id,
        parsed.secret_access_key,
        parsed.token,
        expiration,
        region,
        source,
        now,
        policy,
    )
}

fn parse_sts_response(
    response: AwsHttpResponse,
    region: Option<String>,
    source: AwsCredentialSource,
    now: i64,
    policy: &AwsCredentialPolicy,
) -> Result<AwsCredentials, AwsCredentialError> {
    if response.status != 200 {
        return Err(AwsCredentialError::http("AWS STS returned an error"));
    }
    if response.body.len() > policy.max_http_response_bytes {
        return Err(AwsCredentialError::limited("AWS STS response is too large"));
    }
    let text = std::str::from_utf8(&response.body)
        .map_err(|_| AwsCredentialError::invalid("AWS STS response is not UTF-8"))?;
    let fields = parse_sts_xml(text)?;
    let access = fields
        .get("AccessKeyId")
        .cloned()
        .ok_or(AwsCredentialError::invalid("AWS STS omitted AccessKeyId"))?;
    let secret = fields
        .get("SecretAccessKey")
        .cloned()
        .ok_or(AwsCredentialError::invalid("AWS STS omitted SecretAccessKey"))?;
    let token = fields
        .get("SessionToken")
        .cloned()
        .ok_or(AwsCredentialError::invalid("AWS STS omitted SessionToken"))?;
    let expiration = fields
        .get("Expiration")
        .ok_or(AwsCredentialError::invalid("AWS STS omitted Expiration"))?;
    credentials_from_strings(
        access,
        secret,
        Some(token),
        parse_expiration(Some(expiration))?,
        region,
        source,
        now,
        policy,
    )
}

fn parse_sts_xml(text: &str) -> Result<BTreeMap<String, String>, AwsCredentialError> {
    let targets = ["AccessKeyId", "SecretAccessKey", "SessionToken", "Expiration"];
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut stack = Vec::<String>::new();
    let mut credential_blocks = 0_usize;
    let mut fields = BTreeMap::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                let qualified_name = start.name();
                let name = qualified_name.as_ref();
                let local = name.rsplit(':').next().unwrap_or(name);
                if local == "Credentials" {
                    credential_blocks += 1;
                    if credential_blocks > 1 {
                        return Err(AwsCredentialError::invalid(
                            "duplicate AWS STS Credentials block",
                        ));
                    }
                }
                stack.push(local.to_string());
            }
            Ok(Event::Text(value)) => {
                let target = stack.last().filter(|name| targets.contains(&name.as_str()));
                let inside_credentials = stack
                    .get(stack.len().saturating_sub(2))
                    .is_some_and(|name| name == "Credentials");
                if let Some(name) = target.filter(|_| inside_credentials) {
                    let decoded = quick_xml::escape::unescape(value.as_ref())
                        .map_err(|_| AwsCredentialError::invalid("invalid AWS STS XML"))?
                        .into_owned();
                    if fields.insert(name.clone(), decoded).is_some() {
                        return Err(AwsCredentialError::invalid(
                            "duplicate AWS STS credential field",
                        ));
                    }
                }
            }
            Ok(Event::End(_)) => {
                stack.pop().ok_or(AwsCredentialError::invalid(
                    "invalid AWS STS XML nesting",
                ))?;
            }
            Ok(Event::DocType(_)) => {
                return Err(AwsCredentialError::invalid("AWS STS XML DTD is forbidden"))
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(AwsCredentialError::invalid("invalid AWS STS XML")),
        }
    }
    if credential_blocks != 1 || !stack.is_empty() {
        return Err(AwsCredentialError::invalid(
            "AWS STS response omitted Credentials",
        ));
    }
    Ok(fields)
}

fn credentials_from_strings(
    access: String,
    secret: String,
    session: Option<String>,
    expiration: Option<i64>,
    region: Option<String>,
    source: AwsCredentialSource,
    now: i64,
    policy: &AwsCredentialPolicy,
) -> Result<AwsCredentials, AwsCredentialError> {
    credentials_from_secrets(
        SecretString::new(access),
        SecretString::new(secret),
        session.map(SecretString::new),
        expiration,
        validate_optional_region(region)?,
        source,
        now,
        policy,
    )
}

fn credentials_from_secrets(
    access: SecretString,
    secret: SecretString,
    session: Option<SecretString>,
    expiration: Option<i64>,
    region: Option<String>,
    source: AwsCredentialSource,
    now: i64,
    policy: &AwsCredentialPolicy,
) -> Result<AwsCredentials, AwsCredentialError> {
    validate_secret(access.expose(), "invalid AWS access key")?;
    validate_secret(secret.expose(), "invalid AWS secret key")?;
    if let Some(token) = session.as_ref() {
        validate_secret(token.expose(), "invalid AWS session token")?;
    }
    if expiration.is_some_and(|expires| {
        expires < now.saturating_add(policy.refresh_before.as_secs() as i64)
    }) {
        return Err(AwsCredentialError::expired(
            "AWS credentials expire in less than five minutes",
        ));
    }
    Ok(AwsCredentials {
        access_key_id: access,
        secret_access_key: secret,
        session_token: session,
        expires_at_unix_seconds: expiration,
        region,
        source,
    })
}

fn validate_profile_shape(profile: &Profile) -> Result<(), AwsCredentialError> {
    let static_present = has_any(
        profile,
        &[
            "aws_access_key_id",
            "aws_secret_access_key",
            "aws_session_token",
        ],
    );
    let process = profile.contains_key("credential_process");
    let role = profile.contains_key("role_arn");
    let web = profile.contains_key("web_identity_token_file");
    let source = has_any(profile, &["source_profile", "credential_source"]);
    let methods = usize::from(static_present)
        + usize::from(process)
        + usize::from(web)
        + usize::from(role && !web);
    if methods > 1
        || static_present && source
        || process && source
        || web && source
        || profile.contains_key("source_profile") && profile.contains_key("credential_source")
    {
        return Err(AwsCredentialError::invalid(
            "ambiguous AWS profile credential sources",
        ));
    }
    if static_present
        && (!profile.contains_key("aws_access_key_id")
            || !profile.contains_key("aws_secret_access_key"))
    {
        return Err(AwsCredentialError::invalid(
            "incomplete AWS profile static credentials",
        ));
    }
    Ok(())
}

fn has_any(profile: &Profile, names: &[&str]) -> bool {
    names.iter().any(|name| profile.contains_key(*name))
}

fn required_profile_value(
    profile: &Profile,
    name: &str,
) -> Result<String, AwsCredentialError> {
    profile
        .get(name)
        .filter(|value| !value.is_empty())
        .cloned()
        .ok_or(AwsCredentialError::invalid(
            "AWS profile has incomplete credentials",
        ))
}

fn validate_role_arn(role: &str) -> Result<(), AwsCredentialError> {
    if !valid_plain(role, 2048) || !role.starts_with("arn:") || !role.contains(":role/") {
        return Err(AwsCredentialError::invalid("invalid AWS role ARN"));
    }
    Ok(())
}

fn validate_role_session_name(name: &str) -> Result<(), AwsCredentialError> {
    if !(2..=64).contains(&name.len())
        || !name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'=' | b',' | b'.' | b'@' | b'-')
        })
    {
        return Err(AwsCredentialError::invalid(
            "invalid AWS role session name",
        ));
    }
    Ok(())
}

fn validate_secret(value: &str, message: &'static str) -> Result<(), AwsCredentialError> {
    if !valid_plain(value, 64 * 1024) {
        return Err(AwsCredentialError::invalid(message));
    }
    Ok(())
}

fn valid_plain(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.trim() == value
        && !value.bytes().any(|byte| byte.is_ascii_control())
}

fn validate_optional_region(region: Option<String>) -> Result<Option<String>, AwsCredentialError> {
    region
        .map(|region| {
            if region.is_empty()
                || region.len() > 64
                || !region
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return Err(AwsCredentialError::invalid("invalid AWS region"));
            }
            Ok(region)
        })
        .transpose()
}

fn validate_relative_container_uri(uri: &str) -> Result<String, AwsCredentialError> {
    if uri.len() > 4096
        || !uri.starts_with('/')
        || uri.starts_with("//")
        || uri.contains('?')
        || uri.contains('#')
        || uri.contains('\\')
        || uri.bytes().any(|byte| byte.is_ascii_control() || byte == b' ')
        || uri.split('/').any(dangerous_path_segment)
    {
        return Err(AwsCredentialError::invalid(
            "invalid AWS container relative URI",
        ));
    }
    Ok(uri.to_string())
}

fn validate_full_container_uri(uri: &str) -> Result<(), AwsCredentialError> {
    if uri.len() > 4096
        || uri.trim() != uri
        || uri.contains('\\')
        || uri.bytes().any(|byte| byte.is_ascii_control() || byte == b' ')
        || uri.contains('?')
        || uri.contains('#')
        || raw_path_has_dot_segments(uri)
    {
        return Err(AwsCredentialError::invalid(
            "invalid AWS container credential URI",
        ));
    }
    let parsed = Url::parse(uri)
        .map_err(|_| AwsCredentialError::invalid("invalid AWS container credential URI"))?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.host().is_none()
        || parsed.port() == Some(0)
        || !matches!(parsed.scheme(), "http" | "https")
    {
        return Err(AwsCredentialError::invalid(
            "invalid AWS container credential URI",
        ));
    }
    if parsed.scheme() == "http" {
        let host = parsed
            .host()
            .ok_or(AwsCredentialError::invalid(
                "invalid AWS container credential URI",
            ))?;
        if !allowed_http_container_host(host.clone())
            || matches!(host, Host::Ipv4(address) if raw_authority_host(uri) != address.to_string())
        {
            return Err(AwsCredentialError::invalid(
                "untrusted AWS container credential URI",
            ));
        }
    }
    Ok(())
}

fn raw_path_has_dot_segments(uri: &str) -> bool {
    let path = uri
        .split_once("://")
        .map(|(_, rest)| rest.split_once('/').map(|(_, path)| path).unwrap_or(""))
        .unwrap_or("");
    path.split('/').any(dangerous_path_segment)
}

fn dangerous_path_segment(segment: &str) -> bool {
    let segment = segment.to_ascii_lowercase();
    matches!(segment.as_str(), "." | "..")
        || segment.contains("%2e")
        || segment.contains("%2f")
        || segment.contains("%5c")
}

fn raw_authority_host(uri: &str) -> String {
    let authority = uri
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    if let Some(bracketed) = authority.strip_prefix('[') {
        return bracketed
            .split_once(']')
            .map(|(host, _)| host.to_string())
            .unwrap_or_default();
    }
    authority.split(':').next().unwrap_or("").to_string()
}

fn allowed_http_container_host(host: Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(address) => {
            address.octets()[0] == 127
                || address.octets() == [169, 254, 170, 2]
                || address.octets() == [169, 254, 170, 23]
        }
        Host::Ipv6(address) => address.is_loopback() || address.segments() == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x23],
    }
}

fn expand_secret_path(
    io: &dyn AwsCredentialIo,
    raw: &str,
) -> Result<PathBuf, AwsCredentialError> {
    if raw == "~" || raw.starts_with("~/") {
        let home = io
            .env("HOME")
            .ok_or(AwsCredentialError::unavailable("AWS home is unavailable"))?;
        return Ok(if raw == "~" {
            PathBuf::from(home)
        } else {
            PathBuf::from(home).join(&raw[2..])
        });
    }
    Ok(PathBuf::from(raw))
}

fn parse_process_command(command: &str) -> Result<Vec<String>, AwsCredentialError> {
    if command.is_empty() || command.len() > 16 * 1024 || command.bytes().any(|byte| byte == 0) {
        return Err(AwsCredentialError::invalid("invalid AWS credential_process"));
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut started = false;
    for character in command.chars() {
        if escaped {
            word.push(character);
            escaped = false;
            started = true;
            continue;
        }
        match (quote, character) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('"'), '\\') | (None, '\\') => escaped = true,
            (Some(_), character) => {
                word.push(character);
                started = true;
            }
            (None, '\'' | '"') => {
                quote = Some(character);
                started = true;
            }
            (None, character) if character.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, character) => {
                word.push(character);
                started = true;
            }
        }
    }
    if quote.is_some() || escaped {
        return Err(AwsCredentialError::invalid(
            "malformed AWS credential_process",
        ));
    }
    if started {
        words.push(word);
    }
    if words.is_empty()
        || words.first().is_some_and(String::is_empty)
        || words.iter().any(|word| word.len() > 4096)
    {
        return Err(AwsCredentialError::invalid("invalid AWS credential_process"));
    }
    Ok(words)
}

fn parse_expiration(value: Option<&str>) -> Result<Option<i64>, AwsCredentialError> {
    value
        .map(|value| {
            OffsetDateTime::parse(value, &Rfc3339)
                .map(OffsetDateTime::unix_timestamp)
                .map_err(|_| AwsCredentialError::invalid("invalid AWS credential expiration"))
        })
        .transpose()
}

struct StsEndpoint {
    uri: String,
    host: String,
    signing_region: String,
}

fn sts_endpoint(region: Option<&str>, role_arn: &str) -> Result<StsEndpoint, AwsCredentialError> {
    let signing_region = region.unwrap_or("us-east-1");
    validate_optional_region(Some(signing_region.to_string()))?;
    let partition = role_arn.split(':').nth(1).unwrap_or("");
    let host = match (partition, region) {
        ("aws", Some(_)) | ("aws-us-gov", Some(_)) => {
            format!("sts.{signing_region}.amazonaws.com")
        }
        ("aws", None) => "sts.amazonaws.com".to_string(),
        ("aws-cn", Some(_)) => format!("sts.{signing_region}.amazonaws.com.cn"),
        ("aws-cn" | "aws-us-gov", None) => {
            return Err(AwsCredentialError::invalid(
                "AWS partition requires an explicit STS region",
            ))
        }
        _ => return Err(AwsCredentialError::invalid("unsupported AWS partition")),
    };
    Ok(StsEndpoint {
        uri: format!("https://{host}/"),
        host,
        signing_region: signing_region.to_string(),
    })
}

fn sigv4_headers(
    endpoint: &StsEndpoint,
    body: &str,
    credentials: &AwsCredentials,
    now: i64,
) -> Result<Vec<(String, SecretString)>, AwsCredentialError> {
    let datetime = OffsetDateTime::from_unix_timestamp(now)
        .map_err(|_| AwsCredentialError::invalid("invalid AWS signing time"))?;
    let month = datetime.month() as u8;
    let date = format!("{:04}{month:02}{:02}", datetime.year(), datetime.day());
    let amz_date = format!(
        "{date}T{:02}{:02}{:02}Z",
        datetime.hour(),
        datetime.minute(),
        datetime.second()
    );
    let mut canonical_headers = format!(
        "content-type:application/x-www-form-urlencoded\nhost:{}\nx-amz-date:{}\n",
        endpoint.host, amz_date
    );
    let mut signed_headers = "content-type;host;x-amz-date".to_string();
    if let Some(token) = credentials.session_token.as_ref() {
        canonical_headers.push_str("x-amz-security-token:");
        canonical_headers.push_str(token.expose());
        canonical_headers.push('\n');
        signed_headers.push_str(";x-amz-security-token");
    }
    let payload_hash = sha256_hex(body.as_bytes());
    let canonical_request = format!(
        "POST\n/\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date}/{}/sts/aws4_request", endpoint.signing_region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let mut first = b"AWS4".to_vec();
    first.extend_from_slice(credentials.secret_access_key.expose().as_bytes());
    let date_key = hmac_sha256(&first, date.as_bytes());
    let region_key = hmac_sha256(&date_key, endpoint.signing_region.as_bytes());
    let service_key = hmac_sha256(&region_key, b"sts");
    let signing_key = hmac_sha256(&service_key, b"aws4_request");
    let signature = hex(&hmac_sha256(&signing_key, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key_id.expose()
    );
    let mut headers = vec![
        secret_header("Content-Type", "application/x-www-form-urlencoded"),
        secret_header("X-Amz-Date", &amz_date),
        ("Authorization".to_string(), SecretString::new(authorization)),
    ];
    if let Some(token) = credentials.session_token.as_ref() {
        headers.push(("X-Amz-Security-Token".to_string(), token.clone()));
    }
    Ok(headers)
}

fn hmac_sha256(key: &[u8], input: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut normalized = [0_u8; BLOCK];
    if key.len() > BLOCK {
        normalized[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        normalized[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36_u8; BLOCK];
    let mut outer_pad = [0x5c_u8; BLOCK];
    for index in 0..BLOCK {
        inner_pad[index] ^= normalized[index];
        outer_pad[index] ^= normalized[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(input);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner);
    let digest = outer.finalize();
    let mut output = [0_u8; 32];
    output.copy_from_slice(&digest);
    output
}

fn sha256_hex(value: &[u8]) -> String {
    hex(&Sha256::digest(value))
}

fn hex(value: &[u8]) -> String {
    let mut output = String::with_capacity(value.len() * 2);
    for byte in value {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn form_body(fields: &[(&str, &str)]) -> String {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (name, value) in fields {
        serializer.append_pair(name, value);
    }
    serializer.finish()
}

fn secret_header(name: &str, value: &str) -> (String, SecretString) {
    (name.to_string(), SecretString::new(value))
}

fn response_secret(
    response: AwsHttpResponse,
    max_bytes: usize,
    error: &'static str,
) -> Result<SecretString, AwsCredentialError> {
    if response.status != 200 {
        return Err(AwsCredentialError::http(error));
    }
    if response.body.len() > max_bytes {
        return Err(AwsCredentialError::limited(
            "AWS credential response is too large",
        ));
    }
    let value = String::from_utf8(response.body)
        .map_err(|_| AwsCredentialError::invalid("AWS credential response is not UTF-8"))?;
    let value = value.trim().to_string();
    validate_secret(&value, "invalid AWS credential response")?;
    Ok(SecretString::new(value))
}

fn response_plain(
    response: AwsHttpResponse,
    max_bytes: usize,
    error: &'static str,
) -> Result<String, AwsCredentialError> {
    response_secret(response, max_bytes, error).map(SecretString::into_inner)
}

fn redacted_uri(uri: &str) -> String {
    Url::parse(uri)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?;
            let port = url.port().map(|port| format!(":{port}")).unwrap_or_default();
            Some(format!("{}://{host}{port}/[REDACTED]", url.scheme()))
        })
        .unwrap_or_else(|| "[REDACTED_URI]".to_string())
}

