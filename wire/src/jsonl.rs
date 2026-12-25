use serde::Serialize;
use std::error::Error;
use std::fmt::{Display, Formatter};

#[derive(Debug, PartialEq, Eq)]
pub enum JsonlError {
    InvalidUtf8(String),
    Serialize(String),
}

impl Display for JsonlError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUtf8(error) => write!(formatter, "invalid UTF-8 JSONL record: {error}"),
            Self::Serialize(error) => {
                write!(formatter, "could not serialize JSONL record: {error}")
            }
        }
    }
}

impl Error for JsonlError {}

#[derive(Debug, Default)]
pub struct JsonlDecoder {
    pending: Vec<u8>,
}

impl JsonlDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, JsonlError> {
        let mut lines = Vec::new();
        let mut remaining = bytes;
        while let Some(index) = remaining.iter().position(|byte| *byte == b'\n') {
            self.pending.extend_from_slice(&remaining[..index]);
            let mut line = std::mem::take(&mut self.pending);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            lines.push(
                String::from_utf8(line)
                    .map_err(|error| JsonlError::InvalidUtf8(error.to_string()))?,
            );
            remaining = &remaining[index + 1..];
        }
        self.pending.extend_from_slice(remaining);
        Ok(lines)
    }

    pub fn finish(&mut self) -> Result<Vec<String>, JsonlError> {
        if self.pending.is_empty() {
            return Ok(Vec::new());
        }
        let mut line = std::mem::take(&mut self.pending);
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(vec![String::from_utf8(line).map_err(|error| {
            JsonlError::InvalidUtf8(error.to_string())
        })?])
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

pub fn serialize_json_line<T: Serialize>(value: &T) -> Result<String, JsonlError> {
    serde_json::to_string(value)
        .map(|json| format!("{json}\n"))
        .map_err(|error| JsonlError::Serialize(error.to_string()))
}
