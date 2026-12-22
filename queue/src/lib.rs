use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueueMode {
    #[serde(rename = "all")]
    All,
    #[default]
    #[serde(rename = "one-at-a-time")]
    OneAtATime,
}

impl QueueMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::OneAtATime => "one-at-a-time",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "all" => Some(Self::All),
            "one-at-a-time" => Some(Self::OneAtATime),
            _ => None,
        }
    }

    #[must_use]
    pub const fn take(self, pending: usize) -> usize {
        match self {
            Self::All => pending,
            Self::OneAtATime => {
                if pending == 0 {
                    0
                } else {
                    1
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Steering,
    FollowUp,
}

pub mod limits {
    pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
    pub const MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Occupancy {
    pub text_bytes: usize,
    pub image_bytes: usize,
}

pub const QUEUE_FULL: &str = "pending message queue limit exceeded";

impl Occupancy {
    pub fn admit(&self, text_bytes: usize, image_bytes: usize) -> Result<(), &'static str> {
        if text_bytes > limits::MAX_TEXT_BYTES.saturating_sub(self.text_bytes)
            || image_bytes > limits::MAX_IMAGE_BYTES.saturating_sub(self.image_bytes)
        {
            return Err(QUEUE_FULL);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boundary {
    AfterTools,
    Turn,
}

#[must_use]
pub fn steering_text(text: &str, boundary: Boundary) -> String {
    match boundary {
        Boundary::AfterTools => format!(
            "The user sent a message while you were working:\n<user_query>\n{text}\n</user_query>\nPlease take this into account as you continue your work."
        ),
        Boundary::Turn => text.to_owned(),
    }
}

#[must_use]
pub fn interjection_query(text: &str) -> Option<&str> {
    let start_tag = "<user_query>\n";
    let end_tag = "\n</user_query>";
    let start = text.find(start_tag)? + start_tag.len();
    let end = text[start..].find(end_tag)? + start;
    Some(&text[start..end])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterResponse {
    Continue,
    Settle,
}

#[must_use]
pub const fn after_response(steering_pending: usize) -> AfterResponse {
    if steering_pending > 0 {
        AfterResponse::Continue
    } else {
        AfterResponse::Settle
    }
}

#[must_use]
pub const fn starts_operation_when_idle(kind: Kind) -> bool {
    matches!(kind, Kind::FollowUp)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub text: String,
    #[serde(default)]
    pub images: Vec<Value>,
}

#[must_use]
pub fn snapshot(steering: &[&str], follow_up: &[&str], revision: u64) -> Value {
    json!({"steering":steering,"followUp":follow_up,"queueRevision":revision})
}

#[must_use]
pub fn cleared(steering: &[Draft], follow_up: &[Draft], revision: u64) -> Value {
    let texts = |drafts: &[Draft]| drafts.iter().map(|d| d.text.clone()).collect::<Vec<_>>();
    let images = |drafts: &[Draft]| drafts.iter().map(|d| d.images.clone()).collect::<Vec<_>>();
    let mut receipt = json!({
        "steering": texts(steering),
        "followUp": texts(follow_up),
        "queueRevision": revision,
    });
    if steering.iter().chain(follow_up).any(|d| !d.images.is_empty()) {
        receipt["steeringImages"] = json!(images(steering));
        receipt["followUpImages"] = json!(images(follow_up));
    }
    receipt
}

