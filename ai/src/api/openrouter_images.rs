use crate::error::Error;
use crate::budget::BudgetRequest;
use serde_json::{json, Value};

pub fn generate(base: &str, bearer: &str, model: &str, prompt: &str) -> Result<String, Error> {
    let url = format!("{}/images/generations", base.trim_end_matches('/'));
    let resp = ureq::post(&url)
        .set("Authorization", &format!("Bearer {bearer}"))
        .set("Content-Type", "application/json")
        .send_budgeted_json(json!({"model": model, "prompt": prompt, "n": 1}))?;
    image_from(&crate::budget::read_json(resp)?)
}

fn image_from(v: &Value) -> Result<String, Error> {
    if let Some(u) = v["data"][0]["url"].as_str().filter(|s| !s.is_empty()) {
        return Ok(u.to_string());
    }
    if let Some(b) = v["data"][0]["b64_json"].as_str().filter(|s| !s.is_empty()) {
        return Ok(b.to_string());
    }
    Err(Error::Model(crate::errors::from_value(
        v,
        "empty image generation",
    )))
}

pub fn complete(
    base: &str,
    bearer: &str,
    model: &str,
    messages: &[crate::types::ChatMsg],
) -> Result<String, Error> {
    let prompt = messages
        .last()
        .map(|m| m.text.as_str())
        .ok_or_else(|| Error::Usage("image complete needs a prompt".into()))?;
    generate(base, bearer, model, prompt)
}

