use super::Transcript;
use serde_json::Value;

pub(crate) struct BoundUserReplacement {
    origin: String,
    painter: Box<Transcript>,
    from: usize,
    history: usize,
    old_text: String,
}

pub(crate) fn replayed_user(entry: &Value) -> bool {
    let entry = entry.get("entry").unwrap_or(entry);
    if entry["type"] != "message" || entry["message"]["role"] != "user" { return false; }
    let content = &entry["message"]["content"];
    content.as_str().is_some_and(|text| !text.is_empty()) || content.as_array().is_some_and(|blocks|
        blocks.iter().any(|block| block["type"] == "text" && block["text"].as_str().is_some_and(|text| !text.is_empty())))
}

fn same_user_context(old: &Value, next: &Value) -> bool {
    use super::bound_replace::same_except;
    if old.get("entry").is_some() || next.get("entry").is_some()
        || old["type"] != "message" || next["type"] != "message"
        || old["message"]["role"] != "user" || next["message"]["role"] != "user"
        || !same_except(old, next, &["message"])
        || !same_except(&old["message"], &next["message"], &["content"]) { return false; }
    match (&old["message"]["content"], &next["message"]["content"]) {
        (Value::String(_), Value::String(_)) => true,
        (Value::Array(old), Value::Array(next)) if !old.is_empty() && old.len() == next.len() =>
            old.iter().zip(next).all(|(old, next)| old["type"] == "text" && next["type"] == "text"
                && old["text"].is_string() && next["text"].is_string() && same_except(old, next, &["text"])),
        _ => false,
    }
}

impl Transcript {
    fn bound_user_span(&self, origin: &str) -> Option<(usize, usize)> {
        let mut marks = self.origins.iter().filter(|(_, value)| value.as_ref() == origin);
        let (&start, _) = marks.next()?;
        if marks.next().is_some() { return None; }
        let end = self.origins.range((std::ops::Bound::Excluded(start), std::ops::Bound::Unbounded))
            .next().map_or(self.lines.len(), |(line, _)| *line).min(self.lines.len());
        if start >= end || self.tool_spans.values().any(|(a, b)| *a < end && start < *b) { return None; }
        Some((start, end))
    }

    fn user_shadow(&self, entry: &Value, before: Option<usize>) -> (Box<Transcript>, usize) {
        let mut painter = Box::new(Transcript::default()); painter.take_look(self); painter.cwd.clone_from(&self.cwd);
        if let Some(line) = before {
            painter.record([if self.lines[line].is_empty() { String::new() } else { "before".into() }]);
            if let Some(prefix) = self.line_prefixes.get(&line) {
                painter.line_prefixes.insert(0, crate::ui::layout::Prefix {
                    rule: prefix.rule, prompt: prefix.prompt, ..Default::default()
                });
            }
        }
        let from = painter.lines.len(); painter.replay_appended([entry]); (painter, from)
    }

    pub(crate) fn prepare_bound_user(&self, origin: &str, old: &Value, next: &Value,
        history: usize) -> Option<BoundUserReplacement> {
        if !same_user_context(old, next) { return None; }
        let (start, end) = self.bound_user_span(origin)?;
        let before = start.checked_sub(1);
        let (previous, from) = self.user_shadow(old, before);
        let (painter, next_from) = self.user_shadow(next, before);
        for candidate in [&previous, &painter] {
            if !candidate.tool_spans.is_empty() || !candidate.skill_cards.is_empty()
                || !candidate.card_snapshots.is_empty() || candidate.replay_users.len() != 1 { return None; }
        }
        if from != next_from || painter.lines.len() <= next_from || previous.lines[from..] != self.lines[start..end]
            || self.replay_users.get(history) != previous.replay_users.first() { return None; }
        let prompt: Vec<_> = painter.lines[next_from..].iter().enumerate()
            .filter(|(offset, _)| painter.line_prefixes.get(&(next_from + offset)).is_some_and(|prefix| prefix.prompt))
            .map(|(_, line)| super::strip_osc133(line).to_string()).collect();
        if prompt.len() < 3 || self.user_block_already_written_before(start, &prompt[1..prompt.len() - 1]) { return None; }
        for (offset, _) in previous.lines[from..].iter().enumerate() {
            let normalized = |prefix: Option<&crate::ui::layout::Prefix>| {
                let mut prefix = prefix.cloned().unwrap_or_default(); prefix.mapped = None; prefix
            };
            if normalized(previous.line_prefixes.get(&(from + offset))) != normalized(self.line_prefixes.get(&(start + offset))) {
                return None;
            }
        }
        let old_text = previous.last_user.as_ref()?.0.clone();
        Some(BoundUserReplacement { origin: origin.into(), painter, from: next_from, history, old_text })
    }

    pub(crate) fn apply_bound_user(&mut self, replacement: BoundUserReplacement) {
        let BoundUserReplacement { origin, painter, from, history, old_text } = replacement;
        let (old_start, old_end) = self.bound_user_span(&origin).expect("prepared user origin remains in its scene");
        let latest = self.last_user.as_ref().is_some_and(|(text, end)| text == &old_text && *end == old_end);
        let indexed = self.capture_bound_rows(old_start, old_end);
        let mut span = Some((old_start, old_end)); self.replace_span(&mut span, painter.lines[from..].to_vec());
        let (start, end) = span.unwrap();
        for (line, prefix) in painter.line_prefixes.range(from..) { self.line_prefixes.insert(start + line - from, prefix.clone()); }
        self.replay_users[history] = painter.replay_users[0].clone();
        if latest {
            let (text, user_end) = painter.last_user.as_ref().expect("prepared native user");
            self.last_user = Some((text.clone(), start + user_end - from));
        }
        self.restore_bound_rows(indexed, start, end);
    }
}
