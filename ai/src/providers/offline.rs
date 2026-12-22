use crate::api::cloudflare;
use crate::models::{MaxTokensField, ModelCompat, ModelCost, ModelInfo, ModelInput, Provider, ThinkingFormat, ThinkingLevel};
use crate::Api;
use std::collections::BTreeMap;

fn route(p: Provider, id: &str) -> (Api, &'static str) {
    use Api::*;
    let base = p.base_url.unwrap_or_default();
    let claude = id.starts_with("claude-");
    match p.id {
        "amazon-bedrock" if id.starts_with("eu.") => (p.api, "https://bedrock-runtime.eu-central-1.amazonaws.com"),
        "amazon-bedrock" => (p.api, "https://bedrock-runtime.us-east-1.amazonaws.com"),
        "google-vertex" => (p.api, "https://{location}-aiplatform.googleapis.com"),
        "cloudflare-workers-ai" => (p.api, cloudflare::WORKERS_AI),
        "cloudflare-ai-gateway" if claude => (AnthropicMessages, cloudflare::GATEWAY_ANTHROPIC),
        "cloudflare-ai-gateway" if id.starts_with("workers-ai/") => (OpenaiCompletions, cloudflare::GATEWAY_COMPAT),
        "cloudflare-ai-gateway" => (OpenaiResponses, cloudflare::GATEWAY_OPENAI),
        "github-copilot" if claude && !id.starts_with("claude-fable") => (AnthropicMessages, base),
        "github-copilot" if id.starts_with("gpt-5") || id.starts_with("gpt-6") || id.starts_with("grok-") || id.starts_with("mai-code-") => (OpenaiResponses, base),
        "fireworks" if id.contains("/routers/") || id.ends_with("/glm-5p2") || id.ends_with("/kimi-k3") =>
            (OpenaiCompletions, "https://api.fireworks.ai/inference/v1"),
        "fireworks" => (AnthropicMessages, base),
        "opencode" | "opencode-go" => {
            let go = p.id == "opencode-go";
            if claude || (!go && matches!(id, "qwen3.5-plus" | "qwen3.6-plus")) || (go && matches!(id, "minimax-m3" | "qwen3.8-flash")) {
                return (AnthropicMessages, if go { "https://opencode.ai/zen/go" } else { "https://opencode.ai/zen" });
            }
            let api = if id.starts_with("gpt-") || id.starts_with("grok-") || id.starts_with("muse-") { OpenaiResponses }
                else if id.starts_with("gemini-") { GoogleGenerativeAi }
                else { OpenaiCompletions };
            (api, if go { "https://opencode.ai/zen/go/v1" } else { "https://opencode.ai/zen/v1" })
        }
        _ => (p.api, base),
    }
}

fn transport(provider: &str, id: &str, api: Api) -> ModelCompat {
    let mut settings = ModelCompat::default();
    match api {
        Api::OpenaiCompletions => {
            settings.supports_store = Some(false);
            settings.supports_developer_role = Some(false);
            settings.thinking_format = match provider {
                "openrouter" => Some(ThinkingFormat::Openrouter),
                "ant-ling" => Some(ThinkingFormat::AntLing),
                "baseten" => Some(ThinkingFormat::Baseten),
                "together" => Some(ThinkingFormat::Together),
                "zai" | "zai-coding-cn" => {
                    settings.zai_tool_stream = Some(true);
                    Some(ThinkingFormat::Zai)
                }
                "deepseek" | "xiaomi" | "xiaomi-token-plan-ams" | "xiaomi-token-plan-cn" | "xiaomi-token-plan-sgp" => {
                    settings.requires_reasoning_content_on_assistant_messages = Some(true);
                    Some(ThinkingFormat::Deepseek)
                }
                _ if provider.starts_with("qwen-token-plan") => Some(ThinkingFormat::Qwen),
                _ => None,
            };
            if !matches!(provider, "openrouter" | "github-copilot") {
                settings.max_tokens_field = Some(MaxTokensField::MaxTokens);
                settings.supports_reasoning_effort = Some(false);
            }
        }
        Api::OpenaiResponses | Api::OpenaiCodexResponses => {
            if matches!(provider, "openai" | "openai-codex") {
                settings.supports_strict_mode = Some(true);
                if id.starts_with("gpt-5.") || id.starts_with("gpt-6") {
                    settings.supports_openai_grammar_tools = Some(true);
                    settings.supports_additional_tools = Some(!id.ends_with("-spark"));
                }
            }
            if provider == "xai" { settings.supports_long_cache_retention = Some(false); }
        }
        Api::AnthropicMessages => {
            if provider == "github-copilot" { settings.supports_eager_tool_input_streaming = Some(false); }
            if provider == "anthropic" { settings.supports_strict_tools = Some(true); }
            if ["opus-4-6", "opus-4-7", "opus-4-8", "opus-5", "sonnet-4-6", "sonnet-5", "fable-5"]
                .iter().any(|family| id.replace('.', "-").contains(family)) {
                settings.force_adaptive_thinking = Some(true);
            }
        }
        _ => {}
    }
    settings
}

fn record(p: Provider, id: &str, name: &str, flags: &str, context_window: u64, max_tokens: u64) -> ModelInfo {
    let (api, base) = route(p, id);
    let mut input = vec![ModelInput::Text];
    if flags.contains('i') { input.push(ModelInput::Image); }
    let tools = if flags.contains('t') { Some(true) } else if flags.contains('n') { Some(false) } else { None };
    let reasoning = flags.contains('r');
    let thinking_level_map = match (p.id, reasoning) {
        ("openai-codex", true) => Some(BTreeMap::from([(ThinkingLevel::Xhigh, Some("xhigh".into())), (ThinkingLevel::Minimal, Some("low".into()))])),
        ("deepseek", true) => Some(BTreeMap::from([(ThinkingLevel::Minimal, None), (ThinkingLevel::Medium, None), (ThinkingLevel::Max, Some("max".into()))])),
        _ => None,
    };
    ModelInfo {
        id: id.into(), name: name.trim().into(), api, base_url: base.into(), provider: p.id.into(),
        reasoning, thinking_level_map, input, tools, input_limits: None, context_window, max_tokens,
        cost: ModelCost { input: 0.into(), output: 0.into(), cache_read: 0.into(), cache_write: 0.into(), tiers: None },
        free: false, prompt_cache: None, sampling_params: None, headers: None,
        compat: Some(transport(p.id, id, api)),
    }
}

pub(super) fn inventory() -> BTreeMap<&'static str, BTreeMap<String, ModelInfo>> {
    let providers: BTreeMap<_, _> = super::builtin_providers().into_iter().map(|p| (p.id, p)).collect();
    let mut rows: BTreeMap<_, BTreeMap<String, ModelInfo>> = BTreeMap::new();
    for line in include_str!("offers.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let &[provider, id, window, limit, flags, input, output, read, write, name] = fields.as_slice() else { continue };
        let Some(&p) = providers.get(provider) else { continue };
        let mut model = record(p, id, name, flags, window.parse().unwrap_or(0), limit.parse().unwrap_or(8192));
        model.cost.input = input.parse().unwrap_or_else(|_| 0.into());
        model.cost.output = output.parse().unwrap_or_else(|_| 0.into());
        model.cost.cache_read = read.parse().unwrap_or_else(|_| 0.into());
        model.cost.cache_write = write.parse().unwrap_or_else(|_| 0.into());
        model.free = id.ends_with(":free");
        rows.entry(p.id).or_default().insert(id.into(), model);
    }
    for item in serde_json::from_str::<Vec<crate::model_store::Model>>(crate::model_store::CURATED_JSON).unwrap_or_default() {
        let Some(&p) = providers.get(item.provider.as_str()) else { continue };
        let flags = if p.id == "openai-codex" && !item.id.ends_with("-spark") { "irt" } else { "rt" };
        rows.entry(p.id).or_default().entry(item.id.clone()).or_insert_with(||
            record(p, &item.id, &item.name, flags, item.context_window.unwrap_or_default().into(), 8192));
    }
    for id in ["Ling-2.6-1T", "Ling-2.6-flash", "Ring-2.6-1T"] {
        let p = providers["ant-ling"];
        rows.entry(p.id).or_default().insert(id.into(), record(p, id, id, "rt", 262144, 65536));
    }
    for (alias, source, prefix) in [
        ("qwen-token-plan-individual", "qwen-token-plan", ""),
        ("cloudflare-ai-gateway", "cloudflare-workers-ai", "workers-ai/"),
    ] {
        let p = providers[alias];
        for (_, mut model) in rows.get(source).cloned().unwrap_or_default() {
            model.id = format!("{prefix}{}", model.id);
            model.provider = alias.into();
            let (api, base) = route(p, &model.id);
            model.api = api;
            model.base_url = base.into();
            model.compat = Some(transport(alias, &model.id, api));
            rows.entry(alias).or_default().entry(model.id.clone()).or_insert(model);
        }
    }
    rows
}

pub(super) fn previous(provider: &str, id: &str) -> Option<ModelInfo> {
    let key = match provider {
        "qwen-token-plan-individual" => "qwen-token-plan",
        "cloudflare-ai-gateway" if id.starts_with("workers-ai/") => "cloudflare-workers-ai",
        _ => provider,
    };
    let wanted = id.strip_prefix("workers-ai/").unwrap_or(id);
    let known = include_str!("continuity.txt").lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.next() == Some(key) && fields.any(|item| item == wanted)
    });
    if !known { return None; }
    let p = crate::get(provider)?;
    let (flags, window) = if provider == "openai-codex" { ("irt", 272000) } else { ("", 0) };
    Some(record(p, id, id, flags, window, 8192))
}
