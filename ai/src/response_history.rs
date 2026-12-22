use crate::{Error, LlmMsg, ProviderOrigin};
use crate::api::openai_responses::responses_input;
use oxv1_memory::{Grant, Quota, Resources};
use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::sync::{Arc, Mutex};

#[derive(Default,Clone)]
pub struct ResponseHistory(Arc<Mutex<Prefix>>);

#[derive(Clone)]
pub struct HistoryRange {
    history: ResponseHistory,
    quota: Arc<Quota>,
    pub(crate) start: usize,
    stable: usize,
}

#[derive(Default)]
struct Prefix {
    origin: Option<ProviderOrigin>,
    messages: usize,
    chunks: Vec<Arc<Chunk>>,
    bytes: usize,
}

struct Chunk {
    bytes: Vec<u8>,
    _grant: Grant,
}

struct Segment(Arc<Chunk>);

impl AsRef<[u8]> for Segment {
    fn as_ref(&self)->&[u8] { &self.0.bytes }
}

impl Prefix {
    fn append(&mut self, bytes:Vec<u8>, quota:&Arc<Quota>) -> bool {
        if let Some(last)=self.chunks.last_mut().and_then(Arc::get_mut) {
            if bytes.len()<=last.bytes.capacity()-last.bytes.len() {
                last.bytes.extend_from_slice(&bytes);
                self.bytes+=bytes.len();
                return true;
            }
        }
        let overhead=std::mem::size_of::<Chunk>()+3*std::mem::size_of::<usize>();
        let capacity=self.bytes.max(bytes.len());
        let Ok(grant)=quota.reserve(Resources::bytes(capacity+overhead)) else {return false};
        let mut block=Vec::new();
        if block.try_reserve_exact(capacity).is_err() {return false;}
        block.extend_from_slice(&bytes);
        self.bytes+=block.len();
        self.chunks.push(Arc::new(Chunk {bytes:block,_grant:grant}));
        true
    }
}

#[derive(Deserialize)]
struct Positions<'a> {
    #[serde(borrow)]
    input: Vec<&'a RawValue>,
}

impl ResponseHistory {
    pub fn range(&self, quota:Arc<Quota>, start:usize, stable:usize) -> HistoryRange {
        HistoryRange { history:self.clone(), quota, start, stable }
    }
}

impl HistoryRange {
    pub(crate) fn encode(&self, context:&crate::execution::ExecutionContext, origin:&ProviderOrigin,
        messages:&[LlmMsg], body:&mut Value) -> Result<(reqwest::Body,usize),Error> {
        let history=&messages[self.start..];
        let mut stable=self.stable;
        while stable>0 && matches!(history[stable-1].role.as_str(),"tool"|"toolResult") {
            stable-=1;
        }
        let mut prefix=self.history.0.lock().unwrap_or_else(|e|e.into_inner());
        if prefix.origin.as_ref()!=Some(origin) || stable<prefix.messages {
            *prefix=Prefix { origin:Some(origin.clone()), ..Prefix::default() };
        }
        if prefix.messages<stable {
            let (_,added)=responses_input(origin,&history[prefix.messages..stable],&[])?;
            if !added.is_empty() {
                let mut bytes=Vec::new();
                for item in added {
                    if prefix.bytes!=0 || !bytes.is_empty() {bytes.push(b',');}
                    serde_json::to_writer(&mut bytes,&item).map_err(|e|Error::Model(e.to_string().into()))?;
                }
                if !prefix.append(bytes,&self.quota) {
                    stable=prefix.messages;
                }
            }
            prefix.messages=stable;
        }
        let (_,tail)=responses_input(origin,&history[prefix.messages..],&[])?;
        let input=body["input"].as_array_mut().unwrap();
        let index=input.len();
        if prefix.chunks.is_empty() {
            input.extend(tail);
            let bytes=context.encode_messages(body,messages)?.into_bytes();
            let len=bytes.len();
            return Ok((bytes.into(),len));
        }
        input.push(Value::Null);
        input.extend(tail);
        let bytes=context.encode_messages(body,&history[prefix.messages..])?.into_bytes();
        let positions:Positions<'_>=serde_json::from_slice(&bytes).map_err(|e|Error::Model(e.to_string().into()))?;
        let marker=positions.input[index].get();
        let start=marker.as_ptr() as usize-bytes.as_ptr() as usize;
        let end=start+marker.len();
        let len=bytes.len()-marker.len()+prefix.bytes;
        let mut chunks=Vec::with_capacity(prefix.chunks.len()+2);
        chunks.push(bytes.slice(..start));
        chunks.extend(prefix.chunks.iter().map(|c|Bytes::from_owner(Segment(c.clone()))));
        chunks.push(bytes.slice(end..));
        let stream=futures_util::stream::iter(chunks.into_iter().map(Ok::<_,std::io::Error>));
        Ok((reqwest::Body::wrap_stream(stream),len))
    }
}
