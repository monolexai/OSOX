use super::{field_u64, format_fixed2, format_tokens, json_f64};
use ox_protocol::ui::MessageUsage;
use serde_json::Value;

const CACHE_TTL_MS: u64 = 5 * 60 * 1000;
const CACHE_NOISE_FLOOR: i64 = 1024;
pub(super) const CACHE_NOTICE_TOKENS: u64 = 20_000;
pub(super) const CACHE_NOTICE_COST: f64 = 0.1;

#[derive(Debug, Clone)]
pub(super) struct CachePrev {
    pub(super) prompt_tokens: u64,
    pub(super) model_key: String,
    pub(super) timestamp: u64,
    pub(super) reported_cache: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct CacheMiss {
    pub(super) missed_tokens: u64,
    pub(super) missed_cost: f64,
    pub(super) idle_ms: u64,
    pub(super) model_changed: bool,
}

#[derive(Debug, Default)]
pub(super) struct UsageTotals {
    pub(super) input: u64,
    pub(super) output: u64,
    pub(super) cache_read: u64,
    pub(super) cache_write: u64,
    pub(super) cost: f64,
    pub(super) cost_observed: bool,
    pub(super) cost_incomplete: bool,
}

pub(super) struct ParsedUsage {
    pub(super) input: u64,
    pub(super) output: u64,
    pub(super) cache_read: u64,
    pub(super) cache_write: u64,
    pub(super) total_tokens: u64,
    pub(super) cost: f64,
    pub(super) cost_available: Option<bool>,
    pub(super) cost_input: f64,
    pub(super) cost_cache_read: f64,
    pub(super) cost_cache_write: f64,
}

pub(super) fn usage_from(usage: &Value) -> ParsedUsage {
    let cost = usage.get("cost");
    ParsedUsage {
        input: field_u64(usage, "input"),
        output: field_u64(usage, "output"),
        cache_read: field_u64(usage, "cacheRead"),
        cache_write: field_u64(usage, "cacheWrite"),
        total_tokens: field_u64(usage, "totalTokens"),
        cost: cost
            .and_then(|value| value.get("total"))
            .and_then(json_f64)
            .unwrap_or(0.0),
        cost_available: usage["costAvailable"].as_bool(),
        cost_input: cost
            .and_then(|value| value.get("input"))
            .and_then(json_f64)
            .unwrap_or(0.0),
        cost_cache_read: cost
            .and_then(|value| value.get("cacheRead"))
            .and_then(json_f64)
            .unwrap_or(0.0),
        cost_cache_write: cost
            .and_then(|value| value.get("cacheWrite"))
            .and_then(json_f64)
            .unwrap_or(0.0),
    }
}

impl From<&MessageUsage> for ParsedUsage {
    fn from(usage: &MessageUsage) -> Self {
        Self {
            input: usage.input,
            output: usage.output,
            cache_read: usage.cache_read,
            cache_write: usage.cache_write,
            total_tokens: usage.total_tokens,
            cost: usage.cost,
            cost_available: usage.cost_available,
            cost_input: usage.cost_input,
            cost_cache_read: usage.cost_cache_read,
            cost_cache_write: usage.cost_cache_write,
        }
    }
}

pub(super) fn detect_miss(
    prev: Option<&CachePrev>,
    usage: &ParsedUsage,
    model_key: &str,
    timestamp: u64,
) -> Option<CacheMiss> {
    let prev = prev?;
    let prompt_tokens = usage.input + usage.cache_read + usage.cache_write;
    if prompt_tokens == 0 || (usage.cache_read + usage.cache_write == 0 && !prev.reported_cache) {
        return None;
    }
    let missed = i64::try_from(prev.prompt_tokens.min(prompt_tokens)).unwrap_or(i64::MAX)
        - i64::try_from(usage.cache_read).unwrap_or(0);
    if missed <= CACHE_NOISE_FLOOR {
        return None;
    }
    let missed_tokens = u64::try_from(missed).unwrap_or(0);
    let paid_tokens = usage.input + usage.cache_write;
    let paid_per = if paid_tokens > 0 {
        (usage.cost_input + usage.cost_cache_write) / paid_tokens as f64
    } else {
        0.0
    };
    let read_per = if usage.cache_read > 0 {
        usage.cost_cache_read / usage.cache_read as f64
    } else {
        0.0
    };
    Some(CacheMiss {
        missed_tokens,
        missed_cost: missed_tokens as f64 * (paid_per - read_per).max(0.0),
        idle_ms: timestamp.saturating_sub(prev.timestamp),
        model_changed: model_key != prev.model_key,
    })
}

pub(super) fn cache_miss_line(miss: &CacheMiss) -> String {
    let cost = if miss.missed_cost >= 0.01 {
        format!(" (~${})", format_fixed2(miss.missed_cost))
    } else {
        String::new()
    };
    let re_billed = format!(
        "{} tokens re-billed{cost}",
        format_tokens(miss.missed_tokens)
    );
    let label = if miss.model_changed {
        "Cache miss after model switch".to_string()
    } else if miss.idle_ms >= CACHE_TTL_MS {
        format!(
            "Cache miss after {}m idle",
            (miss.idle_ms as f64 / 60_000.0).round() as u64
        )
    } else {
        "Cache miss".into()
    };
    format!("{label}: {re_billed}")
}
