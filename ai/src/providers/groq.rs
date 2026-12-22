use super::openai_env;
use crate::models::Provider;

pub fn groq_provider() -> Provider {
    openai_env(
        "groq",
        "Groq",
        "https://api.groq.com/openai/v1",
        &["GROQ_API_KEY"],
    )
}
