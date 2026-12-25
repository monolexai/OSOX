use std::io::{self, Read};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

pub(crate) struct BodyReader {
    input: tokio::sync::mpsc::Receiver<Result<Vec<u8>, io::Error>>,
    current: std::io::Cursor<Vec<u8>>,
    consumed_error: Option<Arc<AtomicBool>>,
}

impl BodyReader {
    pub(crate) fn new(
        input: tokio::sync::mpsc::Receiver<Result<Vec<u8>, io::Error>>,
    ) -> Self {
        Self {
            input,
            current: std::io::Cursor::new(Vec::new()),
            consumed_error: None,
        }
    }

    pub(crate) fn with_error_notice(input: tokio::sync::mpsc::Receiver<Result<Vec<u8>, io::Error>>,
        consumed_error: Arc<AtomicBool>) -> Self {
        let mut reader = Self::new(input);
        reader.consumed_error = Some(consumed_error);
        reader
    }
}

impl Read for BodyReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.current.read(output)?;
            if count != 0 {
                return Ok(count);
            }
            match self.input.blocking_recv() {
                Some(Ok(bytes)) => self.current = std::io::Cursor::new(bytes),
                Some(Err(error)) => {
                    if let Some(consumed) = &self.consumed_error { consumed.store(true, Ordering::Release); }
                    return Err(error);
                },
                None => return Ok(0),
            }
        }
    }
}
