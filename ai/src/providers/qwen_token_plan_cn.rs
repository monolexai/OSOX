use super::openai_env;
use crate::models::Provider;

pub fn qwen_token_plan_cn_provider() -> Provider {
    openai_env(
        "qwen-token-plan-cn",
        "Qwen Token Plan CN",
        "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1",
        &["QWEN_TOKEN_PLAN_CN_API_KEY"],
    )
}
