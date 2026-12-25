use crate::display::{Input, Step};
use canonical_core::live_view::display_block::{
    DisplayBlockKindV1, DisplayTurnBlockV1, DisplayTurnV1, LiveDisplayWindowV1,
};
use canonical_core::projection::{
    PayloadStorageV1, ProjectionLimitsV1, ProjectionPayloadStoreV1, TurnPresentationV1,
};
use canonical_core::types::Role;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_PROMPTS: usize = 64;
static NEXT_PROMPT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    Queued,
    Sending,
    Sent,
    Unconfirmed,
    Failed,
}

impl Delivery {
    fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued · sends after the prompt before it",
            Self::Sending => "Sending…",
            Self::Sent => "Sent · waiting for conversation",
            Self::Unconfirmed => "Delivery unconfirmed · check TTY",
            Self::Failed => "Message needs attention · check source report",
        }
    }
}

struct PromptEcho {
    id: u64,
    text: String,
    sent: String,
    digest: Option<String>,
    earliest: chrono::DateTime<chrono::Utc>,
    before: Option<(String, u64)>,
    delivery: Delivery,
}

impl PromptEcho {
    fn matches(&self, turn: &DisplayTurnV1) -> bool {
        let texts = turn.blocks.iter().filter_map(|block| match block {
            DisplayTurnBlockV1::Text { value, .. } => Some(value),
            _ => None,
        });
        let mut words = Vec::new();
        let mut inline = true;
        for value in texts {
            if self.digest.as_deref() == Some(value.digest.as_str()) {
                return true;
            }
            match &value.payload {
                PayloadStorageV1::Inline { value } => {
                    if let Some(text) = value.as_str() {
                        if same_words(text, &self.sent) {
                            return true;
                        }
                        words.push(text);
                    }
                }
                PayloadStorageV1::Handle { .. } => inline = false,
            }
        }
        inline && !words.is_empty() && same_words(&words.join("\n"), &self.sent)
    }
}

fn same_words(left: &str, right: &str) -> bool {
    let words = |text: &str| {
        text.replace("\x1b[200~", "")
            .replace("\x1b[201~", "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    words(left) == words(right)
}

#[derive(Default)]
pub(super) struct PromptEchoes {
    prompts: Vec<PromptEcho>,
    seen_users: BTreeSet<String>,
    tip: Option<(String, u64)>,
}

impl PromptEchoes {
    pub(super) fn push(&mut self, text: &str, sent: &str) -> u64 {
        if self.prompts.len() >= MAX_PROMPTS {
            if let Some(index) = self
                .prompts
                .iter()
                .position(|prompt| prompt.delivery == Delivery::Failed)
            {
                self.prompts.remove(index);
            }
        }
        let id = NEXT_PROMPT.fetch_add(1, Ordering::Relaxed);
        let digest = ProjectionPayloadStoreV1::new(ProjectionLimitsV1::default())
            .bind(&serde_json::json!(sent))
            .ok()
            .map(|value| value.digest);
        self.prompts.push(PromptEcho {
            id,
            text: text.to_owned(),
            sent: sent.to_owned(),
            digest,
            earliest: chrono::Utc::now(),
            before: self.tip.clone(),
            delivery: Delivery::Sending,
        });
        id
    }

    pub(super) fn settle(&mut self, id: u64, delivery: Delivery) {
        if let Some(prompt) = self.prompts.iter_mut().find(|prompt| prompt.id == id) {
            prompt.delivery = delivery;
        }
    }

    pub(super) fn refuse_unconfirmed(&mut self, id: u64) -> bool {
        let Some(prompt) = self.prompts.iter_mut()
            .find(|prompt| prompt.id == id && prompt.delivery == Delivery::Unconfirmed) else { return false; };
        prompt.delivery = Delivery::Failed;
        true
    }

    pub(super) fn remove(&mut self, id: u64) -> bool {
        let before = self.prompts.len();
        self.prompts.retain(|prompt| prompt.id != id);
        self.prompts.len() != before
    }

    pub(super) fn succeeded(&mut self, id: u64) {
        self.settle(id, Delivery::Sent);
        self.drop_undelivered(id.saturating_sub(1));
    }

    pub(super) fn drop_undelivered(&mut self, through: u64) -> bool {
        let before = self.prompts.len();
        self.prompts.retain(|prompt| {
            prompt.id > through
                || !matches!(prompt.delivery, Delivery::Failed | Delivery::Unconfirmed)
        });
        self.prompts.len() != before
    }

    pub(super) fn observe<K: canonical_core::source::SessionKey>(&mut self, window: &LiveDisplayWindowV1<K>) {
        for (ordinal, block) in window.blocks.iter().enumerate() {
            let DisplayBlockKindV1::Turn { turn } = &block.block else {
                continue;
            };
            if turn.role != Role::User
                || !turn.human_user
                || turn.presentation != TurnPresentationV1::Visible
            {
                continue;
            }
            if !self.seen_users.insert(block.id.as_str().to_owned()) {
                continue;
            }
            if let Some(index) = self.prompts.iter().position(|prompt| {
                !matches!(prompt.delivery, Delivery::Failed | Delivery::Queued)
                    && block.time.value.map_or_else(
                        || {
                            prompt.before.as_ref().is_some_and(|(generation, end)| {
                                generation == window.generation.as_str()
                                    && window.range.start_index + ordinal as u64 >= *end
                            })
                        },
                        |at| at.timestamp() >= prompt.earliest.timestamp(),
                    )
                    && prompt.matches(turn)
            }) {
                self.prompts.remove(index);
            }
        }
        self.tip = Some((
            window.generation.as_str().to_owned(),
            window.range.total_blocks,
        ));
    }

    pub(super) fn steps(&self) -> Vec<Step> {
        self.prompts
            .iter()
            .flat_map(|prompt| {
                let origin = format!("echo:{}", prompt.id);
                [
                    Step {
                        origin: origin.clone(),
                        input: Input::Entry(serde_json::json!({"type": "message", "message": {
                            "role": "user", "content": [{"type": "text", "text": crate::display::clean(&prompt.text)}]
                        }})),
                    },
                    Step {
                        origin,
                        input: Input::Signal(serde_json::json!({"type": "info", "message": prompt.delivery.label()})),
                    },
                ]
            })
            .collect()
    }
}
