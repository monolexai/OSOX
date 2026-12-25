use canonical_core::live_view::display_wire::{
    verify_display_descriptor_payload, DisplayPayloadChunkV1,
    DisplayPayloadRequestV1,
};
use canonical_core::projection::{BoundedPayloadV1, PayloadStorageV1};
use std::collections::BTreeMap;

pub(crate) const DEFAULT_MAX_HYDRATED_PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;
const PAYLOAD_CHUNK_BYTES: u32 = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DisplayLimits {
    pub payload_chunk_bytes: u32,
    pub max_hydrated_payload_bytes: u64,
}

impl Default for DisplayLimits {
    fn default() -> Self {
        Self {
            payload_chunk_bytes: PAYLOAD_CHUNK_BYTES,
            max_hydrated_payload_bytes: DEFAULT_MAX_HYDRATED_PAYLOAD_BYTES,
        }
    }
}

#[derive(Debug)]
struct PayloadBuffer {
    expected_length: u64,
    bytes: Vec<u8>,
    complete: bool,
}

#[derive(Debug, Default)]
pub(super) struct PayloadCache {
    owners: BTreeMap<String, String>,
    descriptors: BTreeMap<String, BoundedPayloadV1>,
    buffers: BTreeMap<String, PayloadBuffer>,
    total_bytes: u64,
}

#[derive(Debug)]
pub(super) enum PayloadRender<'a> {
    Inline(&'a serde_json::Value),
    Ready(&'a [u8]),
    Deferred {
        total: u64,
        request: Option<DisplayPayloadRequestV1>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PayloadChunkDisposition {
    Progress,
    Complete,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PayloadChunkError {
    StaleOwner,
    UnknownDigest,
    OffsetMismatch,
    PayloadOverrun,
    CacheLimit,
    AlreadyComplete,
    Verification(String),
}

impl std::fmt::Display for PayloadChunkError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StaleOwner => formatter.write_str("payload chunk belongs to a stale owner"),
            Self::UnknownDigest => formatter.write_str("payload chunk digest is not accepted"),
            Self::OffsetMismatch => formatter.write_str("payload chunk offset is not contiguous"),
            Self::PayloadOverrun => formatter.write_str("payload chunk exceeds declared length"),
            Self::CacheLimit => formatter.write_str("hydrated payload cache limit reached"),
            Self::AlreadyComplete => formatter.write_str("payload is already complete"),
            Self::Verification(error) => write!(formatter, "payload verification failed: {error}"),
        }
    }
}

impl std::error::Error for PayloadChunkError {}

impl PayloadCache {
    pub(super) fn retarget<'a>(&mut self, reads: impl IntoIterator<Item = &'a super::reading::ReadDisplayWindow>) {
        self.owners.clear();
        self.descriptors.clear();
        for read in reads {
            for (digest, payload) in read.payloads().iter()
                .filter(|(_, payload)| matches!(&payload.payload, PayloadStorageV1::Handle { .. })) {
                self.owners.insert(digest.clone(), read.owner_token().to_string());
                self.descriptors.insert(digest.clone(), payload.clone());
            }
        }
        self.buffers.retain(|digest, buffer| {
            self.descriptors
                .get(digest)
                .is_some_and(|payload| payload.byte_len == buffer.expected_length)
        });
        self.total_bytes = self.buffers.values().fold(0u64, |total, buffer| {
            total.saturating_add(buffer.bytes.len() as u64)
        });
    }

    pub(super) fn render<'a>(
        &'a self,
        payload: &'a BoundedPayloadV1,
        expanded: bool,
        chunk_limit: u32,
    ) -> PayloadRender<'a> {
        match &payload.payload {
            PayloadStorageV1::Inline { value } => PayloadRender::Inline(value),
            PayloadStorageV1::Handle { .. } => {
                let buffer = self.buffers.get(&payload.digest);
                if let Some(buffer) = buffer.filter(|buffer| buffer.complete && expanded) {
                    return PayloadRender::Ready(&buffer.bytes);
                }
                let received = buffer.map_or(0, |buffer| buffer.bytes.len() as u64);
                let request = expanded.then(|| DisplayPayloadRequestV1 {
                    owner_token: self.owners.get(&payload.digest).cloned().unwrap_or_default(),
                    digest: payload.digest.clone(),
                    offset: received,
                    limit: chunk_limit,
                });
                PayloadRender::Deferred {
                    total: payload.byte_len,
                    request,
                }
            }
        }
    }

    pub(super) fn accept_chunk(
        &mut self,
        chunk: DisplayPayloadChunkV1,
        max_total_bytes: u64,
    ) -> Result<PayloadChunkDisposition, PayloadChunkError> {
        let Some(owner) = self.owners.get(&chunk.digest) else {
            return Err(if self.owners.values().any(|owner| *owner == chunk.owner_token) {
                PayloadChunkError::UnknownDigest
            } else {
                PayloadChunkError::StaleOwner
            });
        };
        if *owner != chunk.owner_token {
            return Err(PayloadChunkError::StaleOwner);
        }
        let Some(descriptor) = self.descriptors.get(&chunk.digest).cloned() else {
            return Err(PayloadChunkError::UnknownDigest);
        };
        let previous = self.buffers.get(&chunk.digest);
        if previous.is_some_and(|buffer| buffer.complete) {
            return Err(PayloadChunkError::AlreadyComplete);
        }
        let expected_offset = previous.map_or(0, |buffer| buffer.bytes.len() as u64);
        if chunk.offset != expected_offset {
            return Err(PayloadChunkError::OffsetMismatch);
        }
        expected_offset
            .checked_add(chunk.bytes.len() as u64)
            .ok_or(PayloadChunkError::PayloadOverrun)?;
        let next_total_bytes = self
            .total_bytes
            .checked_add(chunk.bytes.len() as u64)
            .ok_or(PayloadChunkError::CacheLimit)?;
        if next_total_bytes > max_total_bytes {
            return Err(PayloadChunkError::CacheLimit);
        }

        let digest = chunk.digest;
        let existed = self.buffers.contains_key(&digest);
        let verification_error = {
            let buffer = self
                .buffers
                .entry(digest.clone())
                .or_insert_with(|| PayloadBuffer {
                    expected_length: descriptor.byte_len,
                    bytes: Vec::new(),
                    complete: false,
                });
            let prior_length = buffer.bytes.len();
            buffer.bytes.extend_from_slice(&chunk.bytes);
            if chunk.complete {
                if let Err(error) = verify_display_descriptor_payload(&descriptor, &buffer.bytes) {
                    buffer.bytes.truncate(prior_length);
                    Some(error.to_string())
                } else {
                    buffer.complete = true;
                    None
                }
            } else {
                None
            }
        };
        if let Some(error) = verification_error {
            if !existed {
                self.buffers.remove(&digest);
            }
            return Err(PayloadChunkError::Verification(error));
        }
        self.total_bytes = next_total_bytes;
        Ok(if chunk.complete {
            PayloadChunkDisposition::Complete
        } else {
            PayloadChunkDisposition::Progress
        })
    }
}
