use super::openai_env;
use crate::models::Provider;

pub fn moonshotai_provider() -> Provider {
    openai_env(
        "moonshotai",
        "Moonshot AI",
        "https://api.moonshot.ai/v1",
        &["MOONSHOT_API_KEY"],
    )
}
