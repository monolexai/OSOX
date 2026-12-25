use super::openai_env;
use crate::models::Provider;

pub fn xiaomi_token_plan_sgp_provider() -> Provider {
    openai_env(
        "xiaomi-token-plan-sgp",
        "Xiaomi Token Plan SGP",
        "https://token-plan-sgp.xiaomimimo.com/v1",
        &["XIAOMI_TOKEN_PLAN_SGP_API_KEY"],
    )
}
