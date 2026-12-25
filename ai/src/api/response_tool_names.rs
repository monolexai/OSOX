use crate::{Error, StreamEvent, ToolCall};
use serde_json::{json, Value};
use std::borrow::Cow;

pub(super) struct Names(bool);
impl Names {
    pub(super) fn active(&self) -> bool { self.0 }
    pub(super) fn encode(url: &str, body: &mut Value) -> Result<Self, Error> {
        if url != "https://api.x.ai/v1/responses" { return Ok(Self(false)); }
        let named = |kind:&str,name:&str| body.get(kind).and_then(Value::as_array).is_some_and(|items|
            items.iter().any(|v| matches!(v["type"].as_str(),Some("function"|"function_call")) && v["name"]==name));
        let active=named("tools","Task") || named("input","Task");
        if !active {return Ok(Self(false));}
        for key in ["tools","input"] {
            if let Some(items)=body.get_mut(key).and_then(Value::as_array_mut) {
                for item in items {
                    if matches!(item["type"].as_str(),Some("function"|"function_call")) && item["name"]=="Task" {
                        item["name"]=json!("OXTask");
                    }
                }
            }
        }
        Ok(Self(true))
    }
    fn name<'a>(&self,name:&'a str)->Result<&'a str,Error> {
        match (self.0,name) {
            (true,"OXTask")=>Ok("Task"),
            (true,"Task")=>Err(Error::Model("xAI returned an undeclared unaliased Task".into())),
            _=>Ok(name),
        }
    }
    pub(super) fn calls(&self,calls:&mut [ToolCall])->Result<(),Error> {
        for call in calls.iter() {self.name(&call.name)?;}
        for call in calls {if self.0 && call.name=="OXTask" {call.name="Task".into();}}
        Ok(())
    }
    pub(super) fn event<'a>(&self,event:&'a StreamEvent)->Result<Cow<'a,StreamEvent>,Error> {
        if let StreamEvent::ToolcallStart {id,name}=event {
            let canonical=self.name(name)?;
            if canonical!=name {return Ok(Cow::Owned(StreamEvent::ToolcallStart {id:id.clone(),name:canonical.into()}));}
        }
        Ok(Cow::Borrowed(event))
    }
}

