use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn openrouter_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "openrouter",
        name: "OpenRouter",
        base_url: Some("https://openrouter.ai/api/v1"),
        api: Api::OpenaiCompletions,
        env_keys: &["OPENROUTER_API_KEY"],
        oauth: OAuthKind::OpenrouterPkce,
    })
}
