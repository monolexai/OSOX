use std::ops::Range;
use std::path::Path;

pub use ratatui::style::{Color, Modifier, Style};
pub use ratatui::text::{Line as StyledLine, Span as StyledSpan};

extern crate self as codex_git_utils;
extern crate self as codex_terminal_detection;
extern crate self as codex_utils_path_uri;
extern crate self as codex_utils_string;

mod donor;
mod memory_citations;
mod unicode;
mod width;
mod style_policy;
pub use style_policy::{exact_foreground, foreground_is_exact, patch_style, visual_style};
mod syntax_roles;
pub use syntax_roles::CodeHighlighter;
mod fences;
pub use fences::{FencedCode, fenced_code_blocks, has_syntax};

pub use unicode::width as grapheme_width;
pub use memory_citations::{AssistantTextProjection, project_assistant_text, visible_assistant_text};

pub use donor::diff_paths::get_git_repo_root;
pub use donor::markdown_render::preferences::MarkdownRendering;
pub use donor::path_uri::PathUri;
pub use donor::string::normalize_markdown_hash_location_suffix;
pub use donor::terminal_detection::{Multiplexer, TerminalInfo, TerminalName, terminal_info};
pub use diffy;

pub fn ansi256_index(rgb: (u8, u8, u8)) -> u8 {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<(u8, u8, u8), u8>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some(index) = cache.lock().ok().and_then(|cache| cache.get(&rgb).copied()) { return index; }
    let index = (16u16..=255).min_by(|a, b| {
        donor::color::perceptual_distance(ansi256_rgb(*a as u8), rgb)
            .total_cmp(&donor::color::perceptual_distance(ansi256_rgb(*b as u8), rgb))
    }).unwrap_or(255) as u8;
    if let Ok(mut cache) = cache.lock() {
        if cache.len() >= 1024 { cache.clear(); }
        cache.insert(rgb, index);
    }
    index
}

pub fn ansi16_index(rgb: (u8,u8,u8)) -> u8 {
    (0u8..16).min_by(|a,b| donor::color::perceptual_distance(ansi256_rgb(*a), rgb)
        .total_cmp(&donor::color::perceptual_distance(ansi256_rgb(*b), rgb))).unwrap_or(7)
}

pub fn ansi256_rgb(index: u8) -> (u8, u8, u8) {
    donor::terminal_palette::XTERM_COLORS[usize::from(index)]
}

pub fn color_contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let luminance = |(r, g, b): (u8, u8, u8)| {
        let linear = |v: u8| { let v = f64::from(v) / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn color_hue((r,g,b): (u8,u8,u8)) -> Option<f32> {
    let (r,g,b)=(f32::from(r),f32::from(g),f32::from(b));
    let maximum=r.max(g).max(b); let delta=maximum-r.min(g).min(b);
    if delta<1.0 { return None; }
    Some(60.0*if maximum==r { ((g-b)/delta).rem_euclid(6.0) }
        else if maximum==g { (b-r)/delta+2.0 } else { (r-g)/delta+4.0 })
}

pub fn readable_ansi256(index: u8, background: (u8, u8, u8)) -> u8 {
    if color_contrast(ansi256_rgb(index), background) >= 4.5 { return index; }
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<(u8, (u8,u8,u8)), u8>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let key = (index, background);
    if let Some(found) = cache.lock().ok().and_then(|cache| cache.get(&key).copied()) { return found; }
    let target = ansi256_rgb(index);
    let readable:Vec<_>=(16u16..=255).filter(|candidate| color_contrast(ansi256_rgb(*candidate as u8),background)>=4.5).collect();
    let hue_distance=|candidate:u16| match (color_hue(target),color_hue(ansi256_rgb(candidate as u8))) {
        (Some(a),Some(b))=>{ let distance=(a-b).abs(); Some(distance.min(360.0-distance)) },
        _=>None,
    };
    let closest_hue=readable.iter().filter_map(|candidate|hue_distance(*candidate)).min_by(f32::total_cmp);
    let found = readable.into_iter().filter(|candidate| closest_hue.is_none_or(|closest| hue_distance(*candidate).is_some_and(|distance|distance<=closest+10.0)))
        .min_by(|a, b| donor::color::perceptual_distance(ansi256_rgb(*a as u8), target)
            .total_cmp(&donor::color::perceptual_distance(ansi256_rgb(*b as u8), target)))
        .map_or(index, |index| index as u8);
    if let Ok(mut cache) = cache.lock() {
        if cache.len() >= 1024 { cache.clear(); }
        cache.insert(key, found);
    }
    found
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CodeTheme {
    #[default]
    Zenburn,
    Mocha,
    Latte,
    Palette(SyntaxPalette),
    Overlay(SyntaxOverlay),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyntaxBase { Zenburn, Mocha, Latte, Palette(SyntaxPalette) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntaxOverlay {
    pub base: SyntaxBase,
    pub foregrounds: [Option<Color>; 8],
    pub background: Option<Color>,
    pub diff_added: Option<Color>,
    pub diff_removed: Option<Color>,
    pub diff_added_word: Option<Color>,
    pub diff_removed_word: Option<Color>,
    pub diff_removed_text: Option<Color>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntaxPalette {
    pub text: u32,
    pub comment: u32,
    pub keyword: u32,
    pub string: u32,
    pub number: u32,
    pub function: u32,
    pub type_name: u32,
    pub attribute: u32,
    pub diff_added: u32,
    pub diff_removed: u32,
    pub diff_added_word: u32,
    pub diff_removed_word: u32,
    pub diff_removed_text: u32,
    pub diff_removed_syntax: bool,
}

impl CodeTheme {
    pub fn base(self) -> Self {
        match self {
            Self::Overlay(overlay) => match overlay.base {
                SyntaxBase::Zenburn => Self::Zenburn, SyntaxBase::Mocha => Self::Mocha,
                SyntaxBase::Latte => Self::Latte, SyntaxBase::Palette(value) => Self::Palette(value),
            },
            value => value,
        }
    }

    pub fn syntax_base(self) -> SyntaxBase {
        match self.base() {
            Self::Zenburn => SyntaxBase::Zenburn, Self::Mocha => SyntaxBase::Mocha,
            Self::Latte => SyntaxBase::Latte, Self::Palette(value) => SyntaxBase::Palette(value),
            Self::Overlay(_) => unreachable!(),
        }
    }

    pub fn revision(self) -> u64 {
        match self {
            Self::Zenburn => 0,
            Self::Mocha => 1,
            Self::Latte => 2,
            Self::Overlay(overlay) => overlay.revision,
            Self::Palette(p) => [p.text, p.comment, p.keyword, p.string, p.number,
                p.function, p.type_name, p.attribute, p.diff_added, p.diff_removed, p.diff_added_word,
                p.diff_removed_word, p.diff_removed_text, u32::from(p.diff_removed_syntax)].into_iter().fold(0xcbf29ce484222325_u64,
                    |hash, color| color.to_be_bytes().into_iter().fold(hash, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))),
        }
    }

    pub fn syntect_theme(self) -> std::borrow::Cow<'static, syntect::highlighting::Theme> {
        donor::highlight::resolved_theme(self)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColorLevel {
    TrueColor,
    Ansi256,
    Ansi16,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default)]
pub struct DiffRenderOptions {
    pub theme: CodeTheme,
    pub background: Option<(u8, u8, u8)>,
    pub color_level: ColorLevel,
    pub repo_root: Option<std::path::PathBuf>,
    pub home: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiffChange {
    Add {
        content: String,
    },
    Delete {
        content: String,
    },
    Update {
        unified_diff: String,
    },
    Move {
        unified_diff: String,
        destination: std::path::PathBuf,
    },
}

#[derive(Debug)]
pub struct RenderedDiffLine {
    pub line: StyledLine<'static>,
    pub prefix_cells: Option<usize>,
    pub soft_wrapped: Option<bool>,
    pub source_line: Option<usize>,
}

impl From<ColorLevel> for donor::terminal_palette::StdoutColorLevel {
    fn from(value: ColorLevel) -> Self {
        match value {
            ColorLevel::TrueColor => Self::TrueColor,
            ColorLevel::Ansi256 => Self::Ansi256,
            ColorLevel::Ansi16 => Self::Ansi16,
            ColorLevel::Unknown => Self::Unknown,
        }
    }
}

pub struct StreamingCodeRenderer {
    inner: donor::highlight::CodeStream,
    theme: CodeTheme,
}

impl StreamingCodeRenderer {
    pub fn new(source: &str, language: &str, theme: CodeTheme) -> Option<Self> {
        Some(Self {
            inner: donor::highlight::CodeStream::new(source, language, theme.into())?,
            theme,
        })
    }

    pub fn append(&mut self, appended: &str, theme: CodeTheme) -> Option<Vec<StyledSpan<'static>>> {
        if theme != self.theme {
            return None;
        }
        self.inner.append(appended, theme.into())
    }
}

pub fn render_diff(
    changes: impl IntoIterator<Item = (std::path::PathBuf, DiffChange)>,
    cwd: &Path,
    width: usize,
    options: DiffRenderOptions,
) -> Vec<StyledLine<'static>> {
    render_diff_detailed(changes, cwd, width, options)
        .into_iter()
        .map(|line| line.line)
        .collect()
}

pub fn render_diff_detailed(
    changes: impl IntoIterator<Item = (std::path::PathBuf, DiffChange)>,
    cwd: &Path,
    width: usize,
    options: DiffRenderOptions,
) -> Vec<RenderedDiffLine> {
    render_diff_rows(changes, cwd, width, options, false)
}

pub fn render_diff_detailed_unnumbered(
    changes: impl IntoIterator<Item = (std::path::PathBuf, DiffChange)>,
    cwd: &Path,
    width: usize,
    options: DiffRenderOptions,
) -> Vec<RenderedDiffLine> {
    render_diff_rows(changes, cwd, width, options, true)
}

fn render_diff_rows(
    changes: impl IntoIterator<Item = (std::path::PathBuf, DiffChange)>,
    cwd: &Path,
    width: usize,
    options: DiffRenderOptions,
    unnumbered: bool,
) -> Vec<RenderedDiffLine> {
    let changes = changes
        .into_iter()
        .map(|(path, change)| {
            let change = match change {
                DiffChange::Add { content } => donor::diff_model::FileChange::Add { content },
                DiffChange::Delete { content } => donor::diff_model::FileChange::Delete { content },
                DiffChange::Update { unified_diff } => donor::diff_model::FileChange::Update {
                    unified_diff,
                    move_path: None,
                },
                DiffChange::Move {
                    unified_diff,
                    destination,
                } => donor::diff_model::FileChange::Update {
                    unified_diff,
                    move_path: Some(destination),
                },
            };
            (path, change)
        })
        .collect::<std::collections::HashMap<_, _>>();
    let context = donor::diff_context::DiffContext {
        background: options.background,
        color_level: options.color_level.into(),
        repo_root: options.repo_root,
        home: options.home,
        unnumbered,
    };
    let rendered = donor::diff_context::with_context(context, || {
        donor::highlight::with_highlight_theme(options.theme.into(), || {
            donor::diff_render::create_diff_summary_detailed(&changes, cwd, width)
        })
    });
    rendered
        .lines
        .into_iter()
        .zip(rendered.metadata)
        .map(|(line, metadata)| RenderedDiffLine {
            line,
            prefix_cells: metadata.map(|metadata| metadata.prefix_cells),
            soft_wrapped: metadata.map(|metadata| metadata.soft_wrapped),
            source_line: metadata.map(|metadata| metadata.source_line),
        })
        .collect()
}

#[path = "../../vendor/codex/upstream/codex-rs/tui/src/render/line_utils.rs"]
pub(crate) mod donor_line_utils;
#[path = "../../vendor/codex/upstream/codex-rs/tui/src/line_truncation.rs"]
mod line_truncation;
#[path = "../../vendor/codex/upstream/codex-rs/tui/src/live_wrap.rs"]
mod live_wrap;
#[path = "../../vendor/codex/upstream/codex-rs/tui/src/markdown_text_merge.rs"]
mod markdown_text_merge;
#[path = "../../vendor/codex/upstream/codex-rs/tui/src/wrapping.rs"]
mod wrapping;

#[path = "../../vendor/codex/upstream/codex-rs/tui/src/assistant_directives.rs"]
mod assistant_directives;
#[path = "../../vendor/codex/upstream/codex-rs/tui/src/markdown.rs"]
mod markdown;
#[path = "../../vendor/codex/upstream/codex-rs/tui/src/table_detect.rs"]
mod table_detect;

pub(crate) use donor::git_action_directives;
pub(crate) use donor::{markdown_render, terminal_hyperlinks};

mod color {
    pub(crate) use crate::donor::color::*;
}
mod diff_model {
    pub(crate) use crate::donor::diff_model::*;
}
mod exec_command {
    pub(crate) use crate::donor::diff_paths::relativize_to_home;
}
mod terminal_palette {
    pub(crate) use crate::donor::terminal_palette::*;
}

mod inline_visualization {
    pub(crate) use crate::donor::inline_visualization::*;
}

mod style {
    pub(crate) use crate::donor::style::*;
}

mod render {
    pub(crate) use super::donor_line_utils as line_utils;

    pub(crate) mod highlight {
        pub(crate) use crate::donor::highlight::*;
    }
}

pub fn render_markdown(
    source: &str,
    width: usize,
    cwd: &Path,
) -> Vec<ratatui::text::Line<'static>> {
    render_markdown_with_blocks_and_theme(source, width, cwd, CodeTheme::default())
        .lines
        .into_iter()
        .map(|line| line.line)
        .collect()
}

pub fn render_markdown_with_theme(
    source: &str,
    width: usize,
    cwd: &Path,
    theme: CodeTheme,
) -> Vec<StyledLine<'static>> {
    render_markdown_with_blocks_and_theme(source, width, cwd, theme)
        .lines
        .into_iter()
        .map(|line| line.line)
        .collect()
}

pub fn render_markdown_source(source: &str, cwd: &Path) -> Vec<ratatui::text::Line<'static>> {
    render_markdown_source_with_blocks_and_theme(source, cwd, CodeTheme::default())
        .lines
        .into_iter()
        .map(|line| line.line)
        .collect()
}

pub fn markdown_heading_separator_before(source: &str, previous_heading: bool) -> Option<usize> {
    let normalized = markdown::unwrap_markdown_fences(source);
    let level = match pulldown_cmark::Parser::new(&normalized).next() {
        Some(pulldown_cmark::Event::Start(pulldown_cmark::Tag::Heading { level, .. })) => Some(level),
        _ => None,
    };
    level.map(|level| markdown_render::heading_separator_rows(Some(level), previous_heading))
}

pub fn markdown_ends_with_heading(source: &str) -> bool {
    let normalized = markdown::unwrap_markdown_fences(source);
    matches!(pulldown_cmark::Parser::new(&normalized).last(),
        Some(pulldown_cmark::Event::End(pulldown_cmark::TagEnd::Heading(_))))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderedLink {
    pub columns: Range<usize>,
    pub destination: String,
}

#[derive(Debug)]
pub struct RenderedLine {
    pub line: ratatui::text::Line<'static>,
    pub links: Vec<RenderedLink>,
    pub source_range: Option<Range<usize>>,
    pub soft_wrapped: Option<bool>,
    pub continuation: Option<StyledLine<'static>>,
    pub heading: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderedBlockKind {
    Code,
    Table,
    Math,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderedBlock {
    pub kind: RenderedBlockKind,
    pub source_range: Option<Range<usize>>,
    pub normalized_source_range: Range<usize>,
    pub emitted_lines: Range<usize>,
    pub fence: Option<RenderedFence>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderedFence {
    pub language: String,
    pub code: String,
    pub closed: bool,
}

#[derive(Debug)]
pub struct RenderedMarkdown {
    pub normalized_source: String,
    pub lines: Vec<RenderedLine>,
    pub blocks: Vec<RenderedBlock>,
    pub stable_source_prefix: Range<usize>,
    pub mutable_source_tail: Range<usize>,
    pub has_reference_link_definition: bool,
    pub first_top_level_block_is_html: bool,
}

pub fn render_markdown_with_blocks(source: &str, width: usize, cwd: &Path) -> RenderedMarkdown {
    render_markdown_with_blocks_and_theme(source, width, cwd, CodeTheme::default())
}

pub fn render_markdown_with_blocks_and_theme(
    source: &str,
    width: usize,
    cwd: &Path,
    theme: CodeTheme,
) -> RenderedMarkdown {
    render_markdown_detailed(source, Some(width), cwd, theme)
}

pub fn render_markdown_source_with_blocks(source: &str, cwd: &Path) -> RenderedMarkdown {
    render_markdown_source_with_blocks_and_theme(source, cwd, CodeTheme::default())
}

pub fn render_markdown_source_with_blocks_and_theme(
    source: &str,
    cwd: &Path,
    theme: CodeTheme,
) -> RenderedMarkdown {
    render_markdown_detailed(source, None, cwd, theme)
}

fn render_markdown_detailed(
    source: &str,
    width: Option<usize>,
    cwd: &Path,
    theme: CodeTheme,
) -> RenderedMarkdown {
    donor::highlight::with_highlight_theme(theme.into(), || {
        render_markdown_detailed_inner(source, width, cwd)
    })
}

fn render_markdown_detailed_inner(
    source: &str,
    width: Option<usize>,
    cwd: &Path,
) -> RenderedMarkdown {
    let normalized = markdown::unwrap_markdown_fences(source);
    let mut rendered = markdown_render::render_streaming_markdown_lines_with_width_and_cwd(
        &normalized,
        width,
        Some(cwd),
        &|_| false,
    );
    let block_render = markdown_render::render_markdown_lines_with_metadata(
        &normalized,
        width,
        Some(cwd),
        &|_| false,
    );
    if normalized != source {
        rendered.last_top_level_block_start = rendered
            .last_top_level_block_start
            .and_then(|boundary| source.strip_suffix(&normalized[boundary..]))
            .map(str::len);
    }
    let mutable_start = rendered.last_top_level_block_start.unwrap_or(0);
    let source_ranges_are_raw = normalized.as_ref() == source;
    let normalized_source = normalized.into_owned();
    let mut continuations = block_render.continuations.into_iter().peekable();
    let mut headings = block_render.headings.into_iter().peekable();
    RenderedMarkdown {
        normalized_source,
        lines: block_render
            .lines
            .into_iter()
            .enumerate()
            .map(|(index, line)| RenderedLine {
                continuation: continuations
                    .next_if(|(at, _)| *at == index)
                    .map(|(_, indent)| indent),
                heading: headings
                    .next_if(|(at, _)| *at == index)
                    .map(|(_, level)| level),
                links: line
                    .hyperlinks
                    .into_iter()
                    .filter_map(|link| {
                        terminal_hyperlinks::web_destination(&link.destination).map(|destination| {
                            RenderedLink {
                                columns: link.columns,
                                destination,
                            }
                        })
                    })
                    .collect(),
                line: line.line,
                source_range: None,
                soft_wrapped: None,
            })
            .collect(),
        blocks: block_render
            .blocks
            .into_iter()
            .map(|block| RenderedBlock {
                kind: match block.kind {
                    markdown_render::RenderBlockKind::Code => RenderedBlockKind::Code,
                    markdown_render::RenderBlockKind::Table => RenderedBlockKind::Table,
                    markdown_render::RenderBlockKind::Math => RenderedBlockKind::Math,
                },
                source_range: source_ranges_are_raw.then_some(block.source_range.clone()),
                normalized_source_range: block.source_range,
                emitted_lines: block.rendered_lines,
                fence: block.fence.map(|fence| RenderedFence {
                    language: fence.language,
                    code: fence.code,
                    closed: fence.closed,
                }),
            })
            .collect(),
        stable_source_prefix: 0..mutable_start,
        mutable_source_tail: mutable_start..source.len(),
        has_reference_link_definition: rendered.has_reference_link_definition,
        first_top_level_block_is_html: rendered.first_top_level_block_is_html,
    }
}

pub fn display_width(text: &str) -> usize {
    width::display_width(text)
}

pub fn with_markdown_rendering<T>(rendering: MarkdownRendering, render: impl FnOnce() -> T) -> T {
    donor::markdown_render::preferences::with_rendering(rendering, render)
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MathSpans {
    pub displays: Vec<Range<usize>>,
    pub pending_start: Option<usize>,
}

pub fn math_spans(source: &str) -> MathSpans {
    let (displays, pending_start) = markdown_render::math_spans(source);
    MathSpans {
        displays,
        pending_start,
    }
}

pub fn clear_render_caches() {
    donor::highlight::clear_stream_cache();
}

