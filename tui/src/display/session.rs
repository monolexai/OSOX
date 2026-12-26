use super::conversation::{translate, Translation};
use super::payload::{DisplayLimits, PayloadCache, PayloadChunkDisposition, PayloadChunkError};
use canonical_core::live_view::display_wire::DisplayPayloadChunkV1;
use canonical_core::source::CanonicalSessionKeyOpenV1 as CanonicalSessionKeyV1;
use super::reading::{ReadDisplayWindow, read_source_display};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn accept_source_display(
    selector: Option<&str>,
    value: &serde_json::Value,
) -> Result<ReadDisplayWindow, String> {
    read_source_display(selector,value)
}

#[derive(Debug)]
pub(crate) enum DisplaySessionError {
    Decode(String),
    SessionMismatch,
}

impl std::fmt::Display for DisplaySessionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decode(error) => write!(formatter, "display candidate refused: {error}"),
            Self::SessionMismatch => {
                formatter.write_str("accepted display candidate changed exact session identity")
            }
        }
    }
}

impl std::error::Error for DisplaySessionError {}

#[derive(Debug)]
pub(crate) struct DisplaySession {
    expected: CanonicalSessionKeyV1,
    limits: DisplayLimits,
    accepted: Option<ReadDisplayWindow>,
    pages: Vec<ReadDisplayWindow>,
    more_before: bool,
    more_after: bool,
    payloads: PayloadCache,
    refused: BTreeMap<String, String>,
    changes: u64,
}

impl DisplaySession {
    pub(crate) fn new(expected: impl Into<CanonicalSessionKeyV1>, limits: DisplayLimits) -> Self {
        Self {
            expected:expected.into(),
            limits,
            accepted: None,
            pages: Vec::new(),
            more_before: false,
            more_after: false,
            payloads: PayloadCache::default(),
            refused: BTreeMap::new(),
            changes: 0,
        }
    }

    pub(crate) fn has_pages(&self) -> bool {
        !self.pages.is_empty()
    }

    pub(crate) fn more_before(&self) -> bool {
        self.more_before
    }

    pub(crate) fn more_after(&self) -> bool {
        self.more_after
    }

    pub(crate) fn add_page(&mut self, page: impl Into<ReadDisplayWindow>, answer: &serde_json::Value) -> Result<(), DisplaySessionError> {
        let page = page.into();
        let source = &page.window().session;
        if source.provider != self.expected.provider || source.flavor != self.expected.flavor || source.native_id != self.expected.native_id {
            return Err(DisplaySessionError::SessionMismatch);
        }
        let says = |name: &str| answer[name].as_bool().unwrap_or(false);
        if says("first") {
            self.pages.clear();
        }
        self.pages.insert(if says("behind") { self.pages.len() } else { 0 }, page);
        self.more_before = says("more");
        self.more_after = says("later") && !self.pages_reach_the_end();
        self.pages_changed();
        Ok(())
    }

    pub(crate) fn leave_pages(&mut self) {
        self.pages.clear();
        self.more_before = false;
        self.more_after = false;
        self.pages_changed();
    }

    fn pages_changed(&mut self) {
        self.payloads.retarget(self.pages.iter().chain(self.accepted.iter()));
        self.changes = self.changes.wrapping_add(1);
    }

    fn pages_reach_the_end(&self) -> bool {
        let end = self.accepted_window().and_then(|window| window.blocks.first()).map(|block| &block.id);
        self.pages.last().is_some_and(|page| page.window().blocks.iter().any(|block| Some(&block.id) == end))
    }

    pub(crate) fn blocks_back_from(&self, message: &str) -> Vec<&str> {
        let mut blocks: Vec<_> = self.pages.iter().chain(self.accepted.iter().filter(|_| !self.more_after))
            .flat_map(|page| &page.window().blocks).collect();
        blocks.truncate(blocks.iter().position(|block| block.source_item_id.as_str() == message).map_or(0, |at| at + 1));
        blocks.iter().rev().map(|block| block.id.as_str()).collect()
    }

    pub(crate) fn expected(&self) -> &CanonicalSessionKeyV1 {
        &self.expected
    }

    pub(crate) fn has_v2_window(&self) -> bool {
        self.accepted.as_ref().is_some_and(|read|read.wire().schema=="monolex.display-window-wire.v2")
    }

    pub(crate) fn accepted_window(&self) -> Option<&canonical_core::live_view::display_block::LiveDisplayWindowV1<CanonicalSessionKeyV1>> {
        self.accepted.as_ref().map(ReadDisplayWindow::window)
    }

    pub(crate) fn local_conversation_omissions(&self) -> u64 {
        self.accepted.as_ref().map_or(0, ReadDisplayWindow::local_conversation_omissions)
    }

    pub(crate) fn local_state_omissions(&self) -> u64 {
        self.accepted.as_ref().map_or(0, ReadDisplayWindow::local_state_omissions)
    }

    pub(crate) fn changes(&self) -> u64 {
        self.changes
    }

    pub(crate) fn conversation(&self, thoughts: bool, cwd: &str) -> Option<Translation> {
        self.accepted.as_ref().map(|read| {
            if self.pages.is_empty() {
                return translate(read.window(), &self.payloads, self.limits.payload_chunk_bytes, thoughts, cwd, &self.refused,
                    read.partial_cards(), read.partial(), read.wire().schema=="monolex.display-window-wire.v2");
            }
            let (window, partial_cards, partial) = joined(&self.pages, read, self.more_before, self.more_after);
            translate(&window, &self.payloads, self.limits.payload_chunk_bytes, thoughts, cwd, &self.refused,
                &partial_cards, &partial, read.wire().schema=="monolex.display-window-wire.v2")
        })
    }

    pub(crate) fn commit(
        &mut self,
        next: impl Into<ReadDisplayWindow>,
    ) -> Result<(), DisplaySessionError> {
        let next = next.into();
        let source = &next.window().session;
        if source.provider != self.expected.provider || source.flavor != self.expected.flavor || source.native_id != self.expected.native_id {
            return Err(DisplaySessionError::SessionMismatch);
        }
        let mut identical_refresh = false;
        if let Some(previous) = self.accepted.as_ref() {
            if previous.owner_token() == next.owner_token() {
                let previous_wire = serde_json::to_vec(previous.wire())
                    .map_err(|error| DisplaySessionError::Decode(error.to_string()))?;
                let next_wire = serde_json::to_vec(next.wire())
                    .map_err(|error| DisplaySessionError::Decode(error.to_string()))?;
                identical_refresh = previous_wire == next_wire && previous.partial_cards() == next.partial_cards()
                    && previous.partial() == next.partial()
                    && previous.local_conversation_omissions() == next.local_conversation_omissions();
            }
        }

        self.payloads.retarget(self.pages.iter().chain(std::iter::once(&next)));
        self.accepted = Some(next);
        if !identical_refresh {
            self.refused.clear();
            self.changes = self.changes.wrapping_add(1);
        }

        Ok(())
    }

    pub(crate) fn accept_payload_chunk(
        &mut self,
        chunk: DisplayPayloadChunkV1,
    ) -> Result<PayloadChunkDisposition, PayloadChunkError> {
        let disposition = self
            .payloads
            .accept_chunk(chunk, self.limits.max_hydrated_payload_bytes)?;
        self.changes = self.changes.wrapping_add(1);
        Ok(disposition)
    }

    pub(crate) fn refuse_payload(&mut self, digest: &str, reason: String) {
        self.refused.insert(digest.to_owned(), reason);
        self.changes = self.changes.wrapping_add(1);
    }
}

fn joined(pages: &[ReadDisplayWindow], tail: &ReadDisplayWindow, more_before: bool, more_after: bool)
    -> (canonical_core::live_view::display_block::LiveDisplayWindowV1<CanonicalSessionKeyV1>, BTreeSet<String>, serde_json::Value) {
    let mut window = tail.window().clone();
    if more_after {
        window.blocks.clear();
        window.tool_cards.clear();
    }
    let mut shown: BTreeSet<String> = window.blocks.iter().map(|block| block.id.as_str().to_owned()).collect();
    let mut carded: BTreeSet<String> = window.tool_cards.iter().map(|card| card.id.as_str().to_owned()).collect();
    let mut blocks = Vec::new();
    let mut cards = Vec::new();
    let mut partial_cards = tail.partial_cards().clone();
    let tail_first = window.blocks.first().map(|block| block.id.as_str().to_owned());
    for page in pages.iter().rev() {
        let earlier: Vec<_> = page.window().blocks.iter()
            .take_while(|block| Some(block.id.as_str()) != tail_first.as_deref())
            .filter(|block| shown.insert(block.id.as_str().to_owned())).cloned().collect();
        blocks.splice(0..0, earlier);
        let earlier_cards: Vec<_> = page.window().tool_cards.iter().filter(|card| carded.insert(card.id.as_str().to_owned())).cloned().collect();
        cards.splice(0..0, earlier_cards);
        partial_cards.extend(page.partial_cards().iter().cloned());
    }
    blocks.append(&mut window.blocks);
    cards.append(&mut window.tool_cards);
    window.blocks = blocks;
    window.tool_cards = cards;
    window.range.start_index = u64::from(more_before);
    window.range.has_older = more_before;
    window.range.has_newer = more_after;
    let mut partial = tail.partial().clone();
    if partial.is_object() {
        for name in ["turns", "tool_cards", "records"] {
            let mut rows: Vec<serde_json::Value> = pages.iter()
                .flat_map(|page| page.partial()[name].as_array().cloned().unwrap_or_default()).collect();
            rows.extend(tail.partial()[name].as_array().cloned().unwrap_or_default());
            partial[name] = serde_json::Value::Array(rows);
        }
    }
    (window, partial_cards, partial)
}
