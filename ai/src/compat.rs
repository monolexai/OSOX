use crate::provider_content::{CompletionsReasoningField, ProviderContent};
use crate::{Api, Error, ImageBlock, InputContentBlock, InputToolCall, LlmMsg, ProviderOrigin, ToolSpec};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn messages(values: &[Value]) -> Result<Vec<LlmMsg>, Error> {
    values.iter().filter_map(|value| message(value).transpose()).collect()
}

pub fn tools(values: &[Value]) -> Vec<ToolSpec> {
    values.iter().filter_map(|value| {
        let function = value.get("function").and_then(Value::as_object)?;
        let name = function.get("name").and_then(Value::as_str).unwrap_or("");
        let description = function.get("description").and_then(Value::as_str).unwrap_or("");
        let parameters = function.get("parameters").cloned().unwrap_or_else(|| json!({"type":"object"}));
        Some(ToolSpec { name:name.into(), description:description.into(), parameters })
    }).collect()
}

fn message(value: &Value) -> Result<Option<LlmMsg>, Error> {
    let Some(source_role) = value.get("role").and_then(Value::as_str) else {
        return Ok(None);
    };
    let role = match source_role {
        "toolResult" => "tool",
        "system" if value["developerPrefix"].as_bool() == Some(true) => "developer",
        _ => source_role,
    };
    if !matches!(role, "system" | "developer" | "user" | "assistant" | "tool") {
        return Ok(None);
    }
    let mut text = String::new();
    let mut thinking = String::new();
    let mut images = Vec::new();
    let mut ordered = Vec::new();
    let mut calls = Vec::new();
    let mut blocks = Vec::new();
    match value.get("content") {
        Some(Value::String(value)) => text.push_str(value),
        Some(Value::Array(content)) => for block in content {
            let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "text" => {
                    let value = block.get("text").and_then(Value::as_str).unwrap_or("");
                    text.push_str(value);
                    ordered.push(InputContentBlock::Text(value.into()));
                    blocks.push(block.clone());
                }
                "image" if matches!(role, "user" | "tool") => {
                    let image = ImageBlock {
                        data: block.get("data").and_then(Value::as_str).unwrap_or("").into(),
                        mime_type: block.get("mimeType").and_then(Value::as_str).unwrap_or("").into(),
                    };
                    images.push(image.clone());
                    ordered.push(InputContentBlock::Image(image));
                }
                "thinking" if role == "assistant" => {
                    let value = block.get("thinking").and_then(Value::as_str).unwrap_or("");
                    thinking.push_str(value);
                    blocks.push(block.clone());
                }
                "toolCall" if role == "assistant" => {
                    let id = block.get("id").and_then(Value::as_str).unwrap_or("");
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                    let arguments = block.get("arguments").unwrap_or(&Value::Null);
                    calls.push(InputToolCall { id:id.into(), name:name.into(), arguments:arguments.to_string().into() });
                    blocks.push(block.clone());
                }
                _ => {}
            }
        },
        _ => {}
    }
    let provider_content = if role == "assistant" {
        retained(value, &blocks)?.map(Arc::new)
    } else { None };
    let ordered_content = if matches!(role, "user" | "tool") && !ordered.is_empty() {
        Some(ordered)
    } else { None };
    if ordered_content.is_some() { text.clear(); images.clear(); }
    let result = LlmMsg {
        provider_content,
        role: role.into(),
        text: text.into(),
        thinking: thinking.into(),
        tool_call_id: if role == "tool" {
            Some(value.get("toolCallId").and_then(Value::as_str).unwrap_or("").into())
        } else { None },
        tool_calls: calls,
        images,
        ordered_content,
        tool_result_is_error: value.get("isError").and_then(Value::as_bool).unwrap_or(false),
    };
    Ok(Some(result))
}

fn retained(message: &Value, blocks: &[Value]) -> Result<Option<ProviderContent>, Error> {
    if let Some(value) = message.get("providerContent").filter(|value| !value.is_null()) {
        return Ok(serde_json::from_value(value.clone()).ok());
    }
    let Some(provider) = message.get("provider").and_then(Value::as_str) else { return Ok(None) };
    let Some(model) = message.get("model").and_then(Value::as_str) else { return Ok(None) };
    let Some(api) = message.get("api").and_then(Value::as_str).and_then(parse_api) else { return Ok(None) };
    let origin = ProviderOrigin::new(provider, model, api);
    let content = match api {
        Api::AnthropicMessages => {
            let mut retained = Vec::new();
            for block in blocks {
                match block["type"].as_str() {
                    Some("text") => retained.push(json!({"type":"text","text":block["text"]})),
                    Some("thinking") if block["redacted"] == true => retained.push(json!({
                        "type":"redacted_thinking",
                        "data":block["thinkingSignature"],
                    })),
                    Some("thinking") => {
                        let mut value = json!({"type":"thinking","thinking":block["thinking"]});
                        if block.get("thinkingSignature").is_some_and(Value::is_string) {
                            value["signature"] = block["thinkingSignature"].clone();
                        }
                        retained.push(value);
                    }
                    Some("toolCall") => retained.push(json!({
                        "type":"tool_use","id":block["id"],"name":block["name"],"input":block["arguments"],
                    })),
                    _ => {}
                }
            }
            ProviderContent::anthropic(origin, retained)
        }
        Api::OpenaiResponses | Api::OpenaiCodexResponses | Api::AzureOpenaiResponses => {
            let mut items = Vec::new();
            for block in blocks {
                match block["type"].as_str() {
                    Some("thinking") if block["thinkingSignature"].is_string() => {
                        let Ok(item) = serde_json::from_str(block["thinkingSignature"].as_str().unwrap()) else { continue };
                        items.push(item);
                    }
                    Some("text") => {
                        let Some(signature) = block.get("textSignature").and_then(Value::as_str) else { continue };
                        let Ok(signature) = serde_json::from_str::<Value>(signature) else { continue };
                        let mut item = json!({"type":"message","id":signature["id"],"role":"assistant","content":[{
                            "type":"output_text","text":block["text"],"annotations":[]
                        }],"status":"completed"});
                        if signature.get("phase").is_some() { item["phase"] = signature["phase"].clone(); }
                        items.push(item);
                    }
                    Some("toolCall") => {
                        let id = block["id"].as_str().unwrap_or("");
                        let (call_id,item_id)=id.split_once('|').map_or((id,None),|(a,b)|(a,Some(b)));
                        let Some(item_id)=item_id else { continue };
                        let item=json!({"type":"function_call","id":item_id,"call_id":call_id,"name":block["name"],"arguments":block["arguments"].to_string()});
                        items.push(item);
                    }
                    _ => {}
                }
            }
            ProviderContent::responses(origin, items)
        }
        Api::OpenaiCompletions | Api::MistralConversations | Api::OllamaChat => {
            let Some(block)=blocks.iter().find(|block|block["type"]=="thinking" && block["thinkingSignature"].is_string()) else { return Ok(None) };
            let field=match block["thinkingSignature"].as_str().unwrap() {
                "reasoning_content"=>CompletionsReasoningField::ReasoningContent,
                "reasoning"=>CompletionsReasoningField::Reasoning,
                "reasoning_text"=>CompletionsReasoningField::ReasoningText,
                _=>return Ok(None),
            };
            ProviderContent::completions(origin,field,block["thinking"].as_str().unwrap_or(""))
        }
        _ => return Ok(None),
    }.map_err(|error| usage(&error.to_string()))?;
    Ok(Some(content))
}

fn parse_api(value:&str)->Option<Api> {
    Some(match value {
        "openai-completions"=>Api::OpenaiCompletions,
        "openai-responses"=>Api::OpenaiResponses,
        "openai-codex-responses"=>Api::OpenaiCodexResponses,
        "azure-openai-responses"=>Api::AzureOpenaiResponses,
        "anthropic-messages"=>Api::AnthropicMessages,
        "google-generative-ai"=>Api::GoogleGenerativeAi,
        "google-vertex"=>Api::GoogleVertex,
        "bedrock-converse-stream"=>Api::BedrockConverseStream,
        "mistral-conversations"=>Api::MistralConversations,
        "ollama-chat"=>Api::OllamaChat,
        _=>return None,
    })
}

fn usage(message:&str)->Error { Error::Usage(message.into()) }
