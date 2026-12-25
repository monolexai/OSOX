pub use canonical_core::{agents, journal, message, types, presentation_facts, native_tasks};
use message::{CanonicalMessageBodyV1, CanonicalMessageAuthorshipV1};
use types::{Block, Role, Runtime, ToolCall, ToolResultValue, ImageSource, NativeToolCall, TokenUsage};
use serde_json::{json, Value};

pub fn message_body(value: &Value) -> Result<CanonicalMessageBodyV1, String> {
    let role=match value["role"].as_str() {
        Some("user"|"custom"|"compactionSummary"|"branchSummary"|"bashExecution")=>Role::User,
        Some("assistant")=>Role::Assistant, Some("toolResult")=>Role::Tool,
        Some("system")=>Role::System, _=>return Err("unsupported message role".into()),
    };
    let content=if let Some(text)=value["content"].as_str() {vec![Block::Text{value:text.into()}]}
        else if let Some(blocks)=value["content"].as_array() {blocks.iter().map(block).collect()}else{vec![]};
    let content=if role==Role::Tool {
        if let Some(id)=value["toolCallId"].as_str(){vec![Block::ToolResult{native_id:id.into(),value:ToolResultValue::Mixed{blocks:content},is_error:value["isError"]==true}]}else{content}
    }else{content};
    let facts = if role == Role::Assistant { message_facts(value) } else { None };
    Ok(CanonicalMessageBodyV1{facts,role,content,phase:value["phase"].as_str().map(str::to_owned),attribution:None,
        model:value["model"].as_str().map(str::to_owned),usage:value["usage"].is_object().then(||TokenUsage{
            input:value["usage"]["input"].as_u64().unwrap_or(0),output:value["usage"]["output"].as_u64().unwrap_or(0),
            cache_read:value["usage"]["cacheRead"].as_u64().unwrap_or(0),cache_write:value["usage"]["cacheWrite"].as_u64().unwrap_or(0),reasoning:value["usage"]["reasoning"].as_u64().unwrap_or(0)}),
        authorship:if role==Role::User {Some(if value["role"]=="user" && value["authorship"]!="machine_context" {CanonicalMessageAuthorshipV1::Human}else{CanonicalMessageAuthorshipV1::MachineContext})}else{None}})
}

fn message_facts(value: &Value) -> Option<message::CanonicalMessageFactsV1> {
    use message::{CanonicalMessageFactsV1, TurnEndKindV1, TurnEndV1};
    let kind = match value["endKind"].as_str().or_else(|| value["stopReason"].as_str()) {
        Some("silent") => Some(TurnEndKindV1::Silent),
        Some("interrupted") => Some(TurnEndKindV1::Interrupted),
        Some("aborted") => Some(TurnEndKindV1::Aborted),
        Some("error" | "failed") => Some(TurnEndKindV1::Failed),
        Some("length" | "truncated") => Some(TurnEndKindV1::Truncated),
        _ => None,
    };
    let facts = CanonicalMessageFactsV1 {
        served_model: value["responseModel"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        served_host: value["upstreamProvider"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        end: kind.map(|kind| TurnEndV1 {
            kind, label:value["errorMessage"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
            status:value["httpStatus"].as_u64().filter(|n|(100..=599).contains(n)).map(|n|n as u16),
            retryable:value["retryable"].as_bool(),
            error_kind:value["errorKind"].as_str().map(str::to_owned),
            abort_origin:value["abortOrigin"].as_str().map(str::to_owned),
        }),
    };
    (!facts.is_empty()).then_some(facts)
}

pub fn tool_result(value:&Value)->Result<Block,String>{
    message_body(value)?.content.into_iter().find(|block|matches!(block,Block::ToolResult{..})).ok_or("tool result requires an invocation ID".into())
}

fn block(value:&Value)->Block {
    match (value["type"].as_str(),value["text"].as_str(),value["data"].as_str(),value["mimeType"].as_str(),value["id"].as_str(),value["name"].as_str()) {
        (Some("text"),Some(text),..)=>Block::Text{value:text.into()},
        (Some("thinking"),..)=>Block::Thinking{value:value["thinking"].as_str().unwrap_or("").into(),signature:value["thinkingSignature"].as_str().map(str::to_owned)},
        (Some("image"),_,Some(data),Some(mime),..)=>Block::Image{source:ImageSource::Base64{data:data.into()},mime:mime.into()},
        (Some("toolCall"),_,_,_,Some(id),Some(name))=>Block::ToolUse{native_id:id.into(),
            call:tool(name,&value["arguments"]),
            native:Some(NativeToolCall{provider:Runtime::Ox.into(),name:name.into(),args:value["arguments"].clone()})},
        _=>Block::NativeEvent{provider:Runtime::Ox.into(),name:value["type"].as_str().unwrap_or("unknown").into(),native_id:None,payload:value.clone()},
    }
}

fn tool(name:&str,args:&Value)->ToolCall {
    match name {
        "read" if args["path"].is_string()=>ToolCall::Read{path:args["path"].as_str().unwrap().into(),offset:args["offset"].as_u64(),limit:args["limit"].as_u64()},
        "write" if args["path"].is_string() && args["content"].is_string()=>ToolCall::Write{path:args["path"].as_str().unwrap().into(),content:args["content"].as_str().unwrap().into()},
        "edit" if args["path"].is_string() && args["oldText"].is_string() && args["newText"].is_string()=>ToolCall::Edit{path:args["path"].as_str().unwrap().into(),old:args["oldText"].as_str().unwrap().into(),new:args["newText"].as_str().unwrap().into(),replace_all:false},
        "bash" if args["command"].is_string()=>ToolCall::Bash{cmd:args["command"].as_str().unwrap().into(),timeout_ms:args["timeout"].as_u64().and_then(|s|s.checked_mul(1000)),cwd:None,run_in_background:false},
        "find" if args["pattern"].is_string()=>ToolCall::Glob{pattern:args["pattern"].as_str().unwrap().into(),path:args["path"].as_str().map(Into::into)},
        _=>ToolCall::Unknown{provider:Runtime::Ox.into(),raw_name:name.into(),raw_args:args.clone()},
    }
}

pub fn metadata(value:&Value)->Value {
    let mut metadata=value.clone();
    let blocks=value["content"].as_array().map(|blocks| blocks.iter().map(|block| {
        let mut extra=block.clone();
        if let Some(object)=extra.as_object_mut(){for key in ["text","thinking","data","arguments"]{object.remove(key);}}
        extra
    }).collect::<Vec<_>>());
    if let Some(object)=metadata.as_object_mut(){
        object.remove("content");
        object.insert("_content_was_string".into(),json!(value["content"].is_string()));
        object.insert("_block_metadata".into(),json!(blocks));
    }
    metadata
}

pub fn restore_message(message:&CanonicalMessageBodyV1,metadata:&Value)->Value {
    let mut restored=metadata.clone();
    let canonical=legacy_message(message);
    let extras=metadata["_block_metadata"].as_array();
    let content=canonical["content"].as_array().expect("canonical content").iter().enumerate().map(|(index,block)|{
        let mut combined=extras.and_then(|blocks|blocks.get(index)).and_then(Value::as_object).cloned().unwrap_or_default();
        if let Some(object)=block.as_object(){for(key,value)in object {if !value.is_null(){combined.insert(key.clone(),value.clone());}}}
        Value::Object(combined)
    }).collect::<Vec<_>>();
    let content=if metadata["_content_was_string"]==true {content.first().map(|block|block["text"].clone()).unwrap_or(json!(""))}else{json!(content)};
    if let Some(object)=restored.as_object_mut(){object.remove("_block_metadata");object.remove("_content_was_string");object.insert("content".into(),content);}
    restored
}

pub fn legacy_message(message:&CanonicalMessageBodyV1)->Value {
    let expanded:Vec<Block>=message.content.iter().flat_map(|block|match block {
        Block::ToolResult{value:ToolResultValue::Mixed{blocks},..}=>blocks.clone(),
        Block::ToolResult{value:ToolResultValue::Text{value},..}=>vec![Block::Text{value:value.clone()}],
        Block::ToolResult{value:ToolResultValue::Image{mime,data_base64},..}=>vec![Block::Image{mime:mime.clone(),source:ImageSource::Base64{data:data_base64.clone()}}],
        other=>vec![other.clone()],
    }).collect();
    let content:Vec<Value>=expanded.iter().map(|block|match block {
        Block::Text{value}=>json!({"type":"text","text":value}),
        Block::Thinking{value,signature}=>json!({"type":"thinking","thinking":value,"thinkingSignature":signature}),
        Block::Image{source:ImageSource::Base64{data},mime}=>json!({"type":"image","data":data,"mimeType":mime}),
        Block::ToolUse{native_id,native:Some(native),..}=>json!({"type":"toolCall","id":native_id,"name":native.name,"arguments":native.args}),
        Block::ToolUse{native_id,call:ToolCall::Unknown{raw_name,raw_args,..},..}=>json!({"type":"toolCall","id":native_id,"name":raw_name,"arguments":raw_args}),
        Block::NativeEvent{payload,..}=>payload.clone(),
        Block::ToolResult{value:ToolResultValue::Text{value},..}=>json!({"type":"text","text":value}),
        _=>json!({"type":"text","text":"[retained canonical block]"}),
    }).collect();
    let mut value = json!({"role":match message.role{Role::User=>"user",Role::Assistant=>"assistant",Role::System=>"system",Role::Tool=>"toolResult"},"content":content,"model":message.model});
    if let Some(facts) = &message.facts {
        if let Some(model) = &facts.served_model { value["responseModel"] = json!(model); }
        if let Some(host) = &facts.served_host { value["upstreamProvider"] = json!(host); }
        if let Some(end) = &facts.end {
            let reason = match end.kind {
                message::TurnEndKindV1::Silent=>"silent",message::TurnEndKindV1::Interrupted=>"interrupted",
                message::TurnEndKindV1::Aborted=>"aborted",message::TurnEndKindV1::Failed=>"error",
                message::TurnEndKindV1::Truncated=>"length",
            };
            value["stopReason"] = json!(reason); value["endKind"] = json!(reason);
            if let Some(label) = &end.label { value["errorMessage"] = json!(label); }
            if let Some(status) = end.status { value["httpStatus"] = json!(status); }
            if let Some(retryable) = end.retryable { value["retryable"] = json!(retryable); }
            if let Some(kind) = &end.error_kind { value["errorKind"] = json!(kind); }
            if let Some(origin) = &end.abort_origin { value["abortOrigin"] = json!(origin); }
        }
    }
    value
}

pub fn entry_view(record:&journal::Record)->Option<Value> {
    match &record.body {
        journal::Event::StateRecorded{name,value} if name=="session"=>{
            let mut header=value.clone();header["type"]=json!("session");header["version"]=json!(3);header["runtime"]=json!("ox");Some(header)
        }
        journal::Event::StateRecorded{name,value} if name!="branch_head"=>{
            let mut entry=value.clone();entry["type"]=json!(name);Some(entry)
        }
        journal::Event::MessageRecorded{message_id,parent_id,timestamp,message,metadata}=>Some(json!({"type":"message","id":message_id,"parentId":parent_id,"timestamp":timestamp,
            "message":if metadata.is_object(){restore_message(message,metadata)}else{legacy_message(message)}})),
        _=>None,
    }
}

pub fn inspect_line(line:&str)->Option<Value> {
    let value:Value=serde_json::from_str(line).ok()?;
    if value["schema"]==journal::SCHEMA {
        entry_view(&journal::Record::from_line(format!("{line}\n").as_bytes()).ok()?)
    } else {Some(value)}
}
