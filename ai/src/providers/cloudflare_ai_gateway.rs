use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn cloudflare_ai_gateway_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "cloudflare-ai-gateway",
        name: "Cloudflare AI Gateway",
        base_url: None,
        api: Api::OpenaiCompletions,
        env_keys: &["CLOUDFLARE_API_KEY"],
        oauth: OAuthKind::None,
    })
}
