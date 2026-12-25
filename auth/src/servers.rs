use crate::error::Error;
use crate::store::{load_api_key_settings, lock_auth, runtime_root, save_api_key_with_lock, stored_servers, AuthDirLock};
use crate::types::{AuthHeader, AuthScheme, AuthSource, CredentialKind, RequestAuth, SecretString, ValidatedBaseUrl};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub(crate) const ADDRESS: &str = "OX_ADDRESS";
const NAME: &str = "OX_NAME";
const VARIABLE: &str = "OX_VARIABLE";

pub struct Local {
    pub id: &'static str,
    pub name: &'static str,
    pub start: &'static str,
    address: &'static str,
    owner: Option<&'static str>,
}

pub const LOCAL: &[Local] = &[
    Local { id: "ollama", name: "Ollama", start: "ollama serve", address: "http://localhost:11434/v1", owner: None },
    Local { id: "lmstudio", name: "LM Studio", start: "lms server start", address: "http://localhost:1234/v1", owner: None },
    Local { id: "llamacpp", name: "llama.cpp", start: "llama-server -m <file.gguf>", address: "http://localhost:8080/v1", owner: Some("llamacpp") },
    Local { id: "mlx", name: "MLX", start: "mlx_lm.server --model <model>", address: "http://localhost:8080/v1", owner: Some("") },
    Local { id: "vllm", name: "vLLM", start: "vllm serve <model> --enable-auto-tool-choice --tool-call-parser <parser>", address: "http://localhost:8000/v1", owner: Some("vllm") },
    Local { id: "sglang", name: "SGLang", start: "python -m sglang.launch_server --model-path <model> --tool-call-parser <parser>", address: "http://localhost:30000/v1", owner: Some("sglang") },
];

impl Local {
    pub fn address(&self) -> String {
        (self.id == "ollama").then(|| std::env::var("OLLAMA_HOST").ok()).flatten()
            .and_then(|set| ollama_address(&set)).unwrap_or_else(|| self.address.into())
    }
}

fn ollama_address(set: &str) -> Option<String> {
    let mut url = url::Url::parse(&address(set).ok()?).ok()?;
    if url.port().is_none() && url.scheme() == "http" { url.set_port(Some(11434)).ok()?; }
    if url.host_str() == Some("0.0.0.0") { url.set_host(Some("localhost")).ok()?; }
    Some(url.into())
}

pub fn local(id: &str) -> Option<&'static Local> {
    LOCAL.iter().find(|server| server.id == id)
}

#[derive(Clone, Debug)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub address: String,
    pub variable: String,
}

impl Server {
    pub fn typed(id: Option<&str>, typed: &str, name: Option<&str>, variable: Option<&str>) -> Result<Self, Error> {
        let address = address(typed)?;
        let id = id.filter(|id| !id.is_empty()).map_or_else(|| id_of(&address), str::to_owned);
        if known(&id) { return Err(Error::Usage(format!("{id} has an address of its own"))); }
        let before = server(&id);
        let name = name.map(str::to_owned).or_else(|| local(&id).map(|server| server.name.into()))
            .or_else(|| before.as_ref().filter(|before| before.listed()).map(|before| before.name.clone()))
            .or_else(|| host_of(&address)).unwrap_or_else(|| id.clone());
        let variable = variable.map(str::to_owned).or_else(|| before.map(|before| before.variable)).unwrap_or_default();
        Ok(Self { id, name, address, variable })
    }

    fn saved(id: &str, env: &BTreeMap<String, String>) -> Option<Self> {
        Some(Self {
            id: id.into(),
            name: env.get(NAME).cloned().or_else(|| local(id).map(|server| server.name.into())).unwrap_or_else(|| id.into()),
            address: env.get(ADDRESS)?.clone(),
            variable: env.get(VARIABLE).cloned().unwrap_or_default(),
        })
    }

    pub fn listed(&self) -> bool { !self.variable.is_empty() }

    pub fn here(&self) -> bool {
        url::Url::parse(&self.address).ok().and_then(|url| Some(match url.host()? {
            url::Host::Domain(name) => name == "localhost",
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
        })).unwrap_or(false)
    }

    fn held(&self) -> Option<String> {
        if !self.listed() { return None; }
        std::env::var(&self.variable).ok().map(|value| value.trim().to_owned()).filter(|value| !value.is_empty())
    }

    pub fn kept_key(&self) -> Result<Option<String>, Error> {
        let settings = load_api_key_settings(&runtime_root()?, &self.id, None)?.unwrap_or_default();
        Ok(settings.key.filter(|_| settings.env.get(ADDRESS) == Some(&self.address)))
    }

    pub(crate) fn state(&self) -> &'static str {
        if self.held().is_some() { "environment" }
        else if self.listed() && !self.kept_key().is_ok_and(|key| key.is_some()) { "" }
        else { "saved" }
    }

    pub fn request(&self, key: Option<&str>) -> Result<Option<RequestAuth>, Error> {
        let held = self.held();
        let source = if held.is_some() { AuthSource::process_environment([self.variable.as_str()]) }
            else { AuthSource::auth_store(&self.id, [if key.is_some() { "key" } else { "address" }]) };
        let secret = held.or_else(|| key.map(str::to_owned));
        if secret.is_none() && self.listed() { return Ok(None); }
        let mut headers = BTreeMap::new();
        if let Some(secret) = &secret {
            if !crate::resolve::valid_header_value(secret) { return Err(Error::Custody("credential is empty or invalid".into())); }
            headers.insert(AuthHeader::Authorization, SecretString::new(format!("Bearer {secret}")));
        }
        Ok(Some(RequestAuth {
            provider_id: self.id.clone(),
            source,
            kind: CredentialKind::ApiKey,
            scheme: AuthScheme::Bearer,
            secret: secret.map(SecretString::new),
            headers,
            base_url: Some(ValidatedBaseUrl::saved(&self.address)),
            ambient: None,
            refresh_required: false,
        }))
    }

    pub fn save(&self, key: Option<&str>) -> Result<(), Error> {
        let mut env = BTreeMap::from([(ADDRESS.to_owned(), self.address.clone())]);
        if local(&self.id).is_none() { env.insert(NAME.into(), self.name.clone()); }
        if self.listed() { env.insert(VARIABLE.into(), self.variable.clone()); }
        save_api_key_with_lock(&lock_auth()?, &self.id, key, env)
    }
}

pub fn servers() -> Vec<Server> {
    let Ok(rows) = runtime_root().and_then(|root| stored_servers(&root)) else { return Vec::new() };
    rows.iter().filter_map(|(id, env)| Server::saved(id, env)).collect()
}

pub fn server(id: &str) -> Option<Server> {
    if known(id) { return None; }
    Server::saved(id, &load_api_key_settings(&runtime_root().ok()?, id, None).ok()??.env)
}

pub(crate) fn known(id: &str) -> bool {
    !crate::env::env_keys(id).is_empty() || crate::oauth::flow(id).is_some()
}

pub(crate) fn request(id: &str, root: &Path, lock: Option<&AuthDirLock>) -> Result<Option<RequestAuth>, Error> {
    let Some(settings) = load_api_key_settings(root, id, lock)? else { return Ok(None) };
    let Some(server) = Server::saved(id, &settings.env) else { return Ok(None) };
    server.request(settings.key.as_deref())
}

pub fn address(typed: &str) -> Result<String, Error> {
    let typed = typed.trim().trim_end_matches('/');
    let bare = ["/chat/completions", "/models"].iter().find_map(|tail| typed.strip_suffix(tail)).unwrap_or(typed);
    let full = if bare.contains("://") { bare.to_owned() }
        else { format!("{}://{bare}", if nearby(bare) { "http" } else { "https" }) };
    let wrong = || Error::Usage("Enter a server address without credentials, like http://localhost:8080/v1".into());
    let mut url = url::Url::parse(&full).map_err(|_| wrong())?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(wrong());
    }
    if url.path() == "/" { url.set_path("/v1"); }
    Ok(String::from(url).trim_end_matches('/').to_owned())
}

fn nearby(typed: &str) -> bool {
    let place = typed.split('/').next().unwrap_or(typed);
    if place.starts_with('[') { return true; }
    let host = place.split(':').next().unwrap_or(place);
    !host.contains('.') || host.ends_with(".local") || host.parse::<std::net::IpAddr>().is_ok()
}

fn host_of(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    let host = url.host_str()?.to_owned();
    Some(url.port().map_or(host.clone(), |port| format!("{host}:{port}")))
}

fn id_of(address: &str) -> String {
    if let Some(server) = LOCAL.iter().find(|server| server.owner.is_none() && server.address == address) { return server.id.into(); }
    let id: String = host_of(address).unwrap_or_default().to_ascii_lowercase().chars()
        .map(|letter| if letter.is_ascii_alphanumeric() || letter == '.' { letter } else { '-' }).collect();
    let id = id.trim_matches('-');
    if id.is_empty() || known(id) || local(id).is_some() { format!("server-{id}") } else { id.to_owned() }
}

pub(crate) fn observations() -> BTreeMap<&'static str, &'static str> {
    let mut addresses: Vec<String> = LOCAL.iter().map(Local::address).collect();
    addresses.sort();
    addresses.dedup();
    let asked: Vec<_> = addresses.into_iter().map(|address| {
        let asking = address.clone();
        (address, std::thread::spawn(move || observe(&asking)))
    }).collect();
    let answered: BTreeMap<_, _> = asked.into_iter()
        .filter_map(|(address, asking)| Some((address, asking.join().ok()?))).collect();
    LOCAL.iter().filter_map(|server| {
        let (state, owner) = answered.get(&server.address())?;
        let state = if owner.as_deref().zip(server.owner).is_some_and(|(found,expected)|found!=expected) {
            "Other server"
        } else { *state };
        Some((server.id, state))
    }).collect()
}

fn observe(address: &str) -> (&'static str, Option<String>) {
    let limit = Duration::from_millis(500);
    let response = ureq::AgentBuilder::new().timeout_connect(limit).timeout(limit).build()
        .get(&format!("{address}/models")).call();
    let listed = match response {
        Ok(reply) => reply.into_json::<serde_json::Value>().ok(),
        Err(ureq::Error::Status(401 | 403,_)) => return ("Needs key",None),
        Err(ureq::Error::Status(503,reply)) => {
            let loading=reply.into_json::<serde_json::Value>().ok().is_some_and(|v|
                v.pointer("/error/message").and_then(|m|m.as_str()).is_some_and(|m|m.to_lowercase().contains("loading")));
            return (if loading {"Loading"}else{"Unavailable"},None);
        }
        Err(ureq::Error::Status(_, _)) => return ("Unavailable",None),
        Err(_) => return ("No answer",None),
    };
    let Some(rows) = listed.as_ref().and_then(|value|value["data"].as_array()) else { return ("No list",None); };
    let Some(first) = rows.first() else { return ("No models",None); };
    ("Running",Some(first["owned_by"].as_str().unwrap_or_default().into()))
}
