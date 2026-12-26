use super::event::{WhenEvent, WhenKind};
use super::fingerprint::{peek_fingerprint_after, FileFingerprint};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub event: WhenEvent,
    pub checkpoint: Option<FileFingerprint>,
}

fn terminal_observation(kind: WhenKind) -> Observation {
    Observation {
        event: WhenEvent::new(kind),
        checkpoint: None,
    }
}

pub fn peek(path: &Path, previous: Option<&FileFingerprint>) -> Observation {
    let Ok(first) = std::fs::metadata(path) else {
        return terminal_observation(WhenKind::Missing);
    };
    let current = peek_fingerprint_after(first);
    let Some(previous) = previous else {
        return Observation {
            event: WhenEvent::new(WhenKind::Baseline),
            checkpoint: Some(current),
        };
    };
    let event = peek_relation(previous, &current);
    Observation {
        event,
        checkpoint: Some(current),
    }
}

fn file_identity_changed(previous: &FileFingerprint, current: &FileFingerprint) -> bool {
    previous
        .file_key
        .as_ref()
        .zip(current.file_key.as_ref())
        .is_some_and(|(left, right)| left != right)
}

fn peek_relation(previous: &FileFingerprint, current: &FileFingerprint) -> WhenEvent {
    if file_identity_changed(previous, current) {
        return WhenEvent::new(WhenKind::Rotated);
    }
    let kind = if current.byte_len < previous.byte_len {
        WhenKind::Truncated
    } else if current.byte_len > previous.byte_len {
        WhenKind::Appended
    } else if current.modified_at != previous.modified_at {
        WhenKind::Touched
    } else {
        WhenKind::Unchanged
    };
    WhenEvent::new(kind)
}
