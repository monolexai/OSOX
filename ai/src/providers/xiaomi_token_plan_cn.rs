use super::openai_env;
use crate::models::Provider;

pub fn xiaomi_token_plan_cn_provider() -> Provider {
    openai_env(
        "xiaomi-token-plan-cn",
        "Xiaomi Token Plan CN",
        "https://token-plan-cn.xiaomimimo.com/v1",
        &["XIAOMI_TOKEN_PLAN_CN_API_KEY"],
    )
}
