use super::openai_env;
use crate::models::Provider;

pub fn deepseek_provider() -> Provider {
    openai_env(
        "deepseek",
        "DeepSeek",
        "https://api.deepseek.com",
        &["DEEPSEEK_API_KEY"],
    )
}
