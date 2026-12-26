use std::{fmt,ops::{Deref,DerefMut},sync::Arc};
use serde::{Deserialize,Deserializer,Serialize,Serializer};

#[derive(Clone,Debug,Default,PartialEq,Eq)]
pub struct SharedText(Arc<String>);
impl From<String> for SharedText {fn from(value:String)->Self {Self(Arc::new(value))}}
impl From<&str> for SharedText {fn from(value:&str)->Self {value.to_owned().into()}}
impl From<SharedText> for String {fn from(value:SharedText)->Self {Arc::try_unwrap(value.0).unwrap_or_else(|shared|(*shared).clone())}}
impl Deref for SharedText {type Target=String;fn deref(&self)->&String {&self.0}}
impl DerefMut for SharedText {fn deref_mut(&mut self)->&mut String {Arc::make_mut(&mut self.0)}}
impl AsRef<str> for SharedText {fn as_ref(&self)->&str {self.as_str()}}
impl fmt::Display for SharedText {fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result {self.0.fmt(f)}}
impl PartialEq<str> for SharedText {fn eq(&self,other:&str)->bool {self.as_str()==other}}
impl PartialEq<&str> for SharedText {fn eq(&self,other:&&str)->bool {self.as_str()==*other}}
impl PartialEq<String> for SharedText {fn eq(&self,other:&String)->bool {self.as_str()==other.as_str()}}
impl Serialize for SharedText {fn serialize<S:Serializer>(&self,serializer:S)->Result<S::Ok,S::Error> {self.as_str().serialize(serializer)}}
impl<'de> Deserialize<'de> for SharedText {fn deserialize<D:Deserializer<'de>>(deserializer:D)->Result<Self,D::Error> {String::deserialize(deserializer).map(Into::into)}}

