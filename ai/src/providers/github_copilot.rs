use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn github_copilot_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "github-copilot",
        name: "GitHub Copilot",
        base_url: Some("https://api.individual.githubcopilot.com"),
        api: Api::OpenaiCompletions,
        env_keys: &[],
        oauth: OAuthKind::None,
    })
}
