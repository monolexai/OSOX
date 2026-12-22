use std::{collections::VecDeque, sync::Arc};
use syntect::util::LinesWithEndings;

const MAX_BYTES: usize = 64 * 1024;
const MAX_LINES: usize = 2048;
const MAX_LINE_BYTES: usize = 4096;
const CACHE_BYTES: usize = 256 * 1024;
const CACHE_ENTRIES: usize = 8;

pub(crate) use ox_output::CodeTheme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub text: String,
    pub foreground: Option<ox_output::Color>,
    pub exact: bool,
    pub background: Option<ox_output::Color>,
    pub bold: bool,
}

impl Span {
    pub fn prefix(&self, background: Option<ox_output::Color>) -> String {
        let mut prefix = String::new();
        if background.is_none() && crate::palette::colour_allowed() {
            if let Some(color) = self.background { prefix.push_str(&format!("\x1b[{}m",super::markdown_output::color_code(color,true))); }
        }
        if let Some(color) = self.foreground { prefix.push_str(&crate::color256::syntax_color(color,self.exact,background.or(self.background))); }
        prefix
    }
}

#[derive(Debug)]
struct Cached {
    language: String,
    source: String,
    spans: Arc<Vec<Span>>,
    bytes: usize,
}

#[derive(Default)]
pub(crate) struct Highlighter {
    theme: CodeTheme,
    cache: VecDeque<Cached>,
    bytes: usize,
}

impl std::fmt::Debug for Highlighter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Highlighter").field("theme", &self.theme)
            .field("bytes", &self.bytes).finish()
    }
}

impl Highlighter {
    pub fn theme(&self) -> CodeTheme { self.theme }

    pub fn set_theme(&mut self, theme: CodeTheme) {
        if self.theme != theme {
            self.theme = theme;
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
        self.bytes = 0;
    }

    pub fn highlight(&mut self, language: &str, source: &str) -> Arc<Vec<Span>> {
        if let Some(entry) = self.cache.iter().find(|entry| entry.language == language && entry.source == source) {
            return Arc::clone(&entry.spans);
        }
        if source.len() > MAX_BYTES || source.lines().count() > MAX_LINES
            || source.lines().any(|line| line.len() > MAX_LINE_BYTES) || language.is_empty() || language.len() > 128
        {
            return plain(source);
        }
        let Some(mut parser) = ox_output::CodeHighlighter::new(language,self.theme) else {
            return plain(source);
        };
        let mut spans = Vec::new();
        for line in LinesWithEndings::from(source) {
            let Some(parts) = parser.line(line) else { return plain(source); };
            for (style, text) in parts {
                spans.push(Span {
                    text: text.into(),
                    foreground: style.fg,
                    exact: ox_output::foreground_is_exact(style),
                    background: style.bg,
                    bold: style.add_modifier.contains(ox_output::Modifier::BOLD),
                });
            }
        }
        let bytes = source.len() + language.len() + spans.iter().map(|span| span.text.len() + std::mem::size_of::<Span>()).sum::<usize>();
        let spans = Arc::new(spans);
        if bytes <= CACHE_BYTES {
            while self.bytes + bytes > CACHE_BYTES || self.cache.len() >= CACHE_ENTRIES {
                if let Some(old) = self.cache.pop_front() { self.bytes -= old.bytes; } else { break; }
            }
            self.cache.push_back(Cached { language: language.into(), source: source.into(), spans: spans.clone(), bytes });
            self.bytes += bytes;
        }
        spans
    }
}

fn plain(source: &str) -> Arc<Vec<Span>> {
    Arc::new(vec![Span { text: source.into(), foreground: None, exact: false, background:None, bold: false }])
}

