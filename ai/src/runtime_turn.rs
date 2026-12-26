use crate::api::anthropic_messages::AnthropicRequestOptions;
use crate::execution::ExecutionContext;
use crate::models::{ModelInfo, ThinkingLevel};
use crate::{Api, AssistantTurn, Error, LlmMsg, ProviderOrigin, StreamEvent, ToolSpec};
use monolex_auth::RequestAuth;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

struct DirectTransport {
    peer: Arc<str>,
    base_url: String,
    http: HttpTransport,
}

struct HttpTransport {
    timeout: std::time::Duration,
    direct_http: bool,
    client: reqwest::Client,
    runtime: tokio::runtime::Runtime,
}

thread_local! {
    static DIRECT_TRANSPORT: std::cell::RefCell<Option<DirectTransport>> = const { std::cell::RefCell::new(None) };
}

fn taken_levels() -> &'static Mutex<HashMap<(String, String), Vec<ThinkingLevel>>> {
    static TAKEN: OnceLock<Mutex<HashMap<(String, String), Vec<ThinkingLevel>>>> = OnceLock::new();
    TAKEN.get_or_init(Default::default)
}

fn learn_levels(origin: &ProviderOrigin, error: &Error) -> bool {
    if error.http_status() != Some(400) { return false; }
    let Some(said) = error.detail().and_then(|detail| serde_json::from_str::<serde_json::Value>(detail).ok()) else { return false };
    let refused = said.get("error").unwrap_or(&said);
    if !matches!(refused["param"].as_str(), Some("reasoning.effort" | "reasoning_effort")) { return false; }
    let Some((_, listed)) = refused["message"].as_str().and_then(|said| said.split_once("Supported values are")) else { return false };
    let levels: Vec<_> = listed.split('\'')
        .filter_map(|word| ThinkingLevel::parse(if word == "none" { "off" } else { word }).ok()).collect();
    if levels.is_empty() { return false; }
    taken_levels().lock().unwrap_or_else(|error| error.into_inner())
        .insert((origin.provider.clone(), origin.model.clone()), levels);
    true
}

fn blocking_runtime() -> Result<tokio::runtime::Runtime, Error> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()
        .map_err(|error| Error::Io(format!("provider runtime initialization failed: {error}")))
}

impl DirectTransport {
    fn take(peer: &Arc<str>, base_url: &str, context: &ExecutionContext) -> Result<Self, Error> {
        let idle = DIRECT_TRANSPORT.with(|slot| slot.borrow_mut().take());
        if let Some(transport) = idle.filter(|t| t.peer == *peer && t.base_url == base_url && t.http.matches(context)) {
            return Ok(transport);
        }
        Ok(Self { peer: peer.clone(), base_url: base_url.to_owned(), http: HttpTransport::new(context)? })
    }
}

impl HttpTransport {
    fn matches(&self, context: &ExecutionContext) -> bool {
        self.timeout == context.policy.connect_timeout && self.direct_http == context.direct_http()
    }

    fn shared(context: &ExecutionContext) -> Result<Arc<Self>, Error> {
        static SHARED: Mutex<Option<Arc<HttpTransport>>> = Mutex::new(None);
        let mut slot = SHARED.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(transport) = slot.as_ref().filter(|transport| transport.matches(context)) {
            return Ok(Arc::clone(transport));
        }
        let transport = Arc::new(Self::new(context)?);
        let previous = slot.replace(Arc::clone(&transport));
        drop(slot);
        drop(previous);
        Ok(transport)
    }

    fn new(context: &ExecutionContext) -> Result<Self, Error> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("ox-model-http")
            .enable_all()
            .build()
            .map_err(|error| Error::Io(format!("provider runtime initialization failed: {error}")))?;
        let client = {
            let _enter = runtime.enter();
            crate::transport::asynchronous::build_client(context)?
        };
        Ok(Self { timeout: context.policy.connect_timeout, direct_http: context.direct_http(), client, runtime })
    }
}

#[derive(Clone)]
pub struct PreparedTurn {
    pub origin: ProviderOrigin,
    pub base_url: String,
    pub catalog: Option<ModelInfo>,
    pub thinking: Option<String>,
    pub codex_thinking_levels: Option<Vec<String>>,
    pub max_output_tokens: Option<u64>,
    pub session_id: Option<String>,
    pub anthropic_options: Option<AnthropicRequestOptions>,
    pub anthropic_endpoint: Option<String>,
    pub websocket: bool,
}

impl PreparedTurn {
    pub fn resolve(provider: &str, model: &str, thinking: Option<&str>) -> Result<Self, Error> {
        let catalog = crate::providers::catalog::catalog_model(provider, model)?;
        let (api, base_url) = match &catalog {
            Some(model) => (model.api, model.base_url.clone()),
            None => {
                let known = crate::get(provider).ok_or_else(|| Error::Usage(format!("unknown provider {provider}")))?;
                (known.api, crate::base_for_api(known, known.api)?.to_owned())
            }
        };
        crate::require_conversational_api(api)?;
        let origin = ProviderOrigin::new(provider, model, api);
        let anthropic_options = (api == Api::AnthropicMessages)
            .then(|| crate::anthropic_request_options(provider, model, thinking))
            .transpose()?;
        Ok(Self {
            origin,
            base_url,
            max_output_tokens: None,
            catalog,
            thinking: thinking.map(str::to_owned),
            codex_thinking_levels: None,
            session_id: None,
            anthropic_options,
            anthropic_endpoint: None,
            websocket: false,
        })
    }

    fn validate(&self, auth: &RequestAuth) -> Result<(), Error> {
        if auth.provider_id != self.origin.provider || auth.refresh_required {
            return Err(Error::Custody(
                "provider authentication does not match prepared route".into(),
            ));
        }
        Ok(())
    }

    fn anthropic_options_for_turn(&self) -> AnthropicRequestOptions {
        let mut options = self
            .anthropic_options
            .clone()
            .unwrap_or_else(|| AnthropicRequestOptions::new(self.origin.clone()));
        if let Some(requested) = self.max_output_tokens {
            let ceiling = options
                .max_output_tokens
                .unwrap_or(crate::api::anthropic_messages::DEFAULT_MAX_OUTPUT_TOKENS);
            options.max_output_tokens = Some(ceiling.min(requested));
        }
        options
    }

    pub async fn stream(
        &self,
        auth: &RequestAuth,
        messages: &[LlmMsg],
        tools: &[ToolSpec],
        context: ExecutionContext,
        output: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Result<AssistantTurn, Error> {
        let turn = self.at_taken_level();
        let mut answer = turn.send(auth, messages, tools, context.clone(), output.clone()).await;
        if answer.as_ref().is_err_and(|error| learn_levels(&self.origin, error)) {
            let again = self.at_taken_level();
            if again.thinking != turn.thinking {
                answer = again.send(auth, messages, tools, context, output).await;
            }
        }
        answer.map_err(|error| error.worded(auth, &self.origin.model))
    }

    fn at_taken_level(&self) -> Self {
        let mut turn = self.clone();
        if let Some(level) = self.thinking.as_deref().and_then(|level| ThinkingLevel::parse(level).ok()) {
            if let Some(levels) = taken_levels().lock().unwrap_or_else(|error| error.into_inner())
                .get(&(self.origin.provider.clone(), self.origin.model.clone())) {
                turn.thinking = Some(crate::thinking::nearest_level(levels, level).as_str().to_owned());
            }
        }
        turn
    }

    async fn send(
        &self,
        auth: &RequestAuth,
        messages: &[LlmMsg],
        tools: &[ToolSpec],
        context: ExecutionContext,
        output: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Result<AssistantTurn, Error> {
        context.check()?;
        self.validate(auth)?;
        let mut context = context.with_native_thread(self.session_id.as_deref());
        if auth.base_url.is_some() && monolex_auth::server(&self.origin.provider).is_some_and(|server| !server.listed()) {
            context.policy.idle_timeout = None;
        }
        let tools = if self.catalog.as_ref().is_some_and(|model| model.tools == Some(false)) { &[] } else { tools };
        let thinking = self.thinking.as_deref().filter(|level| !level.is_empty() && *level != "default");
        match self.origin.api {
            Api::AnthropicMessages => {
                let options = self.anthropic_options_for_turn();
                if let Some(endpoint) = &self.anthropic_endpoint {
                    crate::transport::asynchronous::anthropic::stream_turn_at_endpoint(
                        endpoint, auth, messages, tools, &options, context, output,
                    )
                    .await
                } else {
                    crate::transport::asynchronous::anthropic::stream_turn(
                        &self.base_url,
                        auth,
                        messages,
                        tools,
                        &options,
                        context,
                        output,
                    )
                    .await
                }
            }
            Api::OpenaiCompletions | Api::MistralConversations | Api::OllamaChat => {
                let route = crate::transport::asynchronous::completions::Route {
                    provider: self.origin.provider.clone(),
                    api: self.origin.api,
                    model: self.origin.model.clone(),
                    catalog: self.catalog.clone(),
                    leaves_thinking: self.thinking.as_deref() == Some("default"),
                };
                let effort = thinking
                    .filter(|value| self.origin.provider == "openrouter" || *value != "off")
                    .map(ThinkingLevel::parse)
                    .transpose()
                    .map_err(Error::Usage)?;
                crate::transport::asynchronous::completions::stream_turn_with_session(
                    &self.base_url,
                    auth,
                    route,
                    messages,
                    tools,
                    effort,
                    self.max_output_tokens,
                    self.session_id.as_deref(),
                    context,
                    output,
                )
                .await
            }
            Api::OpenaiResponses | Api::OpenaiCodexResponses | Api::AzureOpenaiResponses => {
                let options = crate::api::openai_responses::ResponsesRequestOptions {
                    max_output_tokens: (self.origin.api != Api::OpenaiCodexResponses)
                        .then_some(self.max_output_tokens)
                        .flatten(),
                };
                if self.websocket {
                    #[cfg(feature = "websocket")]
                    return crate::transport::websocket::stream_turn_with_catalog_and_codex_levels(
                        &self.base_url,
                        auth.clone(),
                        self.origin.clone(),
                        messages,
                        tools,
                        thinking,
                        options,
                        self.catalog.as_ref(),
                        self.codex_thinking_levels.as_deref(),
                        context,
                        output,
                    )
                    .await;
                    #[cfg(not(feature = "websocket"))]
                    return Err(Error::Usage("WebSocket transport is not enabled".into()));
                }
                crate::transport::asynchronous::responses::stream_turn_with_catalog_and_codex_levels(
                    &self.base_url,
                    auth,
                    self.origin.clone(),
                    messages,
                    tools,
                    thinking,
                    options,
                    self.catalog.as_ref(),
                    self.codex_thinking_levels.as_deref(),
                    context,
                    output,
                )
                .await
            }
            _ => {
                let (turn, auth, messages, tools) = (self.clone(), auth.clone(), messages.to_vec(), tools.to_vec());
                tokio::task::spawn_blocking(move || turn.stream_typed_blocking(&auth, &messages, &tools, &context,
                    |event| { let _ = output.blocking_send(event.clone()); }))
                    .await.map_err(|error| Error::Model(error.to_string().into()))?
            }
        }
    }

    pub fn stream_blocking(
        &self,
        auth: &RequestAuth,
        messages: &[LlmMsg],
        tools: &[ToolSpec],
        mut context: ExecutionContext,
        mut on_event: impl FnMut(&StreamEvent),
    ) -> Result<AssistantTurn, Error> {
        context.check()?;
        self.validate(auth)?;
        let _bindings = context.bind_parser_thread();
        if matches!(
            self.origin.api,
            Api::GoogleGenerativeAi | Api::GoogleVertex | Api::BedrockConverseStream
        ) {
            return self.stream_typed_blocking(auth, messages, tools, &context, on_event)
                .map_err(|error| error.worded(auth, &self.origin.model));
        }
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(Error::Usage(
                "synchronous provider entry must run on the native worker thread".into(),
            ));
        }
        let local = context.direct_peer.as_ref()
            .map(|peer| DirectTransport::take(peer, &self.base_url, &context)).transpose()?;
        let shared;
        let fresh;
        let http = match &local {
            Some(transport) => Some(&transport.http),
            None if !self.websocket => {
                shared = HttpTransport::shared(&context)?;
                Some(shared.as_ref())
            }
            None => None,
        };
        let runtime = if let Some(http) = http {
            context.http_client = Some(http.client.clone());
            &http.runtime
        } else {
            fresh = blocking_runtime()?;
            &fresh
        };
        let (output, mut events) = tokio::sync::mpsc::channel(64);
        let mut unwind = CancelOnUnwind {
            context: context.clone(),
            armed: true,
        };
        let result = runtime.block_on(async {
            let execution = self.stream(auth, messages, tools, context.clone(), output);
            let drain = async {
                while let Some(event) = events.recv().await {
                    if context.check().is_ok() {
                        on_event(&event);
                    }
                }
            };
            futures_util::future::join(execution, drain).await.0
        });
        unwind.armed = false;
        if result.is_ok() {
            if let Some(transport) = local {
                DIRECT_TRANSPORT.with(|slot| *slot.borrow_mut() = Some(transport));
            }
        }
        result
    }

    fn stream_typed_blocking(
        &self,
        auth: &RequestAuth,
        messages: &[LlmMsg],
        tools: &[ToolSpec],
        context: &ExecutionContext,
        on_event: impl FnMut(&StreamEvent),
    ) -> Result<AssistantTurn, Error> {
        let abort = context.cancellation();
        let provider = &self.origin.provider;
        let model = &self.origin.model;
        let thinking = self.thinking.as_deref();
        let google_output_limit = self.max_output_tokens.map(|limit| {
            self.catalog.as_ref().map_or(limit, |model| limit.min(model.max_tokens))
        });
        let result = match self.origin.api {
            Api::GoogleGenerativeAi => crate::api::google_generative_ai::stream_turn_with_auth(
                provider,
                &self.base_url,
                auth,
                model,
                messages,
                tools,
                thinking,
                google_output_limit,
                self.session_id.as_deref(),
                Some(&abort),
                on_event,
            ),
            Api::GoogleVertex => crate::api::google_vertex::stream_turn_with_auth(
                provider,
                auth,
                model,
                messages,
                tools,
                thinking,
                google_output_limit,
                Some(&abort),
                on_event,
            ),
            Api::BedrockConverseStream => {
                let material =
                    crate::api::bedrock_converse_stream::BedrockAuth::from_request(auth)?;
                let mut options = crate::bedrock_options(provider, model)?;
                if let Some(limit) = self.max_output_tokens {
                    options.max_output_tokens = Some(options.max_output_tokens.map_or(limit, |maximum| maximum.min(limit)));
                }
                crate::api::bedrock_converse_stream::stream_turn(
                    &self.base_url,
                    &material,
                    messages,
                    tools,
                    &options,
                    Some(&abort),
                    on_event,
                )
            }
            _ => return Err(Error::Usage("not a synchronous provider API".into())),
        };
        context.check()?;
        result
    }
}

pub(crate) fn codex_admitted_effort<'a>(requested: Option<&'a str>) -> Option<&'a str> {
    let Some(requested) = requested.filter(|level| !level.is_empty()) else {
        return None;
    };
    Some(if requested == "off" {
        "none"
    } else {
        requested
    })
}

pub(crate) fn responses_body(
    origin: &ProviderOrigin, messages: &[LlmMsg], tools: &[ToolSpec], thinking: Option<&str>,
    stream: bool, options: crate::api::openai_responses::ResponsesRequestOptions,
    catalog: Option<&ModelInfo>, codex_levels: Option<&[String]>, selected: Option<&str>,
) -> Result<serde_json::Value, Error> {
    use crate::api::{openai_codex_responses as codex, openai_responses as responses};
    let mut body = if origin.api == Api::OpenaiCodexResponses {
        if let Some(selected) = selected {
            let (baseline, changes) = crate::provider_content::effort_history(origin, messages, selected);
            let mut body = codex::turn_body_with_updates(origin, messages, tools, Some(baseline), &changes)?;
            body["reasoning"] = serde_json::json!({"effort":baseline,"summary":"auto"});
            return Ok(body);
        }
        codex::turn_body(&origin.model, messages, tools, thinking)?
    } else {
        responses::turn_body_for_origin_with_options(origin, messages, tools, thinking, stream, options, &[])?
    };
    apply_responses_thinking(&mut body, catalog, codex_levels, thinking)?;
    Ok(body)
}

pub(crate) fn effort_receipt(body: &serde_json::Value, selected: Option<&str>) -> Option<serde_json::Value> {
    let selected = selected?;
    let input = body["input"].as_array().or_else(|| body["messages"].as_array())?;
    let updates: Vec<_> = input.iter().enumerate().filter_map(|(index, item)| {
        let update = if item["type"] == "configuration_update" { item } else { item.get("configuration_update")? };
        Some(serde_json::json!({"index":index,"effort":update["reasoning"]["effort"]}))
    }).collect();
    let baseline = body["reasoning"]["effort"].as_str().or(body["verbosity"].as_str())
        .or_else(|| (body["reasoning"]["enabled"] == false).then_some("none"));
    Some(serde_json::json!({"baseline":baseline,"effective":selected,
        "inputItems":input.len(),"updates":updates}))
}

pub(crate) fn record_responses_effort(turn: &mut AssistantTurn, receipt: Option<serde_json::Value>) {
    if let Some(receipt) = receipt {
        if let (Some(content), Some(level)) = (&mut turn.provider_content, receipt["effective"].as_str()) {
            std::sync::Arc::make_mut(content).record_effort(level);
        }
        if let Some(route) = &mut turn.cache_routing {
            route["reasoning"] = receipt;
        }
    }
}

fn apply_responses_thinking(
    body: &mut serde_json::Value,
    catalog: Option<&ModelInfo>,
    codex_levels: Option<&[String]>,
    requested: Option<&str>,
) -> Result<(), Error> {
    let reasoning = if codex_levels.is_some() {
        codex_admitted_effort(requested)
            .map(|effort| serde_json::json!({"effort":effort,"summary":"auto"}))
    } else if let Some(model) = catalog {
        let requested = requested
            .filter(|value| !value.is_empty())
            .map(ThinkingLevel::parse)
            .transpose()
            .map_err(Error::Usage)?;
        crate::thinking::responses_request_policy(model, requested).reasoning_value()
    } else {
        return Ok(());
    };
    body.as_object_mut()
        .ok_or_else(|| Error::Usage("Responses body must be an object".into()))?
        .remove("reasoning");
    if let Some(reasoning) = reasoning {
        body["reasoning"] = reasoning;
    }
    Ok(())
}

struct CancelOnUnwind {
    context: ExecutionContext,
    armed: bool,
}
impl Drop for CancelOnUnwind {
    fn drop(&mut self) {
        if self.armed {
            self.context.cancel();
        }
    }
}

pub fn stream_turn(
    provider_id: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    session_id: Option<&str>,
    context: ExecutionContext,
    on_event: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    context.check()?;
    let _bindings = context.bind_parser_thread();
    let mut prepared = PreparedTurn::resolve(provider_id, model, thinking)?;
    let auth = crate::request_auth(provider_id)?;
    context.check()?;
    if let Some(base) = &auth.base_url {
        prepared.base_url = base.as_str().to_owned();
    }
    prepared.session_id = session_id.map(str::to_owned);
    prepared.stream_blocking(&auth, messages, tools, context, on_event)
}

pub fn native_stream_turn(
    provider_id: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    session_id: Option<&str>,
    context: ExecutionContext,
    on_event: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    native_stream_turn_with_output_limit(provider_id,model,messages,tools,thinking,session_id,None,context,on_event)
}

pub fn native_stream_turn_with_output_limit(
    provider_id: &str, model: &str, messages: &[LlmMsg], tools: &[ToolSpec], thinking: Option<&str>,
    session_id: Option<&str>, output_limit: Option<u64>, context: ExecutionContext, on_event: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    let settings = crate::request_settings::current();
    settings.validate_for(provider_id, model)?;
    let mut context = context.with_native_sync();
    if let Some(ms) = settings.http_idle_timeout_ms {
        context.policy.idle_timeout = (ms != 0).then(|| std::time::Duration::from_millis(ms));
    }
    context.check()?;
    let _bindings = context.bind_parser_thread();
    let mut prepared = PreparedTurn::resolve(provider_id, model, thinking)?;
    prepared.max_output_tokens=output_limit;
    let auth = crate::request_auth(provider_id)?;
    context.check()?;
    if let Some(base) = &auth.base_url { prepared.base_url = base.as_str().to_owned(); }
    prepared.session_id = session_id.map(str::to_owned);
    prepared.websocket = settings.transport == "websocket";
    prepared.stream_blocking(&auth, messages, tools, context, on_event)
}

