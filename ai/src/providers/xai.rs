use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn xai_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "xai",
        name: "xAI",
        base_url: Some("https://api.x.ai/v1"),
        api: Api::OpenaiResponses,
        env_keys: &["XAI_API_KEY"],
        oauth: OAuthKind::XaiDevice,
    })
}
