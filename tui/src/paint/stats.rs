use super::usage::{
    cache_miss_line, detect_miss, usage_from, CachePrev, ParsedUsage, UsageTotals,
    CACHE_NOTICE_COST, CACHE_NOTICE_TOKENS,
};
use super::{format_fixed2, format_fixed3, format_tokens, pad_footer, short_model, Transcript};
use ox_protocol::ui::{MessageEndPayload, SessionStatsData};
use serde_json::Value;

impl Transcript {
    pub(crate) fn observed_context_tokens(&self) -> Option<u64> { self.last_context_tokens }

    pub(crate) fn current_model(&self) -> String {
        if self.model_provider.is_empty() { self.model.clone() } else { format!("{}/{}", self.model_provider, self.model) }
    }

    pub(crate) fn context_measurement(&self) -> Option<(u64, u64, Option<u64>)> {
        let tokens = self.last_context_tokens?;
        (self.context_window > 0).then_some((
            tokens,
            self.context_window,
            self.auto_compaction_threshold_tokens,
        ))
    }

    pub fn stats_for(&self, width: usize) -> String {
        let mut parts = vec![self.footer_for(0)];
        parts.extend(self.context_parts(true));
        pad_footer("", &parts.join(" \u{b7} "), width)
    }

    pub(crate) fn context_parts(&self, include_usage: bool) -> Vec<String> {
        let mut parts = Vec::new();
        if self.model.is_empty() {
            if !self.host_label.is_empty() {
                let state = if self.streaming { "working" } else { "idle" };
                parts.push(format!("{} \u{b7} {state}", self.host_label));
            }
        } else {
            if self.host_label.starts_with("OXnet") {
                parts.push(self.host_label.clone());
            }
            let mut providers: Vec<&str> = Vec::new();
            for (provider, _) in &self.models {
                if !providers.contains(&provider.as_str()) {
                    providers.push(provider.as_str());
                }
            }
            let provider = if providers.len() > 1 && !self.model_provider.is_empty() {
                format!("({}) ",self.model_provider)
            } else {
                String::new()
            };
            let level = if self.thinking.is_empty() { String::new() }
                else if self.configured_thinking.as_deref()==Some("auto") {format!(" auto · {}",self.thinking)}
                else { format!(" {}", self.thinking) };
            parts.push(format!("{provider}{}{level}", short_model(&self.model)));
        }
        if let Some(kind)=&self.credential_kind {
            parts.push(match kind.as_str() {"api_key"=>"api key","environment"=>"environment",_=>kind}.into());
        }
        if self.usage.cost_observed&&!self.usage.cost_incomplete&&self.usage.cost>=0.0&&self.usage.cost.is_finite() {
            parts.push(format!("${:.3}", self.usage.cost));
        } else if self.credential_kind.as_deref()==Some("subscription") {
            parts.push("included".into());
        }
        if let Some((tokens, window, _)) = self.context_measurement().filter(|_| include_usage) {
            let used = tokens as f64 / window as f64 * 100.0;
            let left = (100.0 - used).clamp(0.0, 100.0).round();
            parts.push(format!("{left}% context left"));
        }
        parts
    }

    pub(super) fn add_usage(&mut self, usage: &ParsedUsage, assistant: bool) {
        self.usage.input += usage.input;
        self.usage.output += usage.output;
        self.usage.cache_read += usage.cache_read;
        self.usage.cache_write += usage.cache_write;
        self.usage.cost += usage.cost;
        self.usage.cost_observed |= usage.cost_available==Some(true)||usage.cost>0.0;
        self.usage.cost_incomplete|=usage.cost_available==Some(false)||usage.cost<0.0||!self.usage.cost.is_finite();
        if assistant {
            self.last_prompt_tokens = usage.input + usage.cache_read + usage.cache_write;
            self.last_cache_read = usage.cache_read;
        }
    }

    pub(super) fn observe_context_usage(&mut self, usage: &ParsedUsage) {
        let tokens = if usage.total_tokens > 0 {
            usage.total_tokens
        } else {
            usage.input + usage.output + usage.cache_read + usage.cache_write
        };
        if tokens > 0 {
            self.last_context_tokens = Some(tokens);
        }
    }

    pub(super) fn reset_usage(&mut self) {
        self.usage = UsageTotals::default();
        self.last_prompt_tokens = 0;
        self.last_cache_read = 0;
        self.last_context_tokens = None;
        self.set_live(None);
        self.cache_prev = None;
        self.compaction_queue.clear();
    }

    pub(super) fn maybe_cache_miss(&mut self, usage: &ParsedUsage, message: &MessageEndPayload) {
        let provider = message.provider.as_deref().filter(|provider| !provider.is_empty())
            .or_else(|| (!self.model_provider.is_empty()).then_some(self.model_provider.as_str()));
        let model = message.model.as_deref().filter(|model| !model.is_empty())
            .unwrap_or(self.model.as_str());
        let Some(provider) = provider.filter(|_| !model.is_empty()) else {
            self.cache_prev = None;
            return;
        };
        let model_key = format!("{provider}/{model}");
        let timestamp = message.timestamp.unwrap_or(0);
        if self.show_cache_miss {
            if let Some(miss) = detect_miss(self.cache_prev.as_ref(), usage, &model_key, timestamp)
            {
                if miss.missed_tokens >= CACHE_NOTICE_TOKENS
                    || miss.missed_cost >= CACHE_NOTICE_COST
                {
                    self.push_notice(&cache_miss_line(&miss));
                }
            }
        }
        self.remember_cache(usage, model_key, timestamp);
    }

    fn remember_cache(&mut self, usage: &ParsedUsage, model_key: String, timestamp: u64) {
        let prompt_tokens = usage.input + usage.cache_read + usage.cache_write;
        if prompt_tokens == 0 {
            return;
        }
        let reported = self
            .cache_prev
            .as_ref()
            .is_some_and(|prev| prev.reported_cache)
            || usage.cache_read + usage.cache_write > 0;
        self.cache_prev = Some(CachePrev {
            prompt_tokens,
            model_key,
            timestamp,
            reported_cache: reported,
        });
    }

    pub(super) fn maybe_compaction_cost(&mut self, event: &Value) {
        let Some(usage) = event.pointer("/result/usage") else {
            return;
        };
        let parsed = usage_from(usage);
        self.add_usage(&parsed,false);
        if !self.show_cache_miss {return;}
        let tokens = parsed.input + parsed.output + parsed.cache_read + parsed.cache_write;
        let cost = if parsed.cost >= 0.01 {
            format!(" (~${})", format_fixed2(parsed.cost))
        } else {
            String::new()
        };
        self.push_notice(&format!(
            "Compaction: {} tokens billed{cost}",
            format_tokens(tokens)
        ));
    }

    pub fn ingest_stats(&mut self, stats: &SessionStatsData) {
        if let Some(tokens) = stats.tokens {
            self.usage.input = tokens.input;
            self.usage.output = tokens.output;
            self.usage.cache_read = tokens.cache_read;
            self.usage.cache_write = tokens.cache_write;
        }
        if stats.cost_available==Some(false) {
            self.usage.cost=0.0;self.usage.cost_observed=false;self.usage.cost_incomplete=true;
        } else if let Some(cost) = stats.cost.filter(|cost|cost.is_finite()&&*cost>=0.0) {
            self.usage.cost = cost;
            self.usage.cost_observed=true;
            self.usage.cost_incomplete=false;
        } else if stats.cost.is_some()||stats.cost_available.is_some() {
            self.usage.cost=0.0;self.usage.cost_observed=false;self.usage.cost_incomplete=true;
        }
        if let Some(context) = stats.context_usage {
            if let Some(window) = context.context_window {
                self.context_window = window;
            }
            self.last_context_tokens = context.tokens;
        }
    }

    pub(super) fn dump_session_stats(&mut self, stats: &SessionStatsData) {
        self.blank_before();
        self.lines.push("Session Info".into());
        self.lines.push(String::new());
        let name = stats
            .session_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .or_else(|| {
                if self.session_name.is_empty() {
                    None
                } else {
                    Some(self.session_name.as_str())
                }
            });
        if let Some(name) = name {
            self.lines.push(format!("Name: {name}"));
        }
        let file = stats
            .session_file
            .as_deref()
            .filter(|path| !path.is_empty())
            .unwrap_or("In-memory");
        self.lines.push(format!("File: {file}"));
        let id = stats.session_id.as_deref().unwrap_or("-");
        self.lines.push(format!("ID: {id}"));
        self.lines.push(String::new());
        self.lines.push("Messages".into());
        self.lines
            .push(format!("Total: {}", stats.total_messages.unwrap_or(0)));
        self.lines
            .push(format!("User: {}", stats.user_messages.unwrap_or(0)));
        self.lines.push(format!(
            "Assistant: {}",
            stats.assistant_messages.unwrap_or(0)
        ));
        let calls = stats.tool_calls.unwrap_or(0);
        let results = stats.tool_results.unwrap_or(0);
        self.lines
            .push(format!("Tools: {calls} calls, {results} results"));
        self.lines.push(String::new());
        self.lines.push("Tokens".into());
        if stats.usage_available == Some(false) {
            self.lines.push("Usage not reported by provider".into());
            return;
        }
        if stats.usage_complete == Some(false) {
            self.lines
                .push("Partial totals: some replies have no reported usage".into());
        }
        let tokens = stats.tokens;
        let input = tokens.map_or(0, |tokens| tokens.input);
        let output = tokens.map_or(0, |tokens| tokens.output);
        let cache_read = tokens.map_or(0, |tokens| tokens.cache_read);
        let cache_write = tokens.map_or(0, |tokens| tokens.cache_write);
        let total = tokens.map_or(
            input + output + cache_read + cache_write,
            |tokens| tokens.total,
        );
        let prompt = input + cache_read + cache_write;
        self.lines.push(format!("Input: {prompt}"));
        if prompt > 0 && (cache_read > 0 || cache_write > 0) {
            let rate = (cache_read as f64 / prompt as f64) * 100.0;
            self.lines
                .push(format!("  Cached: {cache_read} ({:.1}%)", rate));
            let uncached = input + cache_write;
            let written = if cache_write > 0 {
                format!(" ({cache_write} written to cache)")
            } else {
                String::new()
            };
            self.lines.push(format!("  Uncached: {uncached}{written}"));
        }
        self.lines.push(format!("Output: {output}"));
        self.lines.push(format!("Total: {total}"));
        let cost = stats.cost.unwrap_or(0.0);
        if cost > 0.0 {
            self.lines.push(String::new());
            self.lines.push("Cost".into());
            self.lines.push(format!("Total: ${}", format_fixed3(cost)));
        }
    }
}
