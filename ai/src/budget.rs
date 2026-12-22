use crate::Error;
use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
mod raw;
mod stream;
mod text;
pub(crate) use text::Text;
pub(crate) use stream::provider_lines;
pub(crate) fn memory_owner()->Option<std::sync::Arc<oxv1_memory::Quota>> {raw::owner()}
pub use raw::{bind_memory,MemoryGuard};
pub(crate) use raw::Bytes as ProviderBytes;

pub fn read_bytes(mut reader: impl Read) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            return Ok(out);
        }
        out.try_reserve(n)
            .map_err(|_| Error::Limited("provider body allocation unavailable".into()))?;
        out.extend_from_slice(&chunk[..n]);
    }
}
pub fn read_json(response: ureq::Response) -> Result<Value, Error> {
    let bytes = raw::read(response.into_reader())?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Model(e.to_string().into()))
}
pub fn read_text(response: ureq::Response) -> Result<String, Error> {
    raw::read(response.into_reader())?.into_text()
}

pub struct Lines<R> {
    reader: BufReader<R>,
    finished: bool,
}
impl<R: Read> Iterator for Lines<R> {
    type Item = Result<String, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        let mut line = String::new();
        let result=self.reader.read_line(&mut line);
        match result {
            Ok(0) => {
                self.finished = true;
                None
            }
            Ok(_) => {
                if line.ends_with('\n') {
                    line.pop();
                    if line.ends_with('\r') {
                        line.pop();
                    }
                }
                Some(Ok(line))
            }
            Err(e) => {
                self.finished = true;
                Some(Err(Error::from(e)))
            }
        }
    }
}
pub fn lines<R: Read>(reader: R) -> Lines<R> {
    Lines {
        reader: BufReader::new(reader),
        finished: false,
    }
}

pub trait BudgetRequest {
    fn send_budgeted_json<T: Serialize>(self, body: T) -> Result<ureq::Response, Error>;
    fn send_budgeted_string(self, body: &str) -> Result<ureq::Response, Error>;
    fn send_budgeted_bytes(self, body: &[u8]) -> Result<ureq::Response, Error>;
}

pub fn encode_request<T: Serialize>(body: &T) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(body).map_err(|e| Error::Model(e.to_string().into()))
}
pub(crate) use raw::encode as encode_messages;
pub(crate) fn encode_provider_request<T:Serialize>(body:&T)->Result<ProviderBytes,Error> {raw::encode(body,&[])}
impl BudgetRequest for ureq::Request {
    fn send_budgeted_json<T: Serialize>(self, body: T) -> Result<ureq::Response, Error> {
        self.send_budgeted_bytes(&encode_provider_request(&body)?)
    }
    fn send_budgeted_string(self, body: &str) -> Result<ureq::Response, Error> {
        self.send_budgeted_bytes(body.as_bytes())
    }
    fn send_budgeted_bytes(self, body: &[u8]) -> Result<ureq::Response, Error> {
        send_bytes_with_admission(self, body, crate::sync_auth::admit)
    }
}

pub(crate) fn send_bytes_with_admission(
    request: ureq::Request,
    body: &[u8],
    admit: impl FnOnce() -> Result<(), Error>,
) -> Result<ureq::Response, Error> {
    admit()?;
    request.send_bytes(body).map_err(Error::from)
}

