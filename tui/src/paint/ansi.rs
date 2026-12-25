use std::borrow::Cow;

pub(crate) fn sequence_end(text: &str, start: usize) -> Option<usize> {
    #[derive(Default)]
    struct Seen(Option<bool>);
    impl vte::Perform for Seen {
        fn csi_dispatch(&mut self, _: &vte::Params, _: &[u8], _: bool, _: char) {
            self.0 = Some(true);
        }
        fn esc_dispatch(&mut self, _: &[u8], _: bool, _: u8) {
            self.0 = Some(true);
        }
        fn osc_dispatch(&mut self, _: &[&[u8]], bell_terminated: bool) {
            self.0 = Some(bell_terminated);
        }
        fn unhook(&mut self) {
            self.0 = Some(false);
        }
    }
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&0x1b) {
        return None;
    }
    if bytes.get(start + 1).is_some_and(|byte| !byte.is_ascii()) {
        return Some(start + 1);
    }
    let mut parser = vte::Parser::new();
    let mut seen = Seen::default();
    for (offset, byte) in bytes[start..].iter().enumerate() {
        parser.advance(&mut seen, std::slice::from_ref(byte));
        let at = start + offset;
        let mut end = match seen.0.take() {
            None => continue,
            Some(true) => at + 1,
            Some(false) if bytes[at] == 0x1b && bytes.get(at + 1) == Some(&b'\\') => at + 2,
            Some(false) => at,
        };
        while !text.is_char_boundary(end) {
            end += 1;
        }
        return Some(end);
    }
    None
}

pub(crate) fn sgr_params(code: &str) -> Option<Vec<Vec<u16>>> {
    #[derive(Default)]
    struct Sgr(Option<Vec<Vec<u16>>>);
    impl vte::Perform for Sgr {
        fn csi_dispatch(&mut self, params: &vte::Params, intermediates: &[u8], _: bool, action: char) {
            if action == 'm' && intermediates.is_empty() {
                self.0 = Some(params.iter().map(<[u16]>::to_vec).collect());
            }
        }
    }
    if !code.starts_with("\x1b[") {
        return None;
    }
    let mut sgr = Sgr::default();
    vte::Parser::new().advance(&mut sgr, code.as_bytes());
    sgr.0
}

pub(crate) fn osc8_uri(code: &str) -> Option<&str> {
    let body = code.strip_prefix("\x1b]8;")?;
    let body = body.strip_suffix('\x07').or_else(|| body.strip_suffix("\x1b\\")).unwrap_or(body);
    Some(body.split_once(';')?.1)
}

pub(super) struct Parser<'a> {
    text: &'a str,
    exhausted: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self { text, exhausted: false }
    }

    pub(super) fn end(&mut self, start: usize) -> Option<usize> {
        if self.exhausted || self.text.as_bytes().get(start) != Some(&0x1b) {
            return None;
        }
        let end = sequence_end(self.text, start);
        self.exhausted = end.is_none();
        end
    }

    pub(super) fn raw_segment(&mut self, cursor: &mut usize, visible_bytes: usize) -> &'a str {
        let start = *cursor;
        let mut consumed = 0;
        while consumed < visible_bytes {
            if let Some(end) = self.end(*cursor) {
                *cursor = end;
            } else {
                let length = self.text[*cursor..]
                    .chars()
                    .next()
                    .expect("matching visible input")
                    .len_utf8();
                consumed += length;
                *cursor += length;
            }
        }
        &self.text[start..*cursor]
    }

    pub(super) fn leading_codes(&mut self, cursor: &mut usize) -> &'a str {
        let start = *cursor;
        while let Some(end) = self.end(*cursor) {
            *cursor = end;
        }
        &self.text[start..*cursor]
    }
}

pub(crate) fn strip(text: &str) -> Cow<'_, str> {
    if !text.contains('\x1b') {
        return Cow::Borrowed(text);
    }
    let mut parser = Parser::new(text);
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some(end) = parser.end(cursor) {
            cursor = end;
        } else {
            let ch = text[cursor..].chars().next().unwrap();
            output.push(ch);
            cursor += ch.len_utf8();
        }
    }
    Cow::Owned(output)
}

fn extended(spec: &[u16]) -> Option<String> {
    match spec {
        [5, n, ..] => Some(format!("5;{n}")),
        [2, _, r, g, b, ..] => Some(format!("2;{r};{g};{b}")),
        [2, r, g, b] => Some(format!("2;{r};{g};{b}")),
        _ => None,
    }
}

fn indexed_parameters(groups: &[Vec<u16>]) -> String {
    let index = |r: u16, g: u16, b: u16| -> Option<u8> {
        Some(ox_output::ansi256_index((u8::try_from(r).ok()?, u8::try_from(g).ok()?, u8::try_from(b).ok()?)))
    };
    let mut parts = Vec::new();
    let mut at = 0;
    while at < groups.len() {
        let group = groups[at].as_slice();
        if let [plane @ (38 | 48), 2, rest @ ..] = group {
            let rgb = if rest.len() >= 4 { &rest[1..] } else { rest };
            if let [r, g, b, ..] = rgb {
                if let Some(n) = index(*r, *g, *b) {
                    parts.push(format!("{plane};5;{n}"));
                    at += 1;
                    continue;
                }
            }
        }
        if matches!(group, [38 | 48]) && groups.get(at + 1).is_some_and(|next| next.as_slice() == [2]) {
            if let Some(next) = groups.get(at + 2..at + 5) {
                if let Some(n) = index(next[0][0], next[1][0], next[2][0]) {
                    parts.push(format!("{};5;{n}", group[0]));
                    at += 5;
                    continue;
                }
            }
        }
        parts.push(group.iter().map(u16::to_string).collect::<Vec<_>>().join(":"));
        at += 1;
    }
    parts.join(";")
}

pub(crate) fn indexed_styles(text: &str) -> String {
    let mut parser = Parser::new(text);
    let mut out = String::new();
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some(end) = parser.end(cursor) {
            let sequence = &text[cursor..end];
            match sgr_params(sequence) {
                Some(groups) => out.push_str(&format!("\x1b[{}m", indexed_parameters(&groups))),
                None => out.push_str(sequence),
            }
            cursor = end;
        } else {
            let ch = text[cursor..].chars().next().unwrap();
            out.push(ch); cursor += ch.len_utf8();
        }
    }
    out
}

pub(crate) fn style_runs(text: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let mut state = Style::default();
    let mut runs: Vec<(std::ops::Range<usize>,bool)> = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let styled = !state.prefix().is_empty() || line.contains('\x1b');
        state.observe(line);
        let end=offset+line.len();
        if let Some((range,previous))=runs.last_mut().filter(|(_,previous)| *previous==styled) {
            let _=previous;
            range.end=end;
        } else { runs.push((offset..end,styled)); }
        offset=end;
    }
    runs
}

pub(crate) fn styled_lines(text: &str) -> Vec<String> {
    let mut state=Style::default();
    text.split('\n').map(|line| {
        let row=format!("{}{line}",state.prefix());
        state.observe(line);
        row
    }).collect()
}

pub(crate) fn append_selected(output: &mut String, text: &str) {
    if !text.contains('\x1b') {
        output.push_str(text);
        return;
    }
    let mut parser = Parser::new(text);
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some(end) = parser.end(cursor) {
            output.push_str(&text[cursor..end]);
            output.push_str("\x1b[7m");
            cursor = end;
        } else {
            let ch = text[cursor..].chars().next().unwrap();
            output.push(ch);
            cursor += ch.len_utf8();
        }
    }
}

#[derive(Default)]
pub(crate) struct Style {
    attributes: [bool; 8],
    overline: bool,
    foreground: Option<String>,
    background: Option<String>,
    hyperlink: Option<String>,
    saw_sgr: bool,
}

impl Style {
    pub(crate) fn observe(&mut self, text: &str) {
        if !text.contains('\x1b') {
            return;
        }
        let mut parser = Parser::new(text);
        let mut cursor = 0;
        while cursor < text.len() {
            if let Some(end) = parser.end(cursor) {
                self.process(&text[cursor..end]);
                cursor = end;
            } else {
                cursor += text[cursor..].chars().next().unwrap().len_utf8();
            }
        }
    }

    pub(crate) fn paints_blank_cell(&self) -> bool {
        self.background.is_some() || self.attributes[3] || self.attributes[5] || self.attributes[7] || self.overline
    }

    fn reset(&mut self) {
        self.attributes = [false; 8];
        self.overline = false;
        self.foreground = None;
        self.background = None;
    }

    fn colour(&mut self, plane: u16, spec: Option<String>) {
        let Some(spec) = spec else { return };
        match plane {
            38 => self.foreground = Some(format!("38;{spec}")),
            48 => self.background = Some(format!("48;{spec}")),
            _ => {}
        }
    }

    fn process(&mut self, code: &str) {
        if let Some(uri) = osc8_uri(code) {
            self.hyperlink = (!uri.is_empty()).then(|| code.to_owned());
            return;
        }
        let Some(groups) = sgr_params(code) else {
            return;
        };
        self.saw_sgr = true;
        let mut index = 0;
        while index < groups.len() {
            let group = groups[index].as_slice();
            index += 1;
            match group {
                [] | [0] => self.reset(),
                [1] => self.attributes[0] = true,
                [2] => self.attributes[1] = true,
                [3] => self.attributes[2] = true,
                [4, 0] => self.attributes[3] = false,
                [4, ..] => self.attributes[3] = true,
                [5] | [6] => self.attributes[4] = true,
                [7] => self.attributes[5] = true,
                [8] => self.attributes[6] = true,
                [9] => self.attributes[7] = true,
                [21] => self.attributes[0] = false,
                [22] => {
                    self.attributes[0] = false;
                    self.attributes[1] = false;
                }
                [23] => self.attributes[2] = false,
                [24] => self.attributes[3] = false,
                [25] => self.attributes[4] = false,
                [27] => self.attributes[5] = false,
                [28] => self.attributes[6] = false,
                [29] => self.attributes[7] = false,
                [39] => self.foreground = None,
                [49] => self.background = None,
                [53] => self.overline = true,
                [55] => self.overline = false,
                [n @ (30..=37 | 90..=97)] => self.foreground = Some(n.to_string()),
                [n @ (40..=47 | 100..=107)] => self.background = Some(n.to_string()),
                [plane @ (38 | 48 | 58)] => {
                    let spec: Vec<u16> = groups[index..].iter().take(4).map(|group| group[0]).collect();
                    let used = match spec.first() {
                        Some(5) => 2,
                        Some(2) => 4,
                        _ => 0,
                    };
                    if used > 0 && spec.len() >= used {
                        self.colour(*plane, extended(&spec[..used]));
                        index += used;
                    }
                }
                [plane @ (38 | 48 | 58), spec @ ..] => self.colour(*plane, extended(spec)),
                _ => {}
            }
        }
    }

    pub(super) fn prefix(&self) -> String {
        let mut codes: Vec<String> = [1, 2, 3, 4, 5, 7, 8, 9]
            .into_iter()
            .zip(self.attributes)
            .filter_map(|(code, active)| active.then(|| code.to_string()))
            .collect();
        if self.overline {
            codes.push("53".into());
        }
        codes.extend(self.foreground.iter().cloned());
        codes.extend(self.background.iter().cloned());
        let mut output = if codes.is_empty() {
            String::new()
        } else {
            format!("\x1b[{}m", codes.join(";"))
        };
        if let Some(link) = &self.hyperlink {
            output.push_str(link);
        }
        output
    }

    pub(super) fn close(&self, output: &mut String) {
        if let Some(link) = &self.hyperlink {
            output.push_str(if link.ends_with('\x07') {
                "\x1b]8;;\x07"
            } else {
                "\x1b]8;;\x1b\\"
            });
        }
        if self.saw_sgr {
            output.push_str("\x1b[0m");
        }
    }
}

