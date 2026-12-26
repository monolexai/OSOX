use crate::error::Error;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub reasoning: u64,
    pub total_tokens: u64,
    pub cache_write_1h: Option<u64>,
}

fn count(value: Option<&Value>, invalid: &'static str) -> Result<Option<u64>, Error> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| Error::Model(invalid.into())),
    }
}

const OPENAI_INVALID: &str = "invalid provider token count";
const OPENAI_OVERFLOW: &str = "provider token count overflow";
const ANTHROPIC_INVALID: &str = "invalid Anthropic usage count";
const ANTHROPIC_OVERFLOW: &str = "Anthropic token count overflow";
const GOOGLE_INVALID: &str = "invalid Google usage count";
const GOOGLE_OVERFLOW: &str = "Google token count overflow";
const BEDROCK_INVALID: &str = "invalid Bedrock usage count";
const BEDROCK_OVERFLOW: &str = "Bedrock token count overflow";

impl Usage {
    pub fn to_json(self) -> Value {
        let mut value = json!({
            "input":self.input,
            "output":self.output,
            "cacheRead":self.cache_read,
            "cacheWrite":self.cache_write,
            "reasoning":self.reasoning,
            "totalTokens":self.total_tokens,
            "cost":null,
            "costAvailable":false,
        });
        if let Some(hour) = self.cache_write_1h {
            value["cacheWrite1h"] = json!(hour);
        }
        value
    }

    pub fn openai(raw: &Value) -> Result<Option<Self>, Error> {
        let input = count(raw.get("prompt_tokens"), OPENAI_INVALID)?;
        let output = count(raw.get("completion_tokens"), OPENAI_INVALID)?;
        let read = match count(raw.pointer("/prompt_tokens_details/cached_tokens"), OPENAI_INVALID)? {
            Some(read) => Some(read),
            None => match count(raw.get("prompt_cache_hit_tokens"), OPENAI_INVALID)? {
                Some(read) => Some(read),
                None => count(raw.get("cached_tokens"), OPENAI_INVALID)?,
            },
        }
        .unwrap_or(0);
        let write = count(
            raw.pointer("/prompt_tokens_details/cache_write_tokens"),
            OPENAI_INVALID,
        )?
        .unwrap_or(0);
        let reasoning = count(
            raw.pointer("/completion_tokens_details/reasoning_tokens"),
            OPENAI_INVALID,
        )?
        .unwrap_or(0);
        let (Some(prompt), Some(output)) = (input, output) else {
            return Ok(None);
        };
        let cached = read
            .checked_add(write)
            .ok_or_else(|| Error::Model(OPENAI_OVERFLOW.into()))?;
        let input = prompt.saturating_sub(cached);
        let total = input
            .checked_add(cached)
            .and_then(|n| n.checked_add(output))
            .ok_or_else(|| Error::Model(OPENAI_OVERFLOW.into()))?;
        Ok(Some(Self {
            input,
            output,
            cache_read: read,
            cache_write: write,
            reasoning,
            total_tokens: total,
            cache_write_1h: None,
        }))
    }

    pub fn responses(raw: &Value) -> Result<Option<Self>, Error> {
        let mut normalized = Self::openai(&json!({
            "prompt_tokens": raw["input_tokens"],
            "completion_tokens": raw["output_tokens"],
            "prompt_tokens_details": raw["input_tokens_details"],
            "completion_tokens_details": raw["output_tokens_details"]
        }))?;
        if let Some(total) = raw.get("total_tokens") {
            let total = total
                .as_u64()
                .ok_or_else(|| Error::Model("invalid Responses total token count".into()))?;
            if let Some(usage) = normalized.as_mut() {
                usage.total_tokens = total;
            }
        }
        Ok(normalized)
    }

    pub fn anthropic(raw: &Value, delta: Option<&Value>) -> Result<Option<Self>, Error> {
        let merged = match delta {
            None => raw.clone(),
            Some(delta) => {
                let mut merged = raw.clone();
                merge(&mut merged, delta)?;
                merged
            }
        };
        let raw = &merged;
        let input = count(Some(&raw["input_tokens"]), ANTHROPIC_INVALID)?;
        let output = count(Some(&raw["output_tokens"]), ANTHROPIC_INVALID)?;
        let read = count(Some(&raw["cache_read_input_tokens"]), ANTHROPIC_INVALID)?.unwrap_or(0);
        let write =
            count(Some(&raw["cache_creation_input_tokens"]), ANTHROPIC_INVALID)?.unwrap_or(0);
        let hour = count(
            Some(&raw["cache_creation"]["ephemeral_1h_input_tokens"]),
            ANTHROPIC_INVALID,
        )?
        .unwrap_or(0);
        let reasoning = count(
            Some(&raw["output_tokens_details"]["thinking_tokens"]),
            ANTHROPIC_INVALID,
        )?
        .unwrap_or(0);
        let (Some(input), Some(output)) = (input, output) else {
            return Ok(None);
        };
        let total = input
            .checked_add(output)
            .and_then(|n| n.checked_add(read))
            .and_then(|n| n.checked_add(write))
            .ok_or_else(|| Error::Model(ANTHROPIC_OVERFLOW.into()))?;
        Ok(Some(Self {
            input,
            output,
            cache_read: read,
            cache_write: write,
            reasoning,
            total_tokens: total,
            cache_write_1h: Some(hour),
        }))
    }

    pub fn google(raw: &Value) -> Result<Option<Self>, Error> {
        let prompt = count(raw.get("promptTokenCount"), GOOGLE_INVALID)?;
        let candidates = count(raw.get("candidatesTokenCount"), GOOGLE_INVALID)?;
        let tool_input = count(raw.get("toolUsePromptTokenCount"), GOOGLE_INVALID)?.unwrap_or(0);
        let cache_read =
            count(raw.get("cachedContentTokenCount"), GOOGLE_INVALID)?.unwrap_or(0);
        let reasoning = count(raw.get("thoughtsTokenCount"), GOOGLE_INVALID)?.unwrap_or(0);
        let provider_total = count(raw.get("totalTokenCount"), GOOGLE_INVALID)?;
        let (Some(prompt), Some(candidates)) = (prompt, candidates) else {
            return Ok(None);
        };

        let prompt = prompt
            .checked_add(tool_input)
            .ok_or_else(|| Error::Model(GOOGLE_OVERFLOW.into()))?;
        let input = prompt.saturating_sub(cache_read);
        let output = candidates
            .checked_add(reasoning)
            .ok_or_else(|| Error::Model(GOOGLE_OVERFLOW.into()))?;
        let normalized_total = input
            .checked_add(cache_read)
            .and_then(|n| n.checked_add(output))
            .ok_or_else(|| Error::Model(GOOGLE_OVERFLOW.into()))?;
        let total_tokens = provider_total.unwrap_or(normalized_total);
        Ok(Some(Self {
            input,
            output,
            cache_read,
            cache_write: 0,
            reasoning,
            total_tokens,
            cache_write_1h: None,
        }))
    }

    pub fn bedrock(raw: &Value) -> Result<Option<Self>, Error> {
        let input = count(raw.get("inputTokens"), BEDROCK_INVALID)?;
        let output = count(raw.get("outputTokens"), BEDROCK_INVALID)?;
        let cache_read =
            count(raw.get("cacheReadInputTokens"), BEDROCK_INVALID)?.unwrap_or(0);
        let cache_write =
            count(raw.get("cacheWriteInputTokens"), BEDROCK_INVALID)?.unwrap_or(0);
        let total_tokens = count(raw.get("totalTokens"), BEDROCK_INVALID)?;
        let (Some(input), Some(output), Some(total_tokens)) = (input, output, total_tokens) else {
            return Ok(None);
        };
        input
            .checked_add(cache_read)
            .and_then(|n| n.checked_add(cache_write))
            .and_then(|n| n.checked_add(output))
            .ok_or_else(|| Error::Model(BEDROCK_OVERFLOW.into()))?;
        Ok(Some(Self {
            input,
            output,
            cache_read,
            cache_write,
            reasoning: 0,
            total_tokens,
            cache_write_1h: None,
        }))
    }

    pub fn to_wire(&self) -> Value {
        let mut wire = json!({"input":self.input,"output":self.output,"cacheRead":self.cache_read,
            "cacheWrite":self.cache_write,"reasoning":self.reasoning,"totalTokens":self.total_tokens,
            "cost":Value::Null,"costAvailable":false});
        if let Some(hour) = self.cache_write_1h {
            wire["cacheWrite1h"] = json!(hour);
        }
        wire
    }
}

pub fn merge(current: &mut Value, update: &Value) -> Result<(), Error> {
    if update.is_null() {
        return Ok(());
    }
    let update = update
        .as_object()
        .ok_or_else(|| Error::Model("invalid Anthropic usage".into()))?;
    if !current.is_object() {
        *current = json!({});
    }
    for (key, value) in update {
        if !value.is_null() {
            current[key] = value.clone();
        }
    }
    Usage::anthropic(current, None)?;
    Ok(())
}

pub fn cache_attribution(raw: &Value) -> Option<Value> {
    let attribution = raw.get("attribution")?;
    let mut counts = serde_json::Map::new();
    for field in ["tools", "instructions"] {
        if let Some(value) = attribution["request_fields"][field]["cached_tokens"].as_u64() {
            counts.insert(field.to_owned(), value.into());
        }
    }
    if let Some(items) = attribution["items"].as_object() {
        let mut messages = items.iter().filter(|(id, item)| id.starts_with("msg_") || item["type"] == "message").peekable();
        if messages.peek().is_some() {
            if let Some(total) = messages.try_fold(0_u64, |sum, (_, item)| sum.checked_add(item["cached_tokens"].as_u64()?)) {
                counts.insert("messages".into(), total.into());
            }
        }
    }
    (!counts.is_empty()).then_some(Value::Object(counts))
}

pub(crate) fn provider_usage(raw: &Value) -> Option<Value> {
    (!raw.is_null()).then(|| raw.clone())
}

