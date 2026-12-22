use crate::Error;
use oxv1_memory::{OwnedBuffer, Quota};
use std::sync::Arc;

const INITIAL_CAPACITY: usize = 64;

enum Backing {
    Legacy(Vec<u8>),
    Managed(Option<OwnedBuffer>),
}

struct Buffer {
    owner: Option<Arc<Quota>>,
    backing: Backing,
    length: usize,
}

impl Buffer {
    fn new(owner: Option<Arc<Quota>>) -> Self {
        let backing = if owner.is_some() {
            Backing::Managed(None)
        } else {
            Backing::Legacy(Vec::new())
        };
        Self {
            owner,
            backing,
            length: 0,
        }
    }

    fn as_slice(&self) -> &[u8] {
        match &self.backing {
            Backing::Legacy(bytes) => &bytes[..self.length],
            Backing::Managed(Some(bytes)) => &bytes.as_slice()[..self.length],
            Backing::Managed(None) => &[],
        }
    }

    fn len(&self) -> usize {
        self.length
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn line_span(&self) -> usize {
        let capacity = match &self.backing {
            Backing::Legacy(buf) => buf.capacity(),
            Backing::Managed(buf) => buf.as_ref().map_or(0, OwnedBuffer::capacity),
        };
        growth_target(capacity, self.length.saturating_add(1))
            .saturating_sub(self.length).max(1)
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() {
            return Ok(());
        }
        let next = self.len().saturating_add(bytes.len());
        match &mut self.backing {
            Backing::Legacy(buffer) => {
                if buffer.capacity() < next {
                    let capacity = growth_target(buffer.capacity(), next);
                    buffer
                        .try_reserve_exact(capacity - buffer.len())
                        .map_err(|_| Error::Limited("SSE decoder allocation unavailable".into()))?;
                }
                buffer.extend_from_slice(bytes);
                self.length = buffer.len();
            }
            Backing::Managed(buffer) => {
                if buffer.as_ref().is_some_and(|current| current.capacity() >= next) {
                    let current = buffer.as_mut().expect("managed buffer checked above");
                    let reusable = current.len().saturating_sub(self.length).min(bytes.len());
                    current
                        .try_overwrite(self.length, &bytes[..reusable])
                        .map_err(managed_error)?;
                    current
                        .try_append(&bytes[reusable..])
                        .map_err(managed_error)?;
                    self.length = next;
                    return Ok(());
                }
                let capacity = growth_target(
                    buffer.as_ref().map_or(0, OwnedBuffer::capacity),
                    next,
                );
                let mut replacement = OwnedBuffer::new(
                    self.owner.as_ref().expect("managed buffer has owner").clone(),
                    capacity,
                )
                .map_err(managed_error)?;
                replacement
                    .try_reserve_capacity(capacity)
                    .map_err(managed_error)?;
                if let Some(current) = buffer.as_ref() {
                    replacement
                        .try_append(&current.as_slice()[..self.length])
                        .map_err(managed_error)?;
                }
                replacement.try_append(bytes).map_err(managed_error)?;
                *buffer = Some(replacement);
                self.length = next;
            }
        }
        Ok(())
    }

    fn clear(&mut self) {
        if let Backing::Legacy(bytes) = &mut self.backing {
            bytes.clear();
        }
        self.length = 0;
    }

    fn release(&mut self) {
        self.backing = if self.owner.is_some() {
            Backing::Managed(None)
        } else {
            Backing::Legacy(Vec::new())
        };
        self.length = 0;
    }
}

fn growth_target(current: usize, needed: usize) -> usize {
    needed
        .max(current.saturating_mul(2))
        .max(INITIAL_CAPACITY)
}

fn managed_error(error: oxv1_memory::Error) -> Error {
    Error::Limited(format!("SSE decoder backing: {error}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Active,
    Finished,
    Failed,
}

struct CallbackUnwindGuard<'a> {
    line: &'a mut Buffer,
    state: &'a mut State,
    keep: bool,
}

impl Drop for CallbackUnwindGuard<'_> {
    fn drop(&mut self) {
        if !self.keep {
            self.line.release();
            *self.state = State::Failed;
        }
    }
}

pub struct Decoder {
    line: Buffer,
    data: Buffer,
    has_data: bool,
    after_cr: bool,
    first_line: bool,
    record_started: bool,
    state: State,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        let owner = crate::budget::memory_owner();
        Self {
            line: Buffer::new(owner.clone()),
            data: Buffer::new(owner),
            has_data: false,
            after_cr: false,
            first_line: true,
            record_started: false,
            state: State::Active,
        }
    }

    pub fn push(
        &mut self,
        bytes: &[u8],
        mut on_record: impl FnMut(&str) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if !self.require_active()? {
            return Ok(());
        }

        let result = self.push_active(bytes, &mut on_record);
        if let Err(error) = result {
            return Err(self.terminal_error(error));
        }
        Ok(())
    }

    fn push_active(
        &mut self,
        mut bytes: &[u8],
        on_record: &mut impl FnMut(&str) -> Result<(), Error>,
    ) -> Result<(), Error> {
        while let Some(&first) = bytes.first() {
            let after_cr = std::mem::take(&mut self.after_cr);
            if matches!(first, b'\r' | b'\n') {
                if !(after_cr && first == b'\n') {
                    self.finish_line(on_record)?;
                    self.after_cr = first == b'\r';
                }
                bytes = &bytes[1..];
            } else {
                let limit = bytes.len().min(self.line.line_span());
                let end = bytes[..limit].iter().position(|b| matches!(*b, b'\r' | b'\n')).unwrap_or(limit);
                self.record_started = true;
                self.line.append(&bytes[..end])?;
                bytes = &bytes[end..];
            }
        }
        Ok(())
    }

    fn finish_line(
        &mut self,
        on_record: &mut impl FnMut(&str) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let line = std::str::from_utf8(self.line.as_slice())
            .map_err(|_| Error::Model("invalid SSE UTF-8".into()))?;
        let line = if self.first_line {
            self.first_line = false;
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };

        if line.is_empty() {
            self.line.clear();
            self.record_started = false;
            if self.has_data {
                self.has_data = false;
                let owner = self.data.owner.clone();
                let data =
                    std::mem::replace(&mut self.data, Buffer::new(owner));
                let bytes = data.as_slice();
                debug_assert_eq!(bytes.last(), Some(&b'\n'));
                let record = std::str::from_utf8(&bytes[..bytes.len() - 1])
                    .expect("SSE data is assembled from validated UTF-8");
                let mut guard = CallbackUnwindGuard {
                    line: &mut self.line,
                    state: &mut self.state,
                    keep: false,
                };
                let result = on_record(record);
                guard.keep = result.is_ok();
                drop(guard);
                match result {
                    Ok(()) => {
                        let mut data = data;
                        data.clear();
                        self.data = data;
                    }
                    Err(error) => return Err(error),
                }
            }
            return Ok(());
        }

        if let Some(value) = data_field(line) {
            self.data.append(value.as_bytes())?;
            self.data.append(b"\n")?;
            self.has_data = true;
        }
        self.line.clear();
        Ok(())
    }

    pub fn finish(&mut self) -> Result<(), Error> {
        if !self.require_active()? {
            return Ok(());
        }
        if !self.line.is_empty() && std::str::from_utf8(self.line.as_slice()).is_err() {
            let error = Error::Model("invalid SSE UTF-8".into());
            return Err(self.terminal_error(error));
        }
        if self.record_started || self.has_data || !self.line.is_empty() {
            let error = Error::Model("truncated SSE record".into());
            return Err(self.terminal_error(error));
        }
        self.release_backing();
        self.state = State::Finished;
        Ok(())
    }

    fn terminal_error(&mut self, error: Error) -> Error {
        self.release_backing();
        self.state = State::Failed;
        error
    }

    fn release_backing(&mut self) {
        self.line.release();
        self.data.release();
        self.has_data = false;
    }

    fn require_active(&self) -> Result<bool, Error> {
        match self.state {
            State::Active => Ok(true),
            State::Finished => Ok(false),
            State::Failed => Err(Error::Usage("SSE decoder already failed".into())),
        }
    }
}

fn data_field(line: &str) -> Option<&str> {
    let (field, value) = line.split_once(':').unwrap_or((line, ""));
    (field == "data").then(|| value.strip_prefix(' ').unwrap_or(value))
}

