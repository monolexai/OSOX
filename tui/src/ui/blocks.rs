use super::layout::Line;

pub(crate) fn tool_lines(lines: Vec<String>) -> Vec<Line> {
    tool_lines_with_badge(lines, None)
}

pub(crate) fn tool_lines_with_badge(lines: Vec<String>, badge: Option<String>) -> Vec<Line> {
    card_lines(lines, badge, Body::Result)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Body { Result, Change }

pub(crate) fn folded_card(header: String, body: &[String], badge: Option<String>, kind: Body, row_limit: Option<usize>) -> Vec<Line> {
    let mut lines = card_lines(vec![header], badge, kind);
    if body.is_empty() {
        return lines;
    }
    lines.push(match kind {
        Body::Result => super::execution::output_line(body, row_limit),
        Body::Change => {
            let mut line = Line::prefixed(body.join("\n"), "    ", "    ");
            line.prefix.word_wrap = false;
            line.prefix.row_limit = row_limit;
            line.prefix.head_tail = true;
            line
        }
    });
    lines
}

fn card_lines(lines: Vec<String>, badge: Option<String>, body: Body) -> Vec<Line> {
    let color = super::execution::color();
    let header = badge.unwrap_or_else(|| crate::glyphs::pick("• ","• ","* ").into());
    let (rail, connector) = (super::execution::dim(&crate::glyphs::decoration("  │ "), color), super::execution::dim(&crate::glyphs::decoration("  ╰ "), color));
    lines.into_iter().enumerate().flat_map(|(index, content)| {
        content.split('\n').enumerate().map(|(part, content)| {
            let first = if index == 0 { if part == 0 { header.as_str() } else { rail.as_str() } }
                else if index == 1 && part == 0 && body == Body::Result { connector.as_str() } else { "    " };
            let gutter = if index == 0 { rail.as_str() } else { "    " };
            let mut indent = 0;
            crate::paint::visit_cells(content, |_, _, segment, width| {
                if segment == " " || segment == "\t" { indent += width; true } else { false }
            });
            let content = if index == 0 || body == Body::Change || content.contains('\x1b') { content.to_string() }
                else if color { super::execution::dim(content, color) }
                else { content.to_string() };
            Line::prefixed(content, first, format!("{gutter}{}", " ".repeat(indent)))
        }).collect::<Vec<_>>()
    }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThinkingBlock {
    pub streaming: bool,
    pub duration: Option<std::time::Duration>,
}

#[allow(dead_code)]
impl ThinkingBlock {
    pub(crate) fn new(streaming: bool, duration: Option<std::time::Duration>) -> Self {
        Self { streaming, duration }
    }

    pub(crate) fn format_duration(d: std::time::Duration) -> String {
        let secs = d.as_secs();
        if secs < 60 {
            format!("{secs}s")
        } else {
            format!("{}m {:02}s", secs / 60, secs % 60)
        }
    }

    pub(crate) fn label(&self) -> String {
        if self.streaming {
            if let Some(d) = self.duration {
                let s = Self::format_duration(d);
                if d.as_secs() > 0 {
                    format!("Thinking... ({s})")
                } else {
                    "Thinking...".into()
                }
            } else {
                "Thinking...".into()
            }
        } else if let Some(d) = self.duration {
            let s = Self::format_duration(d);
            format!("Thought for {s}")
        } else {
            "Thought".into()
        }
    }

    pub(crate) fn header_line(&self) -> Line {
        Line::prefixed(self.label(), crate::glyphs::pick("• ","• ","* "), "  ")
    }

    pub(crate) fn fold_card_lines(&self, content: Vec<Line>, collapsed: bool) -> Vec<Line> {
        if collapsed {
            vec![self.header_line()]
        } else {
            let mut lines = vec![self.header_line()];
            for line in content {
                lines.push(Line::prefixed(line.content, "│ ", "│ "));
            }
            lines
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CodeBlockHeader {
    pub language: String,
    pub line_count: usize,
    pub raw_source: Option<String>,
}

#[allow(dead_code)]
impl CodeBlockHeader {
    pub(crate) fn new(language: impl Into<String>, line_count: usize) -> Self {
        Self {
            language: language.into(),
            line_count,
            raw_source: None,
        }
    }

    pub(crate) fn with_source(mut self, source: impl Into<String>) -> Self {
        self.raw_source = Some(source.into());
        self
    }

    pub(crate) fn language_badge(&self) -> &str {
        let trimmed = self.language.trim();
        if trimmed.is_empty() {
            "code"
        } else {
            trimmed
        }
    }

    pub(crate) fn line_count_label(&self) -> String {
        if self.line_count == 1 {
            "1 line".to_string()
        } else {
            format!("{} lines", self.line_count)
        }
    }

    pub(crate) fn label(&self) -> String {
        format!("[{}] · {}", self.language_badge(), self.line_count_label())
    }

    pub(crate) fn osc52_sequence(&self) -> Option<String> {
        let text = self.raw_source.as_deref()?;
        const OSC52_MAX_RAW_BYTES: usize = 100_000;
        if text.len() > OSC52_MAX_RAW_BYTES {
            return None;
        }
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
        let tmux = std::env::var_os("TMUX").is_some();
        if tmux {
            Some(format!("\x1bPtmux;\x1b\x1b]52;c;{encoded}\x07\x1b\\"))
        } else {
            Some(format!("\x1b]52;c;{encoded}\x07"))
        }
    }

    pub(crate) fn header_line(&self) -> Line {
        let text = format!(
            "\x1b[2m─── \x1b[0m\x1b[1;36m[{}]\x1b[0m \x1b[2m({})\x1b[0m",
            self.language_badge(),
            self.line_count_label()
        );
        Line::prefixed(text, "  ", "  ")
    }
}

