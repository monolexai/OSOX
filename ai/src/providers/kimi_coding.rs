use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn kimi_coding_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "kimi-coding",
        name: "Kimi Code",
        base_url: Some("https://api.kimi.com/coding"),
        api: Api::AnthropicMessages,
        env_keys: &["KIMI_API_KEY"],
        oauth: OAuthKind::None,
    })
}
