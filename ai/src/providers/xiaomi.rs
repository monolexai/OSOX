use super::openai_env;
use crate::models::Provider;

pub fn xiaomi_provider() -> Provider {
    openai_env(
        "xiaomi",
        "Xiaomi",
        "https://api.xiaomimimo.com/v1",
        &["XIAOMI_API_KEY"],
    )
}
