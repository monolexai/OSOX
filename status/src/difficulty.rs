use serde::{Deserialize,Serialize};
use serde_json::{json,Value};

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Decision {pub level:String,pub input_tokens:u64,pub model:String}

pub fn state(prompt:&str)->Value { json!({"request":crate::bounded_text(prompt)}) }

pub fn question()->Value {
    json!({"type":"choice",
        "instructions":"How much reasoning does this request need?",
        "criteria":{"low":"Routine lookup or a direct, well-specified edit.",
            "medium":"Several steps with ordinary analysis.",
            "high":"Difficult debugging, design or a substantial proof.",
            "xhigh":"Unusually difficult reasoning with many interacting constraints."}})
}
