use super::Transcript;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) struct BoundCardReplacement {
    id: String,
    painter: Box<Transcript>,
    summary: Option<BoundSummary>,
}

enum BoundSummary { Compaction(usize, String), Branch(usize, String) }

pub(super) struct BoundRows {
    width: usize,
    rows: Vec<usize>,
    start: usize,
    end: usize,
}

impl BoundCardReplacement {
    pub(crate) fn id(&self) -> &str { &self.id }
}

fn move_entry<T>(source: &mut HashMap<String, T>, target: &mut HashMap<String, T>, id: &str) {
    if let Some(value) = source.remove(id) { target.insert(id.to_owned(), value); }
    else { target.remove(id); }
}

pub(super) fn same_except(old: &Value, next: &Value, ignored: &[&str]) -> bool {
    let (Some(old), Some(next)) = (old.as_object(), next.as_object()) else { return false; };
    old.iter().all(|(key, value)| ignored.contains(&key.as_str()) || next.get(key) == Some(value))
        && next.keys().all(|key| ignored.contains(&key.as_str()) || old.contains_key(key))
}

pub(crate) fn target(signal: &Value) -> Option<String> {
    let (field, prefix) = match signal["type"].as_str()? {
        "tool_execution_end" => ("toolCallId", ""),
        "presentation_card" => ("id", "__observation_"),
        _ => return None,
    };
    let id = signal[field].as_str().filter(|id| !id.is_empty() && id.len() <= 1024)?;
    Some(format!("{prefix}{id}"))
}

impl Transcript {
    pub(super) fn capture_bound_rows(&self, start: usize, end: usize) -> Option<BoundRows> {
        let offsets = self.row_offsets.borrow();
        offsets.width.filter(|_| offsets.rows.len() == self.lines.len() + 1)
            .map(|width| BoundRows { width, rows: offsets.rows.clone(), start, end })
    }

    pub(super) fn restore_bound_rows(&mut self, cached: Option<BoundRows>, start: usize, end: usize) {
        let Some(cached) = cached else { return; };
        let mut rows = cached.rows[..=cached.start].to_vec();
        let mut total = cached.rows[cached.start];
        for line in start..end { total += self.layout_line_shared(line, cached.width).len(); rows.push(total); }
        let previous = cached.rows[cached.end];
        rows.extend(cached.rows[cached.end + 1..].iter().map(|row| total + row - previous));
        debug_assert_eq!(rows.len(), self.lines.len() + 1);
        let offsets = self.row_offsets.get_mut(); offsets.width = Some(cached.width); offsets.rows = rows;
    }

    pub(crate) fn prepare_bound_card(&self, old: &Value, next: &Value) -> Option<BoundCardReplacement> {
        self.prepare_bound_card_inner(old, next, None)
    }

    pub(crate) fn prepare_bound_call(&self, old_start: &Value, next_start: &Value,
        old_end: &Value, next_end: &Value) -> Option<BoundCardReplacement> {
        let label_normalization = self.card_snapshots.get(old_end["toolCallId"].as_str()?)
            .is_some_and(|snapshot| snapshot.family() == lib_presentation::cards::Family::Tool)
            && old_start["toolName"].as_str().zip(next_start["toolName"].as_str())
                .is_some_and(|(old, next)| old.eq_ignore_ascii_case(next));
        if old_start["type"] != "tool_execution_start" || next_start["type"] != "tool_execution_start"
            || old_start["toolCallId"] != old_end["toolCallId"] || next_start["toolCallId"] != next_end["toolCallId"]
            || !same_except(old_start, next_start, if label_normalization { &["args", "toolName"] } else { &["args"] }) { return None; }
        self.prepare_bound_card_inner(old_end, next_end, Some(next_start))
    }

    fn prepare_bound_card_inner(&self, old: &Value, next: &Value, start: Option<&Value>) -> Option<BoundCardReplacement> {
        use crate::ui::card_design::Body;
        let id = target(old)?;
        if target(next).as_ref() != Some(&id) || old["type"] != next["type"] { return None; }
        let before = self.card_snapshots.get(&id)?;
        if matches!(before.body, Body::Observation(_) | Body::Execution { user: true, .. }) { return None; }
        self.tool_spans.get(&id)?;
        let mut painter = Box::new(Transcript::default());
        painter.take_look(self);
        painter.cwd.clone_from(&self.cwd);
        for (key, snapshot) in &self.card_snapshots {
            if matches!(&snapshot.body, Body::Structured {diagnostics:Some(association),..}
                if association.inline && association.tool_call_id.as_deref()==Some(id.as_str())) {
                if self.tool_spans.contains_key(key) {return None;}
                painter.card_snapshots.insert(key.clone(), snapshot.clone());
            }
        }
        if start.is_none() { painter.card_snapshots.insert(id.clone(), before.clone()); }
        painter.card_expansion.insert((None, id.clone()), self.card_expanded(&id));
        if let Some(value) = self.tool_args.get(&id) { painter.tool_args.insert(id.clone(), value.clone()); }
        if let Some(value) = self.tool_names.get(&id) { painter.tool_names.insert(id.clone(), value.clone()); }
        if let Some(header) = self.tool_full.get(&id).and_then(|full| full.first()).filter(|_| start.is_none()) {
            painter.tool_full.insert(id.clone(), vec![header.clone()]);
        }
        match next["type"].as_str()? {
            "tool_execution_end" => {
                let label_normalization = start.is_some() && before.family() == lib_presentation::cards::Family::Tool
                    && old["toolName"].as_str().zip(next["toolName"].as_str()).is_some_and(|(old, next)| old.eq_ignore_ascii_case(next));
                let ignored = if label_normalization { &[
                    "result", "cardCompleteness", "cardCompletenessReason", "cardSourceAvailable", "toolName"][..]
                } else { &["result", "cardCompleteness", "cardCompletenessReason", "cardSourceAvailable"][..] };
                if !same_except(old, next, ignored)
                    || !next.as_object()?.contains_key("result") { return None; }
                if let Some(start) = start {
                    painter.paint_tool(&ox_protocol::ui::ToolEndPayload::from_value(start), false);
                }
                let tool = ox_protocol::ui::ToolEndPayload::from_value(next);
                if tool.result_is_error != ox_protocol::ui::ToolEndPayload::from_value(old).result_is_error { return None; }
                painter.paint_tool(&tool, true);
            }
            "presentation_card" => painter.observation_card(next),
            _ => return None,
        }
        let snapshot = painter.card_snapshots.get(&id)?;
        if start.is_none() && snapshot.family() != before.family() || painter.tool_spans.len() != 1 { return None; }
        if matches!(snapshot.body, Body::Observation(_) | Body::Execution { user: true, .. }) { return None; }
        if next["type"] == "tool_execution_end" && snapshot.state != before.state { return None; }
        let (start, end) = *painter.tool_spans.get(&id)?;
        if start >= end || end != painter.lines.len() { return None; }
        Some(BoundCardReplacement { id, painter, summary: None })
    }

    pub(crate) fn prepare_bound_summary(&self, origin: &str, old: &Value, next: &Value) -> Option<BoundCardReplacement> {
        use crate::ui::card_design::{Body, CardSnapshot};
        if !matches!(old["type"].as_str(), Some("compaction" | "branch_summary" | "handoff"))
            || !same_except(old, next, &["summary"]) { return None; }
        let (old_text, text) = (old["summary"].as_str()?, next["summary"].as_str()?);
        let mut cards = self.card_snapshots.iter().filter(|(id, snapshot)|
            snapshot.family() == lib_presentation::cards::Family::Divider
                && self.card_origins.get(*id).is_some_and(|value| value == origin));
        let (id, before) = cards.next()?; if cards.next().is_some() { return None; }
        self.tool_spans.get(id)?;
        let Body::Structured { source, .. } = &before.body else { return None; };
        let compaction = self.compaction_cards.iter().enumerate()
            .find(|(index, _)| format!("__summary_compaction_{index}") == *id);
        let old_detail = compaction.map(|(_, card)|
            super::regions::compaction_detail(old_text, card.tokens_before, &card.facts).1)
            .unwrap_or_else(|| old_text.to_owned());
        let new_detail = compaction.map(|(_, card)|
            super::regions::compaction_detail(text, card.tokens_before, &card.facts).1)
            .unwrap_or_else(|| text.to_owned());
        if CardSnapshot::source(Some(source), &old_detail).text() != source.text() { return None; }
        let mut snapshot = (**before).clone();
        let Body::Structured { source, .. } = &mut snapshot.body else { unreachable!() };
        *source = CardSnapshot::source(Some(source), &new_detail);
        let mut painter = Box::new(Transcript::default()); painter.take_look(self); painter.cwd.clone_from(&self.cwd);
        painter.card_origins.insert(id.clone(), origin.into());
        painter.card_expansion.insert(self.card_fold_identity(id), self.card_expanded(id));
        painter.card_snapshots.insert(id.clone(), std::sync::Arc::new(snapshot));
        let (full, summary) = if old["type"] == "compaction" {
            let (index, card) = compaction?;
            let (title, detail) = super::regions::compaction_detail(text, card.tokens_before, &card.facts);
            (vec![title, detail], Some(BoundSummary::Compaction(index, text.into())))
        } else if let Some((index, _)) = self.branch_cards.iter().enumerate().find(|(index, _)| format!("__summary_branch_{index}") == *id) {
            (vec!["Branch summarized".into(), text.into()], Some(BoundSummary::Branch(index, text.into())))
        } else { (vec![], None) };
        let lines = if summary.is_some() {
            painter.compaction_layout(id, &full[0], &full[1])
        } else { painter.tool_layout(id, &full) };
        if lines.is_empty() { return None; }
        painter.append_layout_lines(lines); painter.tool_full.insert(id.clone(), full);
        painter.tool_spans.insert(id.clone(), (0, painter.lines.len()));
        Some(BoundCardReplacement { id: id.clone(), painter, summary })
    }

    pub(crate) fn apply_bound_card(&mut self, replacement: BoundCardReplacement) {
        let BoundCardReplacement { id, mut painter, summary } = replacement;
        let (from, end) = painter.tool_spans[&id];
        let lines = painter.lines[from..end].to_vec();
        let prefixes: Vec<_> = painter.line_prefixes.range(from..end)
            .map(|(line, prefix)| (*line - from, prefix.clone())).collect();
        let mut span = self.tool_spans.get(&id).copied();
        assert!(span.is_some(), "prepared card still belongs to the same transcript");
        let (old_start, old_end) = span.unwrap();
        let indexed = self.capture_bound_rows(old_start, old_end);
        self.replace_span(&mut span, lines);
        let (start, end) = span.expect("a prepared card has nonempty rows");
        for (offset, prefix) in prefixes { self.line_prefixes.insert(start + offset, prefix); }
        self.tool_spans.insert(id.clone(), (start, end));
        match summary {
            Some(BoundSummary::Compaction(index, summary)) => { self.compaction_cards[index].summary = summary; self.compaction_cards[index].span = Some((start, end)); }
            Some(BoundSummary::Branch(index, summary)) => { self.branch_cards[index].summary = summary; self.branch_cards[index].span = Some((start, end)); }
            None => {},
        }
        let snapshot = painter.card_snapshots.remove(&id).expect("prepared native snapshot");
        self.card_snapshots.insert(id.clone(), snapshot.clone());
        if self.latest_card_snapshot.as_ref().is_some_and(|last| last.id() == id) {
            self.latest_card_snapshot = Some(self.freeze_card_associations(snapshot.clone()));
        }
        move_entry(&mut painter.tool_args, &mut self.tool_args, &id);
        move_entry(&mut painter.tool_names, &mut self.tool_names, &id);
        move_entry(&mut painter.tool_full, &mut self.tool_full, &id);
        move_entry(&mut painter.tool_sources, &mut self.tool_sources, &id);
        move_entry(&mut painter.tool_states, &mut self.tool_states, &id);
        move_entry(&mut painter.tool_metadata, &mut self.tool_metadata, &id);
        move_entry(&mut painter.tool_file_changes, &mut self.tool_file_changes, &id);
        if painter.tool_diff_ids.remove(&id) { self.tool_diff_ids.insert(id); }
        else { self.tool_diff_ids.remove(&id); }
        self.restore_bound_rows(indexed, start, end);
    }
}

