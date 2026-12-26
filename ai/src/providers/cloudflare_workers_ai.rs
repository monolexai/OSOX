use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn cloudflare_workers_ai_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "cloudflare-workers-ai",
        name: "Cloudflare Workers AI",
        base_url: None,
        api: Api::OpenaiCompletions,
        env_keys: &["CLOUDFLARE_API_KEY"],
        oauth: OAuthKind::None,
    })
}
