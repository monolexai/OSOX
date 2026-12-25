use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::OnceLock;

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use syntect::highlighting::Highlighter as SyntectHighlighter;
use syntect::highlighting::{FontStyle, Style as SyntectStyle};
use syntect::parsing::{Scope, SyntaxSet};
use syntect::util::LinesWithEndings;
use two_face::theme::EmbeddedThemeName;

pub(crate) const MAX_HIGHLIGHT_BYTES: usize = 512 * 1024;
pub(crate) const MAX_HIGHLIGHT_LINES: usize = 10_000;
const MAX_HIGHLIGHT_LINE_BYTES: usize = 4 * 1024;

static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
static THEMES: OnceLock<two_face::theme::EmbeddedLazyThemeSet> = OnceLock::new();

pub(crate) use crate::CodeTheme as HighlightTheme;

thread_local! {
    static ACTIVE_THEME: Cell<HighlightTheme> = const { Cell::new(HighlightTheme::Zenburn) };
}

pub(crate) fn with_highlight_theme<T>(theme: HighlightTheme, render: impl FnOnce() -> T) -> T {
    ACTIVE_THEME.with(|active| {
        let prior = active.replace(theme);
        struct Reset<'a>(&'a Cell<HighlightTheme>, HighlightTheme);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _reset = Reset(active, prior);
        render()
    })
}

pub(crate) fn syntax_set() -> &'static SyntaxSet {
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

pub(crate) fn convert_style(source: SyntectStyle) -> Style {
    let mut style = Style::new().fg(Color::Rgb(
        source.foreground.r,
        source.foreground.g,
        source.foreground.b,
    ));
    if source.font_style.contains(FontStyle::BOLD) {
        style = style.add_modifier(Modifier::BOLD);
    }
    if source.font_style.contains(FontStyle::ITALIC) {
        style = style.add_modifier(Modifier::ITALIC);
    }
    style
}

pub(crate) fn resolved_theme(theme: HighlightTheme) -> std::borrow::Cow<'static, syntect::highlighting::Theme> {
    use std::borrow::Cow;
    use syntect::highlighting::{Color as Ink, StyleModifier, Theme, ThemeItem, ThemeSettings};
    let theme = theme.base();
    if let HighlightTheme::Palette(palette) = theme {
        let ink = |hex: u32| { let [_, r, g, b] = hex.to_be_bytes(); Ink { r, g, b, a: 255 } };
        let mut scopes = Vec::new();
        for (scope, (color, font_style)) in crate::syntax_roles::SELECTORS.into_iter().zip([
            (palette.comment, Some(FontStyle::ITALIC)), (palette.keyword, Some(FontStyle::BOLD)),
            (palette.string, None), (palette.number, None), (palette.function, None),
            (palette.type_name, None), (palette.attribute, None),
        ]) {
            scopes.push(ThemeItem {
                scope: scope.parse().expect("static syntax scope selectors"),
                style: StyleModifier { foreground: Some(ink(color)), font_style, ..Default::default() },
            });
        }
        return Cow::Owned(Theme {
            name: Some("Shared surface theme".into()),
            settings: ThemeSettings { foreground: Some(ink(palette.text)), ..Default::default() },
            scopes,
            ..Default::default()
        });
    }
    let name = match theme {
        HighlightTheme::Zenburn => EmbeddedThemeName::Zenburn,
        HighlightTheme::Mocha => EmbeddedThemeName::CatppuccinMocha,
        HighlightTheme::Latte => EmbeddedThemeName::CatppuccinLatte,
        HighlightTheme::Palette(_) | HighlightTheme::Overlay(_) => unreachable!(),
    };
    Cow::Borrowed(THEMES.get_or_init(two_face::theme::extra).get(name))
}

pub(crate) fn syntax_for(language: &str) -> Option<&'static syntect::parsing::SyntaxReference> {
    let normalized = language.to_ascii_lowercase();
    let token = match normalized.as_str() {
        "csharp" | "c-sharp" => "c#",
        "cu" | "cuh" | "cppm" | "cxxm" | "ixx" => "cpp",
        "golang" => "go",
        "python3" => "python",
        "shell" | "sh" => "bash",
        "rs" => "rust",
        "py" => "python",
        "js" => "javascript",
        "ts" => "typescript",
        _ => language,
    };
    syntax_set()
        .find_syntax_by_token(token)
        .or_else(|| syntax_set().find_syntax_by_name(token))
        .or_else(|| syntax_set().find_syntax_by_extension(language))
}

pub(crate) struct CodeStream {
    inner: Option<super::highlight_streaming::StreamingCodeHighlighter>,
    theme: HighlightTheme,
    roles: Option<crate::CodeHighlighter>,
    bytes: usize,
    lines: usize,
}

struct CachedCode {
    language: String,
    source: String,
    theme: HighlightTheme,
    lines: Vec<Line<'static>>,
    stream: CodeStream,
    retained_bytes: usize,
}

const STREAM_CACHE_ENTRIES: usize = 4;
const STREAM_CACHE_BYTES: usize = 2 * 1024 * 1024;

thread_local! {
    static STREAM_CACHE: RefCell<VecDeque<CachedCode>> = const { RefCell::new(VecDeque::new()) };
}

pub(crate) fn clear_stream_cache() {
    STREAM_CACHE.with(|cache| cache.borrow_mut().clear());
}

impl CodeStream {
    pub(crate) fn new(source: &str, language: &str, theme: HighlightTheme) -> Option<Self> {
        if matches!(theme, HighlightTheme::Overlay(_)) {
            if exceeds_highlight_limits(source.len(),source.lines().count()) || source.lines().any(|line| line.len() > MAX_HIGHLIGHT_LINE_BYTES) { return None; }
            if let Some(mut roles) = crate::CodeHighlighter::new(language,theme) {
                for line in LinesWithEndings::from(source) { roles.line(line)?; }
                return Some(Self { inner:None,theme,roles:Some(roles),bytes:source.len(),lines:source.lines().count() });
            }
        }
        let resolved = resolved_theme(theme);
        let context = super::highlight_streaming::Context {
            syntaxes: syntax_set(),
            syntax: syntax_for(language),
            theme: &resolved,
            revision: theme.revision(),
            max_bytes: MAX_HIGHLIGHT_BYTES,
            max_lines: MAX_HIGHLIGHT_LINES,
            max_line_bytes: MAX_HIGHLIGHT_LINE_BYTES,
        };
        Some(Self {
            inner: Some(super::highlight_streaming::StreamingCodeHighlighter::new(
                source, &context,
            )?),
            theme,
            roles: None, bytes: source.len(), lines: source.lines().count(),
        })
    }

    pub(crate) fn append(
        &mut self,
        appended: &str,
        theme: HighlightTheme,
    ) -> Option<Vec<Span<'static>>> {
        if theme != self.theme {
            self.inner = None;
            self.roles = None;
            return None;
        }
        if let Some(roles) = &mut self.roles {
            self.bytes = self.bytes.checked_add(appended.len())?;
            self.lines = self.lines.checked_add(appended.lines().count())?;
            if !appended.ends_with('\n') || exceeds_highlight_limits(self.bytes,self.lines)
                || appended.lines().any(|line| line.len() > MAX_HIGHLIGHT_LINE_BYTES) { self.roles = None; return None; }
            let mut result = Vec::new();
            for line in LinesWithEndings::from(appended) {
                result.extend(roles.line(line)?.into_iter().map(|(style,text)| Span::styled(text.to_owned(),style)));
            }
            return Some(result);
        }
        let resolved = resolved_theme(theme);
        let context = super::highlight_streaming::Context {
            syntaxes: syntax_set(),
            syntax: None,
            theme: &resolved,
            revision: theme.revision(),
            max_bytes: MAX_HIGHLIGHT_BYTES,
            max_lines: MAX_HIGHLIGHT_LINES,
            max_line_bytes: MAX_HIGHLIGHT_LINE_BYTES,
        };
        let inner = self.inner.take()?;
        let (inner, fragments) = inner.append(appended, &context)?;
        self.inner = Some(inner);
        Some(
            fragments
                .into_iter()
                .map(|(style, text)| match style {
                    Some(style) => Span::styled(text, convert_style(style)),
                    None => Span::raw(text),
                })
                .collect(),
        )
    }
}

pub(crate) fn highlight_code_to_lines(code: &str, lang: &str) -> Vec<Line<'static>> {
    let theme = ACTIVE_THEME.with(Cell::get);
    let eligible = code.ends_with('\n')
        && code.len() <= MAX_HIGHLIGHT_BYTES
        && code.lines().count() <= MAX_HIGHLIGHT_LINES
        && !code
            .lines()
            .any(|line| line.len() > MAX_HIGHLIGHT_LINE_BYTES);
    if eligible {
        let hit = STREAM_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let position = cache
                .iter()
                .position(|entry| entry.language == lang && entry.theme == theme)?;
            let mut entry = cache.remove(position)?;
            if entry.source == code {
                let lines = entry.lines.clone();
                cache.push_back(entry);
                return Some(lines);
            }
            if code.starts_with(&entry.source) {
                let appended = &code[entry.source.len()..];
                if let Some(spans) = entry.stream.append(appended, theme) {
                    let added = stream_spans_to_lines(spans);
                    entry.retained_bytes += retained_code_bytes(appended, &added);
                    entry.lines.extend(added);
                    entry.source.push_str(appended);
                    let lines = entry.lines.clone();
                    cache.push_back(entry);
                    trim_stream_cache(&mut cache);
                    return Some(lines);
                }
            }
            None
        });
        if let Some(lines) = hit {
            return lines;
        }
    }

    let (lines, highlighter) = highlight_code_to_lines_uncached(code, lang);
    if eligible && let Some(roles) = highlighter {
        let stream = CodeStream {
            inner: None, theme, roles: Some(roles), bytes: code.len(), lines: lines.len(),
        };
        STREAM_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.retain(|entry| !(entry.language == lang && entry.theme == theme));
            cache.push_back(CachedCode {
                language: lang.to_owned(),
                source: code.to_owned(),
                theme,
                retained_bytes: retained_code_bytes(code, &lines),
                lines: lines.clone(),
                stream,
            });
            trim_stream_cache(&mut cache);
        });
    }
    lines
}

fn highlight_code_to_lines_uncached(code: &str, lang: &str) -> (Vec<Line<'static>>, Option<crate::CodeHighlighter>) {
    let fallback = || {
        let mut lines: Vec<_> = code
            .lines()
            .map(|line| Line::from(line.to_owned()))
            .collect();
        if lines.is_empty() {
            lines.push(Line::default());
        }
        (lines, None)
    };
    if code.is_empty()
        || code.len() > MAX_HIGHLIGHT_BYTES
        || code.lines().count() > MAX_HIGHLIGHT_LINES
        || code
            .lines()
            .any(|line| line.len() > MAX_HIGHLIGHT_LINE_BYTES)
    {
        return fallback();
    }
    let normalized = lang.to_ascii_lowercase();
    let token = match normalized.as_str() {
        "csharp" | "c-sharp" => "c#",
        "cu" | "cuh" | "cppm" | "cxxm" | "ixx" => "cpp",
        "golang" => "go",
        "python3" => "python",
        "shell" => "bash",
        "rs" => "rust",
        "py" => "python",
        "sh" => "bash",
        "js" => "javascript",
        "ts" => "typescript",
        _ => lang,
    };
    let syntaxes = syntax_set();
    let Some(syntax) = syntaxes
        .find_syntax_by_token(token)
        .or_else(|| syntaxes.find_syntax_by_extension(token))
    else {
        return fallback();
    };
    let _ = syntax;
    let Some(mut highlighter) = crate::CodeHighlighter::new(lang,ACTIVE_THEME.with(Cell::get)) else { return fallback(); };
    let mut output = Vec::new();
    for source_line in LinesWithEndings::from(code) {
        let Some(ranges) = highlighter.line(source_line) else {
            return fallback();
        };
        let mut spans = Vec::new();
        for (style, text) in ranges {
            let text = text.trim_end_matches(['\n', '\r']);
            if !text.is_empty() {
                spans.push(Span::styled(text.to_owned(), style));
            }
        }
        if spans.is_empty() {
            spans.push(Span::raw(String::new()));
        }
        output.push(Line::from(spans));
    }
    if output.is_empty() {
        fallback()
    } else {
        (output, Some(highlighter))
    }
}

fn stream_spans_to_lines(spans: Vec<Span<'static>>) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut current = Vec::new();
    for span in spans {
        let style = span.style;
        for part in span.content.split_inclusive('\n') {
            let complete = part.ends_with('\n');
            let text = part.trim_end_matches(['\n', '\r']);
            if !text.is_empty() {
                current.push(Span::styled(text.to_owned(), style));
            }
            if complete {
                if current.is_empty() {
                    current.push(Span::raw(String::new()));
                }
                lines.push(Line::from(std::mem::take(&mut current)));
            }
        }
    }
    if !current.is_empty() {
        lines.push(Line::from(current));
    }
    lines
}

fn retained_code_bytes(source: &str, lines: &[Line<'_>]) -> usize {
    source.len()
        + lines
            .iter()
            .flat_map(|line| &line.spans)
            .map(|span| span.content.len() + std::mem::size_of::<Span<'static>>())
            .sum::<usize>()
}

fn trim_stream_cache(cache: &mut VecDeque<CachedCode>) {
    while cache.len() > STREAM_CACHE_ENTRIES
        || cache
            .iter()
            .map(|entry| entry.retained_bytes)
            .sum::<usize>()
            > STREAM_CACHE_BYTES
    {
        cache.pop_front();
    }
}

pub(crate) fn exceeds_highlight_limits(total_bytes: usize, total_lines: usize) -> bool {
    total_bytes > MAX_HIGHLIGHT_BYTES || total_lines > MAX_HIGHLIGHT_LINES
}

pub(crate) fn highlight_code_to_styled_spans(
    code: &str,
    lang: &str,
) -> Option<Vec<Vec<Span<'static>>>> {
    let lines = highlight_code_to_lines(code, lang);
    if code.is_empty()
        || code.len() > MAX_HIGHLIGHT_BYTES
        || code.lines().count() > MAX_HIGHLIGHT_LINES
        || lines
            .iter()
            .all(|line| line.spans.iter().all(|span| span.style == Style::default()))
    {
        None
    } else {
        Some(lines.into_iter().map(|line| line.spans).collect())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DiffScopeBackgroundRgbs {
    pub(crate) inserted: Option<(u8, u8, u8)>,
    pub(crate) deleted: Option<(u8, u8, u8)>,
    pub(crate) inserted_word: Option<(u8, u8, u8)>,
    pub(crate) deleted_word: Option<(u8, u8, u8)>,
    pub(crate) deleted_text: Option<(u8, u8, u8)>,
}

pub(crate) fn diff_scope_background_rgbs() -> DiffScopeBackgroundRgbs {
    if let HighlightTheme::Palette(palette) = ACTIVE_THEME.with(Cell::get).base() {
        let rgb = |hex: u32| { let [_, r, g, b] = hex.to_be_bytes(); (r,g,b) };
        return DiffScopeBackgroundRgbs {
            inserted: Some(rgb(palette.diff_added)),
            deleted: Some(rgb(palette.diff_removed)),
            inserted_word: Some(rgb(palette.diff_added_word)),
            deleted_word: Some(rgb(palette.diff_removed_word)),
            deleted_text: (!palette.diff_removed_syntax).then(|| rgb(palette.diff_removed_text)),
        };
    }
    DiffScopeBackgroundRgbs::default()
}

pub(crate) fn diff_background_overrides() -> [Option<Color>; 5] {
    match ACTIVE_THEME.with(Cell::get) {
        HighlightTheme::Overlay(value) => [value.diff_added, value.diff_removed, value.diff_added_word,
            value.diff_removed_word, value.diff_removed_text],
        _ => [None; 5],
    }
}

pub(crate) fn foreground_style_for_scopes(scope_names: &[&str]) -> Option<Style> {
    if scope_names == ["entity.name.type", "support.type", "variable"] {
        if let HighlightTheme::Palette(palette) = ACTIVE_THEME.with(Cell::get) {
            let [_, r, g, b] = palette.type_name.to_be_bytes();
            return Some(Style::new().fg(Color::Rgb(r,g,b)));
        }
        return Some(Style::new().fg(Color::Rgb(249, 226, 175)));
    }
    foreground_style_for_scopes_in_theme(scope_names)
}

pub(crate) fn foreground_style_for_scopes_in_theme(scope_names: &[&str]) -> Option<Style> {
    let theme = resolved_theme(ACTIVE_THEME.with(Cell::get));
    let highlighter = SyntectHighlighter::new(&theme);
    scope_names.iter().find_map(|name| {
        let scope = Scope::new(name).ok()?;
        let color = highlighter.style_mod_for_stack(&[scope]).foreground?;
        Some(Style::new().fg(Color::Rgb(color.r, color.g, color.b)))
    })
}

