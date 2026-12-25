use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn opencode_go_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "opencode-go",
        name: "OpenCode Go",
        base_url: None,
        api: Api::OpenaiCompletions,
        env_keys: &["OPENCODE_API_KEY"],
        oauth: OAuthKind::None,
    })
}
