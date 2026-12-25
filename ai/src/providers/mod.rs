mod all;
mod offline;
pub mod catalog;
mod amazon_bedrock;
mod ant_ling;
mod anthropic;
mod azure_openai_responses;
mod baseten;
mod cerebras;
mod cloudflare_ai_gateway;
mod cloudflare_workers_ai;
mod deepseek;
mod faux;
mod fireworks;
mod github_copilot;
mod google;
mod google_vertex;
mod groq;
mod huggingface;
mod kimi_coding;
mod minimax;
mod minimax_cn;
mod mistral;
mod moonshotai;
mod moonshotai_cn;
mod nvidia;
mod openai;
mod openai_codex;
mod opencode;
mod opencode_go;
mod openrouter;
mod openrouter_images;
mod qwen_token_plan;
mod qwen_token_plan_cn;
mod qwen_token_plan_individual;
mod together;
mod vercel_ai_gateway;
mod xai;
mod xiaomi;
mod xiaomi_token_plan_ams;
mod xiaomi_token_plan_cn;
mod xiaomi_token_plan_sgp;
mod zai;
mod zai_coding_cn;

pub use all::{builtin_models, builtin_providers, get_builtin_providers};

use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub(crate) fn openai_env(
    id: &'static str,
    name: &'static str,
    base_url: &'static str,
    env_keys: &'static [&'static str],
) -> Provider {
    create_provider(ProviderSpec {
        id,
        name,
        base_url: Some(base_url),
        api: Api::OpenaiCompletions,
        env_keys,
        oauth: OAuthKind::None,
    })
}

pub(crate) fn anthropic_env(
    id: &'static str,
    name: &'static str,
    base_url: &'static str,
    env_keys: &'static [&'static str],
) -> Provider {
    create_provider(ProviderSpec {
        id,
        name,
        base_url: Some(base_url),
        api: Api::AnthropicMessages,
        env_keys,
        oauth: OAuthKind::None,
    })
}
