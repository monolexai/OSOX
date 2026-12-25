use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

#[cfg(unix)]
mod terminal;
mod endpoints;
pub(crate) mod asking;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AuthTarget {
    socket: Option<PathBuf>,
    session_id: String,
    host_name: String,
    host_generation: String,
    context: Option<serde_json::Value>,
    program: Option<PathBuf>,
}

impl AuthTarget {
    pub(crate) fn from_client(client: &mut crate::rpc::RuntimeClient) -> Option<Self> {
        let mut target = Self::from_client_route(client)?;
        if target.host_name == "ox-runtime" && target.host_generation == "v0" {
            target.context = client.auth_context();
        }
        Some(target)
    }

    pub(crate) fn from_client_route(client: &crate::rpc::RuntimeClient) -> Option<Self> {
        if client.is_unattached() {
            return None;
        }
        let profile = client.profile();
        #[cfg(unix)]
        let socket = client.socket_path().map(Path::to_path_buf);
        #[cfg(not(unix))]
        let socket = None;
        Some(Self {
            socket,
            session_id: profile.session.id.clone(),
            host_name: profile.host.name.clone(),
            host_generation: profile.host.generation.clone(),
            context: None,
            program: endpoints::selected(&profile.host.name, &profile.host.generation),
        })
    }

    pub(crate) fn from_client_with_context(
        client: &crate::rpc::RuntimeClient,
        envelope: &serde_json::Value,
    ) -> Option<Self> {
        let mut target = Self::from_client_route(client)?;
        target.context = Some(envelope.clone());
        target.store_address()?;
        Some(target)
    }

    pub(crate) fn store_address(&self) -> Option<(&str, &str)> {
        let context = self.context.as_ref()?.get("context")?;
        Some((context["auth_path"].as_str()?, context["backend"].as_str()?))
    }

    fn selected(&self) -> bool {
        self.socket.is_some()
            || self.context.is_some()
            || self.host_name != "ox-runtime"
            || self.host_generation != "v0"
    }
}

const AUTH_INVOCATION_ENV: &str = "OX_AUTH_INVOCATION";

const AUTH_TARGET_ENV: [&str; 5] = [
    "OX_AUTH_TARGET_SOCKET",
    "OX_AUTH_TARGET_SESSION_ID",
    "OX_AUTH_TARGET_HOST_NAME",
    "OX_AUTH_TARGET_HOST_GENERATION",
    "OX_AUTH_TARGET_CONTEXT",
];

pub(crate) fn auth_command(runtime_bin: &Path, verb: &str, target: Option<&AuthTarget>) -> Command {
    let mut command = Command::new(target.and_then(|target| target.program.as_deref()).unwrap_or(runtime_bin));
    command.arg(verb);
    for key in AUTH_TARGET_ENV {
        command.env_remove(key);
    }
    command.env_remove(AUTH_INVOCATION_ENV);
    command.env_remove("OX_AUTH_LOGIN_RECEIPT");
    let target = target.filter(|target| target.selected());
    command.env(AUTH_INVOCATION_ENV, if target.is_some() { "selected" } else { "standalone" });
    if let Some(target) = target {
        if let Some(context) = &target.context {
            command.env("OX_AUTH_TARGET_CONTEXT", context.to_string());
        }
        if let Some(socket) = &target.socket {
            command.env("OX_AUTH_TARGET_SOCKET", socket);
        }
        command
            .env("OX_AUTH_TARGET_SESSION_ID", &target.session_id)
            .env("OX_AUTH_TARGET_HOST_NAME", &target.host_name)
            .env("OX_AUTH_TARGET_HOST_GENERATION", &target.host_generation);
    }
    command
}

pub fn auth_path_display() -> String {
    ox_protocol::paths::auth_root(&crate::home::directory().unwrap_or_else(|| ".".into()))
        .join("auth.json")
        .display()
        .to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthExit {
    Success,
    Cancelled,
    Failed,
}

#[must_use]
#[allow(dead_code)]
pub fn login_result(code: i32) -> (bool, String) {
    if code == 0 {
        (true, format!("Credentials saved to {}", auth_path_display()))
    } else {
        (false, "Login failed".into())
    }
}

#[must_use]
pub fn classify_status(status: &ExitStatus) -> AuthExit {
    if status.success() {
        AuthExit::Success
    } else if interrupted(status) {
        AuthExit::Cancelled
    } else {
        AuthExit::Failed
    }
}

fn interrupted(status: &ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        matches!(status.signal(), Some(2) | Some(15))
    }
    #[cfg(windows)]
    {
        status.code() == Some(0xC000_013A_u32 as i32)
    }
}

#[must_use]
pub(crate) fn login_success_status(
    name: &str,
    selected: Option<&str>,
    api_key: bool,
    destination: Option<&str>,
) -> String {
    let mut message = if api_key {
        format!("Saved API key for {name}.")
    } else {
        format!("Logged in to {name}.")
    };
    if let Some(model) = selected {
        message.push_str(&format!(" Selected {model}."));
    }
    if let Some(destination) = destination {
        message.push_str(&format!(" Credentials saved to {}.", crate::paint::safe_output(destination)));
    }
    message
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoginRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub how: String,
    pub state: String,
    pub variable: String,
    pub page: String,
    pub address: String,
    pub models: String,
    pub server_status: String,
    pub wanted: String,
}

impl LoginRow {
    pub(crate) fn api_key(&self) -> bool {
        self.kind == "api_key"
    }

    pub(crate) fn signed_in(&self) -> bool {
        matches!(self.state.as_str(), "saved" | "environment")
    }

    pub(crate) fn server_help(&self) -> String {
        match self.server_status.as_str() {
            "Needs key" => "Confirm the address, then enter the server key.".into(),
            "No models" => "Load a model on this server and retry.".into(),
            "Loading" => "Retry when the model has loaded.".into(),
            "Other server" => "A different server answered. Check the address.".into(),
            "No list" => "Check the model list address on this server.".into(),
            "Unavailable" => "The server is unavailable. Retry when it is ready.".into(),
            "No answer" | "" if !self.page.is_empty() && (self.state.is_empty() || self.server_status == "No answer") =>
                format!("Start with {}", self.page),
            _ => String::new(),
        }
    }

    pub(crate) fn needs(&self) -> String {
        match self.how.as_str() {
            "browser" => "Opens the browser".into(),
            "code" => "Opens the browser and shows a code; any device can enter it".into(),
            "key" => [self.page.as_str(), self.variable.as_str()].into_iter()
                .filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
            "address" => [self.address.clone(), self.server_help()].into_iter()
                .filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
            _ => "Asks in the terminal".into(),
        }
    }

    pub(crate) fn standing(&self) -> &'static str {
        match self.state.as_str() {
            "saved" => "signed in",
            "environment" => "environment",
            "running" => "running",
            _ => "",
        }
    }
}

pub(crate) fn named<'a>(rows: &'a [LoginRow], spec: &str) -> Option<&'a LoginRow> {
    let mut found = rows.iter()
        .filter(|row| row.id.eq_ignore_ascii_case(spec) || row.name.eq_ignore_ascii_case(spec));
    found.next().filter(|_| found.next().is_none())
}

#[must_use]
pub fn auth_type_label(kind: &str) -> &'static str {
    match kind {
        "api_key" => "API key",
        "oauth" | "subscription" => "account",
        "server" => "server",
        _ => "other",
    }
}

#[must_use]
pub fn catalog_provider(login_id: &str) -> &str {
    match login_id {
        "openai-codex-device" => "openai-codex",
        id => id,
    }
}

#[must_use]
pub fn default_model_for(provider_id: &str) -> Option<&'static str> {
    match catalog_provider(provider_id) {
        "openai-codex" => None,
        "xai" => Some("grok-4.6"),
        "openrouter" => Some("moonshotai/kimi-k2.6"),
        _ => None,
    }
}

#[must_use]
pub fn selected_default_in_catalog<'a>(
    login_id: &str,
    models: &'a [(String, String)],
) -> Option<(&'a str, &'a str)> {
    let catalog = catalog_provider(login_id);
    if catalog == "openai-codex" {
        return models.iter().find(|(provider, _)| provider == catalog)
            .map(|(provider, id)| (provider.as_str(), id.as_str()));
    }
    let model = default_model_for(login_id)?;
    models
        .iter()
        .find(|(provider, id)| provider == catalog && id == model)
        .map(|(provider, _)| (provider.as_str(), model))
}

#[must_use]
pub fn provider_label(provider_id: Option<&str>) -> String {
    match provider_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some("openai-codex") | Some("openai-codex-device") => "OpenAI Codex".into(),
        Some("xai") => "xAI (Grok/X subscription)".into(),
        Some("anthropic") => "Anthropic".into(),
        Some("openrouter") => "OpenRouter".into(),
        Some("kimi-coding") => "Kimi Code".into(),
        Some(id) => id.to_string(),
        None => "xAI (Grok/X subscription)".into(),
    }
}

#[must_use]
#[allow(dead_code)]
pub fn logout_result(code: i32) -> (bool, String) {
    logout_result_for(code, None, false)
}

#[must_use]
pub fn logout_result_for(code: i32, name: Option<&str>, api_key: bool) -> (bool, String) {
    if code == 0 {
        (true, logout_success_status(name, api_key))
    } else {
        (false, "Logout failed".into())
    }
}

#[must_use]
pub fn logout_success_status(name: Option<&str>, api_key: bool) -> String {
    match name {
        Some(name) if api_key => format!(
            "Deleted the saved {name} key. Keys in the environment and models.json still apply."
        ),
        Some(name) => format!("Logged out of {name}"),
        None => "Logged out".into(),
    }
}

#[must_use]
pub fn logout_empty_status() -> String {
    "No sign-in saved by /login was found. /logout leaves environment variables and models.json intact.".into()
}

pub(crate) fn spawn_login(
    runtime_bin: &Path,
    provider: Option<&str>,
    target: Option<&AuthTarget>,
) -> Result<i32, String> {
    let status = spawn_login_status(runtime_bin, provider, false, target)?;
    Ok(status.code().unwrap_or(if interrupted(&status) { 130 } else { 1 }))
}

pub(crate) fn spawn_login_status(
    runtime_bin: &Path,
    provider: Option<&str>,
    api_key: bool,
    target: Option<&AuthTarget>,
) -> Result<ExitStatus, String> {
    login_command(runtime_bin, provider, api_key, target)
        .stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit())
        .status().map_err(|error| format!("spawn login: {error}"))
}

fn login_command(runtime_bin: &Path, provider: Option<&str>, api_key: bool, target: Option<&AuthTarget>) -> Command {
    let mut command = auth_command(runtime_bin, "login", target);
    if let Some(provider) = provider.filter(|id| !id.is_empty()) {
        command.arg(provider);
        if api_key { command.arg("--api-key"); }
    }
    command
}

pub(crate) fn spawn_login_in_terminal(
    runtime_bin: &Path,
    provider: Option<&str>,
    api_key: bool,
    target: Option<&AuthTarget>,
    release_terminal: impl FnOnce(),
) -> Result<(ExitStatus, Option<String>), AuthTerminalError> {
    let receipt = tempfile::tempdir().ok();
    let path = receipt.as_ref().map(|directory| directory.path().join("saved-to"));
    let mut command = login_command(runtime_bin, provider, api_key, target);
    if let Some(path) = &path {
        command.env("OX_AUTH_LOGIN_RECEIPT", path);
    }
    let status = terminal_auth(command, release_terminal)?;
    Ok((status, saved_to(path.as_deref())))
}

fn saved_to(receipt: Option<&Path>) -> Option<String> {
    serde_json::from_reader(std::fs::File::open(receipt?).ok()?).ok()
}

pub(crate) fn save_key(
    runtime_bin: &Path,
    provider: &str,
    key: &[u8],
    target: Option<&AuthTarget>,
) -> Result<Option<String>, String> {
    use std::io::Write;
    let receipt = tempfile::tempdir().ok();
    let path = receipt.as_ref().map(|directory| directory.path().join("saved-to"));
    let mut command = login_command(runtime_bin, Some(provider), true, target);
    if let Some(path) = &path {
        command.env("OX_AUTH_LOGIN_RECEIPT", path);
    }
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn().map_err(|error| format!("spawn login: {error}"))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(key).and_then(|()| input.write_all(b"\n"));
    }
    let output = child.wait_with_output().map_err(|error| format!("login: {error}"))?;
    if output.status.success() {
        return Ok(saved_to(path.as_deref()));
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(said.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no reason given").into())
}

pub(crate) fn spawn_logout_in_terminal(
    runtime_bin: &Path,
    provider: Option<&str>,
    target: Option<&AuthTarget>,
    release_terminal: impl FnOnce(),
) -> Result<i32, AuthTerminalError> {
    spawn_logout_kind_in_terminal(runtime_bin, provider, None, target, release_terminal)
}

pub(crate) fn spawn_logout_kind_in_terminal(
    runtime_bin: &Path,
    provider: Option<&str>,
    kind: Option<&str>,
    target: Option<&AuthTarget>,
    release_terminal: impl FnOnce(),
) -> Result<i32, AuthTerminalError> {
    let mut command = auth_command(runtime_bin, "logout", target);
    if let Some(provider) = provider.filter(|id| !id.is_empty()) { command.arg(provider); }
    if let Some(kind) = kind {
        command.args(["--kind", kind]);
    }
    terminal_auth(command, release_terminal).map(|status| status.code().unwrap_or(1))
}

#[derive(Debug)]
pub(crate) struct AuthTerminalError {
    pub(crate) message: String,
    pub(crate) terminal_restored: bool,
}

impl AuthTerminalError {
    fn before_release(message: impl Into<String>) -> Self {
        Self { message: message.into(), terminal_restored: true }
    }
}

fn terminal_auth(command: Command, release_terminal: impl FnOnce()) -> Result<ExitStatus, AuthTerminalError> {
    #[cfg(unix)]
    { terminal::run(&command, release_terminal) }
    #[cfg(windows)]
    {
        let mut command = command;
        let ctrl_c = tokio::signal::windows::ctrl_c().ok();
        release_terminal();
        let status = command.stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit())
            .status().map_err(|error| AuthTerminalError { message: format!("spawn auth: {error}"), terminal_restored: true });
        drop(ctrl_c);
        status
    }
}

pub(crate) fn spawn_logout(
    runtime_bin: &Path,
    provider: Option<&str>,
    target: Option<&AuthTarget>,
) -> Result<i32, String> {
    let status = match provider {
        Some(id) if !id.is_empty() => spawn_auth(runtime_bin, "logout", &[id], target)?,
        _ => spawn_auth(runtime_bin, "logout", &[], target)?,
    };
    Ok(status.code().unwrap_or(1))
}

pub(crate) fn list_login_providers(runtime_bin: &Path, target: Option<&AuthTarget>) -> Result<(Vec<LoginRow>, String), String> {
    list_provider_command(runtime_bin, "providers", target)
}

pub(crate) fn list_logout_providers(runtime_bin: &Path, target: Option<&AuthTarget>) -> Result<Vec<LoginRow>, String> {
    list_provider_command(runtime_bin, "logged-in", target).map(|(rows, _)| rows)
}

fn list_provider_command(runtime_bin: &Path, verb: &str, target: Option<&AuthTarget>) -> Result<(Vec<LoginRow>, String), String> {
    let output = auth_command(runtime_bin, verb, target)
        .env("OX_AUTH_LOGIN_DETAILS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not read provider list: {error}"))?;
    let said = String::from_utf8_lossy(&output.stderr).lines().map(str::trim).filter(|line| !line.is_empty()).last().unwrap_or_default().to_owned();
    if !output.status.success() {
        return Err(if said.is_empty() { format!("Could not read provider list ({})", output.status) } else { format!("Could not read provider list: {said}") });
    }
    Ok((parse_provider_tab_lines(&String::from_utf8_lossy(&output.stdout)), said))
}

#[must_use]
pub fn parse_provider_tab_lines(text: &str) -> Vec<LoginRow> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t').map(str::trim);
            let mut next = || parts.next().unwrap_or("").to_string();
            let (id, name, kind) = (next(), next(), next());
            (!id.is_empty()).then(|| LoginRow {
                name: if name.is_empty() { id.clone() } else { name },
                kind: if kind.is_empty() { "oauth".into() } else { kind },
                id,
                how: next(),
                state: next(),
                variable: next(),
                page: next(),
                address: next(),
                models: next(),
                server_status: next(),
                wanted: String::new(),
            })
        })
        .collect()
}

fn spawn_auth(runtime_bin: &Path, verb: &str, extra: &[&str], target: Option<&AuthTarget>) -> Result<ExitStatus, String> {
    auth_command(runtime_bin, verb, target)
        .args(extra)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|error| format!("spawn {verb}: {error}"))
}

