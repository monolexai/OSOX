use super::{ansi, OSC133_A, OSC133_B, OSC133_C, OSC133_D};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn add_delta(value: usize, delta: i32) -> usize {
    let next = i32::try_from(value).unwrap_or(0) + delta;
    usize::try_from(next.max(0)).unwrap_or(0)
}

#[must_use]
pub fn wrap_cols(line: &str, cols: usize) -> Vec<String> {
    wrap_rows(line, cols).into_iter().map(|(text, _)| text).collect()
}

#[must_use]
pub fn wrap_words(line: &str, cols: usize) -> Vec<String> {
    if cols == 0 { return vec![line.to_string()]; }
    wrap_prefixed_rows(line, cols, "", "", true).into_iter().map(|row| row.text).collect()
}

pub(crate) fn wrap_rows(line: &str, cols: usize) -> Vec<(String, bool)> {
    if cols == 0 { return vec![(line.to_string(), false)]; }
    wrap_prefixed_rows(line, cols, "", "", false).into_iter().map(|row| (row.text, row.soft)).collect()
}

pub(crate) fn wrap_prefixed_rows(line: &str, cols: usize, first: &str, continuation: &str, word_wrap: bool) -> Vec<crate::ui::layout::Row> {
    wrap_source_rows(line, cols, first, continuation, word_wrap, None)
}

pub(crate) fn wrap_source_rows(line: &str, cols: usize, first: &str, continuation: &str, word_wrap: bool,
    mapped: Option<&crate::ui::mapped_text::MappedText>) -> Vec<crate::ui::layout::Row> {
    use crate::ui::layout::Row;
    use crate::ui::mapped_text::RowMap;
    let trusted_map = mapped.filter(|map| map.text == line);
    if cols == 0 {
        return vec![Row { text: String::new(), background: None, soft: false, prefix_cells: 0, source_suffix: String::new(), tabs: Vec::new(), source_map: mapped.map(|_| RowMap::default()) }];
    }
    let first = truncate_cells(first, cols.saturating_sub(1));
    let continuation = truncate_cells(continuation, cols.saturating_sub(1));
    let continuation_width = cells(&continuation);
    let mut out = Vec::new();
    let mut cur = first.clone();
    let mut prefix_width = cells(&first);
    let mut used = prefix_width;
    let clean = ansi::strip(line);
    let mut parser = ansi::Parser::new(line);
    let mut style = ansi::Style::default();
    let mut cursor = 0;
    let mut clean_offset = 0;
    let mut word_boundary = true;
    let mut source_suffix = String::new();
    let mut content_column = 0;
    let mut tabs = Vec::new();
    let mut source_map = mapped.map(|_| RowMap::default());
    for segment in clean.graphemes(true) {
        let offset = clean_offset;
        clean_offset += segment.len();
        let whitespace = segment.chars().all(char::is_whitespace);
        let word_width = if word_wrap && word_boundary && !whitespace {
            cells(clean[offset..].split_whitespace().next().unwrap_or(""))
        } else { 0 };
        word_boundary = whitespace;
        let raw = parser.raw_segment(&mut cursor, segment.len());
        if matches!(segment, "\n" | "\r" | "\r\n") {
            if let Some(map) = trusted_map {
                source_map.as_mut().unwrap().runs.extend(map.source_runs(offset..clean_offset, used..used));
            }
            let codes = &raw[..raw.len() - segment.len()];
            cur.push_str(codes);
            style.observe(codes);
            style.close(&mut cur);
            out.push(Row { text: std::mem::take(&mut cur), background: None, soft: false, prefix_cells: prefix_width, source_suffix: std::mem::take(&mut source_suffix), tabs: std::mem::take(&mut tabs), source_map: source_map.as_mut().map(std::mem::take) });
            cur = continuation.clone() + &style.prefix();
            prefix_width = continuation_width;
            used = prefix_width;
            content_column = 0;
            continue;
        }
        let width = segment_width(segment, content_column);
        content_column += width;
        if segment == "\t" {
            let codes = &raw[..raw.len() - 1];
            cur.push_str(codes);
            style.observe(codes);
            for _ in 0..width {
                if used >= cols {
                    style.close(&mut cur);
                    out.push(Row { text: std::mem::take(&mut cur), background: None, soft: true, prefix_cells: prefix_width, source_suffix: std::mem::take(&mut source_suffix), tabs: std::mem::take(&mut tabs), source_map: source_map.as_mut().map(std::mem::take) });
                    cur = continuation.clone() + &style.prefix();
                    prefix_width = continuation_width;
                    used = prefix_width;
                }
                cur.push(' ');
                tabs.push(crate::ui::layout::TabCell { column: used, source_offset: offset });
                if let Some(map) = trusted_map {
                    source_map.as_mut().unwrap().runs.extend(map.source_runs(offset..clean_offset, used..used + 1));
                }
                used += 1;
            }
            continue;
        }
        if word_wrap && whitespace && used > prefix_width && used + width > cols {
            source_suffix.push_str(segment);
            if let Some(map) = trusted_map {
                source_map.as_mut().unwrap().runs.extend(map.source_runs(offset..clean_offset, used..used));
            }
            cur.push_str(&raw[..raw.len() - segment.len()]);
            style.observe(raw);
            continue;
        }
        if !source_suffix.is_empty() || (word_width > 0 && word_width <= cols.saturating_sub(continuation_width)
            && used > prefix_width && used + word_width > cols) {
            style.close(&mut cur);
            out.push(Row { text: std::mem::take(&mut cur), background: None, soft: true, prefix_cells: prefix_width, source_suffix: std::mem::take(&mut source_suffix), tabs: std::mem::take(&mut tabs), source_map: source_map.as_mut().map(std::mem::take) });
            cur = continuation.clone() + &style.prefix();
            prefix_width = continuation_width;
            used = prefix_width;
        }
        if width > 0 && used > prefix_width && used + width > cols {
            style.close(&mut cur);
            out.push(Row { text: std::mem::take(&mut cur), background: None, soft: true, prefix_cells: prefix_width, source_suffix: std::mem::take(&mut source_suffix), tabs: std::mem::take(&mut tabs), source_map: source_map.as_mut().map(std::mem::take) });
            cur = continuation.clone() + &style.prefix();
            prefix_width = continuation_width;
            used = prefix_width;
        }
        if used == prefix_width && used + width > cols && width <= cols {
            let prefix = if out.is_empty() { &first } else { &continuation };
            cur = truncate_cells(prefix, cols - width) + &style.prefix();
            prefix_width = cells(&cur);
            used = prefix_width;
        }
        style.observe(raw);
        if let Some(map) = trusted_map {
            source_map.as_mut().unwrap().runs.extend(map.source_runs(offset..clean_offset, used..used + width));
        }
        append_segment(&mut cur, raw, segment, width);
        used += width;
    }
    let tail = &line[cursor..];
    cur.push_str(tail);
    style.observe(tail);
    if !out.is_empty() {
        style.close(&mut cur);
    }
    if !cur.is_empty() || out.is_empty() || clean.ends_with(['\n', '\r']) {
        out.push(Row { text: cur, background: None, soft: false, prefix_cells: prefix_width, source_suffix, tabs, source_map });
    }
    out
}

thread_local! {
    static WIDTHS: std::cell::RefCell<super::memo::Memo<usize>> = std::cell::RefCell::new(super::memo::Memo::new());
    static CUTS: std::cell::RefCell<super::memo::Memo<String>> = std::cell::RefCell::new(super::memo::Memo::new());
}

#[must_use]
pub fn cells(text: &str) -> usize {
    if text.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return text.len();
    }
    super::memo::through(&WIDTHS, text, 0, || {
        ansi::strip(text).graphemes(true).fold(0, |column, segment| column + segment_width(segment, column))
    })
}

#[must_use]
pub(crate) fn skip_cells(line: &str, cells: usize) -> String {
    if cells == 0 {
        return line.to_string();
    }
    let clean = ansi::strip(line);
    let mut parser = ansi::Parser::new(line);
    let mut cursor = 0;
    let mut used: usize = 0;
    let mut ended = false;
    for segment in clean.graphemes(true) {
        if used >= cells {
            break;
        }
        if matches!(segment, "\n" | "\r" | "\r\n") {
            parser.leading_codes(&mut cursor);
            ended = true;
            break;
        }
        parser.raw_segment(&mut cursor, segment.len());
        used += segment_width(segment, used);
    }
    let mut out = String::new();
    let mut codes = ansi::Parser::new(&line[..cursor]);
    let mut at = 0;
    while at < cursor {
        match codes.end(at) {
            Some(end) => {
                out.push_str(&line[at..end]);
                at = end;
            }
            None => at += line[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    if !ended {
        out.push_str(&line[cursor..]);
    }
    out
}

#[must_use]
pub fn truncate_cells(line: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return line[..line.len().min(width)].to_owned();
    }
    super::memo::through(&CUTS, line, width, || cut_cells(line, width))
}

fn cut_cells(line: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used: usize = 0;
    let clean = ansi::strip(line);
    let mut parser = ansi::Parser::new(line);
    let mut style = ansi::Style::default();
    let mut cursor = 0;
    for segment in clean.graphemes(true) {
        if matches!(segment, "\n" | "\r" | "\r\n") {
            style.close(&mut out);
            return out;
        }
        let w = segment_width(segment, used);
        if used.saturating_add(w) > width {
            if out.is_empty() {
                return out;
            }
            let codes = parser.leading_codes(&mut cursor);
            out.push_str(codes);
            style.observe(codes);
            style.close(&mut out);
            return out;
        }
        let raw = parser.raw_segment(&mut cursor, segment.len());
        append_segment(&mut out, raw, segment, w);
        style.observe(raw);
        used += w;
    }
    out.push_str(&line[cursor..]);
    out
}

fn segment_width(segment: &str, column: usize) -> usize {
    if segment == "\t" { 4 - column % 4 } else { ox_output::grapheme_width(segment) }
}

fn append_segment(output: &mut String, raw: &str, segment: &str, width: usize) {
    if segment == "\t" {
        output.push_str(&raw[..raw.len() - 1]);
        output.extend(std::iter::repeat_n(' ', width));
    } else {
        output.push_str(raw);
    }
}

pub(crate) fn visit_cells(line: &str, mut visit: impl FnMut(&str, &str, &str, usize) -> bool) {
    let clean = ansi::strip(line);
    let mut parser = ansi::Parser::new(line);
    let mut cursor = 0;
    let mut column = 0;
    for segment in clean.graphemes(true) {
        let raw = parser.raw_segment(&mut cursor, segment.len());
        let mut prefix_parser = ansi::Parser::new(raw);
        let mut prefix_end = 0;
        let prefix = prefix_parser.leading_codes(&mut prefix_end);
        let width = segment_width(segment, column);
        if !visit(prefix, &raw[prefix_end..], segment, width) {
            return;
        }
        column += width;
    }
    if cursor < line.len() {
        visit(&line[cursor..], "", "", 0);
    }
}

pub(super) fn strip_osc133(line: &str) -> String {
    line.replace(OSC133_A, "")
        .replace(OSC133_B, "")
        .replace(OSC133_C, "")
        .replace(OSC133_D, "")
}

