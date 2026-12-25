use super::openai_env;
use crate::models::Provider;

pub fn cerebras_provider() -> Provider {
    openai_env(
        "cerebras",
        "Cerebras",
        "https://api.cerebras.ai/v1",
        &["CEREBRAS_API_KEY"],
    )
}
