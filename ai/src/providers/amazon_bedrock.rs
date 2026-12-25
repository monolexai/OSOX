use crate::models::{create_provider, OAuthKind, Provider, ProviderSpec};
use crate::types::Api;

pub fn amazon_bedrock_provider() -> Provider {
    create_provider(ProviderSpec {
        id: "amazon-bedrock",
        name: "Amazon Bedrock",
        base_url: None,
        api: Api::BedrockConverseStream,
        env_keys: &["AWS_BEARER_TOKEN_BEDROCK"],
        oauth: OAuthKind::None,
    })
}
