use std::borrow::Cow;
use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

const OPEN: &str = "<oai-mem-citation>";
const CLOSE: &str = "</oai-mem-citation>";

#[derive(Debug)]
pub struct AssistantTextProjection<'a> {
    pub text: Cow<'a, str>,
    pub incomplete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Outer,
    Entries,
    Ids,
    Candidate,
}

#[derive(Debug)]
struct Token {
    range: Range<usize>,
    kind: Kind,
    close: bool,
    canonical: bool,
    pair: Option<usize>,
    previous: Option<usize>,
}

pub fn project_assistant_text(text: &str, streaming: bool) -> AssistantTextProjection<'_> {
    let unchanged = || AssistantTextProjection {
        text: Cow::Borrowed(text),
        incomplete: false,
    };
    if !text.contains('<') {
        return unchanged();
    }
    let mut tokens = tokens(text);
    let partial = partial_tag(text).filter(|&(start, _)| !escaped(text, start));
    if tokens.is_empty() && partial.is_none() {
        return unchanged();
    }
    let (code, paragraphs) = markdown_ranges(text);
    tokens.retain(|token| !protected(&code, token.range.start));
    let partial = partial.filter(|&(start, _)| !protected(&code, start));
    if tokens.is_empty() && partial.is_none() {
        return unchanged();
    }
    let mut removed = Vec::new();
    let mut incomplete = false;

    let candidates: Vec<_> = tokens
        .iter()
        .enumerate()
        .map(|(i, token)| {
            if token.kind != Kind::Candidate {
                return true;
            }
            let neighbor = if token.close {
                i.checked_sub(1)
            } else {
                (i + 1 < tokens.len()).then_some(i + 1)
            };
            neighbor.is_some_and(|n| {
                let other = &tokens[n];
                let gap = if token.close {
                    other.range.end..token.range.start
                } else {
                    token.range.end..other.range.start
                };
                matches!(other.kind, Kind::Entries | Kind::Ids) && text[gap].trim().is_empty()
            })
        })
        .collect();
    if streaming && let Some((token, false)) = tokens.last().zip(candidates.last()) {
        let suffix = text[token.range.end..].trim().to_ascii_lowercase();
        let name = suffix.trim_start_matches('<').trim();
        let pending_inner = (suffix.is_empty() || suffix.starts_with('<'))
            && ["citation_entries", "rollout_ids", "thread_ids"]
                .iter()
                .any(|tag| tag.starts_with(name));
        if pending_inner {
            removed.push(token.range.start..text.len());
        }
    }
    let mut index = 0;
    tokens.retain_mut(|token| {
        let keep = candidates[index];
        index += 1;
        if keep && token.kind == Kind::Candidate {
            token.kind = Kind::Outer;
        }
        keep
    });

    let mut stack: Vec<usize> = Vec::new();
    let mut last = [None; 4];
    for i in 0..tokens.len() {
        let kind = tokens[i].kind as usize;
        if !tokens[i].close {
            tokens[i].previous = last[kind];
            last[kind] = Some(i);
            stack.push(i);
        } else if let Some(open) = last[kind] {
            tokens[open].pair = Some(i);
            tokens[i].pair = Some(open);
            while let Some(popped) = stack.pop() {
                last[tokens[popped].kind as usize] = tokens[popped].previous;
                if popped == open {
                    break;
                }
            }
        }
    }

    let mut framed: Vec<Range<usize>> = Vec::new();
    for token in &tokens {
        if token.close {
            continue;
        }
        let Some(close) = token.pair else {
            continue;
        };
        let range = token.range.start..tokens[close].range.end;
        if let Some(last) = framed.last_mut().filter(|last| range.start <= last.end) {
            last.end = last.end.max(range.end);
        } else {
            framed.push(range);
        }
    }
    let mut pending_until = 0;
    for (start, ch) in text.char_indices() {
        if ch != '`'
            || start < pending_until
            || protected(&code, start)
            || protected(&framed, start)
            || escaped(text, start)
        {
            continue;
        }
        let Some(paragraph) = paragraphs
            .get(paragraphs.partition_point(|range| range.end <= start))
            .filter(|range| range.contains(&start))
        else {
            continue;
        };
        pending_until = paragraph.end;
        let has_marker = tokens
            .get(tokens.partition_point(|token| token.range.start <= start))
            .is_some_and(|token| token.range.start < paragraph.end)
            || partial.is_some_and(|(at, _)| start < at && at < paragraph.end);
        if has_marker {
            removed.push(start..paragraph.end);
            incomplete |= !streaming;
        }
    }

    let mut consumed = 0;
    for (i, token) in tokens.iter().enumerate() {
        if token.range.start < consumed {
            continue;
        }
        if !token.close
            && let Some(close) = token.pair
        {
            consumed = tokens[close].range.end;
            removed.push(token.range.start..consumed);
            incomplete |= token.kind != Kind::Outer || !token.canonical || !tokens[close].canonical;
            continue;
        }
        if !token.close && streaming {
            removed.push(token.range.start..text.len());
            break;
        }
        incomplete = true;
        removed.push(token.range.clone());
        let before = i.checked_sub(1).map_or(0, |j| tokens[j].range.end);
        let after = tokens
            .get(i + 1)
            .map_or(text.len(), |next| next.range.start);
        let body = if token.close {
            before..token.range.start
        } else {
            token.range.end..after
        };
        recover_fields(text, body, token.kind, token.close, &code, &mut removed);
    }

    if let Some((start, strong)) = partial {
        if start >= consumed && (streaming || strong) {
            removed.push(start..text.len());
            incomplete |= !streaming;
        }
    }
    if removed.is_empty() {
        return unchanged();
    }
    removed.sort_unstable_by_key(|range| range.start);
    let mut visible = String::with_capacity(text.len());
    let mut kept = 0;
    for range in removed {
        if range.start > kept {
            visible.push_str(&text[kept..range.start]);
        }
        kept = kept.max(range.end);
    }
    visible.push_str(&text[kept..]);
    AssistantTextProjection {
        text: Cow::Owned(visible),
        incomplete,
    }
}

pub fn visible_assistant_text(text: &str, streaming: bool) -> Cow<'_, str> {
    project_assistant_text(text, streaming).text
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    for (start, _) in text.match_indices('<') {
        if escaped(text, start) {
            continue;
        }
        let tail = &text[start..];
        let Some(end) = tail.bytes().take(80).position(|b| b == b'>') else {
            continue;
        };
        let inner = tail[1..end].trim();
        let close = inner.starts_with('/');
        let name = inner.trim_start_matches('/').trim();
        let lower = name.to_ascii_lowercase();
        let kind = match lower.as_str() {
            "oai-mem-citation" => Kind::Outer,
            "citation_entries" => Kind::Entries,
            "rollout_ids" | "thread_ids" => Kind::Ids,
            name if name.starts_with("oai-mem-")
                && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') =>
            {
                Kind::Candidate
            }
            _ => continue,
        };
        let canonical = kind != Kind::Candidate
            && tail[1..end] == format!("{}{lower}", if close { "/" } else { "" });
        out.push(Token {
            range: start..start + end + 1,
            kind,
            close,
            canonical,
            pair: None,
            previous: None,
        });
    }
    out
}

fn partial_tag(text: &str) -> Option<(usize, bool)> {
    let start = text.rfind('<')?;
    let tail = text[start..].to_ascii_lowercase();
    if tail.contains('>') {
        return None;
    }
    let name = tail
        .trim_start_matches('<')
        .trim()
        .trim_start_matches('/')
        .trim();
    let names = [
        OPEN,
        CLOSE,
        "<citation_entries>",
        "</citation_entries>",
        "<rollout_ids>",
        "</rollout_ids>",
        "<thread_ids>",
        "</thread_ids>",
    ];
    let prefix = names.iter().any(|tag| {
        tag.trim_start_matches('<')
            .trim_start_matches('/')
            .trim_end_matches('>')
            .starts_with(name)
    });
    let family =
        name.starts_with("oai-mem-") && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-');
    (prefix || family).then_some((start, name.len() >= 8))
}

fn recover_fields(
    text: &str,
    body: Range<usize>,
    kind: Kind,
    backwards: bool,
    code: &[Range<usize>],
    removed: &mut Vec<Range<usize>>,
) {
    let mut offset = body.start;
    let mut lines = Vec::new();
    for line in text[body].split_inclusive('\n') {
        lines.push((offset..offset + line.len(), line));
        offset += line.len();
    }
    if backwards {
        lines.reverse();
    }
    for (range, line) in lines {
        let value = line.trim();
        if value.is_empty() {
            continue;
        }
        let first = range.start + line.len() - line.trim_start().len();
        if protected(code, first) {
            break;
        }
        let entry = kind != Kind::Ids && citation_entry(value);
        let id = kind != Kind::Entries && rollout_id(value);
        if entry || id {
            removed.push(range);
        } else {
            break;
        }
    }
}

fn citation_entry(value: &str) -> bool {
    let Some((location, _)) = value.split_once("|note=[") else {
        return false;
    };
    let Some((path, lines)) = location.rsplit_once(':') else {
        return false;
    };
    let Some((start, end)) = lines.split_once('-') else {
        return false;
    };
    !path.trim().is_empty()
        && start.trim().parse::<u32>().is_ok()
        && end.trim().parse::<u32>().is_ok()
}

fn rollout_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn escaped(text: &str, start: usize) -> bool {
    text.as_bytes()[..start]
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count()
        % 2
        == 1
}

fn protected(ranges: &[Range<usize>], position: usize) -> bool {
    ranges
        .get(ranges.partition_point(|range| range.end <= position))
        .is_some_and(|range| range.contains(&position))
}

fn markdown_ranges(text: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let mut ranges = Vec::new();
    let mut paragraphs = Vec::new();
    let mut block = None;
    let markdown = text.replace('<', " ");
    for (event, range) in Parser::new(&markdown).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => block = Some(range.start),
            Event::End(TagEnd::CodeBlock) => {
                if let Some(start) = block.take() {
                    ranges.push(start..range.end);
                }
            }
            Event::Code(_) => ranges.push(range),
            Event::Start(Tag::Paragraph) => paragraphs.push(range),
            _ => {}
        }
    }
    ranges.sort_unstable_by_key(|range| range.start);
    (ranges, paragraphs)
}

