use super::openai_env;
use crate::models::Provider;

pub fn baseten_provider() -> Provider {
    openai_env(
        "baseten",
        "Baseten",
        "https://inference.baseten.co/v1",
        &["BASETEN_API_KEY"],
    )
}
