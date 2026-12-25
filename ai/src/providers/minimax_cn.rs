use super::anthropic_env;
use crate::models::Provider;

pub fn minimax_cn_provider() -> Provider {
    anthropic_env(
        "minimax-cn",
        "MiniMax CN",
        "https://api.minimaxi.com/anthropic",
        &["MINIMAX_CN_API_KEY"],
    )
}
