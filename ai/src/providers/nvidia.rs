use super::openai_env;
use crate::models::Provider;

pub fn nvidia_provider() -> Provider {
    openai_env(
        "nvidia",
        "NVIDIA NIM",
        "https://integrate.api.nvidia.com/v1",
        &["NVIDIA_API_KEY"],
    )
}
