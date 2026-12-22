use crate::Error;
use oxv1_memory::{OwnedBuffer,Quota};
use std::sync::Arc;

enum Backing {Empty,Legacy(String),Managed(OwnedBuffer)}
pub(crate) struct Text {owner:Option<Arc<Quota>>,backing:Backing,growing:bool,reserved:usize}
fn limited(e:oxv1_memory::Error)->Error {Error::Limited(format!("provider text backing: {e}"))}
impl Text {
    pub(crate) fn new()->Self {Self {owner:super::memory_owner(),backing:Backing::Empty,growing:false,reserved:0}}
    pub(crate) fn growing()->Self {Self {growing:true,..Self::new()}}
    pub(crate) fn as_str(&self)->&str {match &self.backing {
        Backing::Empty=>"",Backing::Legacy(text)=>text,
        Backing::Managed(bytes)=>std::str::from_utf8(bytes.as_slice()).expect("only UTF-8 appended"),
    }}
    fn len(&self)->usize {match &self.backing {Backing::Empty=>0,Backing::Legacy(text)=>text.len(),Backing::Managed(bytes)=>bytes.len()}}
    pub(crate) fn is_empty(&self)->bool {self.len()==0}
    pub(crate) fn push_str(&mut self,text:&str)->Result<(),Error> {
        if text.is_empty() {return Ok(());}
        let next=self.len().saturating_add(text.len());
        let target=if self.growing {next.max(self.reserved.saturating_mul(2)).max(64)}else{next};
        match &mut self.backing {
            Backing::Empty=>{
                self.backing=if let Some(owner)=&self.owner {
                    let mut bytes=OwnedBuffer::new(owner.clone(),target).map_err(limited)?;
                    if self.growing {bytes.try_reserve_capacity(target).map_err(limited)?;}
                    bytes.try_append(text.as_bytes()).map_err(limited)?;self.reserved=target;Backing::Managed(bytes)
                }else {
                    let mut value=String::new();value.try_reserve_exact(next).map_err(|_|Error::Limited("provider text allocation unavailable".into()))?;
                    value.push_str(text);Backing::Legacy(value)
                };
            },
            Backing::Managed(bytes)=>{
                if self.growing && next>self.reserved {
                    let mut replacement=OwnedBuffer::new(self.owner.as_ref().expect("managed owner").clone(),target).map_err(limited)?;
                    replacement.try_reserve_capacity(target).map_err(limited)?;
                    replacement.try_append(bytes.as_slice()).map_err(limited)?;
                    replacement.try_append(text.as_bytes()).map_err(limited)?;
                    *bytes=replacement;self.reserved=target;
                }else{bytes.try_append(text.as_bytes()).map_err(limited)?;}
            },
            Backing::Legacy(value)=>{
                if value.capacity()<next {
                    let target=next.max(value.capacity().saturating_mul(2));
                    value.try_reserve_exact(target-value.len()).map_err(|_|Error::Limited("provider text allocation unavailable".into()))?;
                }
                value.push_str(text);
            },
        }
        Ok(())
    }
    pub(crate) fn replace_with(&mut self,fill:impl FnOnce(&mut Self)->Result<(),Error>)->Result<(),Error> {
        let mut next=Self {owner:self.owner.clone(),backing:Backing::Empty,growing:self.growing,reserved:0};
        fill(&mut next)?;*self=next;Ok(())
    }
    pub(crate) fn into_string(self)->Result<String,Error> {match self.backing {
        Backing::Empty=>Ok(String::new()),Backing::Legacy(text)=>Ok(text),
        Backing::Managed(backing)=>{
            let mut bytes=Vec::new();bytes.try_reserve_exact(backing.len()).map_err(|_|Error::Limited("provider output allocation unavailable".into()))?;
            bytes.extend_from_slice(backing.as_slice());
            String::from_utf8(bytes).map_err(|e|Error::Model(e.to_string().into()))
        },
    }}
}

