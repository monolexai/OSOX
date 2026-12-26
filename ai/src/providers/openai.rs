use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn openai_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "openai",
        name: "OpenAI",
        base_url: Some("https://api.openai.com/v1"),
        api: Api::OpenaiResponses,
        env_keys: &["OPENAI_API_KEY"],
        oauth: OAuthKind::None,
    })
}
