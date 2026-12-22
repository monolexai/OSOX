use super::Lines;
use crate::Error;
use oxv1_memory::{OwnedBuffer,Quota};
use std::{io::Read,sync::Arc};

pub(crate) enum Line {Legacy(String),Managed {backing:OwnedBuffer,end:usize}}
impl AsRef<str> for Line {
    fn as_ref(&self)->&str {match self {
        Self::Legacy(text)=>text,
        Self::Managed {backing,end}=>std::str::from_utf8(&backing.as_slice()[..*end]).expect("validated immutable line"),
    }}
}
pub(crate) enum ProviderLines<R> {Legacy(Lines<R>),Managed(Managed<R>)}
pub(crate) struct Managed<R> {
    reader:R,quota:Arc<Quota>,
    scratch:[u8;8192],start:usize,end:usize,finished:bool,
}
pub(crate) fn provider_lines<R:Read>(reader:R)->ProviderLines<R> {
    let Some(quota)=super::raw::owner() else {return ProviderLines::Legacy(super::lines(reader));};
    ProviderLines::Managed(Managed {reader,
        quota,scratch:[0;8192],start:0,end:0,finished:false})
}
impl<R:Read> Iterator for ProviderLines<R> {
    type Item=Result<Line,Error>;
    fn next(&mut self)->Option<Self::Item> {match self {
        Self::Legacy(lines)=>lines.next().map(|line|line.map(Line::Legacy)),
        Self::Managed(lines)=>{
            if lines.finished {return None;}
            match lines.read_line() {
                Ok(line)=>line.map(Ok),
                Err(error)=>{lines.finished=true;Some(Err(error))},
            }
        }
    }}
}
impl<R:Read> Managed<R> {
    fn read_line(&mut self)->Result<Option<Line>,Error> {
        let limited=|e:oxv1_memory::Error|Error::Limited(format!("provider stream backing: {e}"));
        let mut backing=OwnedBuffer::new(self.quota.clone(),0).map_err(limited)?;
        loop {
            if self.start==self.end {
                self.start=0;
                let read=match self.reader.read(&mut self.scratch) {
                    Err(error) if error.kind()==std::io::ErrorKind::Interrupted=>continue,
                    result=>result,
                };
                self.end=read.map_err(Error::from)?;
                if self.end==0 {self.finished=true;break;}
            }
            let bytes=&self.scratch[self.start..self.end];
            let newline=bytes.iter().position(|byte|*byte==b'\n');
            let count=newline.map_or(bytes.len(),|index|index+1);
            backing.try_append(&bytes[..count]).map_err(limited)?;
            self.start+=count;
            if newline.is_some() {break;}
        }
        if backing.is_empty() && self.finished {return Ok(None);}
        let bytes=backing.as_slice();
        std::str::from_utf8(bytes).map_err(|e|Error::Io(e.to_string()))?;
        let mut end=bytes.len();
        if bytes.last()==Some(&b'\n') {end-=1;if end>0 && bytes[end-1]==b'\r' {end-=1;}}
        Ok(Some(Line::Managed {backing,end}))
    }
}

