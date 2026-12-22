use super::openai_env;
use crate::models::Provider;

pub fn huggingface_provider() -> Provider {
    openai_env(
        "huggingface",
        "Hugging Face",
        "https://router.huggingface.co/v1",
        &["HF_TOKEN"],
    )
}
