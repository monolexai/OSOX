use std::ops::Range;

pub(crate) fn url_ranges(chars: &[char]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        if !(opens(&chars[start..], "http://") || opens(&chars[start..], "https://")) {
            start += 1;
            continue;
        }
        let mut end = start;
        while end + 1 < chars.len() && !stops(chars[end + 1]) {
            end += 1;
        }
        let next = end + 1;
        while end > start && trims_end(chars, start, end) {
            end -= 1;
        }
        ranges.push(start..end + 1);
        start = next;
    }
    ranges
}

fn opens(chars: &[char], scheme: &str) -> bool {
    scheme.chars().enumerate().all(|(index, expected)| chars.get(index) == Some(&expected))
}

fn stops(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '<' | '>' | '\x1b')
}

fn trims_end(chars: &[char], start: usize, end: usize) -> bool {
    let opened = |open: char, close: char| {
        chars[start..end].iter().fold(0_i32, |balance, ch| balance + i32::from(*ch == open) - i32::from(*ch == close)) > 0
    };
    match chars[end] {
        '"' | '\'' | '`' | '.' | ',' | ';' | ':' | '!' | '?' => true,
        ')' => !opened('(', ')'),
        ']' => !opened('[', ']'),
        '}' => !opened('{', '}'),
        _ => false,
    }
}

