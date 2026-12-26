use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn fireworks_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "fireworks",
        name: "Fireworks",
        base_url: Some("https://api.fireworks.ai/inference"),
        api: Api::OpenaiCompletions,
        env_keys: &["FIREWORKS_API_KEY"],
        oauth: OAuthKind::None,
    })
}
