use super::openai_env;
use crate::models::Provider;

pub fn zai_provider() -> Provider {
    openai_env(
        "zai",
        "Z.AI",
        "https://api.z.ai/api/coding/paas/v4",
        &["ZAI_API_KEY"],
    )
}
