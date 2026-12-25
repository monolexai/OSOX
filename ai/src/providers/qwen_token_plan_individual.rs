use super::openai_env;
use crate::models::Provider;

pub fn qwen_token_plan_individual_provider() -> Provider {
    openai_env(
        "qwen-token-plan-individual",
        "Qwen Token Plan Individual",
        "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1",
        &["QWEN_TOKEN_PLAN_API_KEY"],
    )
}
