use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn google_vertex_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "google-vertex",
        name: "Google Vertex",
        base_url: None,
        api: Api::GoogleVertex,
        env_keys: &["GOOGLE_CLOUD_API_KEY"],
        oauth: OAuthKind::None,
    })
}
