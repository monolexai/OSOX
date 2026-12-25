use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn mistral_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "mistral",
        name: "Mistral",
        base_url: Some("https://api.mistral.ai"),
        api: Api::MistralConversations,
        env_keys: &["MISTRAL_API_KEY"],
        oauth: OAuthKind::None,
    })
}
