pub fn env_keys(provider: &str) -> &'static [&'static str] {
    match provider {
        "typesafe" => &["TYPESAFE_API_KEY"],
        "anthropic" => &["ANTHROPIC_API_KEY"],
        "ant-ling" => &["ANT_LING_API_KEY"],
        "qwen-token-plan" | "qwen-token-plan-individual" => &["QWEN_TOKEN_PLAN_API_KEY"],
        "qwen-token-plan-cn" => &["QWEN_TOKEN_PLAN_CN_API_KEY"],
        "openai" => &["OPENAI_API_KEY"],
        "azure-openai-responses" => &["AZURE_OPENAI_API_KEY"],
        "nvidia" => &["NVIDIA_API_KEY"],
        "deepseek" => &["DEEPSEEK_API_KEY"],
        "google" => &["GEMINI_API_KEY"],
        "google-vertex" => &["GOOGLE_CLOUD_API_KEY"],
        "amazon-bedrock" => &["AWS_BEARER_TOKEN_BEDROCK"],
        "groq" => &["GROQ_API_KEY"],
        "cerebras" => &["CEREBRAS_API_KEY"],
        "xai" => &["XAI_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "vercel-ai-gateway" => &["AI_GATEWAY_API_KEY"],
        "zai" => &["ZAI_API_KEY"],
        "zai-coding-cn" => &["ZAI_CODING_CN_API_KEY"],
        "mistral" => &["MISTRAL_API_KEY"],
        "minimax" => &["MINIMAX_API_KEY"],
        "minimax-cn" => &["MINIMAX_CN_API_KEY"],
        "moonshotai" | "moonshotai-cn" => &["MOONSHOT_API_KEY"],
        "huggingface" => &["HF_TOKEN"],
        "fireworks" => &["FIREWORKS_API_KEY"],
        "together" => &["TOGETHER_API_KEY"],
        "baseten" => &["BASETEN_API_KEY"],
        "opencode" | "opencode-go" => &["OPENCODE_API_KEY"],
        "kimi-coding" => &["KIMI_API_KEY"],
        "cloudflare-workers-ai" | "cloudflare-ai-gateway" => &["CLOUDFLARE_API_KEY"],
        "xiaomi" => &["XIAOMI_API_KEY"],
        "xiaomi-token-plan-cn" => &["XIAOMI_TOKEN_PLAN_CN_API_KEY"],
        "xiaomi-token-plan-ams" => &["XIAOMI_TOKEN_PLAN_AMS_API_KEY"],
        "xiaomi-token-plan-sgp" => &["XIAOMI_TOKEN_PLAN_SGP_API_KEY"],
        _ => &[],
    }
}

pub fn company(provider: &str) -> Option<(&'static str, &'static str)> {
    Some(match provider {
        "typesafe" => ("TypeSafe (Jev)", "https://console.typesafe.ai"),
        "anthropic" => ("Anthropic (Claude)", "https://platform.claude.com/settings/keys"),
        "ant-ling" => ("Ant Ling", "https://developer.ant-ling.com"),
        "qwen-token-plan" => ("Qwen Token Plan", "https://modelstudio.console.alibabacloud.com"),
        "qwen-token-plan-individual" => ("Qwen Token Plan (individual)", "https://modelstudio.console.alibabacloud.com"),
        "qwen-token-plan-cn" => ("Qwen Token Plan (China)", "https://bailian.console.aliyun.com"),
        "openai" => ("OpenAI", "https://platform.openai.com/api-keys"),
        "azure-openai-responses" => ("Azure OpenAI", "https://ai.azure.com"),
        "nvidia" => ("NVIDIA", "https://build.nvidia.com/settings/api-keys"),
        "deepseek" => ("DeepSeek", "https://platform.deepseek.com/api_keys"),
        "google" => ("Google Gemini", "https://aistudio.google.com/apikey"),
        "google-vertex" => ("Google Vertex AI", "https://console.cloud.google.com/vertex-ai"),
        "amazon-bedrock" => ("Amazon Bedrock", "https://console.aws.amazon.com/bedrock/home#/api-keys"),
        "groq" => ("Groq", "https://console.groq.com/keys"),
        "cerebras" => ("Cerebras", "https://cloud.cerebras.ai"),
        "xai" => ("xAI (Grok)", "https://console.x.ai"),
        "openrouter" => ("OpenRouter", "https://openrouter.ai/settings/keys"),
        "vercel-ai-gateway" => ("Vercel AI Gateway", "https://vercel.com/ai-gateway"),
        "zai" => ("Z.AI (GLM)", "https://z.ai/manage-apikey/apikey-list"),
        "zai-coding-cn" => ("Z.AI Coding (China)", "https://bigmodel.cn/usercenter/proj-mgmt/apikeys"),
        "mistral" => ("Mistral", "https://console.mistral.ai/api-keys"),
        "minimax" => ("MiniMax", "https://platform.minimax.io/console/keys"),
        "minimax-cn" => ("MiniMax (China)", "https://platform.minimax.cn/console/keys"),
        "moonshotai" => ("Moonshot AI (Kimi)", "https://platform.kimi.ai/console/api-keys"),
        "moonshotai-cn" => ("Moonshot AI (Kimi, China)", "https://platform.kimi.com/console/api-keys"),
        "huggingface" => ("Hugging Face", "https://huggingface.co/settings/tokens"),
        "fireworks" => ("Fireworks", "https://app.fireworks.ai/settings/users/api-keys"),
        "together" => ("Together AI", "https://api.together.ai/settings/api-keys"),
        "baseten" => ("Baseten", "https://app.baseten.co/settings/api_keys"),
        "opencode" => ("OpenCode Zen", "https://opencode.ai/auth"),
        "opencode-go" => ("OpenCode Go", "https://opencode.ai/auth"),
        "kimi-coding" => ("Kimi Code", "https://www.kimi.com/code/console"),
        "cloudflare-workers-ai" => ("Cloudflare Workers AI", "https://dash.cloudflare.com/profile/api-tokens"),
        "cloudflare-ai-gateway" => ("Cloudflare AI Gateway", "https://dash.cloudflare.com/profile/api-tokens"),
        "xiaomi" => ("Xiaomi MiMo", "https://platform.xiaomimimo.com"),
        "xiaomi-token-plan-cn" => ("Xiaomi MiMo Token Plan (China)", "https://platform.xiaomimimo.com"),
        "xiaomi-token-plan-ams" => ("Xiaomi MiMo Token Plan (Amsterdam)", "https://platform.xiaomimimo.com"),
        "xiaomi-token-plan-sgp" => ("Xiaomi MiMo Token Plan (Singapore)", "https://platform.xiaomimimo.com"),
        _ => return None,
    })
}

pub fn env_provider_ids() -> &'static [&'static str] {
    &[
        "typesafe",
        "anthropic",
        "ant-ling",
        "qwen-token-plan",
        "qwen-token-plan-individual",
        "qwen-token-plan-cn",
        "openai",
        "azure-openai-responses",
        "nvidia",
        "deepseek",
        "google",
        "google-vertex",
        "amazon-bedrock",
        "groq",
        "cerebras",
        "xai",
        "openrouter",
        "vercel-ai-gateway",
        "zai",
        "zai-coding-cn",
        "mistral",
        "minimax",
        "minimax-cn",
        "moonshotai",
        "moonshotai-cn",
        "huggingface",
        "fireworks",
        "together",
        "baseten",
        "opencode",
        "opencode-go",
        "kimi-coding",
        "cloudflare-workers-ai",
        "cloudflare-ai-gateway",
        "xiaomi",
        "xiaomi-token-plan-cn",
        "xiaomi-token-plan-ams",
        "xiaomi-token-plan-sgp",
    ]
}

pub fn env_api_key(provider: &str) -> Option<String> {
    env_api_key_with_source(provider).map(|(_, value)| value)
}

pub fn env_api_key_with_source(provider: &str) -> Option<(&'static str, String)> {
    env_api_key_with(provider, |name| std::env::var(name).ok())
}

fn env_api_key_with(
    provider: &str,
    lookup: impl Fn(&str) -> Option<String>,
) -> Option<(&'static str, String)> {
    env_keys(provider).iter().find_map(|name| {
        lookup(name)
            .filter(|value| !value.trim().is_empty())
            .map(|value| (*name, value))
    })
}

