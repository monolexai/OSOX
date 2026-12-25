use super::{
    amazon_bedrock::amazon_bedrock_provider, ant_ling::ant_ling_provider,
    anthropic::anthropic_provider, azure_openai_responses::azure_openai_responses_provider,
    baseten::baseten_provider, cerebras::cerebras_provider,
    cloudflare_ai_gateway::cloudflare_ai_gateway_provider,
    cloudflare_workers_ai::cloudflare_workers_ai_provider, deepseek::deepseek_provider,
    fireworks::fireworks_provider, github_copilot::github_copilot_provider,
    google::google_provider, google_vertex::google_vertex_provider, groq::groq_provider,
    huggingface::huggingface_provider, kimi_coding::kimi_coding_provider,
    minimax::minimax_provider, minimax_cn::minimax_cn_provider, mistral::mistral_provider,
    moonshotai::moonshotai_provider, moonshotai_cn::moonshotai_cn_provider,
    nvidia::nvidia_provider, openai::openai_provider, openai_codex::openai_codex_provider,
    opencode::opencode_provider, opencode_go::opencode_go_provider,
    openrouter::openrouter_provider, qwen_token_plan::qwen_token_plan_provider,
    qwen_token_plan_cn::qwen_token_plan_cn_provider,
    qwen_token_plan_individual::qwen_token_plan_individual_provider,
    together::together_provider, vercel_ai_gateway::vercel_ai_gateway_provider, xai::xai_provider,
    xiaomi::xiaomi_provider, xiaomi_token_plan_ams::xiaomi_token_plan_ams_provider,
    xiaomi_token_plan_cn::xiaomi_token_plan_cn_provider,
    xiaomi_token_plan_sgp::xiaomi_token_plan_sgp_provider, zai::zai_provider,
    zai_coding_cn::zai_coding_cn_provider,
};
use crate::models::{create_models, Models, Provider};

pub fn builtin_providers() -> Vec<Provider> {
    vec![
        amazon_bedrock_provider(),
        ant_ling_provider(),
        anthropic_provider(),
        azure_openai_responses_provider(),
        baseten_provider(),
        cerebras_provider(),
        cloudflare_ai_gateway_provider(),
        cloudflare_workers_ai_provider(),
        deepseek_provider(),
        fireworks_provider(),
        github_copilot_provider(),
        google_provider(),
        google_vertex_provider(),
        groq_provider(),
        huggingface_provider(),
        kimi_coding_provider(),
        minimax_provider(),
        minimax_cn_provider(),
        mistral_provider(),
        moonshotai_provider(),
        moonshotai_cn_provider(),
        nvidia_provider(),
        openai_provider(),
        openai_codex_provider(),
        opencode_provider(),
        opencode_go_provider(),
        openrouter_provider(),
        qwen_token_plan_provider(),
        qwen_token_plan_cn_provider(),
        qwen_token_plan_individual_provider(),
        together_provider(),
        vercel_ai_gateway_provider(),
        xai_provider(),
        xiaomi_provider(),
        xiaomi_token_plan_ams_provider(),
        xiaomi_token_plan_cn_provider(),
        xiaomi_token_plan_sgp_provider(),
        zai_provider(),
        zai_coding_cn_provider(),
    ]
}

pub fn builtin_models() -> Models {
    let mut models = create_models();
    for provider in builtin_providers() {
        models.set_provider(provider);
    }
    models
}

pub fn get_builtin_providers() -> Vec<&'static str> {
    builtin_providers().into_iter().map(|p| p.id).collect()
}

