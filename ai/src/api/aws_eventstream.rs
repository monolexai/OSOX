use crate::error::Error;
use std::collections::HashSet;
use std::fmt;
use std::io::Read;
use std::{ops::Range, sync::Arc};
use oxv1_memory::{OwnedBuffer, Quota};

const MAX_TYPE_BYTES: usize = 256;
const MAX_ERROR_MESSAGE_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameKind {
    Event(String),
    Exception(String),
    Error(UnmodeledError),
    Other,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UnmodeledError {
    code: String,
    message: String,
}

impl UnmodeledError {
    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Debug for UnmodeledError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UnmodeledError")
            .field("code_bytes", &self.code.len())
            .field("message_bytes", &self.message.len())
            .finish()
    }
}

impl FrameKind {
    pub fn name(&self) -> &str {
        match self {
            Self::Event(name) | Self::Exception(name) => name,
            Self::Error(error) => error.code(),
            Self::Other => "",
        }
    }
}

pub struct Event<P = Vec<u8>> {
    pub kind: FrameKind,
    pub payload: P,
}

pub(crate) enum Payload {
    Legacy(Vec<u8>),
    Managed {
        frame: OwnedBuffer,
        range: Range<usize>,
    },
}

impl AsRef<[u8]> for Payload {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Legacy(bytes) => bytes,
            Self::Managed { frame, range } => &frame.as_slice()[range.clone()],
        }
    }
}

pub(crate) struct ProviderEvents<R, A = fn() -> Result<(), Error>> {
    inner: Events<R, A>,
    quota: Option<Arc<Quota>>,
}

pub(crate) fn provider_events<R: Read>(reader: R) -> ProviderEvents<R> {
    ProviderEvents {
        inner: events(reader),
        quota: crate::budget::memory_owner(),
    }
}

pub(crate) fn provider_events_with_abort<R, A>(reader: R, abort: A) -> ProviderEvents<R, A>
where
    R: Read,
    A: FnMut() -> Result<(), Error>,
{
    ProviderEvents {
        inner: events_with_abort(reader, abort),
        quota: crate::budget::memory_owner(),
    }
}

impl<R, A> Iterator for ProviderEvents<R, A>
where
    R: Read,
    A: FnMut() -> Result<(), Error>,
{
    type Item = Result<Event<Payload>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let Some(quota) = &self.quota else {
            return self.inner.next().map(|result| {
                result.map(|event| Event {
                    kind: event.kind,
                    payload: Payload::Legacy(event.payload),
                })
            });
        };
        if self.inner.finished {
            return None;
        }
        match self.inner.read_owned_frame(quota.clone()) {
            Ok(Some(event)) => Some(Ok(event)),
            Ok(None) => {
                self.inner.finished = true;
                None
            }
            Err(error) => {
                self.inner.finished = true;
                Some(Err(error))
            }
        }
    }
}

pub struct Events<R, A = fn() -> Result<(), Error>> {
    reader: R,
    finished: bool,
    abort: A,
}

fn never_abort() -> Result<(), Error> {
    Ok(())
}

pub fn events<R: Read>(reader: R) -> Events<R> {
    events_with_abort(reader, never_abort as fn() -> Result<(), Error>)
}

pub fn events_with_abort<R, A>(reader: R, abort: A) -> Events<R, A>
where
    R: Read,
    A: FnMut() -> Result<(), Error>,
{
    Events {
        reader,
        finished: false,
        abort,
    }
}

impl<R, A> Events<R, A>
where
    R: Read,
    A: FnMut() -> Result<(), Error>,
{
    fn check_boundary(&mut self) -> Result<(), Error> {
        (self.abort)()?;
        Ok(())
    }

    fn read_checked(&mut self, buf: &mut [u8]) -> Result<usize, Error> {
        loop {
            self.check_boundary()?;
            let result = self.reader.read(buf);
            self.check_boundary()?;
            match result {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                result => return result.map_err(Error::from),
            }
        }
    }

    fn read_prelude(&mut self) -> Result<Option<([u8;12],usize)>, Error> {
        let mut prelude = [0u8; 12];
        if self.read_checked(&mut prelude[..1])? == 0 { return Ok(None); }
        let mut filled = 1;
        while filled < prelude.len() {
            let n = self.read_checked(&mut prelude[filled..])?;
            if n == 0 { return Err(Error::Model("event-stream truncated prelude".into())); }
            filled += n;
        }
        let total = u32::from_be_bytes(prelude[..4].try_into().unwrap()) as usize;
        let headers = u32::from_be_bytes(prelude[4..8].try_into().unwrap()) as usize;
        if crc32(&prelude[..8]) != u32::from_be_bytes(prelude[8..].try_into().unwrap()) {
            return Err(Error::Model("event-stream prelude crc".into()));
        }
        if total < 16 || headers > total - 16 {
            return Err(Error::Model("event-stream invalid frame lengths".into()));
        }
        Ok(Some((prelude,total)))
    }

    fn read_frame(&mut self) -> Result<Option<Event>, Error> {
        self.check_boundary()?;
        let result = self.read_frame_inner();
        self.check_boundary()?;
        result
    }

    fn read_frame_inner(&mut self) -> Result<Option<Event>, Error> {
        let Some((prelude, total)) = self.read_prelude()? else {
            return Ok(None);
        };
        let mut frame = Vec::new();
        frame.try_reserve_exact(total)
            .map_err(|_| Error::Limited("provider frame allocation unavailable".into()))?;
        frame.extend_from_slice(&prelude);
        frame.resize(total, 0);
        let mut filled = prelude.len();
        while filled < total {
            let end = total.min(filled.saturating_add(8192));
            let n = self.read_checked(&mut frame[filled..end])?;
            if n == 0 { return Err(Error::Model("event-stream truncated body".into())); }
            filled += n;
        }
        let (event, _) = parse_message(&frame)?;
        Ok(Some(event))
    }

    fn read_owned_frame(
        &mut self,
        quota: Arc<Quota>,
    ) -> Result<Option<Event<Payload>>, Error> {
        self.check_boundary()?;
        let result = self.read_owned_frame_inner(quota);
        self.check_boundary()?;
        result
    }

    fn read_owned_frame_inner(
        &mut self,
        quota: Arc<Quota>,
    ) -> Result<Option<Event<Payload>>, Error> {
        let Some((prelude, total)) = self.read_prelude()? else {
            return Ok(None);
        };
        let limited = |e: oxv1_memory::Error| {
            Error::Limited(format!("provider event frame backing: {e}"))
        };
        let mut frame = OwnedBuffer::new(quota, total).map_err(limited)?;
        frame.try_reserve_capacity(total).map_err(limited)?;
        frame.try_append(&prelude).map_err(limited)?;
        let mut scratch = [0u8; 8192];
        while frame.len() < total {
            let end = (total - frame.len()).min(scratch.len());
            let count = self.read_checked(&mut scratch[..end])?;
            if count == 0 {
                return Err(Error::Model("event-stream truncated body".into()));
            }
            frame.try_append(&scratch[..count]).map_err(limited)?;
        }
        let (kind, range, _) = parse_layout(frame.as_slice())?;
        Ok(Some(Event {
            kind,
            payload: Payload::Managed { frame, range },
        }))
    }
}

impl<R, A> Iterator for Events<R, A>
where
    R: Read,
    A: FnMut() -> Result<(), Error>,
{
    type Item = Result<Event, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.finished { return None; }
        match self.read_frame() {
            Ok(Some(event)) => Some(Ok(event)),
            Ok(None) => { self.finished = true; None }
            Err(error) => { self.finished = true; Some(Err(error)) }
        }
    }
}

pub fn parse_message(bytes: &[u8]) -> Result<(Event, usize), Error> {
    let (kind, range, total) = parse_layout(bytes)?;
    Ok((
        Event {
            kind,
            payload: bytes[range].to_vec(),
        },
        total,
    ))
}

fn parse_layout(bytes: &[u8]) -> Result<(FrameKind, Range<usize>, usize), Error> {
    if bytes.len() < 16 {
        return Err(Error::Model("event-stream truncated".into()));
    }
    let total = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
    let headers_len = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if total < 16 || bytes.len() < total {
        return Err(Error::Model("event-stream length mismatch".into()));
    }
    let prelude_crc = u32::from_be_bytes(bytes[8..12].try_into().unwrap());
    if crc32(&bytes[0..8]) != prelude_crc {
        return Err(Error::Model("event-stream prelude crc".into()));
    }
    let headers_end = 12usize
        .checked_add(headers_len)
        .ok_or_else(|| Error::Model("event-stream header overflow".into()))?;
    let payload_end = total - 4;
    if headers_end > payload_end {
        return Err(Error::Model("event-stream header overflow".into()));
    }
    let msg_crc = u32::from_be_bytes(bytes[payload_end..total].try_into().unwrap());
    if crc32(&bytes[0..payload_end]) != msg_crc {
        return Err(Error::Model("event-stream message crc".into()));
    }
    let kind = parse_headers(&bytes[12..headers_end])?;
    Ok((kind, headers_end..payload_end, total))
}

enum HeaderValue<'a> {
    String(&'a str),
    Other,
}

fn parse_headers(headers: &[u8]) -> Result<FrameKind, Error> {
    let mut cursor = 0usize;
    let mut names = HashSet::new();
    let mut message_type = None;
    let mut event_type = None;
    let mut exception_type = None;
    let mut error_code = None;
    let mut error_message = None;
    let mut content_type = None;

    while cursor < headers.len() {
        let name_len = take(headers, &mut cursor, 1)?[0] as usize;
        if name_len == 0 {
            return Err(Error::Model("event-stream empty header name".into()));
        }
        let name = std::str::from_utf8(take(headers, &mut cursor, name_len)?)
            .map_err(|_| Error::Model("event-stream invalid header name utf-8".into()))?;
        names.try_reserve(1).map_err(|_| {
            Error::Limited("provider event-stream header index allocation unavailable".into())
        })?;
        if !names.insert(name) {
            return Err(Error::Model("event-stream duplicate header".into()));
        }
        let header_type = take(headers, &mut cursor, 1)?[0];
        let value = parse_header_value(header_type, headers, &mut cursor)?;

        let string = match value {
            HeaderValue::String(value) => Some(value),
            HeaderValue::Other => None,
        };
        match name {
            ":message-type" => {
                message_type = Some(string.ok_or_else(|| {
                    Error::Model("event-stream :message-type must be a string".into())
                })?);
            }
            ":event-type" => {
                event_type = Some(string.ok_or_else(|| {
                    Error::Model("event-stream :event-type must be a string".into())
                })?);
            }
            ":exception-type" => {
                exception_type = Some(string.ok_or_else(|| {
                    Error::Model("event-stream :exception-type must be a string".into())
                })?);
            }
            ":error-code" => {
                error_code = Some(string.ok_or_else(|| {
                    Error::Model("event-stream :error-code must be a string".into())
                })?);
            }
            ":error-message" => {
                error_message = Some(string.ok_or_else(|| {
                    Error::Model("event-stream :error-message must be a string".into())
                })?);
            }
            ":content-type" => {
                content_type = Some(string.ok_or_else(|| {
                    Error::Model("event-stream :content-type must be a string".into())
                })?);
            }
            _ => {}
        }
    }

    match message_type {
        Some("event") => match (
            event_type,
            exception_type,
            error_code,
            error_message,
            content_type,
        ) {
            (Some(name), None, None, None, Some("application/json")) if !name.is_empty() => {
                Ok(FrameKind::Event(copy_bounded_type(name)?))
            }
            _ => Err(Error::Model(
                "event-stream event pseudo-headers are incomplete or contradictory".into(),
            )),
        },
        Some("exception") => match (
            event_type,
            exception_type,
            error_code,
            error_message,
            content_type,
        ) {
            (None, Some(name), None, None, Some("application/json")) if !name.is_empty() => {
                Ok(FrameKind::Exception(copy_bounded_type(name)?))
            }
            _ => Err(Error::Model(
                "event-stream exception pseudo-headers are incomplete or contradictory".into(),
            )),
        },
        Some("error") => match (
            event_type,
            exception_type,
            error_code,
            error_message,
            content_type,
        ) {
            (None, None, Some(code), Some(message), None) if !code.is_empty() => {
                Ok(FrameKind::Error(UnmodeledError {
                    code: copy_bounded_type(code)?,
                    message: copy_bounded_error_message(message)?,
                }))
            }
            _ => Err(Error::Model(
                "event-stream error pseudo-headers are incomplete or contradictory".into(),
            )),
        },
        Some(_) | None => Ok(FrameKind::Other),
    }
}

fn copy_bounded_type(value: &str) -> Result<String, Error> {
    copy_bounded(
        value,
        MAX_TYPE_BYTES,
        "event-stream type metadata exceeds limit",
    )
}

fn copy_bounded_error_message(value: &str) -> Result<String, Error> {
    copy_bounded(
        value,
        MAX_ERROR_MESSAGE_BYTES,
        "event-stream error message exceeds limit",
    )
}

fn copy_bounded(value: &str, limit: usize, too_long: &'static str) -> Result<String, Error> {
    if value.len() > limit {
        return Err(Error::Model(too_long.into()));
    }
    let mut owned = String::new();
    owned
        .try_reserve_exact(value.len())
        .map_err(|_| Error::Limited("provider event metadata allocation unavailable".into()))?;
    owned.push_str(value);
    Ok(owned)
}

fn parse_header_value<'a>(
    header_type: u8,
    headers: &'a [u8],
    cursor: &mut usize,
) -> Result<HeaderValue<'a>, Error> {
    match header_type {
        0 | 1 => Ok(HeaderValue::Other),
        2 => {
            take(headers, cursor, 1)?;
            Ok(HeaderValue::Other)
        }
        3 => {
            take(headers, cursor, 2)?;
            Ok(HeaderValue::Other)
        }
        4 => {
            take(headers, cursor, 4)?;
            Ok(HeaderValue::Other)
        }
        5 | 8 => {
            take(headers, cursor, 8)?;
            Ok(HeaderValue::Other)
        }
        6 | 7 => {
            let length = u16::from_be_bytes(
                take(headers, cursor, 2)?
                    .try_into()
                    .expect("two-byte header length"),
            ) as usize;
            let bytes = take(headers, cursor, length)?;
            if header_type == 7 {
                let value = std::str::from_utf8(bytes).map_err(|_| {
                    Error::Model("event-stream invalid string header utf-8".into())
                })?;
                Ok(HeaderValue::String(value))
            } else {
                Ok(HeaderValue::Other)
            }
        }
        9 => {
            take(headers, cursor, 16)?;
            Ok(HeaderValue::Other)
        }
        _ => Err(Error::Model("event-stream unknown header type".into())),
    }
}

fn take<'a>(bytes: &'a [u8], cursor: &mut usize, length: usize) -> Result<&'a [u8], Error> {
    let end = cursor
        .checked_add(length)
        .ok_or_else(|| Error::Model("event-stream malformed header".into()))?;
    let value = bytes
        .get(*cursor..end)
        .ok_or_else(|| Error::Model("event-stream malformed header".into()))?;
    *cursor = end;
    Ok(value)
}

fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

