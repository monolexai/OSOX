use super::{companies, listing, refresh, Model};
use crate::api::anthropic_messages::DEFAULT_MAX_OUTPUT_TOKENS;
use crate::api::ollama::{root, LEAST_WINDOW};
use crate::models::{MaxTokensField, ModelCompat, ModelCost, ModelInfo, ModelInput};
use crate::providers::catalog::embedded_catalog;
use crate::Api;
use ox_auth::{Error, RequestAuth, Server};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

const LONGEST_ANSWER: u64 = 32_768;

#[derive(Default)]
pub struct SignIn<'a> {
    pub id: Option<&'a str>,
    pub address: Option<&'a str>,
    pub name: Option<&'a str>,
    pub variable: Option<&'a str>,
    pub asks_key: bool,
}

pub fn sign_in(asked: SignIn, agent_dir: &Path) -> Result<String, Error> {
    let id = asked.id.filter(|id| !matches!(*id, "" | "server"));
    let typed = match (asked.address, id.filter(|_| asked.asks_key).and_then(ox_auth::server)) {
        (Some(address), _) => address.to_owned(),
        (None, Some(saved)) => saved.address,
        (None, None) => ask_address(id)?,
    };
    let server = Server::typed(id, &typed, asked.name, asked.variable)?;
    let key = if asked.asks_key { Some(ox_auth::prompt_secret(&format!("Enter {} API key (hidden):", server.name))?) }
        else { server.kept_key()? };
    let auth = server.request(key.as_deref())?.ok_or_else(|| wants_key(&server))?;
    let (models, facts) = read(&server, &auth, agent_dir)?;
    server.save(key.as_deref())?;
    if let Err(error) = refresh::prepare(&server.id, agent_dir).and_then(|(_, publication)| publication.publish(models, facts)) {
        eprintln!("Models: Could not save the model list.");
        eprintln!("{} saved. {error}", server.name);
    }
    Ok(server.id)
}

fn ask_address(id: Option<&str>) -> Result<String, Error> {
    let usual = id.and_then(|id| ox_auth::server(id).map(|server| server.address).or_else(|| ox_auth::local(id).map(|local| local.address())));
    let question = match (&usual, id) {
        (Some(address), Some(id)) => format!("{id} address (Enter for {address}):"),
        _ => "Server address, like http://localhost:8080/v1:".into(),
    };
    match (ox_auth::prompt_line(&question), usual) {
        (Err(Error::Usage(_)), Some(address)) => Ok(address),
        (typed, _) => typed,
    }
}

fn wants_key(server: &Server) -> Error {
    Error::Deny(format!("{} asks for an API key", server.name))
}

pub(crate) fn list(server: &Server) -> String {
    format!("{}/models", server.address)
}

pub(crate) fn model(provider: &str, id: &str) -> Option<ModelInfo> {
    super::cache::facts(provider, id).or_else(|| ox_auth::server(provider).map(|server| blank(&server, id)))
}

pub fn price(server: &Server, id: &str) -> Option<Value> {
    if !server.listed() { return Some(json!({"state":if server.here() { "here" } else { "own" }})); }
    cost(&super::cache::facts(&server.id, id)?)
}

pub fn cost(model: &ModelInfo) -> Option<Value> {
    let rates = &model.cost;
    let paid = [&rates.input, &rates.output].into_iter().any(|rate| rate.as_f64().is_some_and(|rate| rate > 0.0));
    (paid || model.free).then(|| json!({"state":"priced","source":"catalog","perMillion":{
        "input":rates.input,"output":rates.output,"cacheRead":rates.cache_read,"cacheWrite":rates.cache_write}}))
}

fn blank(server: &Server, id: &str) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        name: id.into(),
        api: if server.id == "ollama" { Api::OllamaChat } else { Api::OpenaiCompletions },
        provider: server.id.clone(),
        base_url: server.address.clone(),
        reasoning: false,
        thinking_level_map: None,
        input: vec![ModelInput::Text],
        tools: None,
        input_limits: None,
        cost: ModelCost { input: 0.into(), output: 0.into(), cache_read: 0.into(), cache_write: 0.into(), tiers: None },
        free: false,
        prompt_cache: None,
        context_window: 0,
        max_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
        sampling_params: None,
        headers: None,
        compat: Some(ModelCompat { max_tokens_field: Some(MaxTokensField::MaxTokens), ..Default::default() }),
    }
}

pub(super) fn read(server: &Server, auth: &RequestAuth, agent_dir: &Path) -> Result<(Vec<Model>, Vec<ModelInfo>), Error> {
    let listed = ask(server, auth, &list(server), None);
    let (rows, api, public_only) = if server.listed() {
        let (rows, public_only)=companies::rows_of(server, listed, agent_dir)?;
        (rows, Api::OpenaiCompletions, public_only)
    } else {
        let (rows, api)=own(server, auth, &listed?)?;
        (rows, api, false)
    };
    let windows = super::written_windows(agent_dir, &server.id);
    let carried: BTreeMap<String, &ModelInfo> = embedded_catalog().map(|catalog| catalog.models()
        .map(|known| (companies::plain(&known.id), known)).collect()).unwrap_or_default();
    let mut models = Vec::new();
    let mut facts = Vec::new();
    for row in &rows {
        let Some(id) = row["id"].as_str() else { continue };
        let mut entry = describe(server, id, row, carried.get(&companies::plain(id)).copied());
        entry.api = api;
        if let Some(window) = windows.get(id) { entry.context_window = u64::from(*window); }
        let Some(mut model) = listing::modelled(&entry, row) else { continue };
        model.public_catalog=public_only;
        model.window_source = if windows.contains_key(id) { Some("Configured limit".into()) }
            else if public_only || server.listed() { Some("Catalog".into()) }
            else if let Some(source)=row["window_source"].as_str() { Some(source.into()) }
            else if listing::number(row,listing::WINDOWS).is_some() { Some("Server listing".into()) }
            else { None };
        models.push(model);
        facts.push(entry);
    }
    if models.is_empty() { return Err(Error::Model(format!("{} listed no chat models. Load a model and retry this server.", server.name))); }
    Ok((models, facts))
}

fn own(server: &Server, auth: &RequestAuth, listed: &Value) -> Result<(Vec<Value>, Api), Error> {
    let root = root(&server.address);
    let may_be = |id: &str| server.id == id || ox_auth::local(&server.id).is_none();
    let ask = |path: &str, body: Option<Value>| ask(server, auth, &format!("{root}{path}"), body).ok();
    if may_be("ollama") {
        if let Some(rows) = ask("/api/tags", None).and_then(|tags| ollama(&tags, server.here().then(memory).flatten(), &ask)) { return Ok((rows, Api::OllamaChat)); }
    }
    if may_be("lmstudio") {
        if let Some(rows) = ask("/api/v1/models", None).and_then(|models| lmstudio(&models)) { return Ok((rows, Api::OpenaiCompletions)); }
    }
    let mut rows = listing::rows(listed).ok_or_else(|| Error::Model(format!("{} answered without a list of models", server.address)))?
        .iter().map(|row| (*row).clone()).collect::<Vec<_>>();
    let talks = |row: &Value| row["id"].as_str().is_some_and(listing::converses) && listing::answers_chat(row);
    if rows.iter().any(talks) { rows.retain(talks); }
    for row in &mut rows {
        if row["owned_by"] == "llamacpp" { llamacpp(row, &ask); }
    }
    Ok((rows, Api::OpenaiCompletions))
}

fn ollama(tags: &Value, memory: Option<u64>, ask: &dyn Fn(&str, Option<Value>) -> Option<Value>) -> Option<Vec<Value>> {
    Some(tags["models"].as_array()?.iter().filter_map(|tag| {
        let id = tag["model"].as_str().or_else(|| tag["name"].as_str())?;
        let shown = ask("/api/show", Some(json!({"model":id}))).unwrap_or_default();
        let can = |what: &str| Some(shown["capabilities"].as_array()?.iter().any(|able| able == what));
        if can("completion") == Some(false) { return None; }
        let most = shown["model_info"].as_object().and_then(|facts| facts.iter().find(|(name, _)| name.ends_with(".context_length")))
            .and_then(|(_, length)| length.as_u64()).or_else(|| tag["details"]["context_length"].as_u64()).unwrap_or(LEAST_WINDOW);
        let window = if tag["remote_host"].is_string() { most }
            else {
                let fits = memory.zip(tag["size"].as_u64()).and_then(|(memory, size)| room(&shown["model_info"], (memory / 2).saturating_sub(size)));
                shown["serving_context_length"].as_u64().unwrap_or(0).max(LEAST_WINDOW).max(fits.unwrap_or(0)).min(most)
            };
        let thinking = &shown["thinking"];
        let efforts = can("thinking").map(|thinks| if !thinks { Vec::new() }
            else { levels(&thinking["values"], &thinking["default"]).unwrap_or_else(|| vec!["none"]) });
        let mut row=told(id, id, Some(window), can("vision"), can("tools"), efforts);
        row["window_source"]=json!(if tag["remote_host"].is_string() {"Advertised maximum"}
            else if shown["serving_context_length"].as_u64()==Some(window) {"Server setting"}
            else {"Ollama request window"});
        Some(row)
    }).collect())
}

fn room(facts: &Value, free: u64) -> Option<u64> {
    let fact = |name: &str| facts[format!("{}.{name}", facts["general.architecture"].as_str()?)].as_u64();
    let heads = fact("attention.head_count")?;
    let each = fact("embedding_length")?.checked_div(heads)?;
    let wide = fact("attention.key_length").unwrap_or(each) + fact("attention.value_length").unwrap_or(each);
    let token = fact("block_count")? * fact("attention.head_count_kv")? * wide * 2;
    Some(free.checked_div(token)? / 1024 * 1024)
}

#[cfg(target_os = "macos")]
fn memory() -> Option<u64> {
    let mut bytes = 0u64;
    let mut size = std::mem::size_of::<u64>();
    let read = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&mut bytes as *mut u64).cast(), &mut size, std::ptr::null_mut(), 0) };
    (read == 0).then_some(bytes)
}

#[cfg(not(target_os = "macos"))]
fn memory() -> Option<u64> { None }

fn lmstudio(listed: &Value) -> Option<Vec<Value>> {
    listed["models"].as_array()?.iter().filter(|model| model["type"] == "llm").map(|model| {
        let id = model["key"].as_str()?;
        let window = model["loaded_instances"][0]["config"]["context_length"].as_u64()
            .or_else(|| Some(model["max_context_length"].as_u64()?.min(LEAST_WINDOW)));
        let able = &model["capabilities"];
        let efforts = levels(&able["reasoning"]["allowed_options"], &able["reasoning"]["default"]);
        let mut row = told(id, model["display_name"].as_str().unwrap_or(id), window, able["vision"].as_bool(), able["trained_for_tool_use"].as_bool(), efforts);
        row["window_source"]=json!(if model["loaded_instances"][0]["config"]["context_length"].is_u64() {"Loaded window"} else {"Request window"});
        row["loads_model"] = json!(true);
        Some(row)
    }).collect()
}

fn levels<'a>(values: &'a Value, usual: &Value) -> Option<Vec<&'a str>> {
    Some(values.as_array()?.iter().filter_map(|value| match value {
        Value::String(level) if !matches!(level.as_str(), "on" | "off") => Some(level.as_str()),
        value if value == "off" || *value == false => Some("none"),
        _ => (usual == "off" || *usual == false).then_some("high"),
    }).collect())
}

fn llamacpp(row: &mut Value, ask: &dyn Fn(&str, Option<Value>) -> Option<Value>) {
    let id = row["id"].as_str().unwrap_or_default().to_owned();
    let spelled: String = id.bytes().map(|byte| if byte.is_ascii_alphanumeric() { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect();
    let Some(props) = ask(&format!("/props?model={spelled}&autoload=false"), None) else { return };
    let name = id.rsplit(['/', '\\']).next().unwrap_or(&id);
    let able = &props["chat_template_caps"];
    let levels = |at: &str| able[at].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
    let mut efforts = levels("reasoning_effort_levels");
    if !efforts.is_empty() && !efforts.contains(&"none") { efforts.insert(0, "none"); }
    efforts.retain(|effort| !levels("reasoning_effort_rejected").contains(effort));
    *row = told(&id, name.strip_suffix(".gguf").unwrap_or(name), props["default_generation_settings"]["n_ctx"].as_u64().or_else(|| row["meta"]["n_ctx_train"].as_u64()),
        props["modalities"]["vision"].as_bool(), able["supports_tools"].as_bool(), Some(efforts).filter(|efforts| !efforts.is_empty()));
    row["window_source"]=json!(if props["default_generation_settings"]["n_ctx"].is_u64() {"Server setting"} else {"Training maximum"});
}

fn told(id: &str, name: &str, window: Option<u64>, sees: Option<bool>, tools: Option<bool>, efforts: Option<Vec<&str>>) -> Value {
    json!({"id":id,"name":name,"context_length":window,"tool_call":tools,
        "modalities":{"input":if sees == Some(true) { vec!["text", "image"] } else { vec!["text"] }},
        "reasoning_options":efforts.map(|efforts| vec![json!({"values":efforts})])})
}

fn describe(server: &Server, id: &str, row: &Value, same: Option<&ModelInfo>) -> ModelInfo {
    let mut entry = blank(server, id);
    if let Some(name) = listing::text(row, &["/display_name", "/displayName", "/name"]) { entry.name = name.into(); }
    entry.context_window = listing::number(row, listing::WINDOWS).or(same.map(|known| known.context_window)).unwrap_or(0);
    let stated = listing::number(row, listing::ANSWERS).or(same.map(|known| known.max_tokens));
    if entry.context_window > 0 { entry.max_tokens = stated.unwrap_or(LONGEST_ANSWER).min(entry.context_window / 4); }
    else if let Some(stated) = stated { entry.max_tokens = stated; }
    let sees = ["/modalities/input", "/architecture/input_modalities", "/input_modalities"].iter().find_map(|at| row.pointer(at)?.as_array())
        .map(|kinds| kinds.iter().any(|kind| kind == "image"));
    if sees.unwrap_or_else(|| same.is_some_and(|known| known.input.contains(&ModelInput::Image))) { entry.input.push(ModelInput::Image); }
    entry.tools = row["tool_call"].as_bool();
    if let Some(compat) = &mut entry.compat { compat.loads_model = row["loads_model"].as_bool(); }
    if let (Some(input), Some(output)) = (row["cost"]["input"].as_number(), row["cost"]["output"].as_number()) {
        let other = |name: &str| row["cost"][name].as_number().unwrap_or(input).clone();
        entry.cost = ModelCost { input: input.clone(), output: output.clone(), cache_read: other("cache_read"), cache_write: other("cache_write"), tiers: None };
        entry.free = row["free"] == true;
    }
    listing::think(&mut entry, listing::efforts(row).unwrap_or_default());
    entry
}

fn ask(server: &Server, auth: &RequestAuth, url: &str, body: Option<Value>) -> Result<Value, Error> {
    let request = refresh::asking(auth, if body.is_some() { "POST" } else { "GET" }, url).map_err(Error::Usage)?;
    let sent = match body {
        Some(body) => request.send_json(body),
        None => request.call(),
    };
    let response = match sent {
        Ok(response) => response,
        Err(ureq::Error::Status(401 | 403, _)) if auth.secret.is_none() => return Err(wants_key(server)),
        Err(ureq::Error::Status(401 | 403, _)) => return Err(Error::Deny(auth.refused())),
        Err(ureq::Error::Status(429, _)) => return Err(Error::Model(format!("{} asked to wait. Retry this server later.",server.name))),
        Err(ureq::Error::Status(503, _)) => return Err(Error::Model(format!("{} is unavailable. Check the server and retry.",server.name))),
        Err(ureq::Error::Status(status, _)) => return Err(Error::Model(format!("{url} answered HTTP {status}"))),
        Err(ureq::Error::Transport(failure)) => {
            let said = failure.to_string();
            let why = said.rsplit(": ").next().unwrap_or(&said).split(" (os error").next().unwrap_or_default();
            return Err(Error::Model(format!("No answer from {} ({why})", server.address)));
        }
    };
    let mut bytes = Vec::new();
    response.into_reader().take(64 * 1024 * 1024).read_to_end(&mut bytes).map_err(|_| Error::Model(format!("{url} stopped answering")))?;
    serde_json::from_slice(&bytes).map_err(|_| Error::Model(format!("{url} answered without a list of models")))
}
