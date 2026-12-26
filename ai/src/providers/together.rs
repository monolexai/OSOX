use super::openai_env;
use crate::models::Provider;

pub fn together_provider() -> Provider {
    openai_env(
        "together",
        "Together AI",
        "https://api.together.ai/v1",
        &["TOGETHER_API_KEY"],
    )
}
