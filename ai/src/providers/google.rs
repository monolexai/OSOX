use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn google_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "google",
        name: "Google",
        base_url: Some("https://generativelanguage.googleapis.com/v1beta"),
        api: Api::GoogleGenerativeAi,
        env_keys: &["GEMINI_API_KEY"],
        oauth: OAuthKind::None,
    })
}
