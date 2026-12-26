use super::openai_responses::{self, extract_output_text, responses_url};
use crate::error::Error;
use crate::budget::BudgetRequest;
use crate::types::{Api,ChatMsg,LlmMsg,ToolSpec,AssistantTurn,ProviderOrigin,StreamEvent};
use serde_json::{json, Value};

fn request(key:&str)->Result<ureq::Request,Error> {
    let endpoint = std::env::var("AZURE_OPENAI_ENDPOINT")
        .map_err(|_| Error::Custody("AZURE_OPENAI_ENDPOINT unset".into()))?;
    let version = std::env::var("AZURE_OPENAI_API_VERSION").unwrap_or_else(|_| "2025-04-01-preview".into());
    request_at(&endpoint,&version,key)
}
fn request_at(endpoint:&str,version:&str,key:&str)->Result<ureq::Request,Error> {
    let endpoint = endpoint.trim_end_matches('/');
    if endpoint.is_empty() {
        return Err(Error::Custody("AZURE_OPENAI_ENDPOINT empty".into()));
    }
    Ok(openai_responses::agent()?.post(&responses_url(&format!("{endpoint}/openai/v1"))).query("api-version",version).set("api-key",key))
}
pub fn complete(_base:&str,key:&str,model:&str,messages:&[ChatMsg])->Result<String,Error> {
    let input: Vec<Value> = messages
        .iter()
        .map(|m| json!({"role": m.role, "content": m.text}))
        .collect();
    let resp = request(key)?
        .set("Content-Type", "application/json")
        .send_budgeted_json(json!({"model": model, "input": input, "stream": false}))?;
    let v: Value = crate::budget::read_json(openai_responses::require_json_response(resp)?)?;
    complete_text(&v)
}
fn complete_text(v:&Value)->Result<String,Error> {
    if openai_responses::response_status(v)?=="length" {return Err(Error::Limited("Azure Responses output token limit reached".into()));}
    extract_output_text(&v)
}
pub fn complete_turn(_base:&str,key:&str,model:&str,messages:&[LlmMsg],tools:&[ToolSpec],thinking:Option<&str>)->Result<AssistantTurn,Error> {
    let origin=ProviderOrigin::new("azure-openai-responses",model,Api::AzureOpenaiResponses);
    openai_responses::complete_turn_request_for(request(key)?,origin,messages,tools,thinking)
}
pub fn stream(_base:&str,key:&str,model:&str,messages:&[ChatMsg],on:impl FnMut(&StreamEvent))->Result<(),Error> {
    openai_responses::stream_request(request(key)?,model,messages,on)
}
pub fn stream_turn(_base:&str,key:&str,model:&str,messages:&[LlmMsg],tools:&[ToolSpec],thinking:Option<&str>,abort:Option<&std::sync::atomic::AtomicBool>,on:impl FnMut(&StreamEvent))->Result<AssistantTurn,Error> {
    crate::check_abort(abort)?;
    let origin=ProviderOrigin::new("azure-openai-responses",model,Api::AzureOpenaiResponses);
    openai_responses::stream_turn_request_for(request(key)?,origin,messages,tools,thinking,abort,on)
}

