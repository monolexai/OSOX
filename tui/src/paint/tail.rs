use crate::ui::layout::Line;

#[derive(Debug, Default)]
pub(super) struct SettledTail {
    prefix_len: usize,
    last_heading: bool,
    rows: usize,
    trailing: usize,
    all_rules: bool,
    leading_rule: bool,
    padding: usize,
    previous_rule: bool,
    theme: crate::ui::syntax::CodeTheme,
    rendering: ox_output::MarkdownRendering,
}

impl SettledTail {
    pub(super) fn forget(&mut self) {
        self.prefix_len = 0;
        self.last_heading = false;
        self.rows = 0;
        self.trailing = 0;
        self.all_rules = true;
        self.leading_rule = false;
    }

    pub(super) fn project(
        &mut self,
        text: &str,
        theme: crate::ui::syntax::CodeTheme,
        rendering: ox_output::MarkdownRendering,
        padding: usize,
        previous_rule: bool,
        render: impl Fn(&str) -> Vec<Line>,
    ) -> (usize, Vec<Line>) {
        if self.theme != theme || self.rendering != rendering || self.padding != padding || self.previous_rule != previous_rule {
            self.forget();
            self.padding = padding;
            self.previous_rule = previous_rule;
            self.theme = theme;
            self.rendering = rendering;
        }
        let settled = settled_prefix_len(text);
        if settled < self.prefix_len {
            self.forget();
        }
        if settled == 0 {
            return (0, render(text));
        }
        let keep = self.rows - usize::from(previous_rule && self.leading_rule);
        let mut lines = Vec::new();
        if settled > self.prefix_len {
            let grown = &text[self.prefix_len..settled];
            lines = self.join(grown, render(grown));
            if self.rows == 0 {
                self.all_rules = true;
                self.leading_rule = lines.first().is_some_and(|line| line.prefix.rule);
            }
            self.all_rules &= lines.iter().all(|line| line.prefix.rule);
            let blanks = lines.iter().rev().take_while(|line| !line.prefix.rule && super::ansi::strip(&line.display()).trim().is_empty()).count();
            self.trailing = if blanks == lines.len() { self.trailing + blanks } else { blanks };
            self.rows += lines.len();
            self.last_heading = ox_output::markdown_ends_with_heading(grown);
            self.prefix_len = settled;
        }
        let tail = &text[self.prefix_len..];
        let suffix = self.join(tail, render(tail));
        if lines.is_empty() { return (keep, suffix); }
        lines.extend(suffix);
        (keep, lines)
    }

    fn join(&self, source: &str, mut tail: Vec<Line>) -> Vec<Line> {
        if self.rows == 0 || (tail.is_empty() && source.trim().is_empty()) {
            return tail;
        }
        let gap = ox_output::markdown_heading_separator_before(source, self.last_heading)
            .map_or(1, |before| before.saturating_sub(self.trailing));
        for line in &mut tail {
            if line.prefix.first == "• " {
                line.prefix.first = "  ".into();
            }
        }
        tail.splice(..0, (0..gap).map(|row| {
            Line::prefixed("", if self.all_rules && row == 0 { "• " } else { "  " }, "  ")
        }));
        tail
    }
}

pub(super) fn settled_prefix_len(text: &str) -> usize {
    let math = ox_output::math_spans(text);
    let mut limit = text.len();
    loop {
        let boundary = blank_line_boundary(text, limit);
        let before = math
            .displays
            .iter()
            .filter(|display| display.start < boundary && boundary < display.end)
            .map(|display| display.start)
            .chain(math.pending_start.filter(|pending| boundary > *pending))
            .min();
        match before {
            Some(cut) if cut < limit => limit = cut,
            _ => return boundary,
        }
    }
}

fn blank_line_boundary(text: &str, limit: usize) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut boundary = 0;
    let mut candidate = None;
    let mut blocked = false;
    let mut fence: Option<(u8, usize)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let line = line.strip_suffix('\n').unwrap_or(line);
        let complete = offset > start + line.len();
        if is_link_definition(line) {
            return 0;
        }
        if let Some((marker, opener)) = fence {
            if complete && closes_fence(line, marker, opener) {
                fence = None;
            }
            continue;
        }
        if line.trim().is_empty() {
            if complete {
                candidate = Some(offset);
            }
            continue;
        }
        if complete {
            fence = fence_marker(line);
        }
        if let Some(at) = candidate.take() {
            if !blocked && starts_top_level_block(line) && at <= limit {
                boundary = at;
            }
        }
        if rewritable_line(line) {
            blocked = true;
        }
    }
    boundary
}

fn rewritable_line(line: &str) -> bool {
    let body = line.trim_start();
    let Some(first) = body.as_bytes().first().copied() else {
        return false;
    };
    if matches!(first, b'>' | b'<') {
        return true;
    }
    if matches!(first, b'-' | b'*' | b'+') {
        return matches!(body.as_bytes().get(1), None | Some(b' ' | b'\t'));
    }
    ordered_marker(body)
}

fn ordered_marker(body: &str) -> bool {
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return false;
    }
    let rest = body.as_bytes();
    matches!(rest.get(digits), Some(b'.' | b')'))
        && matches!(rest.get(digits + 1), None | Some(b' ' | b'\t'))
}

fn starts_top_level_block(line: &str) -> bool {
    let Some(first) = line.as_bytes().first().copied() else {
        return false;
    };
    if matches!(first, b' ' | b'\t') {
        return false;
    }
    if atx_heading(line) || fence_marker(line).is_some() || thematic_break(line) {
        return true;
    }
    if matches!(first, b'-' | b'*' | b'+' | b'>' | b'|' | b'<') {
        return false;
    }
    !ordered_marker(line)
}

fn atx_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    (1..=6).contains(&hashes) && matches!(line.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

fn thematic_break(line: &str) -> bool {
    let body = line.trim_start();
    let Some(marker) = body.as_bytes().first().copied() else {
        return false;
    };
    if !matches!(marker, b'-' | b'*' | b'_') {
        return false;
    }
    let mut count = 0;
    for byte in body.bytes() {
        if byte == marker {
            count += 1;
        } else if !matches!(byte, b' ' | b'\t') {
            return false;
        }
    }
    count >= 3
}

fn fence_marker(line: &str) -> Option<(u8, usize)> {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let body = &line[indent..];
    let marker = body.as_bytes().first().copied()?;
    if !matches!(marker, b'`' | b'~') {
        return None;
    }
    let count = body.bytes().take_while(|byte| *byte == marker).count();
    (count >= 3).then_some((marker, count))
}

fn closes_fence(line: &str, marker: u8, opener: usize) -> bool {
    let body = line.trim_start();
    let count = body.bytes().take_while(|byte| *byte == marker).count();
    count >= opener && body[count..].trim().is_empty()
}

fn is_link_definition(line: &str) -> bool {
    let indent = line.bytes().take_while(|byte| *byte == b' ').count();
    if indent > 3 {
        return false;
    }
    let body = &line[indent..];
    let Some(rest) = body.strip_prefix('[') else {
        return false;
    };
    let Some(close) = rest.find(']') else {
        return false;
    };
    close > 0 && rest[close + 1..].starts_with(':')
}

