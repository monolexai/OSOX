// Copyright OpenAI. Licensed under Apache-2.0; see ../LICENSE and ../NOTICE.
use syntect::{
    easy::HighlightLines,
    highlighting::{HighlightState, Style, Theme},
    parsing::{ParseState, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

pub(crate) struct Context<'a> {
    pub syntaxes: &'a SyntaxSet,
    pub syntax: Option<&'a SyntaxReference>,
    pub theme: &'a Theme,
    pub revision: u64,
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_line_bytes: usize,
}

impl Context<'_> {
    fn exceeds(&self, bytes: usize, lines: usize, source: &str) -> bool {
        bytes > self.max_bytes || lines > self.max_lines
            || source.lines().any(|line| line.len() > self.max_line_bytes)
    }
}

pub(crate) struct StreamingCodeHighlighter {
    state: Option<HighlightedCode>,
}

struct HighlightedCode {
    bytes: usize,
    lines: usize,
    theme_revision: u64,
    syntax: (HighlightState, ParseState),
}

pub(crate) type Fragments = Vec<(Option<Style>, String)>;

impl StreamingCodeHighlighter {
    pub fn new(code: &str, context: &Context<'_>) -> Option<Self> {
        let lines = code.lines().count();
        let syntax = context.syntax.filter(|_| !context.exceeds(code.len(), lines, code));
        let Some(syntax) = syntax else { return Some(Self { state: None }); };
        let mut highlighter = HighlightLines::new(syntax, context.theme);
        for line in LinesWithEndings::from(code) {
            highlighter.highlight_line(line, context.syntaxes).ok()?;
        }
        Some(Self { state: Some(HighlightedCode {
            bytes: code.len(), lines, theme_revision: context.revision,
            syntax: highlighter.state(),
        }) })
    }

    pub fn append(mut self, appended: &str, context: &Context<'_>) -> Option<(Self, Fragments)> {
        if !appended.ends_with('\n') { return None; }
        let Some(mut state) = self.state.take() else {
            return Some((self, vec![(None, appended.to_string())]));
        };
        let bytes = state.bytes.checked_add(appended.len())?;
        let lines = state.lines.checked_add(appended.lines().count())?;
        if context.exceeds(bytes, lines, appended) || state.theme_revision != context.revision {
            return None;
        }
        let (highlight_state, parse_state) = state.syntax;
        let mut highlighter = HighlightLines::from_state(context.theme, highlight_state, parse_state);
        let mut rendered = Vec::new();
        for line in LinesWithEndings::from(appended) {
            let ranges = highlighter.highlight_line(line, context.syntaxes).ok()?;
            rendered.extend(ranges.into_iter().map(|(style, text)| (Some(style), text.to_owned())));
        }
        state.bytes = bytes;
        state.lines = lines;
        state.syntax = highlighter.state();
        self.state = Some(state);
        Some((self, rendered))
    }
}
