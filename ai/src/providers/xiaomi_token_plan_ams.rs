use super::openai_env;
use crate::models::Provider;

pub fn xiaomi_token_plan_ams_provider() -> Provider {
    openai_env(
        "xiaomi-token-plan-ams",
        "Xiaomi Token Plan AMS",
        "https://token-plan-ams.xiaomimimo.com/v1",
        &["XIAOMI_TOKEN_PLAN_AMS_API_KEY"],
    )
}
