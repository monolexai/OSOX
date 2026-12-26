use super::{messages, status, usage::ParsedUsage, Transcript};
use ox_protocol::ui::MessageEndPayload;
use serde_json::{json, Value};
use std::hash::{Hash, Hasher};

const BLOCKS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PathEnd {
    Root,
    Leaf(String),
}

impl PathEnd {
    pub(crate) fn of(leaf: Option<&str>) -> Self {
        leaf.map_or(Self::Root, |leaf| Self::Leaf(leaf.to_owned()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    User(u64),
    Assistant {
        text: u64,
        thinking: u64,
        stop: Option<String>,
        tools: Vec<String>,
    },
    ToolStart(String),
    ToolEnd(String),
    Compaction(u64),
    BranchSummary(u64),
    Custom(u64),
    Bash(u64),
}

#[derive(Debug, Default)]
pub(crate) struct LiveRecord {
    blocks: Vec<Block>,
    counted: Vec<bool>,
    stopped: bool,
}

fn fingerprint(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

fn visible(block: &Block) -> bool {
    let empty = fingerprint("");
    !matches!(block, Block::Assistant { text, thinking, stop: None, tools }
        if *text == empty && *thinking == empty && tools.is_empty())
}

impl LiveRecord {
    fn push(&mut self, block: Block) {
        if self.blocks.len() >= BLOCKS {
            self.stopped = true;
            return;
        }
        self.blocks.push(block);
    }

    pub(super) fn user(&mut self, text: &str) {
        self.push(Block::User(fingerprint(text)));
    }

    pub(super) fn assistant(&mut self, text: &str, thinking: &str, stop: Option<String>, counted: bool) {
        self.push(Block::Assistant {
            text: fingerprint(text),
            thinking: fingerprint(thinking),
            stop,
            tools: Vec::new(),
        });
        self.counted.push(counted);
    }

    pub(super) fn tool_start(&mut self, id: &str) {
        let answer = self
            .blocks
            .iter_mut()
            .rev()
            .find(|block| !matches!(block, Block::ToolEnd(_)));
        match answer {
            Some(Block::Assistant { tools, .. }) => tools.push(id.to_owned()),
            _ => self.push(Block::ToolStart(id.to_owned())),
        }
    }

    pub(super) fn tool_end(&mut self, id: &str) {
        self.push(Block::ToolEnd(id.to_owned()));
    }

    pub(super) fn compaction(&mut self, summary: &str) {
        self.push(Block::Compaction(fingerprint(summary)));
    }

    pub(super) fn branch_summary(&mut self, summary: &str) {
        self.push(Block::BranchSummary(fingerprint(summary)));
    }

    pub(super) fn custom(&mut self, custom_type: &str, content: &str) {
        self.push(Block::Custom(fingerprint(&format!("{custom_type}\n{content}"))));
    }

    pub(super) fn bash(&mut self, command: &str) {
        self.push(Block::Bash(fingerprint(command)));
    }
}

struct Expected {
    blocks: Vec<Block>,
    from: Vec<usize>,
    usage: Vec<Option<ParsedUsage>>,
}

fn expected(entries: &[&Value]) -> Expected {
    let mut read = Expected { blocks: Vec::new(), from: Vec::new(), usage: Vec::new() };
    for (index, node) in entries.iter().enumerate() {
        expect_entry(node.get("entry").unwrap_or(node), &mut read);
        read.from.resize(read.blocks.len(), index);
    }
    read
}

fn expect_entry(entry: &Value, read: &mut Expected) {
    let summary = |value: &Value| fingerprint(value["summary"].as_str().unwrap_or(""));
    match entry["type"].as_str().unwrap_or("") {
        "compaction" => read.blocks.push(Block::Compaction(summary(entry))),
        "branch_summary" => read.blocks.push(Block::BranchSummary(summary(entry))),
        "custom_message" if entry["display"] != false => read.blocks.push(Block::Custom(fingerprint(&format!(
            "{}\n{}",
            entry["customType"].as_str().unwrap_or("custom"),
            super::content_text_value(entry.get("content"))
        )))),
        "message" => {
            let message = &entry["message"];
            match message["role"].as_str().unwrap_or("") {
                "bashExecution" => read.blocks.push(Block::Bash(fingerprint(message["command"].as_str().unwrap_or("")))),
                "toolResult" => read.blocks.push(Block::ToolEnd(message["toolCallId"].as_str().unwrap_or("").to_owned())),
                "compactionSummary" => read.blocks.push(Block::Compaction(summary(message))),
                "branchSummary" => read.blocks.push(Block::BranchSummary(summary(message))),
                "user" => {
                    let text = messages::user_display_of(&json!({"message": message}));
                    if !text.is_empty() {
                        read.blocks.push(Block::User(fingerprint(&text)));
                    }
                }
                "assistant" => {
                    let event = json!({"message": message});
                    let payload = MessageEndPayload::from_value(&event);
                    let (thinking, text) = messages::parts_of(&event);
                    let tools = message["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|item| item["type"] == "toolCall")
                        .map(|item| item["id"].as_str().unwrap_or("").to_owned())
                        .collect();
                    read.blocks.push(Block::Assistant {
                        text: fingerprint(&text),
                        thinking: fingerprint(&thinking),
                        stop: status::stop_line(&event, &payload),
                        tools,
                    });
                    read.usage.push(payload.usage.as_ref().map(ParsedUsage::from));
                }
                _ => {}
            }
        }
        _ => {}
    }
}

impl Transcript {
    pub(crate) fn live_painted(&mut self, entries: &[&Value]) -> Option<usize> {
        if self.live.stopped {
            return None;
        }
        let expected = expected(entries);
        let (mut next, mut answer, mut owed) = (0, 0, Vec::new());
        let mut counted = self.live.counted.iter().copied();
        for block in &self.live.blocks {
            let carried = matches!(block, Block::Assistant { .. }).then(|| counted.next().unwrap_or(true));
            loop {
                let wanted = expected.blocks.get(next);
                if wanted == Some(block) {
                    if let Some(carried) = carried {
                        if !carried {
                            owed.push(answer);
                        }
                        answer += 1;
                    }
                    next += 1;
                    break;
                }
                if carried == Some(false) && !visible(block) {
                    break;
                }
                match wanted {
                    Some(entry) if !visible(entry) => {
                        owed.push(answer);
                        answer += 1;
                        next += 1;
                    }
                    _ => return None,
                }
            }
        }
        let last = expected.usage.len().checked_sub(1);
        for index in owed {
            if let Some(usage) = &expected.usage[index] {
                self.add_usage(usage, Some(index) == last);
                if Some(index) == last {
                    self.observe_context_usage(usage);
                }
            }
        }
        Some(next.checked_sub(1).map_or(0, |block| expected.from[block] + 1))
    }

    pub(crate) fn forget_live(&mut self) {
        self.live = LiveRecord::default();
    }
}

