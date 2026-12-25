use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn azure_openai_responses_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "azure-openai-responses",
        name: "Azure OpenAI Responses",
        base_url: None,
        api: Api::AzureOpenaiResponses,
        env_keys: &["AZURE_OPENAI_API_KEY"],
        oauth: OAuthKind::None,
    })
}
