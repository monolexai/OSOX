use super::openai_env;
use crate::models::Provider;

pub fn ant_ling_provider() -> Provider {
    openai_env(
        "ant-ling",
        "Ant Ling",
        "https://api.ant-ling.com/v1",
        &["ANT_LING_API_KEY"],
    )
}
