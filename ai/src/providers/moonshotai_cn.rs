use super::openai_env;
use crate::models::Provider;

pub fn moonshotai_cn_provider() -> Provider {
    openai_env(
        "moonshotai-cn",
        "Moonshot AI CN",
        "https://api.moonshot.cn/v1",
        &["MOONSHOT_API_KEY"],
    )
}
