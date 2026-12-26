pub mod anthropic_messages;
mod aws_eventstream;
mod aws_profile;
pub mod azure_openai_responses;
mod bedrock_cache;
pub mod bedrock_converse_stream;
pub mod cloudflare;
pub mod constrained_sampling;
pub mod github_copilot_headers;
pub mod google_generative_ai;
pub mod google_shared;
pub mod google_vertex;
pub mod mistral_conversations;
pub mod ollama;
pub mod openai_codex_responses;
pub mod openai_completions;
pub mod openai_responses;
pub(crate) mod openrouter;
pub mod openrouter_images;
mod response_tool_names;
mod sigv4;

use crate::error::Error;
use crate::types::{Api, ChatMsg};

pub fn complete(
    api: Api,
    base_url: &str,
    bearer: &str,
    model: &str,
    messages: &[ChatMsg],
) -> Result<String, Error> {
    match api {
        Api::OpenaiCompletions | Api::OllamaChat => openai_completions::complete(base_url, bearer, model, messages),
        Api::AnthropicMessages => anthropic_messages::complete(base_url, bearer, model, messages),
        Api::OpenaiResponses => openai_responses::complete(base_url, bearer, model, messages),
        Api::GoogleGenerativeAi => {
            google_generative_ai::complete(base_url, bearer, model, messages)
        }
        Api::MistralConversations => {
            mistral_conversations::complete(base_url, bearer, model, messages)
        }
        Api::AzureOpenaiResponses => {
            azure_openai_responses::complete(base_url, bearer, model, messages)
        }
        Api::OpenrouterImages => openrouter_images::complete(base_url, bearer, model, messages),
        Api::GoogleVertex => google_vertex::complete(base_url, bearer, model, messages),
        Api::BedrockConverseStream => {
            bedrock_converse_stream::complete(base_url, bearer, model, messages)
        }
        Api::OpenaiCodexResponses => {
            openai_codex_responses::complete(base_url, bearer, model, messages)
        }
    }
}
