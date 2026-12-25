use chrono::{DateTime, Utc};
use std::fs::Metadata;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFingerprint {
    pub byte_len: u64,
    pub file_key: Option<String>,
    pub modified_at: Option<DateTime<Utc>>,
}

pub(crate) fn file_key_from_metadata(metadata: &Metadata) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(format!("unix:{}:{}", metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        None
    }
}

pub(crate) fn modified_at_from_metadata(metadata: &Metadata) -> Option<DateTime<Utc>> {
    metadata.modified().ok().map(DateTime::<Utc>::from)
}

pub(crate) fn peek_fingerprint_after(first: Metadata) -> FileFingerprint {
    FileFingerprint {
        byte_len: first.len(),
        file_key: file_key_from_metadata(&first),
        modified_at: modified_at_from_metadata(&first),
    }
}
