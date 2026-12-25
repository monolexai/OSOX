use super::anthropic_env;
use crate::models::Provider;

pub fn vercel_ai_gateway_provider() -> Provider {
    anthropic_env(
        "vercel-ai-gateway",
        "Vercel AI Gateway",
        "https://ai-gateway.vercel.sh",
        &["AI_GATEWAY_API_KEY"],
    )
}
