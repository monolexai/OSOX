use std::ops::Deref;
use serde::{Serialize,Serializer,Deserialize,Deserializer};

#[derive(Clone,Debug)]
pub enum InputText {Legacy(crate::SharedText),Managed(oxv1_memory::ChargedText)}
impl InputText {
    pub fn as_str(&self)->&str {match self {Self::Legacy(text)=>text.as_str(),Self::Managed(text)=>text.as_str()}}
    pub fn is_managed(&self)->bool {matches!(self,Self::Managed(_))}
    pub fn try_append(&mut self,suffix:&str,maximum:usize)->Result<(),oxv1_memory::Error> {
        match self {
            Self::Managed(text)=>text.try_append(suffix,maximum),
            Self::Legacy(text)=>{
                let length=text.len().checked_add(suffix.len()).filter(|n|*n<=maximum).ok_or(oxv1_memory::Error::Limit)?;
                if suffix.is_empty() {return Ok(());}
                let mut next=String::new();next.try_reserve_exact(length).map_err(|_|oxv1_memory::Error::Allocation)?;
                next.push_str(text.as_str());next.push_str(suffix);*text=next.into();Ok(())
            },
        }
    }
    pub fn try_replace(&mut self,from:&str,to:&str,maximum:usize)->Result<(),oxv1_memory::Error> {
        match self {
            Self::Managed(text)=>text.try_replace(from,to,maximum),
            Self::Legacy(text)=>{
                let count=text.matches(from).count();
                let length=text.len().checked_sub(count.checked_mul(from.len()).ok_or(oxv1_memory::Error::Limit)?)
                    .and_then(|n|n.checked_add(count.checked_mul(to.len())?)).filter(|n|*n<=maximum).ok_or(oxv1_memory::Error::Limit)?;
                if count==0 || from==to {return Ok(());}
                let mut next=String::new();next.try_reserve_exact(length).map_err(|_|oxv1_memory::Error::Allocation)?;
                let mut cursor=0;
                for (at,matched) in text.match_indices(from) {next.push_str(&text[cursor..at]);next.push_str(to);cursor=at+matched.len();}
                next.push_str(&text[cursor..]);*text=next.into();Ok(())
            },
        }
    }
    pub fn into_legacy_string(self)->String {match self {
        Self::Legacy(text)=>text.into(),Self::Managed(text)=>text.as_str().to_owned(),
    }}
}
impl Default for InputText {fn default()->Self {Self::Legacy(Default::default())}}
impl From<crate::SharedText> for InputText {fn from(text:crate::SharedText)->Self {Self::Legacy(text)}}
impl From<oxv1_memory::ChargedText> for InputText {fn from(text:oxv1_memory::ChargedText)->Self {Self::Managed(text)}}
impl From<String> for InputText {fn from(text:String)->Self {Self::Legacy(text.into())}}
impl From<&str> for InputText {fn from(text:&str)->Self {Self::Legacy(text.into())}}
impl Deref for InputText {type Target=str;fn deref(&self)->&str {self.as_str()}}
impl AsRef<str> for InputText {fn as_ref(&self)->&str {self.as_str()}}
impl std::fmt::Display for InputText {fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {f.write_str(self.as_str())}}
impl PartialEq for InputText {fn eq(&self,other:&Self)->bool {self.as_str()==other.as_str()}}
impl Eq for InputText {}
impl PartialOrd for InputText {fn partial_cmp(&self,other:&Self)->Option<std::cmp::Ordering> {Some(self.cmp(other))}}
impl Ord for InputText {fn cmp(&self,other:&Self)->std::cmp::Ordering {self.as_str().cmp(other.as_str())}}
impl std::hash::Hash for InputText {fn hash<H:std::hash::Hasher>(&self,state:&mut H) {self.as_str().hash(state)}}
impl std::borrow::Borrow<str> for InputText {fn borrow(&self)->&str {self.as_str()}}
impl PartialEq<InputText> for String {fn eq(&self,other:&InputText)->bool {self.as_str()==other.as_str()}}
impl PartialEq<str> for InputText {fn eq(&self,other:&str)->bool {self.as_str()==other}}
impl PartialEq<&str> for InputText {fn eq(&self,other:&&str)->bool {self.as_str()==*other}}
impl PartialEq<String> for InputText {fn eq(&self,other:&String)->bool {self.as_str()==other}}
impl Serialize for InputText {fn serialize<S:Serializer>(&self,s:S)->Result<S::Ok,S::Error> {s.serialize_str(self.as_str())}}
impl<'de> Deserialize<'de> for InputText {fn deserialize<D:Deserializer<'de>>(d:D)->Result<Self,D::Error> {crate::SharedText::deserialize(d).map(Self::Legacy)}}
