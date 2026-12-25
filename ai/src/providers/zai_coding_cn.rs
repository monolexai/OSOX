use super::openai_env;
use crate::models::Provider;

pub fn zai_coding_cn_provider() -> Provider {
    openai_env(
        "zai-coding-cn",
        "Z.AI Coding CN",
        "https://open.bigmodel.cn/api/coding/paas/v4",
        &["ZAI_CODING_CN_API_KEY"],
    )
}
