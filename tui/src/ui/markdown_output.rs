use super::layout::Line;
use ox_output::{Color, Modifier, StyledLine};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn color_code(color: Color, background: bool) -> String {
    let base = if background { 48 } else { 38 };
    match color {
        Color::Reset => if background { "49" } else { "39" }.into(),
        Color::Rgb(r, g, b) => crate::color256::code((r,g,b), background),
        Color::Indexed(index) => format!("{base};5;{}", if crate::color256::ansi16() && index >= 16 { ox_output::ansi16_index(ox_output::ansi256_rgb(index)) } else { index }),
        other => {
            let index = match other {
                Color::Black => 0,
                Color::Red => 1,
                Color::Green => 2,
                Color::Yellow => 3,
                Color::Blue => 4,
                Color::Magenta => 5,
                Color::Cyan => 6,
                Color::Gray => 7,
                Color::DarkGray => 8,
                Color::LightRed => 9,
                Color::LightGreen => 10,
                Color::LightYellow => 11,
                Color::LightBlue => 12,
                Color::LightMagenta => 13,
                Color::LightCyan => 14,
                Color::White => 15,
                _ => unreachable!(),
            };
            format!("{base};5;{index}")
        }
    }
}

pub(crate) fn background_fill(color: Color, columns: usize) -> String {
    if columns == 0 || !crate::palette::colour_allowed() { return String::new(); }
    format!("\x1b[{}m{}\x1b[49m", color_code(color, true), " ".repeat(columns))
}

pub(crate) fn styled_text(line: &StyledLine<'_>) -> String {
    let use_color = crate::palette::colour_allowed();
    let mut output = String::new();
    for span in &line.spans {
        if !use_color {
            output.push_str(&span.content);
            continue;
        }
        let carried = ox_output::patch_style(line.style,span.style);
        let exact = ox_output::foreground_is_exact(carried);
        let style = ox_output::visual_style(carried);
        let mut codes = Vec::new();
        if let Some(color) = style.fg {
            let explicit_bg = style.bg.and_then(|bg| match bg {
                Color::Rgb(r,g,b) => Some(ox_output::ansi256_rgb(ox_output::ansi256_index((r,g,b)))),
                Color::Indexed(index) if index>=16 => Some(ox_output::ansi256_rgb(index)),
                _ => None,
            });
            let adjusted = if !exact && !crate::color256::truecolor() { match color {
                Color::Rgb(r,g,b) => Color::Indexed(ox_output::readable_ansi256(ox_output::ansi256_index((r,g,b)), explicit_bg.unwrap_or_else(crate::color256::surface))),
                Color::Indexed(index) if index>=16 && explicit_bg.is_some() => Color::Indexed(ox_output::readable_ansi256(index,explicit_bg.unwrap())),
                _ => color,
            } } else { color };
            codes.push(color_code(adjusted, false));
        }
        if let Some(color) = style.bg {
            codes.push(color_code(color, true));
        }
        for (flag, code) in [
            (Modifier::BOLD, "1"),
            (Modifier::DIM, "2"),
            (Modifier::ITALIC, "3"),
            (Modifier::UNDERLINED, "4"),
            (Modifier::REVERSED, "7"),
            (Modifier::CROSSED_OUT, "9"),
        ] {
            if style.add_modifier.contains(flag) {
                codes.push(code.into());
            }
        }
        if !codes.is_empty() {
            output.push_str(&format!("\x1b[{}m", codes.join(";")));
        }
        output.push_str(&span.content);
        if !codes.is_empty() {
            output.push_str("\x1b[0m");
        }
    }
    output
}

pub(crate) fn linked_text(line: &ox_output::RenderedLine) -> String {
    if line.links.is_empty() {
        return styled_text(&line.line);
    }
    let mut output = String::new();
    let plain: String = line
        .line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    let mut active: Option<&str> = None;
    let mut column = 0;
    let mut span_index = 0;
    let mut span_start = 0;
    for (offset, grapheme) in plain.grapheme_indices(true) {
        let destination = line
            .links
            .iter()
            .find(|link| link.columns.contains(&column))
            .map(|link| link.destination.as_str());
        if destination != active {
            if active.is_some() {
                output.push_str("\x1b]8;;\x1b\\");
            }
            if let Some(destination) = destination {
                output.push_str(&format!("\x1b]8;;{destination}\x1b\\"));
            }
            active = destination;
        }
        let end = offset + grapheme.len();
        let mut cursor = offset;
        while cursor < end {
            while span_index < line.line.spans.len()
                && span_start + line.line.spans[span_index].content.len() <= cursor
            {
                span_start += line.line.spans[span_index].content.len();
                span_index += 1;
            }
            let span = &line.line.spans[span_index];
            let part_end = end.min(span_start + span.content.len());
            let fragment = StyledLine::from(ox_output::StyledSpan::styled(
                plain[cursor..part_end].to_owned(),
                span.style,
            ))
            .style(line.line.style);
            output.push_str(&styled_text(&fragment));
            cursor = part_end;
        }
        column += if grapheme == "\t" {
            4 - column % 4
        } else {
            ox_output::display_width(grapheme)
        };
    }
    if active.is_some() {
        output.push_str("\x1b]8;;\x1b\\");
    }
    output
}

pub(crate) fn donor_theme(theme: super::syntax::CodeTheme) -> ox_output::CodeTheme {
    theme
}

fn mermaid_fence(code: &str) -> String {
    let longest = code
        .lines()
        .map(|line| line.trim_start().bytes().take_while(|byte| *byte == b'`').count())
        .max()
        .unwrap_or(0);
    let marker = "`".repeat(longest.max(2) + 1);
    let newline = if code.ends_with('\n') { "" } else { "\n" };
    format!("{marker}mermaid\n{code}{newline}{marker}")
}

pub(crate) fn logical(
    source: &str,
    cwd: &Path,
    reasoning: bool,
    rendering: ox_output::MarkdownRendering,
    theme: super::syntax::CodeTheme,
) -> Vec<Line> {
    let mut rendered = ox_output::with_markdown_rendering(rendering, || {
        ox_output::render_markdown_source_with_blocks_and_theme(source, cwd, donor_theme(theme))
    });
    let mut result = Vec::new();
    let mut index = 0;
    while index < rendered.lines.len() {
        let mut first = if result.iter().all(|l: &Line| l.prefix.rule) { "• " } else { "  " };
        if let Some(block) = rendered.blocks.iter().find(|block| {
            matches!(block.kind, ox_output::RenderedBlockKind::Table | ox_output::RenderedBlockKind::Math)
                && block.emitted_lines.start == index
                && block.emitted_lines.end > index
        }) {
            if let Some(raw) = block
                .source_range
                .clone()
                .and_then(|range| source.get(range))
                .or_else(|| {
                    rendered
                        .normalized_source
                        .get(block.normalized_source_range.clone())
                })
            {
                let mut line = Line::prefixed(raw, first, "  ");
                line.prefix.donor_block = true;
                result.push(line);
                index = block.emitted_lines.end;
                continue;
            }
        }
        if let Some((block, fence)) = rendered.blocks.iter().find_map(|block| {
            let fence = block.fence.as_ref()?;
            (rendering.mermaid
                && block.kind == ox_output::RenderedBlockKind::Code
                && block.emitted_lines.start == index
                && block.emitted_lines.end > index
                && fence.closed
                && fence.language == "mermaid")
                .then_some((block, fence))
        }) {
            let mut line = Line::prefixed(mermaid_fence(&fence.code), first, "  ");
            line.prefix.donor_block = true;
            result.push(line);
            index = block.emitted_lines.end;
            continue;
        }
        if let Some(block) = rendered.blocks.iter().find(|block| {
            block.kind == ox_output::RenderedBlockKind::Code
                && block.emitted_lines.start == index
                && block.emitted_lines.end > index
        }) {
            let raw = block
                .source_range
                .clone()
                .and_then(|range| source.get(range))
                .or_else(|| {
                    rendered
                        .normalized_source
                        .get(block.normalized_source_range.clone())
                });
            let first_line = raw.as_deref().and_then(|r| r.lines().next()).unwrap_or("").trim_start();
            let is_fenced = first_line.starts_with("```") || first_line.starts_with("~~~");
            if is_fenced {
                let lang = first_line.trim_start_matches(['`', '~']).trim();
                let line_count = block.emitted_lines.len();
                let code_source = raw.map(|raw_text| {
                    let mut lines = raw_text.lines();
                    if lines.next().is_some() {
                        let mut inner = Vec::new();
                        for l in lines {
                            if l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~") {
                                break;
                            }
                            inner.push(l);
                        }
                        inner.join("\n")
                    } else {
                        raw_text.to_string()
                    }
                });
                let mut header = super::blocks::CodeBlockHeader::new(lang, line_count);
                if let Some(src) = code_source {
                    header = header.with_source(src);
                }
                let mut header_line = header.header_line();
                header_line.prefix.first = first.into();
                header_line.prefix.continuation = "  ".into();
                header_line.prefix.word_wrap = false;
                result.push(header_line);
                first = "  ";
            }
        }
        let row = &mut rendered.lines[index];
        if row.line.to_string().trim() == "———" {
            if !result.last().is_some_and(|l| l.prefix.rule) {
                result.push(Line::rule(None));
            }
            index += 1;
            continue;
        }
        if reasoning {
            row.line.style = row
                .line
                .style
                .add_modifier(Modifier::ITALIC);
        }
        if let Some(level) = row.heading.filter(|_| !reasoning && crate::paint::heading_marks()) {
            row.links.push(ox_output::RenderedLink {
                columns: 0..usize::MAX,
                destination: format!("{}{level}", crate::paint::HEADING_MARK),
            });
        }
        let text = linked_text(row);
        let text=if reasoning { super::text_style::paint(&text,super::text_style::Level::Secondary,None,false,false) } else { text };
        let continuation = match &row.continuation {
            Some(indent) => format!("  {}", styled_text(indent)),
            None => "  ".to_owned(),
        };
        let mut line = Line::prefixed(text, first, continuation);
        line.prefix.word_wrap = !rendered.blocks.iter().any(|block| {
            block.kind == ox_output::RenderedBlockKind::Code && block.emitted_lines.contains(&index)
        });
        result.push(line);
        index += 1;
    }
    result
}

