use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn openai_codex_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "openai-codex",
        name: "OpenAI Codex",
        base_url: Some("https://chatgpt.com/backend-api"),
        api: Api::OpenaiCodexResponses,
        env_keys: &[],
        oauth: OAuthKind::OpenaiCodexPkce,
    })
}
