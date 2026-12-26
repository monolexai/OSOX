use diffy::Hunk;
use ratatui::style::Color;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::style::Stylize;
use ratatui::text::Line as RtLine;
use ratatui::text::Span as RtSpan;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;

use unicode_width::UnicodeWidthChar;

const TAB_REPLACEMENT: &str = "    ";
const TAB_WIDTH: usize = TAB_REPLACEMENT.len();

const DARK_TC_ADD_LINE_BG_RGB: (u8, u8, u8) = (33, 58, 43);
const DARK_TC_DEL_LINE_BG_RGB: (u8, u8, u8) = (74, 34, 29);
const LIGHT_TC_ADD_LINE_BG_RGB: (u8, u8, u8) = (218, 251, 225);
const LIGHT_TC_DEL_LINE_BG_RGB: (u8, u8, u8) = (255, 235, 233);
const LIGHT_TC_ADD_NUM_BG_RGB: (u8, u8, u8) = (172, 238, 187);
const LIGHT_TC_DEL_NUM_BG_RGB: (u8, u8, u8) = (255, 206, 203);
const LIGHT_TC_GUTTER_FG_RGB: (u8, u8, u8) = (31, 35, 40);

const DARK_256_ADD_LINE_BG_IDX: u8 = 22;
const DARK_256_DEL_LINE_BG_IDX: u8 = 52;
const LIGHT_256_ADD_LINE_BG_IDX: u8 = 194;
const LIGHT_256_DEL_LINE_BG_IDX: u8 = 224;
const LIGHT_256_ADD_NUM_BG_IDX: u8 = 157;
const LIGHT_256_DEL_NUM_BG_IDX: u8 = 217;
const LIGHT_256_GUTTER_FG_IDX: u8 = 236;

const DARK_TC_ADD_WORD_BG_RGB: (u8, u8, u8) = (46, 95, 60);
const DARK_TC_DEL_WORD_BG_RGB: (u8, u8, u8) = (110, 42, 36);
const DARK_256_ADD_WORD_BG_IDX: u8 = 28;
const DARK_256_DEL_WORD_BG_IDX: u8 = 88;

const WORD_DIFF_LINE_BYTES: usize = 2048;
const WORD_DIFF_MAX_CHANGED: f64 = 0.4;

use crate::color::is_light;
use crate::diff_model::FileChange;
use crate::exec_command::relativize_to_home;
use crate::render::highlight::DiffScopeBackgroundRgbs;
use crate::render::highlight::diff_scope_background_rgbs;
use crate::render::highlight::exceeds_highlight_limits;
use crate::render::highlight::highlight_code_to_styled_spans;
use crate::render::line_utils::prefix_lines;
use crate::terminal_palette::StdoutColorLevel;
use crate::terminal_palette::default_bg;
use crate::terminal_palette::indexed_color;
use crate::terminal_palette::rgb_color;
use crate::terminal_palette::stdout_color_level;
use codex_git_utils::get_git_repo_root;
use codex_terminal_detection::TerminalName;
use codex_terminal_detection::terminal_info;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DiffLineMetadata {
    pub(crate) prefix_cells: usize,
    pub(crate) soft_wrapped: bool,
    pub(crate) source_line: usize,
}

pub(crate) struct DiffRenderOutput {
    pub(crate) lines: Vec<RtLine<'static>>,
    pub(crate) metadata: Vec<Option<DiffLineMetadata>>,
}

thread_local! {
    static METADATA_COLLECTOR: RefCell<Option<Vec<Option<DiffLineMetadata>>>> = const { RefCell::new(None) };
}

fn record_diff_rows(count: usize, prefix_cells: usize, source_line: usize) {
    METADATA_COLLECTOR.with(|collector| {
        if let Some(rows) = collector.borrow_mut().as_mut() {
            rows.extend((0..count).map(|index| {
                Some(DiffLineMetadata {
                    prefix_cells,
                    soft_wrapped: index > 0,
                    source_line,
                })
            }));
        }
    });
}

fn record_non_source_row() {
    METADATA_COLLECTOR.with(|collector| {
        if let Some(rows) = collector.borrow_mut().as_mut() {
            rows.push(None);
        }
    });
}

#[derive(Clone, Copy)]
pub(crate) enum DiffLineType {
    Insert,
    Delete,
    Context,
}

#[derive(Clone, Copy, Debug)]
enum DiffTheme {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiffColorLevel {
    TrueColor,
    Ansi256,
    Ansi16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RichDiffColorLevel {
    TrueColor,
    Ansi256,
}

impl RichDiffColorLevel {
    fn from_diff_color_level(level: DiffColorLevel) -> Option<Self> {
        match level {
            DiffColorLevel::TrueColor => Some(Self::TrueColor),
            DiffColorLevel::Ansi256 => Some(Self::Ansi256),
            DiffColorLevel::Ansi16 => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct ResolvedDiffBackgrounds {
    add: Option<Color>,
    del: Option<Color>,
    add_word: Option<Color>,
    del_word: Option<Color>,
    del_text: Option<Color>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct DiffRenderStyleContext {
    theme: DiffTheme,
    color_level: DiffColorLevel,
    diff_backgrounds: ResolvedDiffBackgrounds,
}

fn resolve_diff_backgrounds(
    theme: DiffTheme,
    color_level: DiffColorLevel,
) -> ResolvedDiffBackgrounds {
    let mut resolved = resolve_diff_backgrounds_for(theme, color_level, diff_scope_background_rgbs());
    let [added, removed, added_word, removed_word, removed_text] =
        crate::donor::highlight::diff_background_overrides();
    let project = |color| match color {
        Color::Rgb(r,g,b) => match color_level {
            DiffColorLevel::Ansi16 => Color::Indexed(crate::ansi16_index((r,g,b))),
            DiffColorLevel::TrueColor => color,
            _ => Color::Indexed(crate::ansi256_index((r,g,b))),
        },
        Color::Indexed(index) if index >= 16 && matches!(color_level,DiffColorLevel::Ansi16) => Color::Indexed(crate::ansi16_index(crate::ansi256_rgb(index))),
        color => color,
    };
    if let Some(color) = added { resolved.add = Some(project(color)); }
    if let Some(color) = removed { resolved.del = Some(project(color)); }
    if RichDiffColorLevel::from_diff_color_level(color_level).is_some() {
        if let Some(color) = added_word { resolved.add_word = Some(project(color)); }
        if let Some(color) = removed_word { resolved.del_word = Some(project(color)); }
    }
    if let Some(color) = removed_text { resolved.del_text = Some(project(color)); }
    resolved
}

pub(crate) fn current_diff_render_style_context() -> DiffRenderStyleContext {
    let theme = diff_theme();
    let color_level = diff_color_level();
    let diff_backgrounds = resolve_diff_backgrounds(theme, color_level);
    DiffRenderStyleContext {
        theme,
        color_level,
        diff_backgrounds,
    }
}

fn resolve_diff_backgrounds_for(
    theme: DiffTheme,
    color_level: DiffColorLevel,
    scope_backgrounds: DiffScopeBackgroundRgbs,
) -> ResolvedDiffBackgrounds {
    let mut resolved = fallback_diff_backgrounds(theme, color_level);
    let Some(level) = RichDiffColorLevel::from_diff_color_level(color_level) else {
        return resolved;
    };

    if let Some(rgb) = scope_backgrounds.inserted {
        resolved.add = Some(color_from_rgb_for_level(rgb, level));
    }
    if let Some(rgb) = scope_backgrounds.deleted {
        resolved.del = Some(color_from_rgb_for_level(rgb, level));
    }
    if let Some(rgb) = scope_backgrounds.inserted_word {
        resolved.add_word = Some(color_from_rgb_for_level(rgb, level));
    }
    if let Some(rgb) = scope_backgrounds.deleted_word {
        resolved.del_word = Some(color_from_rgb_for_level(rgb, level));
    }
    if let Some(rgb) = scope_backgrounds.deleted_text {
        resolved.del_text = Some(color_from_rgb_for_level(rgb, level));
    }
    resolved
}

fn fallback_diff_backgrounds(
    theme: DiffTheme,
    color_level: DiffColorLevel,
) -> ResolvedDiffBackgrounds {
    match RichDiffColorLevel::from_diff_color_level(color_level) {
        Some(level) => ResolvedDiffBackgrounds {
            add: Some(add_line_bg(theme, level)),
            del: Some(del_line_bg(theme, level)),
            add_word: Some(add_word_bg(theme, level)),
            del_word: Some(del_word_bg(theme, level)),
            del_text: None,
        },
        None => ResolvedDiffBackgrounds::default(),
    }
}

fn color_from_rgb_for_level(rgb: (u8, u8, u8), color_level: RichDiffColorLevel) -> Color {
    match color_level {
        RichDiffColorLevel::TrueColor => rgb_color(rgb),
        RichDiffColorLevel::Ansi256 => quantize_rgb_to_ansi256(rgb),
    }
}

fn quantize_rgb_to_ansi256(target: (u8, u8, u8)) -> Color {
    indexed_color(crate::ansi256_index(target))
}

pub(crate) fn create_diff_summary(
    changes: &HashMap<PathBuf, FileChange>,
    cwd: &Path,
    wrap_cols: usize,
) -> Vec<RtLine<'static>> {
    create_diff_summary_detailed(changes, cwd, wrap_cols).lines
}

pub(crate) fn create_diff_summary_detailed(
    changes: &HashMap<PathBuf, FileChange>,
    cwd: &Path,
    wrap_cols: usize,
) -> DiffRenderOutput {
    let rows = collect_rows(changes);
    render_changes_block(rows, wrap_cols, cwd)
}

struct Row<'a> {
    path: &'a Path,
    move_path: Option<&'a Path>,
    added: usize,
    removed: usize,
    change: &'a FileChange,
}

fn collect_rows(changes: &HashMap<PathBuf, FileChange>) -> Vec<Row<'_>> {
    let mut rows = Vec::with_capacity(changes.len());
    for (path, change) in changes.iter() {
        let (added, removed) = line_counts(change);
        let move_path = match change {
            FileChange::Update {
                move_path: Some(new),
                ..
            } => Some(new.as_path()),
            _ => None,
        };
        rows.push(Row {
            path: path.as_path(),
            move_path,
            added,
            removed,
            change,
        });
    }
    rows.sort_by(|left, right| left.path.cmp(right.path));
    rows
}

fn line_counts(change: &FileChange) -> (usize, usize) {
    match change {
        FileChange::Add { content } => (content.lines().count(), 0),
        FileChange::Delete { content } => (0, content.lines().count()),
        FileChange::Update { unified_diff, .. } => calculate_add_remove_from_diff(unified_diff),
    }
}

fn render_line_count_summary(added: usize, removed: usize) -> Vec<RtSpan<'static>> {
    let mut spans = Vec::new();
    spans.push("(".into());
    spans.push(format!("+{added}").green());
    spans.push(" ".into());
    spans.push(format!("-{removed}").red());
    spans.push(")".into());
    spans
}

fn render_changes_block(rows: Vec<Row<'_>>, wrap_cols: usize, cwd: &Path) -> DiffRenderOutput {
    let mut out: Vec<RtLine<'static>> = Vec::new();
    let mut metadata: Vec<Option<DiffLineMetadata>> = Vec::new();

    let render_path = |row: &Row<'_>| -> Vec<RtSpan<'static>> {
        let mut spans = Vec::new();
        spans.push(display_path_for(row.path, cwd).into());
        if let Some(move_path) = row.move_path {
            spans.push(format!(" → {}", display_path_for(move_path, cwd)).into());
        }
        spans
    };

    let total_added: usize = rows.iter().map(|r| r.added).sum();
    let total_removed: usize = rows.iter().map(|r| r.removed).sum();
    let file_count = rows.len();
    let noun = if file_count == 1 { "file" } else { "files" };
    let mut header_spans: Vec<RtSpan<'static>> = vec!["• ".dim()];
    if let [row] = &rows[..] {
        let verb = match row.change {
            FileChange::Add { .. } => "Added",
            FileChange::Delete { .. } => "Deleted",
            _ => "Edited",
        };
        header_spans.push(verb.bold());
        header_spans.push(" ".into());
        header_spans.extend(render_path(row));
        header_spans.push(" ".into());
        header_spans.extend(render_line_count_summary(row.added, row.removed));
    } else {
        header_spans.push("Edited".bold());
        header_spans.push(format!(" {file_count} {noun} ").into());
        header_spans.extend(render_line_count_summary(total_added, total_removed));
    }
    out.push(RtLine::from(header_spans));
    metadata.push(None);

    for (idx, r) in rows.into_iter().enumerate() {
        if idx > 0 {
            out.push("".into());
            metadata.push(None);
        }
        let skip_file_header = file_count == 1;
        if !skip_file_header {
            let mut header: Vec<RtSpan<'static>> = Vec::new();
            header.push("  ╰ ".dim());
            header.extend(render_path(&r));
            header.push(" ".into());
            header.extend(render_line_count_summary(r.added, r.removed));
            out.push(RtLine::from(header));
            metadata.push(None);
        }

        let lang_path = r.move_path.unwrap_or(r.path);
        let lang = detect_lang_for_path(lang_path);
        let mut lines = vec![];
        let prefix = "    ";
        let content_width = wrap_cols.saturating_sub(prefix.len());
        let previous = METADATA_COLLECTOR.with(|collector| collector.replace(Some(Vec::new())));
        render_change(r.change, &mut lines, content_width, lang.as_deref());
        let line_metadata = METADATA_COLLECTOR
            .with(|collector| collector.replace(previous))
            .unwrap_or_default();
        out.extend(prefix_lines(lines, prefix.into(), prefix.into()));
        metadata.extend(line_metadata.into_iter().map(|entry| {
            entry.map(|entry| DiffLineMetadata {
                prefix_cells: entry.prefix_cells + prefix.len(),
                ..entry
            })
        }));
    }

    DiffRenderOutput {
        lines: out,
        metadata,
    }
}

fn detect_lang_for_path(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    Some(ext.to_string())
}

fn render_change(
    change: &FileChange,
    out: &mut Vec<RtLine<'static>>,
    width: usize,
    lang: Option<&str>,
) {
    let style_context = current_diff_render_style_context();
    match change {
        FileChange::Add { content } => {
            let syntax_lines = lang.and_then(|l| highlight_code_to_styled_spans(content, l));
            let line_number_width = line_number_width(content.lines().count());
            for (i, raw) in content.lines().enumerate() {
                let syn = syntax_lines.as_ref().and_then(|sl| sl.get(i));
                if let Some(spans) = syn {
                    out.extend(push_wrapped_diff_line_inner_with_theme_and_color_level(
                        i + 1,
                        DiffLineType::Insert,
                        raw,
                        width,
                        line_number_width,
                        Some(spans),
                        style_context.theme,
                        style_context.color_level,
                        style_context.diff_backgrounds,
                    ));
                } else {
                    out.extend(push_wrapped_diff_line_inner_with_theme_and_color_level(
                        i + 1,
                        DiffLineType::Insert,
                        raw,
                        width,
                        line_number_width,
                        None,
                        style_context.theme,
                        style_context.color_level,
                        style_context.diff_backgrounds,
                    ));
                }
            }
        }
        FileChange::Delete { content } => {
            let syntax_lines = lang.and_then(|l| highlight_code_to_styled_spans(content, l));
            let line_number_width = line_number_width(content.lines().count());
            for (i, raw) in content.lines().enumerate() {
                let syn = syntax_lines.as_ref().and_then(|sl| sl.get(i));
                if let Some(spans) = syn {
                    out.extend(push_wrapped_diff_line_inner_with_theme_and_color_level(
                        i + 1,
                        DiffLineType::Delete,
                        raw,
                        width,
                        line_number_width,
                        Some(spans),
                        style_context.theme,
                        style_context.color_level,
                        style_context.diff_backgrounds,
                    ));
                } else {
                    out.extend(push_wrapped_diff_line_inner_with_theme_and_color_level(
                        i + 1,
                        DiffLineType::Delete,
                        raw,
                        width,
                        line_number_width,
                        None,
                        style_context.theme,
                        style_context.color_level,
                        style_context.diff_backgrounds,
                    ));
                }
            }
        }
        FileChange::Update { unified_diff, .. } => {
            if let Ok(patch) = diffy::Patch::from_str(unified_diff) {
                let mut max_line_number = 0;
                let mut total_diff_bytes: usize = 0;
                let mut total_diff_lines: usize = 0;
                for h in patch.hunks() {
                    let mut old_ln = h.old_range().start();
                    let mut new_ln = h.new_range().start();
                    for l in h.lines() {
                        let text = match l {
                            diffy::Line::Insert(t)
                            | diffy::Line::Delete(t)
                            | diffy::Line::Context(t) => t,
                        };
                        total_diff_bytes += text.len();
                        total_diff_lines += 1;
                        match l {
                            diffy::Line::Insert(_) => {
                                max_line_number = max_line_number.max(new_ln);
                                new_ln += 1;
                            }
                            diffy::Line::Delete(_) => {
                                max_line_number = max_line_number.max(old_ln);
                                old_ln += 1;
                            }
                            diffy::Line::Context(_) => {
                                max_line_number = max_line_number.max(new_ln);
                                old_ln += 1;
                                new_ln += 1;
                            }
                        }
                    }
                }

                let small = !exceeds_highlight_limits(total_diff_bytes, total_diff_lines);
                let diff_lang = if small { lang } else { None };

                let line_number_width = if super::diff_context::current().unnumbered {
                    1
                } else {
                    line_number_width(max_line_number)
                };
                let mut is_first_hunk = true;
                for h in patch.hunks() {
                    if !is_first_hunk {
                        let spacer = format!("{:width$} ", "", width = line_number_width.max(1));
                        let spacer_span = RtSpan::styled(
                            spacer,
                            style_gutter_for(
                                DiffLineType::Context,
                                style_context.theme,
                                style_context.color_level,
                            ),
                        );
                        out.push(RtLine::from(vec![spacer_span, "⋮".dim()]));
                        record_non_source_row();
                    }
                    is_first_hunk = false;

                    let lines = h.lines();
                    let hunk_syntax = diff_lang.and_then(|language| hunk_syntax_spans(lines, language));
                    let emphasis = if small { word_emphasis(lines) } else { vec![Vec::new(); lines.len()] };
                    let mut old_ln = h.old_range().start();
                    let mut new_ln = h.new_range().start();
                    for (line_idx, l) in lines.iter().enumerate() {
                        let syntax_spans = hunk_syntax
                            .as_ref()
                            .and_then(|syntax_lines| syntax_lines.get(line_idx))
                            .and_then(Option::as_deref);
                        let (kind, text, number) = match l {
                            diffy::Line::Insert(text) => (DiffLineType::Insert, *text, new_ln),
                            diffy::Line::Delete(text) => (DiffLineType::Delete, *text, old_ln),
                            diffy::Line::Context(text) => (DiffLineType::Context, *text, new_ln),
                        };
                        out.extend(push_wrapped_diff_line_emphasized(
                            number,
                            kind,
                            text.trim_end_matches('\n'),
                            width,
                            line_number_width,
                            syntax_spans,
                            &emphasis[line_idx],
                            style_context,
                        ));
                        match kind {
                            DiffLineType::Insert => new_ln += 1,
                            DiffLineType::Delete => old_ln += 1,
                            DiffLineType::Context => {
                                old_ln += 1;
                                new_ln += 1;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn hunk_syntax_spans(
    lines: &[diffy::Line<'_, str>],
    language: &str,
) -> Option<Vec<Option<Vec<RtSpan<'static>>>>> {
    let side = |keep: fn(&diffy::Line<'_, str>) -> bool| {
        let picked: Vec<&str> = lines.iter().filter(|line| keep(line)).map(line_text).collect();
        if picked.is_empty() {
            return Some(Vec::new());
        }
        let spans = highlight_code_to_styled_spans(&picked.concat(), language)?;
        (spans.len() == picked.len()).then_some(spans)
    };
    let old = side(|line| !matches!(line, diffy::Line::Insert(_)))?;
    let new = side(|line| !matches!(line, diffy::Line::Delete(_)))?;
    let (mut old, mut new) = (old.into_iter(), new.into_iter());
    Some(
        lines
            .iter()
            .map(|line| match line {
                diffy::Line::Delete(_) => old.next(),
                diffy::Line::Insert(_) => new.next(),
                diffy::Line::Context(_) => {
                    old.next();
                    new.next()
                }
            })
            .collect(),
    )
}

fn line_text<'a>(line: &diffy::Line<'a, str>) -> &'a str {
    match line {
        diffy::Line::Insert(text) | diffy::Line::Delete(text) | diffy::Line::Context(text) => *text,
    }
}

fn word_emphasis(lines: &[diffy::Line<'_, str>]) -> Vec<Vec<std::ops::Range<usize>>> {
    let mut emphasis = vec![Vec::new(); lines.len()];
    let mut index = 0;
    while index < lines.len() {
        if !matches!(lines[index], diffy::Line::Delete(_)) {
            index += 1;
            continue;
        }
        let removed = index;
        while index < lines.len() && matches!(lines[index], diffy::Line::Delete(_)) {
            index += 1;
        }
        let added = index;
        while index < lines.len() && matches!(lines[index], diffy::Line::Insert(_)) {
            index += 1;
        }
        for offset in 0..(added - removed).min(index - added) {
            let old = line_text(&lines[removed + offset]).trim_end_matches('\n');
            let new = line_text(&lines[added + offset]).trim_end_matches('\n');
            if let Some((old_ranges, new_ranges)) = changed_words(old, new) {
                emphasis[removed + offset] = old_ranges;
                emphasis[added + offset] = new_ranges;
            }
        }
    }
    emphasis
}

fn changed_words(
    old: &str,
    new: &str,
) -> Option<(Vec<std::ops::Range<usize>>, Vec<std::ops::Range<usize>>)> {
    if old.len() > WORD_DIFF_LINE_BYTES || new.len() > WORD_DIFF_LINE_BYTES {
        return None;
    }
    let (old_tokens, new_tokens) = (word_tokens(old), word_tokens(new));
    let old_words: Vec<&str> = old_tokens.iter().map(|range| &old[range.clone()]).collect();
    let new_words: Vec<&str> = new_tokens.iter().map(|range| &new[range.clone()]).collect();
    let mut old_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut new_ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut changed = 0;
    let mut push = |ranges: &mut Vec<std::ops::Range<usize>>, text: &str, range: std::ops::Range<usize>| {
        changed += text[range.clone()].chars().count();
        match ranges.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => ranges.push(range),
        }
    };
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &old_words, &new_words) {
        let (tag, old_span, new_span) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            continue;
        }
        if !old_span.is_empty() {
            let range = old_tokens[old_span.start].start..old_tokens[old_span.end - 1].end;
            push(&mut old_ranges, old, range);
        }
        if !new_span.is_empty() {
            let range = new_tokens[new_span.start].start..new_tokens[new_span.end - 1].end;
            push(&mut new_ranges, new, range);
        }
    }
    let total = old.chars().count() + new.chars().count();
    if changed == 0 || total == 0 || changed as f64 / total as f64 > WORD_DIFF_MAX_CHANGED {
        return None;
    }
    Some((old_ranges, new_ranges))
}

fn word_tokens(text: &str) -> Vec<std::ops::Range<usize>> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let kind = class(c);
        let mut end = start + c.len_utf8();
        if kind != 0 {
            while let Some(&(at, next)) = chars.peek() {
                if class(next) != kind {
                    break;
                }
                end = at + next.len_utf8();
                chars.next();
            }
        }
        tokens.push(start..end);
    }
    tokens
}

fn emphasize(
    spans: Vec<RtSpan<'static>>,
    ranges: &[std::ops::Range<usize>],
    fill: Option<Color>,
) -> Vec<RtSpan<'static>> {
    let Some(fill) = fill else { return spans };
    if ranges.is_empty() {
        return spans;
    }
    let mut result = Vec::with_capacity(spans.len() + ranges.len() * 2);
    let mut position = 0;
    for span in spans {
        let text = span.content.as_ref();
        let end = position + text.len();
        let mut cuts: Vec<usize> = ranges
            .iter()
            .flat_map(|range| [range.start, range.end])
            .filter(|cut| *cut > position && *cut < end)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        cuts.push(end);
        let mut from = position;
        for cut in cuts {
            let piece = &text[from - position..cut - position];
            if !piece.is_empty() {
                let inside = ranges.iter().any(|range| range.start <= from && from < range.end);
                let style = if inside { span.style.bg(fill) } else { span.style };
                result.push(RtSpan::styled(piece.to_string(), style));
            }
            from = cut;
        }
        position = end;
    }
    result
}

pub(crate) fn display_path_for(path: &Path, cwd: &Path) -> String {
    if path.is_relative() {
        return path.display().to_string();
    }

    if let Ok(stripped) = path.strip_prefix(cwd) {
        return stripped.display().to_string();
    }

    let path_in_same_repo = match (get_git_repo_root(cwd), get_git_repo_root(path)) {
        (Some(cwd_repo), Some(path_repo)) => cwd_repo == path_repo,
        _ => false,
    };
    let chosen = if path_in_same_repo {
        pathdiff::diff_paths(path, cwd).unwrap_or_else(|| path.to_path_buf())
    } else {
        relativize_to_home(path)
            .map(|p| PathBuf::from_iter([Path::new("~"), p.as_path()]))
            .unwrap_or_else(|| path.to_path_buf())
    };
    chosen.display().to_string()
}

pub(crate) fn calculate_add_remove_from_diff(diff: &str) -> (usize, usize) {
    if let Ok(patch) = diffy::Patch::from_str(diff) {
        patch
            .hunks()
            .iter()
            .flat_map(Hunk::lines)
            .fold((0, 0), |(a, d), l| match l {
                diffy::Line::Insert(_) => (a + 1, d),
                diffy::Line::Delete(_) => (a, d + 1),
                diffy::Line::Context(_) => (a, d),
            })
    } else {
        (0, 0)
    }
}

pub(crate) fn push_wrapped_diff_line_with_style_context(
    line_number: usize,
    kind: DiffLineType,
    text: &str,
    width: usize,
    line_number_width: usize,
    style_context: DiffRenderStyleContext,
) -> Vec<RtLine<'static>> {
    push_wrapped_diff_line_inner_with_theme_and_color_level(
        line_number,
        kind,
        text,
        width,
        line_number_width,
        None,
        style_context.theme,
        style_context.color_level,
        style_context.diff_backgrounds,
    )
}

pub(crate) fn push_wrapped_diff_line_with_syntax_and_style_context(
    line_number: usize,
    kind: DiffLineType,
    text: &str,
    width: usize,
    line_number_width: usize,
    syntax_spans: &[RtSpan<'static>],
    style_context: DiffRenderStyleContext,
) -> Vec<RtLine<'static>> {
    push_wrapped_diff_line_inner_with_theme_and_color_level(
        line_number,
        kind,
        text,
        width,
        line_number_width,
        Some(syntax_spans),
        style_context.theme,
        style_context.color_level,
        style_context.diff_backgrounds,
    )
}

#[allow(clippy::too_many_arguments)]
fn push_wrapped_diff_line_inner_with_theme_and_color_level(
    line_number: usize,
    kind: DiffLineType,
    text: &str,
    width: usize,
    line_number_width: usize,
    syntax_spans: Option<&[RtSpan<'static>]>,
    theme: DiffTheme,
    color_level: DiffColorLevel,
    diff_backgrounds: ResolvedDiffBackgrounds,
) -> Vec<RtLine<'static>> {
    push_wrapped_diff_line_core(
        line_number,
        kind,
        text,
        width,
        line_number_width,
        syntax_spans,
        &[],
        DiffRenderStyleContext { theme, color_level, diff_backgrounds },
    )
}

#[allow(clippy::too_many_arguments)]
fn push_wrapped_diff_line_emphasized(
    line_number: usize,
    kind: DiffLineType,
    text: &str,
    width: usize,
    line_number_width: usize,
    syntax_spans: Option<&[RtSpan<'static>]>,
    emphasis: &[std::ops::Range<usize>],
    style_context: DiffRenderStyleContext,
) -> Vec<RtLine<'static>> {
    push_wrapped_diff_line_core(
        line_number,
        kind,
        text,
        width,
        line_number_width,
        syntax_spans,
        emphasis,
        style_context,
    )
}

#[allow(clippy::too_many_arguments)]
fn push_wrapped_diff_line_core(
    line_number: usize,
    kind: DiffLineType,
    text: &str,
    width: usize,
    line_number_width: usize,
    syntax_spans: Option<&[RtSpan<'static>]>,
    emphasis: &[std::ops::Range<usize>],
    context: DiffRenderStyleContext,
) -> Vec<RtLine<'static>> {
    let DiffRenderStyleContext { theme, color_level, diff_backgrounds } = context;
    let plain_removed = matches!(kind, DiffLineType::Delete)
        .then_some(diff_backgrounds.del_text)
        .flatten();
    let syntax_spans = if plain_removed.is_some() { None } else { syntax_spans };
    let word_fill = match kind {
        DiffLineType::Insert => diff_backgrounds.add_word,
        DiffLineType::Delete => diff_backgrounds.del_word,
        DiffLineType::Context => None,
    };
    let ln_str = if super::diff_context::current().unnumbered {
        String::new()
    } else {
        line_number.to_string()
    };

    let gutter_width = line_number_width.max(1);
    let prefix_cols = gutter_width + 1;

    let (sign_char, sign_style, content_style) = match kind {
        DiffLineType::Insert => (
            '+',
            style_sign_add(theme, color_level, diff_backgrounds),
            style_add(theme, color_level, diff_backgrounds),
        ),
        DiffLineType::Delete => (
            '-',
            style_sign_del(theme, color_level, diff_backgrounds),
            style_del(theme, color_level, diff_backgrounds),
        ),
        DiffLineType::Context => (' ', style_context(), style_context()),
    };
    let sign_style = word_fill.map_or(sign_style, |fill| sign_style.bg(fill));
    let content_style = plain_removed.map_or(content_style, |ink| content_style.fg(ink));

    let line_bg = style_line_bg_for(kind, diff_backgrounds);
    let gutter_style = style_gutter_for(kind, theme, color_level);

    if let Some(syn_spans) = syntax_spans {
        let gutter = format!("{ln_str:>gutter_width$} ");
        let sign = format!("{sign_char}");
        let styled: Vec<RtSpan<'static>> = syn_spans
            .iter()
            .map(|sp| {
                let style = if matches!(kind, DiffLineType::Delete) {
                    sp.style.add_modifier(Modifier::DIM)
                } else {
                    sp.style
                };
                RtSpan::styled(sp.content.clone().into_owned(), style)
            })
            .collect();
        let spelled: usize = styled.iter().map(|span| span.content.len()).sum();
        let styled = if spelled == text.len() { emphasize(styled, emphasis, word_fill) } else { styled };

        let available_content_cols = width.saturating_sub(prefix_cols + 1).max(1);

        let wrapped_chunks = wrap_styled_spans(&styled, available_content_cols);

        let mut lines: Vec<RtLine<'static>> = Vec::new();
        for (i, chunk) in wrapped_chunks.into_iter().enumerate() {
            let mut row_spans: Vec<RtSpan<'static>> = Vec::new();
            if i == 0 {
                row_spans.push(RtSpan::styled(gutter.clone(), gutter_style));
                row_spans.push(RtSpan::styled(sign.clone(), sign_style));
            } else {
                let cont_gutter = format!("{:gutter_width$}  ", "");
                row_spans.push(RtSpan::styled(cont_gutter, gutter_style));
            }
            row_spans.extend(chunk);
            lines.push(RtLine::from(row_spans).style(line_bg));
        }
        record_diff_rows(lines.len(), gutter_width + 2, line_number);
        return lines;
    }

    let available_content_cols = width.saturating_sub(prefix_cols + 1).max(1);
    let styled = emphasize(vec![RtSpan::styled(text.to_string(), content_style)], emphasis, word_fill);
    let wrapped_chunks = wrap_styled_spans(&styled, available_content_cols);

    let mut lines: Vec<RtLine<'static>> = Vec::new();
    for (i, chunk) in wrapped_chunks.into_iter().enumerate() {
        let mut row_spans: Vec<RtSpan<'static>> = Vec::new();
        if i == 0 {
            let gutter = format!("{ln_str:>gutter_width$} ");
            let sign = format!("{sign_char}");
            row_spans.push(RtSpan::styled(gutter, gutter_style));
            row_spans.push(RtSpan::styled(sign, sign_style));
        } else {
            let cont_gutter = format!("{:gutter_width$}  ", "");
            row_spans.push(RtSpan::styled(cont_gutter, gutter_style));
        }
        row_spans.extend(chunk);
        lines.push(RtLine::from(row_spans).style(line_bg));
    }

    record_diff_rows(lines.len(), gutter_width + 2, line_number);
    lines
}

fn wrap_styled_spans(spans: &[RtSpan<'static>], max_cols: usize) -> Vec<Vec<RtSpan<'static>>> {
    let mut result: Vec<Vec<RtSpan<'static>>> = Vec::new();
    let mut current_line: Vec<RtSpan<'static>> = Vec::new();
    let mut col: usize = 0;

    for span in spans {
        let style = span.style;
        let text = span.content.as_ref();
        let mut remaining = text;

        while !remaining.is_empty() {
            let mut byte_end = 0;
            let mut chars_col = 0;

            for ch in remaining.chars() {
                let w = ch.width().unwrap_or(if ch == '\t' { TAB_WIDTH } else { 0 });
                if col + chars_col + w > max_cols {
                    break;
                }
                byte_end += ch.len_utf8();
                chars_col += w;
            }

            if byte_end == 0 {
                if !current_line.is_empty() {
                    result.push(std::mem::take(&mut current_line));
                }
                let Some(ch) = remaining.chars().next() else {
                    break;
                };
                let ch_len = ch.len_utf8();
                current_line.push(RtSpan::styled(
                    remaining[..ch_len].replace('\t', TAB_REPLACEMENT),
                    style,
                ));
                col = ch.width().unwrap_or(if ch == '\t' { TAB_WIDTH } else { 1 });
                remaining = &remaining[ch_len..];
                continue;
            }

            let (chunk, rest) = remaining.split_at(byte_end);
            current_line.push(RtSpan::styled(chunk.replace('\t', TAB_REPLACEMENT), style));
            col += chars_col;
            remaining = rest;

            if col >= max_cols {
                result.push(std::mem::take(&mut current_line));
                col = 0;
            }
        }
    }

    if !current_line.is_empty() || result.is_empty() {
        result.push(current_line);
    }

    result
}

pub(crate) fn line_number_width(max_line_number: usize) -> usize {
    if max_line_number == 0 {
        1
    } else {
        max_line_number.to_string().len()
    }
}

fn diff_theme_for_bg(bg: Option<(u8, u8, u8)>) -> DiffTheme {
    if let Some(rgb) = bg
        && is_light(rgb)
    {
        return DiffTheme::Light;
    }
    DiffTheme::Dark
}

fn diff_theme() -> DiffTheme {
    diff_theme_for_bg(default_bg())
}

fn diff_color_level() -> DiffColorLevel {
    diff_color_level_for_terminal(
        stdout_color_level(),
        terminal_info().name,
        std::env::var_os("WT_SESSION").is_some(),
        has_force_color_override(),
    )
}

fn has_force_color_override() -> bool {
    std::env::var_os("FORCE_COLOR").is_some()
}

fn diff_color_level_for_terminal(
    stdout_level: StdoutColorLevel,
    terminal_name: TerminalName,
    has_wt_session: bool,
    has_force_color_override: bool,
) -> DiffColorLevel {
    if has_wt_session && !has_force_color_override {
        return DiffColorLevel::TrueColor;
    }

    let base = match stdout_level {
        StdoutColorLevel::TrueColor => DiffColorLevel::TrueColor,
        StdoutColorLevel::Ansi256 => DiffColorLevel::Ansi256,
        StdoutColorLevel::Ansi16 | StdoutColorLevel::Unknown => DiffColorLevel::Ansi16,
    };

    if stdout_level == StdoutColorLevel::Ansi16
        && terminal_name == TerminalName::WindowsTerminal
        && !has_force_color_override
    {
        DiffColorLevel::TrueColor
    } else {
        base
    }
}

fn style_line_bg_for(kind: DiffLineType, diff_backgrounds: ResolvedDiffBackgrounds) -> Style {
    match kind {
        DiffLineType::Insert => diff_backgrounds
            .add
            .map_or_else(Style::default, |bg| Style::default().bg(bg)),
        DiffLineType::Delete => diff_backgrounds
            .del
            .map_or_else(Style::default, |bg| Style::default().bg(bg)),
        DiffLineType::Context => Style::default(),
    }
}

fn style_context() -> Style {
    Style::default()
}

fn add_line_bg(theme: DiffTheme, color_level: RichDiffColorLevel) -> Color {
    match (theme, color_level) {
        (DiffTheme::Dark, RichDiffColorLevel::TrueColor) => rgb_color(DARK_TC_ADD_LINE_BG_RGB),
        (DiffTheme::Dark, RichDiffColorLevel::Ansi256) => indexed_color(DARK_256_ADD_LINE_BG_IDX),
        (DiffTheme::Light, RichDiffColorLevel::TrueColor) => rgb_color(LIGHT_TC_ADD_LINE_BG_RGB),
        (DiffTheme::Light, RichDiffColorLevel::Ansi256) => indexed_color(LIGHT_256_ADD_LINE_BG_IDX),
    }
}

fn del_line_bg(theme: DiffTheme, color_level: RichDiffColorLevel) -> Color {
    match (theme, color_level) {
        (DiffTheme::Dark, RichDiffColorLevel::TrueColor) => rgb_color(DARK_TC_DEL_LINE_BG_RGB),
        (DiffTheme::Dark, RichDiffColorLevel::Ansi256) => indexed_color(DARK_256_DEL_LINE_BG_IDX),
        (DiffTheme::Light, RichDiffColorLevel::TrueColor) => rgb_color(LIGHT_TC_DEL_LINE_BG_RGB),
        (DiffTheme::Light, RichDiffColorLevel::Ansi256) => indexed_color(LIGHT_256_DEL_LINE_BG_IDX),
    }
}

fn add_word_bg(theme: DiffTheme, color_level: RichDiffColorLevel) -> Color {
    match (theme, color_level) {
        (DiffTheme::Dark, RichDiffColorLevel::TrueColor) => rgb_color(DARK_TC_ADD_WORD_BG_RGB),
        (DiffTheme::Dark, RichDiffColorLevel::Ansi256) => indexed_color(DARK_256_ADD_WORD_BG_IDX),
        (DiffTheme::Light, level) => light_add_num_bg(level),
    }
}

fn del_word_bg(theme: DiffTheme, color_level: RichDiffColorLevel) -> Color {
    match (theme, color_level) {
        (DiffTheme::Dark, RichDiffColorLevel::TrueColor) => rgb_color(DARK_TC_DEL_WORD_BG_RGB),
        (DiffTheme::Dark, RichDiffColorLevel::Ansi256) => indexed_color(DARK_256_DEL_WORD_BG_IDX),
        (DiffTheme::Light, level) => light_del_num_bg(level),
    }
}

fn light_gutter_fg(color_level: DiffColorLevel) -> Color {
    match color_level {
        DiffColorLevel::TrueColor => rgb_color(LIGHT_TC_GUTTER_FG_RGB),
        DiffColorLevel::Ansi256 => indexed_color(LIGHT_256_GUTTER_FG_IDX),
        DiffColorLevel::Ansi16 => Color::Black,
    }
}

fn light_add_num_bg(color_level: RichDiffColorLevel) -> Color {
    match color_level {
        RichDiffColorLevel::TrueColor => rgb_color(LIGHT_TC_ADD_NUM_BG_RGB),
        RichDiffColorLevel::Ansi256 => indexed_color(LIGHT_256_ADD_NUM_BG_IDX),
    }
}

fn light_del_num_bg(color_level: RichDiffColorLevel) -> Color {
    match color_level {
        RichDiffColorLevel::TrueColor => rgb_color(LIGHT_TC_DEL_NUM_BG_RGB),
        RichDiffColorLevel::Ansi256 => indexed_color(LIGHT_256_DEL_NUM_BG_IDX),
    }
}

fn style_gutter_for(kind: DiffLineType, theme: DiffTheme, color_level: DiffColorLevel) -> Style {
    match (
        theme,
        kind,
        RichDiffColorLevel::from_diff_color_level(color_level),
    ) {
        (DiffTheme::Light, DiffLineType::Insert, None) => {
            Style::default().fg(light_gutter_fg(color_level))
        }
        (DiffTheme::Light, DiffLineType::Delete, None) => {
            Style::default().fg(light_gutter_fg(color_level))
        }
        (DiffTheme::Light, DiffLineType::Insert, Some(level)) => Style::default()
            .fg(light_gutter_fg(color_level))
            .bg(light_add_num_bg(level)),
        (DiffTheme::Light, DiffLineType::Delete, Some(level)) => Style::default()
            .fg(light_gutter_fg(color_level))
            .bg(light_del_num_bg(level)),
        _ => style_gutter_dim(),
    }
}

fn style_sign_add(
    theme: DiffTheme,
    color_level: DiffColorLevel,
    diff_backgrounds: ResolvedDiffBackgrounds,
) -> Style {
    match theme {
        DiffTheme::Light => Style::default().fg(Color::Green),
        DiffTheme::Dark => style_add(theme, color_level, diff_backgrounds),
    }
}

fn style_sign_del(
    theme: DiffTheme,
    color_level: DiffColorLevel,
    diff_backgrounds: ResolvedDiffBackgrounds,
) -> Style {
    match theme {
        DiffTheme::Light => Style::default().fg(Color::Red),
        DiffTheme::Dark => style_del(theme, color_level, diff_backgrounds),
    }
}

fn style_add(
    theme: DiffTheme,
    color_level: DiffColorLevel,
    diff_backgrounds: ResolvedDiffBackgrounds,
) -> Style {
    match (theme, color_level, diff_backgrounds.add) {
        (_, DiffColorLevel::Ansi16, _) => Style::default().fg(Color::Green),
        (DiffTheme::Light, DiffColorLevel::TrueColor, Some(bg))
        | (DiffTheme::Light, DiffColorLevel::Ansi256, Some(bg)) => Style::default().bg(bg),
        (DiffTheme::Dark, DiffColorLevel::TrueColor, Some(bg))
        | (DiffTheme::Dark, DiffColorLevel::Ansi256, Some(bg)) => {
            Style::default().fg(Color::Green).bg(bg)
        }
        (DiffTheme::Light, DiffColorLevel::TrueColor, None)
        | (DiffTheme::Light, DiffColorLevel::Ansi256, None) => Style::default(),
        (DiffTheme::Dark, DiffColorLevel::TrueColor, None)
        | (DiffTheme::Dark, DiffColorLevel::Ansi256, None) => Style::default().fg(Color::Green),
    }
}

fn style_del(
    theme: DiffTheme,
    color_level: DiffColorLevel,
    diff_backgrounds: ResolvedDiffBackgrounds,
) -> Style {
    match (theme, color_level, diff_backgrounds.del) {
        (_, DiffColorLevel::Ansi16, _) => Style::default().fg(Color::Red),
        (DiffTheme::Light, DiffColorLevel::TrueColor, Some(bg))
        | (DiffTheme::Light, DiffColorLevel::Ansi256, Some(bg)) => Style::default().bg(bg),
        (DiffTheme::Dark, DiffColorLevel::TrueColor, Some(bg))
        | (DiffTheme::Dark, DiffColorLevel::Ansi256, Some(bg)) => {
            Style::default().fg(Color::Red).bg(bg)
        }
        (DiffTheme::Light, DiffColorLevel::TrueColor, None)
        | (DiffTheme::Light, DiffColorLevel::Ansi256, None) => Style::default(),
        (DiffTheme::Dark, DiffColorLevel::TrueColor, None)
        | (DiffTheme::Dark, DiffColorLevel::Ansi256, None) => Style::default().fg(Color::Red),
    }
}

fn style_gutter_dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

