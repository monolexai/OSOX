use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn anthropic_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "anthropic",
        name: "Anthropic",
        base_url: Some("https://api.anthropic.com"),
        api: Api::AnthropicMessages,
        env_keys: &["ANTHROPIC_API_KEY"],
        oauth: OAuthKind::None,
    })
}
