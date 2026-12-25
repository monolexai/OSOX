pub const WORKERS_AI: &str =
    "https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/v1";
pub const GATEWAY_COMPAT: &str =
    "https://gateway.ai.cloudflare.com/v1/{CLOUDFLARE_ACCOUNT_ID}/{CLOUDFLARE_GATEWAY_ID}/compat";
pub const GATEWAY_OPENAI: &str =
    "https://gateway.ai.cloudflare.com/v1/{CLOUDFLARE_ACCOUNT_ID}/{CLOUDFLARE_GATEWAY_ID}/openai";
pub const GATEWAY_ANTHROPIC: &str =
    "https://gateway.ai.cloudflare.com/v1/{CLOUDFLARE_ACCOUNT_ID}/{CLOUDFLARE_GATEWAY_ID}/anthropic";

pub fn expand(template: &str, account: &str, gateway: &str) -> String {
    template
        .replace("{CLOUDFLARE_ACCOUNT_ID}", account)
        .replace("{CLOUDFLARE_GATEWAY_ID}", gateway)
}

pub fn from_env(template: &str) -> Option<String> {
    let account = std::env::var("CLOUDFLARE_ACCOUNT_ID").ok()?;
    let gateway = std::env::var("CLOUDFLARE_GATEWAY_ID").unwrap_or_default();
    Some(expand(template, &account, &gateway))
}

