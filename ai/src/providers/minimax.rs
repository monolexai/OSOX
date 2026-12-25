use super::anthropic_env;
use crate::models::Provider;

pub fn minimax_provider() -> Provider {
    anthropic_env(
        "minimax",
        "MiniMax",
        "https://api.minimax.io/anthropic",
        &["MINIMAX_API_KEY"],
    )
}
