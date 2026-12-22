extern crate ox_auth as monolex_auth;

extern crate ox_memory as oxv1_memory;

pub mod api;
pub mod budget;
#[cfg(feature = "async-transport")]
pub mod response_history;
pub mod sync_auth;
pub mod request_settings;
pub mod compat;
pub mod context_tokens;
pub mod auth;
pub mod env_api_keys;
pub mod errors;
pub mod execution;
pub mod history;
pub mod image;
pub mod model_catalog;
pub mod model_store;
pub mod codex_client;
pub mod models;
pub mod overflow;
pub mod prompt_cache;
pub mod provider_content;
#[cfg(feature = "async-transport")]
pub mod runtime_turn;
pub mod providers;
mod sse;
pub mod tool_arguments;
pub mod transport;
pub mod types;
pub mod usage;

mod error;
mod thinking;
mod utils;

pub use thinking::{
    apply_anthropic, apply_codex, apply_completions, apply_google, apply_responses, effort,
};

pub use api::anthropic_messages::messages_url as anthropic_messages_url;
pub use api::openai_completions::chat_completions_url;
pub use error::{Error, ModelMessage, NetworkFailureKind, ProviderError};
mod shared_text;
pub use shared_text::SharedText;
mod input_text;
pub use input_text::InputText;
pub use models::{create_models, create_provider, Models, OAuthKind, Provider, ProviderSpec};
pub use providers::catalog::catalog_model_ids;
pub use providers::{builtin_models, builtin_providers, get_builtin_providers};
pub use provider_content::{
    validate_anthropic, validate_bedrock, validate_completions, validate_google,
    validate_google_legacy, validate_responses, CompletionsReasoningField, ProviderContent,
    ProviderContentError,
    ANTHROPIC_PROVIDER_CONTENT_MAX_BYTES, BEDROCK_PROVIDER_CONTENT_MAX_BYTES,
    COMPLETIONS_PROVIDER_CONTENT_MAX_BYTES, GOOGLE_PROVIDER_CONTENT_MAX_BYTES,
    PROVIDER_CONTENT_MAX_JSON_NODES,
    PROVIDER_ORIGIN_MAX_MODEL_BYTES, RESPONSES_PROVIDER_CONTENT_MAX_BYTES,
};
pub use types::{
    Api, AssistantTurn, ChatMsg, Context, ImageBlock, InputContentBlock, InputToolCall, LlmMsg, ProviderOrigin, StreamEvent, ToolCall, ToolSpec,
};
pub use usage::Usage;
pub use utils::json_parse::{parse_json_with_repair, parse_streaming_json, repair_json};
pub use utils::overflow::is_context_overflow;
pub use utils::retry::is_retryable_assistant_error;

pub fn complete(provider_id: &str, model: &str, messages: &[ChatMsg]) -> Result<String, Error> {
    builtin_models().complete(provider_id, model, messages)
}

pub fn xai_responses_model(model: &str) -> bool {
    crate::providers::catalog::catalog_model("xai", model)
        .ok().flatten().is_some_and(|model| model.api == Api::OpenaiResponses)
}

pub fn resolve_api(provider_id: &str, model: &str) -> Result<Api, Error> {
    if let Some(model) = crate::providers::catalog::catalog_model(provider_id, model)? {
        return Ok(model.api);
    }
    let p = builtin_models()
        .get_provider(provider_id)
        .copied()
        .ok_or_else(|| Error::Usage(format!("unknown provider {provider_id}")))?;
    Ok(p.api)
}
fn require_conversational_api(api:Api)->Result<(),Error> {
    match api {
        Api::OpenrouterImages=>Err(Error::Usage("image API does not support conversational turns or streams".into())),
        _=>Ok(()),
    }
}

pub fn complete_turn(
    provider_id: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    let p = builtin_models()
        .get_provider(provider_id)
        .copied()
        .ok_or_else(|| Error::Usage(format!("unknown provider {provider_id}")))?;
    let api = resolve_api(provider_id, model)?;
    require_conversational_api(api)?;
    #[cfg(feature = "websocket")]
    if request_settings::uses_native_async(provider_id,model)? {
        return transport::sync_websocket::stream_turn(provider_id,model,messages,tools,thinking,None,|_|{});
    }
    let base = base_for_api(p, api)?;
    if api == Api::AnthropicMessages {
        let bearer = sync_auth::bearer(p.id)?;
        let options = anthropic_request_options(p.id, model, thinking)?;
        return crate::api::anthropic_messages::complete_turn_with_options(
            base, &bearer, messages, tools, &options,
        );
    }
    if api == Api::GoogleGenerativeAi {
        let auth = request_auth(p.id)?;
        return crate::api::google_generative_ai::complete_turn_with_auth(
            p.id, base, &auth, model, messages, tools, thinking,
        );
    }
    if api == Api::GoogleVertex {
        let auth = request_auth(p.id)?;
        return crate::api::google_vertex::complete_llm_turn_with_auth(
            p.id, &auth, model, messages, tools, thinking,
        );
    }
    if api == Api::BedrockConverseStream {
        let request = request_auth(p.id)?;
        let auth = crate::api::bedrock_converse_stream::BedrockAuth::from_request(&request)?;
        let options = bedrock_options(p.id, model)?;
        return crate::api::bedrock_converse_stream::complete_llm_turn(
            base, &auth, messages, tools, &options, None,
        );
    }
    if api == Api::OpenaiCodexResponses {
        let auth = request_auth(p.id)?;
        return crate::api::openai_codex_responses::complete_turn_with_auth(
            &auth, model, messages, tools, thinking,
        );
    }
    let bearer = sync_auth::bearer(p.id)?;
    complete_turn_api(api, base, &bearer, model, messages, tools, thinking)
}

fn request_auth(provider_id: &str) -> Result<monolex_auth::RequestAuth, Error> {
    sync_auth::request(provider_id)
}

pub fn anthropic_request_options(
    provider_id: &str,
    model: &str,
    thinking: Option<&str>,
) -> Result<crate::api::anthropic_messages::AnthropicRequestOptions, Error> {
    use crate::api::anthropic_messages::{AnthropicCompat, AnthropicRequestOptions, AnthropicThinking};
    let info = crate::providers::catalog::catalog_model(provider_id, model)?;
    let info = info.as_ref();
    let effort = crate::thinking::effort(thinking);
    let adaptive = info
        .and_then(|model| model.compat.as_ref())
        .and_then(|compat| compat.force_adaptive_thinking)
        .unwrap_or(false);
    let thinking = if effort.is_none() {
        AnthropicThinking::Disabled
    } else if adaptive {
        let requested = thinking.and_then(|level| crate::models::ThinkingLevel::parse(level).ok());
        let mapped = info.and_then(|model| model.thinking_level_map.as_ref())
            .and_then(|levels| requested.and_then(|level| levels.get(&level)));
        let effort = match mapped {
            Some(Some(value)) => value.clone(),
            _ => match effort {
                Some("low") => "low", Some("medium") => "medium", _ => "high",
            }.to_owned(),
        };
        AnthropicThinking::AdaptiveWithEffort { effort }
    } else {
        let budget_tokens = match effort {
            Some("low") => 2_048,
            Some("medium") => 8_192,
            Some("high") => 16_384,
            Some("xhigh") => 32_768,
            _ => return Err(Error::Usage("unsupported Anthropic thinking level".into())),
        };
        AnthropicThinking::Fixed { budget_tokens }
    };
    let origin = ProviderOrigin::new(provider_id, model, Api::AnthropicMessages);
    Ok(AnthropicRequestOptions {
        origin,
        max_output_tokens: info.map(|model| model.max_tokens),
        cache_enabled: true,
        compat: AnthropicCompat {
            thinking,
            allow_empty_signature: provider_id == "vercel-ai-gateway" || info
                .and_then(|model| model.compat.as_ref())
                .and_then(|compat| compat.allow_empty_signature)
                .unwrap_or(false),
        },
    })
}

fn bedrock_options(
    provider_id: &str,
    model: &str,
) -> Result<crate::api::bedrock_converse_stream::BedrockRequestOptions, Error> {
    use crate::api::bedrock_converse_stream::{BedrockCompat, BedrockRequestOptions};
    let info = crate::providers::catalog::catalog_model(provider_id, model)?;
    let info = info.as_ref();
    let origin = ProviderOrigin::new(provider_id, model, Api::BedrockConverseStream);
    Ok(BedrockRequestOptions {
        origin,
        max_output_tokens: info.map(|model| model.max_tokens),
        compat: BedrockCompat {
            reasoning_signatures: info.is_some_and(|model| model.bedrock_reasoning_signatures()),
            strict_tools: info
                .and_then(|model| model.compat.as_ref())
                .and_then(|compat| compat.supports_strict_tools)
                .unwrap_or(false),
            tool_result_status: false,
            tool_result_images: false,
        },
        additional_model_request_fields: None,
    })
}

fn complete_turn_api(
    api: Api, base: &str, bearer: &str, model: &str,
    messages: &[LlmMsg], tools: &[ToolSpec], thinking: Option<&str>,
) -> Result<AssistantTurn, Error> {
    match api {
        Api::AnthropicMessages => crate::api::anthropic_messages::complete_turn(
            base, &bearer, model, messages, tools, thinking,
        ),
        Api::AzureOpenaiResponses => crate::api::azure_openai_responses::complete_turn(base,bearer,model,messages,tools,thinking),
        Api::OpenaiResponses => {
            crate::api::openai_responses::complete_turn(
                base, &bearer, model, messages, tools, thinking,
            )
        }
        Api::OpenaiCodexResponses => crate::api::openai_codex_responses::complete_turn(
            base, &bearer, model, messages, tools, thinking,
        ),
        Api::GoogleGenerativeAi => crate::api::google_generative_ai::complete_turn(
            base, &bearer, model, messages, tools, thinking,
        ),
        Api::GoogleVertex => {
            crate::api::google_vertex::complete_llm_turn(base,bearer,model,messages,tools,thinking)
        }
        Api::BedrockConverseStream => {
            let chats: Vec<ChatMsg> = messages
                .iter()
                .map(|m| ChatMsg {
                    role: m.role.clone(),
                    text: m.text.to_string(),
                })
                .collect();
            crate::api::bedrock_converse_stream::complete_turn(base, &bearer, model, &chats)
        }
        Api::OpenrouterImages => Err(Error::Usage("image API does not support text/tool turns".into())),
        Api::OpenaiCompletions | Api::MistralConversations | Api::OllamaChat => crate::api::openai_completions::complete_turn(
            base, &bearer, model, messages, tools, thinking,
        ),
    }
}

pub fn stream_turn(
    provider_id: &str,
    model: &str,
    messages: &[LlmMsg],
    tools: &[ToolSpec],
    thinking: Option<&str>,
    abort: Option<&std::sync::atomic::AtomicBool>,
    on_event: impl FnMut(&StreamEvent),
) -> Result<AssistantTurn, Error> {
    check_abort(abort)?;
    let p = builtin_models()
        .get_provider(provider_id)
        .copied()
        .ok_or_else(|| Error::Usage(format!("unknown provider {provider_id}")))?;
    let api = resolve_api(provider_id, model)?;
    require_conversational_api(api)?;
    #[cfg(feature = "websocket")]
    if request_settings::uses_native_async(provider_id,model)? {
        return transport::sync_websocket::stream_turn(provider_id,model,messages,tools,thinking,abort,on_event);
    }
    let base = base_for_api(p, api)?;
    if api == Api::AnthropicMessages {
        let bearer = sync_auth::bearer(p.id)?;
        let options = anthropic_request_options(p.id, model, thinking)?;
        return abort_guarded_turn(abort, || {
            crate::api::anthropic_messages::stream_turn_with_options(
                base, &bearer, messages, tools, &options, on_event,
            )
        });
    }
    if api == Api::GoogleGenerativeAi {
        let auth = request_auth(p.id)?;
        return abort_guarded_turn(abort, || {
            crate::api::google_generative_ai::stream_turn_with_auth(
                p.id, base, &auth, model, messages, tools, thinking, None, None, abort, on_event,
            )
        });
    }
    if api == Api::GoogleVertex {
        let auth = request_auth(p.id)?;
        return abort_guarded_turn(abort, || {
            crate::api::google_vertex::stream_turn_with_auth(
                p.id, &auth, model, messages, tools, thinking, None, abort, on_event,
            )
        });
    }
    if api == Api::BedrockConverseStream {
        let request = request_auth(p.id)?;
        let auth = crate::api::bedrock_converse_stream::BedrockAuth::from_request(&request)?;
        let options = bedrock_options(p.id, model)?;
        return abort_guarded_turn(abort, || {
            crate::api::bedrock_converse_stream::stream_turn(
                base, &auth, messages, tools, &options, abort, on_event,
            )
        });
    }
    if api == Api::OpenaiCodexResponses {
        let auth = request_auth(p.id)?;
        return abort_guarded_turn(abort, || {
            crate::api::openai_codex_responses::stream_turn_with_auth(
                &auth, model, messages, tools, thinking, abort, on_event,
            )
        });
    }
    let bearer = sync_auth::bearer(p.id)?;
    abort_guarded_turn(abort, || match api {
        Api::OpenaiCodexResponses => crate::api::openai_codex_responses::stream_turn(base,&bearer,model,messages,tools,thinking,abort,on_event),
        Api::AzureOpenaiResponses => crate::api::azure_openai_responses::stream_turn(base,&bearer,model,messages,tools,thinking,abort,on_event),
        Api::OpenaiResponses => {
            crate::api::openai_responses::stream_turn(
                base, &bearer, model, messages, tools, thinking, abort, on_event,
            )
        }
        _ => complete_turn_api(api, base, &bearer, model, messages, tools, thinking),
    })
}

pub(crate) fn check_abort(abort: Option<&std::sync::atomic::AtomicBool>) -> Result<(), Error> {
    if abort.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::SeqCst)) {
        return Err(Error::Deny("aborted".into()));
    }
    Ok(())
}

fn abort_guarded_turn(
    abort: Option<&std::sync::atomic::AtomicBool>,
    run: impl FnOnce() -> Result<AssistantTurn, Error>,
) -> Result<AssistantTurn, Error> {
    check_abort(abort)?;
    let turn = run()?;
    check_abort(abort)?;
    Ok(turn)
}

pub fn stream(
    provider_id: &str,
    model: &str,
    messages: &[ChatMsg],
    on_event: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    let p = builtin_models()
        .get_provider(provider_id)
        .copied()
        .ok_or_else(|| Error::Usage(format!("unknown provider {provider_id}")))?;
    let api = resolve_api(provider_id, model)?;
    require_conversational_api(api)?;
    let base = base_for_api(p, api)?;
    let bearer = sync_auth::bearer(p.id)?;
    stream_api(api, base, &bearer, model, messages, on_event)
}

fn base_for_api(provider: Provider, api: Api) -> Result<&'static str, Error> {
    match provider.base_url {
        Some(base) => Ok(base),
        None if matches!(api, Api::GoogleVertex | Api::BedrockConverseStream | Api::AzureOpenaiResponses) => Ok(""),
        None => Err(Error::Model(format!("{} has no static base URL", provider.id).into())),
    }
}

fn stream_api(
    api: Api,
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
    on_event: impl FnMut(&StreamEvent),
) -> Result<(), Error> {
    match api {
        Api::GoogleGenerativeAi => {
            crate::api::google_generative_ai::stream(base, bearer, model, messages, on_event)
        }
        Api::GoogleVertex => {
            crate::api::google_vertex::stream(base, bearer, model, messages, on_event)
        }
        Api::BedrockConverseStream => {
            crate::api::bedrock_converse_stream::stream(base, bearer, model, messages, on_event)
        }
        Api::AnthropicMessages => {
            crate::api::anthropic_messages::stream(base, &bearer, model, messages, on_event)
        }
        Api::OpenaiCodexResponses => {
            crate::api::openai_codex_responses::stream(base, &bearer, model, messages, on_event)
        }
        Api::AzureOpenaiResponses => crate::api::azure_openai_responses::stream(base,bearer,model,messages,on_event),
        Api::OpenaiResponses => {
            crate::api::openai_responses::stream(base, &bearer, model, messages, on_event)
        }
        Api::OpenrouterImages => Err(Error::Usage("image API does not support text streaming".into())),
        Api::OpenaiCompletions | Api::MistralConversations | Api::OllamaChat => crate::api::openai_completions::stream(base, &bearer, model, messages, on_event),
    }
}

pub fn get(id: &str) -> Option<Provider> {
    builtin_models().get_provider(id).copied()
}

