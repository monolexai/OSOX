use super::layout::Line;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change { Context, Added, Removed }

struct Palette {
    added: ox_output::Color,
    removed: ox_output::Color,
}

impl Palette {
    fn for_theme(theme: super::syntax::CodeTheme) -> Self {
        use super::syntax::CodeTheme;
        use ox_output::Color::Rgb;
        match theme {
            CodeTheme::Overlay(overlay) => {
                let mut base = Self::for_theme(theme.base());
                if let Some(color) = overlay.diff_added { base.added = color; }
                if let Some(color) = overlay.diff_removed { base.removed = color; }
                base
            }
            CodeTheme::Zenburn => Self { added: Rgb(43, 61, 43), removed: Rgb(67, 43, 43) },
            CodeTheme::Mocha => Self { added: Rgb(40, 56, 45), removed: Rgb(65, 40, 48) },
            CodeTheme::Latte => Self { added: Rgb(218, 237, 213), removed: Rgb(249, 220, 222) },
            CodeTheme::Palette(palette) => {
                let rgb = |hex: u32| { let [_, r, g, b] = hex.to_be_bytes(); Rgb(r,g,b) };
                Self { added: rgb(palette.diff_added), removed: rgb(palette.diff_removed) }
            }
        }
    }

    fn decorate(&self, change: Change, content: &mut String) {
        let color = match change {
            Change::Added => self.added,
            Change::Removed => self.removed,
            Change::Context => return,
        };
        if !crate::palette::colour_allowed() { return; }
        content.insert_str(0, &format!("\x1b[{}m",super::markdown_output::color_code(color,true)));
        content.push_str("\x1b[49m");
    }
}

pub(crate) fn backgrounds(theme: super::syntax::CodeTheme) -> ([u8;3], [u8;3]) {
    let palette = Palette::for_theme(theme.base());
    let rgb = |color| match color { ox_output::Color::Rgb(r,g,b) => [r,g,b], _ => unreachable!("legacy backgrounds are RGB") };
    (rgb(palette.added), rgb(palette.removed))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct DiffLine<'a> {
    pub change: Change,
    pub number: &'a str,
    pub source: &'a str,
}

pub(crate) fn parse(line: &str) -> Option<DiffLine<'_>> {
    let change = match line.as_bytes().first()? {
        b' ' => Change::Context, b'+' => Change::Added, b'-' => Change::Removed, _ => return None,
    };
    let rest = line.get(1..)?.trim_start_matches(' ');
    let end = rest.bytes().take_while(u8::is_ascii_digit).count();
    if end == 0 || rest.as_bytes().get(end) != Some(&b' ') { return None; }
    Some(DiffLine { change, number: &rest[..end], source: &rest[end + 1..] })
}

fn compose_with_color(line: DiffLine<'_>, number_width: usize, colored: bool) -> Line {
    let (sign, color) = match line.change {
        Change::Context => (' ', "90"), Change::Added => ('+', "32"), Change::Removed => ('-', "31"),
    };
    let gutter = if colored { format!("\x1b[{color}m{sign} {:>width$}\x1b[39m ", line.number, width=number_width) }
        else { format!("{sign} {:>width$} ", line.number, width=number_width) };
    let continuation = " ".repeat(number_width + 3);
    let mut result = Line::prefixed(line.source, gutter, continuation);
    result.prefix.word_wrap = false;
    result
}

pub(crate) fn tool_card(lines: Vec<String>, path: &str, highlighter: &mut super::syntax::Highlighter) -> Vec<Line> {
    let language = std::path::Path::new(path).extension().and_then(|value| value.to_str()).unwrap_or("");
    let color = std::env::var_os("NO_COLOR").is_none() && !std::env::var("TERM").is_ok_and(|term| term == "dumb");
    let width = lines.iter().skip(1).filter_map(|line| parse(line))
        .map(|line| line.number.len()).max().unwrap_or(1);
    let mut result = super::blocks::tool_lines(lines.clone());
    if result.len() != lines.len() { return result; }
    for (index, line) in lines.iter().enumerate().skip(1) {
        if let Some(parsed) = parse(line) {
            result[index] = compose_with_color(parsed, width, color);
        }
    }
    if color {
        let mut group = Vec::new();
        for index in 1..=lines.len() {
            let parsed = lines.get(index).and_then(|line| parse(line));
            if let Some(line) = parsed { group.push((index, line)); }
            else { highlight_group(&group, language, highlighter, &mut result); group.clear(); }
        }
        let palette = Palette::for_theme(highlighter.theme());
        for (index, line) in lines.iter().enumerate().skip(1) {
            if let Some(parsed) = parse(line) {
                palette.decorate(parsed.change, &mut result[index].content);
            }
        }
    }
    result
}

fn highlight_group(group: &[(usize, DiffLine<'_>)], language: &str, highlighter: &mut super::syntax::Highlighter, output: &mut [Line]) {
    for old in [true, false] {
        let selected: Vec<_> = group.iter().filter(|(_, line)| if old { line.change != Change::Added } else { line.change != Change::Removed }).collect();
        if selected.is_empty() { continue; }
        let source = selected.iter().map(|(_, line)| line.source).collect::<Vec<_>>().join("\n");
        let palette = Palette::for_theme(highlighter.theme());
        let spans = highlighter.highlight(language, &source);
        let mut rows = vec![String::new()];
        for span in spans.iter() {
            for (index, part) in span.text.split('\n').enumerate() {
                if index > 0 { rows.push(String::new()); }
                if part.is_empty() { continue; }
                let background = selected.get(rows.len()-1).and_then(|(_, line)| match line.change {
                    Change::Added => Some(palette.added),
                    Change::Removed => Some(palette.removed),
                    Change::Context => None,
                });
                let row = rows.last_mut().unwrap();
                if span.foreground.is_some() {
                    row.push_str(&span.prefix(background));
                    if span.bold { row.push_str("\x1b[1m"); }
                    row.push_str(part);
                    row.push_str("\x1b[22;39m");
                } else { row.push_str(part); }
            }
        }
        for ((index, _), content) in selected.into_iter().zip(rows) { output[*index].content = content; }
    }
}

