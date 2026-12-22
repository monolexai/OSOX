use crate::Error;
use oxv1_memory::{OwnedBuffer,Quota};
use std::{cell::RefCell,io::{self,Read,Write},marker::PhantomData,rc::Rc,sync::Arc};

thread_local! {static OWNER:RefCell<Option<Arc<Quota>>>=const {RefCell::new(None)};}
pub struct MemoryGuard(Option<Arc<Quota>>,PhantomData<Rc<()>>);
impl Drop for MemoryGuard {fn drop(&mut self){OWNER.with(|owner|*owner.borrow_mut()=self.0.take());}}
pub fn bind_memory(quota:Option<Arc<Quota>>)->MemoryGuard {
    MemoryGuard(OWNER.with(|owner|owner.replace(quota)),PhantomData)
}
pub(super) fn owner()->Option<Arc<Quota>> {OWNER.with(|owner|owner.borrow().clone())}
fn limited(error:oxv1_memory::Error)->Error {Error::Limited(format!("provider raw backing: {error}"))}

pub(crate) enum Bytes {Legacy(Vec<u8>),Managed(OwnedBuffer)}
impl Bytes {
    pub(crate) fn as_slice(&self)->&[u8] {match self {Self::Legacy(bytes)=>bytes,Self::Managed(bytes)=>bytes.as_slice()}}
    pub(crate) fn into_text(self)->Result<String,Error> {match self {
        Self::Legacy(bytes)=>String::from_utf8(bytes).map_err(|e|Error::Model(e.to_string().into())),
        Self::Managed(bytes)=>std::str::from_utf8(bytes.as_slice()).map(str::to_owned).map_err(|e|Error::Model(e.to_string().into())),
    }}
}
impl std::ops::Deref for Bytes {type Target=[u8];fn deref(&self)->&[u8] {self.as_slice()}}

pub(crate) fn encode(value:&impl serde::Serialize, messages:&[crate::LlmMsg])->Result<Bytes,Error> {
    let Some(quota)=owner() else {return super::encode_request(value).map(Bytes::Legacy);};
    let mut buffer=OwnedBuffer::new(quota,0).map_err(limited)?;
    let text=messages.iter().fold(0usize,|n,m|n.saturating_add(m.text.len()));
    if text>0 {
        buffer.try_reserve_capacity(text.checked_next_power_of_two().unwrap_or(text)).map_err(limited)?;
    }
    struct Output {buffer:OwnedBuffer,failure:Option<oxv1_memory::Error>}
    impl Write for Output {
        #[inline]
        fn write(&mut self,bytes:&[u8])->io::Result<usize> {
            self.buffer.try_append(bytes).map_err(|error|{self.failure=Some(error);io::Error::other(error)})?;
            Ok(bytes.len())
        }
        fn flush(&mut self)->io::Result<()> {Ok(())}
    }
    let mut out=Output {buffer,failure:None};
    let result=serde_json::to_writer(&mut out,value);
    if let Some(error)=out.failure {return Err(limited(error));}
    result.map_err(|e|Error::Model(e.to_string().into()))?;
    Ok(Bytes::Managed(out.buffer))
}

pub(crate) fn read(mut reader:impl Read)->Result<Bytes,Error> {
    let Some(quota)=owner() else {return super::read_bytes(reader).map(Bytes::Legacy);};
    let mut out=OwnedBuffer::new(quota,0).map_err(limited)?;
    let mut chunk=[0u8;8192];
    loop {
        let count=reader.read(&mut chunk)?;
        if count==0 {return Ok(Bytes::Managed(out));}
        out.try_append(&chunk[..count]).map_err(limited)?;
    }
}

