use super::syntax::Highlighter;
use crate::status_style::Role;
const MAX_BYTES: usize = 64 * 1024;
const MAX_LINES: usize = 2048;

pub(crate) fn render_view(source: &str, command: &str, format: &str, view: &str, failed: bool, highlighter: &mut Highlighter) -> String {
    let shown = if view == "original" { super::tool_output_reading::original(source) }
        else { super::tool_output_reading::read(source).unwrap_or_else(|| source.to_owned()) };
    render(&shown, command, format, failed, highlighter)
}

pub(crate) fn render(source: &str, command: &str, format: &str, failed: bool, highlighter: &mut Highlighter) -> String {
    let source = crate::paint::safe_output(source);
    if !super::execution::color() { return crate::paint::ansi_strip(&source).into_owned(); }
    if format == "plain" { return crate::color256::muted(&crate::paint::ansi_strip(&source)); }
    if source.len() > MAX_BYTES || source.lines().count() > MAX_LINES {
        return if source.contains('\x1b') { program_style(&source) } else { crate::color256::muted(&source) };
    }
    if source.contains('\x1b') {
        let plain=crate::paint::ansi_strip(&source);
        let context=if matches!(format,""|"auto") && json(&plain) { "json" }
            else if matches!(format,""|"auto") && unified_diff(&plain) { "diff" } else { format };
        return crate::paint::style_runs(&source).into_iter().map(|(range,styled)| {
            if styled { program_style(&source[range]) } else { render(&source[range],command,context,failed,highlighter) }
        }).collect();
    }
    let manual = (!matches!(format, "" | "auto") && (format == "diff" || ox_output::has_syntax(format))).then_some(format);
    let language = manual.or_else(|| json(&source).then_some("json").or_else(|| language_hint(command)));
    if let Some(language) = language {
        return if language == "diff" { diff(&source) } else { syntax(&source, language, highlighter) };
    }
    if unified_diff(&source) {
        return diff(&source);
    }
    let grammar = super::mono_grammar::writes_grammar(command);
    let mut out = String::new();
    let mut from = 0;
    for fence in ox_output::fenced_code_blocks(&source) {
        out.push_str(&lines(&source[from..fence.block.start], failed && from == 0, grammar, highlighter));
        out.push_str(&muted_lines(&source[fence.block.start..fence.code.start]));
        let code = &source[fence.code.clone()];
        out.push_str(&if ox_output::has_syntax(&fence.language) { syntax(code, &fence.language, highlighter) } else { muted_lines(code) });
        out.push_str(&muted_lines(&source[fence.code.end..fence.block.end]));
        from = fence.block.end;
    }
    out.push_str(&lines(&source[from..], failed && from == 0, grammar, highlighter));
    out
}

fn lines(source: &str, failed: bool, grammar: bool, highlighter: &mut Highlighter) -> String {
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut out = String::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if line.starts_with("diff --git ") || line.starts_with("--- ") {
            let end=(index..lines.len()).find(|i| !diff_line(lines[*i])).unwrap_or(lines.len());
            let patch=lines[index..end].concat();
            if unified_diff(&patch) { out.push_str(&diff(&patch)); index=end; continue; }
        }
        if matches!(trimmed.as_bytes().first(), Some(b'{' | b'[')) {
            let mut candidate = String::new();
            let mut found = None;
            for end in index..lines.len().min(index + 128) {
                candidate.push_str(lines[end]);
                if json(&candidate) { found = Some(end + 1); break; }
                if candidate.len() > 16 * 1024 { break; }
            }
            if let Some(end) = found { out.push_str(&syntax(&candidate, "json", highlighter)); index = end; continue; }
        }
        out.push_str(&log_line(line, failed && index == 0, grammar));
        index += 1;
    }
    out
}

fn muted_lines(text: &str) -> String {
    text.split_inclusive('\n').map(crate::color256::muted).collect()
}

fn program_style(source: &str) -> String {
    let styled=if crate::color256::truecolor() { source.to_owned() } else { crate::paint::indexed_styles(source) };
    format!("{styled}\x1b[0m")
}

fn diff_line(line: &str) -> bool {
    line.trim().is_empty() || line.starts_with(['+','-',' ','\\']) || line.starts_with("@@ ")
        || line.starts_with("diff --git ") || line.starts_with("index ") || line.starts_with("new file mode ") || line.starts_with("deleted file mode ")
}

fn unified_diff(source: &str) -> bool {
    let first=source.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
    (first.starts_with("diff --git ") || first.starts_with("--- "))
        && source.lines().all(diff_line) && source.lines().any(|l| l.starts_with("@@ "))
        && source.lines().any(|l| l.starts_with("--- ")) && source.lines().any(|l| l.starts_with("+++ "))
}

fn json(source: &str) -> bool {
    matches!(source.trim_start().as_bytes().first(), Some(b'{' | b'['))
        && serde_json::from_str::<serde_json::Value>(source).is_ok_and(|v| v.is_object() || v.is_array())
}

fn language_hint(command: &str) -> Option<&str> {
    if command.contains(['|', ';', '&', '$', '`', '\n', '<', '>']) { return None; }
    let mut words = command.split_whitespace();
    if !matches!(words.next(), Some("cat" | "bat" | "head" | "tail")) { return None; }
    let path = words.last()?.trim_matches(['\'', '"']);
    let extension = path.rsplit_once('.')?.1;
    ox_output::has_syntax(extension).then_some(extension)
}

fn syntax(source: &str, language: &str, highlighter: &mut Highlighter) -> String {
    let mut out = String::new();
    for span in highlighter.highlight(language, source).iter() {
        if span.foreground.is_some() {
            out.push_str(&span.prefix(None));
            if span.bold { out.push_str("\x1b[1m"); }
            out.push_str(&span.text);
            out.push_str("\x1b[22;39m");
            if span.background.is_some() { out.push_str("\x1b[49m"); }
        } else { out.push_str(&span.text); }
    }
    out
}

fn diff(source: &str) -> String {
    source.split_inclusive('\n').map(|line| {
        let role = if line.starts_with('+') { Some(Role::Complete) }
            else if line.starts_with('-') { Some(Role::Interrupted) }
            else if line.starts_with("@@") || line.starts_with("diff ") { Some(Role::Working) } else { None };
        role.map_or_else(|| crate::color256::muted(line), |role| format!("{}{line}\x1b[39m", crate::color256::role(role)))
    }).collect()
}

fn log_line(line: &str, failed: bool, grammar: bool) -> String {
    let text = line.trim_start();
    let text = text.strip_prefix("! ").unwrap_or(text);
    let lower = text.to_ascii_lowercase();
    let word = |name: &str| lower.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '[', ' ', '\t', '\n']));
    let role = if word("error") || word("fatal") || word("failed")
        || word("traceback") || lower.starts_with("[error]") || lower.starts_with("[fail]") || lower.contains(": error:")
        || lower.starts_with("test result: failed") || lower.trim_end().ends_with(" ... failed") {
        Some(Role::Interrupted)
    } else if word("warning") || lower.starts_with("warn:") || lower.starts_with("[warn]") || lower.contains(": warning:") { Some(Role::Attention)
    } else if lower.starts_with("test result: ok") || lower.starts_with("[pass]") || lower.starts_with("[ok]") { Some(Role::Complete)
    } else if failed && !text.trim().is_empty() { Some(Role::Interrupted) } else { None };
    if let Some(role) = role { return format!("{}{}\x1b[39m", crate::color256::role(role), locations(line, Some(role))); }
    let located = locations(line, None);
    if located != line { return crate::color256::muted(&located); }
    if !grammar { return crate::color256::muted(line); }
    let styled = super::mono_grammar::style(line.trim_end_matches('\n'));
    if styled.contains('\x1b') { format!("{}{}", crate::color256::muted(&styled), if line.ends_with('\n') { "\n" } else { "" }) }
    else { crate::color256::muted(line) }
}

fn locations(line: &str, role: Option<Role>) -> String {
    use std::sync::OnceLock;
    static FILES: OnceLock<regex::Regex> = OnceLock::new();
    let files = FILES.get_or_init(|| regex::Regex::new(r"(?:[A-Za-z]:)?[^\s:]+[./\\][^\s:]*:[1-9][0-9]*(?::[1-9][0-9]*)?").unwrap());
    let indices: Vec<(usize, char)> = line.char_indices().collect();
    let byte = |index: usize| indices.get(index).map_or(line.len(), |(at, _)| *at);
    let chars: Vec<char> = indices.iter().map(|(_, ch)| *ch).collect();
    let mut targets: Vec<(std::ops::Range<usize>, bool)> = super::links::url_ranges(&chars).into_iter()
        .map(|range| (byte(range.start)..byte(range.end), true)).collect();
    for found in files.find_iter(line) {
        if targets.iter().any(|(range, web)| *web && range.start < found.end() && found.start() < range.end) { continue; }
        let end = found.start() + found.as_str().trim_end_matches(['.', ',', ')', ']', ';']).len();
        targets.push((found.start()..end, false));
    }
    targets.sort_by_key(|(range, _)| range.start);
    let mut out = String::new();
    let mut from = 0;
    for (range, web) in targets.into_iter().take(64) {
        let target = &line[range.clone()];
        if target.len() > 2048 || target.is_empty() { continue; }
        out.push_str(&line[from..range.start]);
        if web { out.push_str(&format!("\x1b]8;;{target}\x1b\\")); }
        out.push_str(&crate::color256::role(Role::Current));
        out.push_str("\x1b[4m"); out.push_str(target); out.push_str("\x1b[24m");
        if web { out.push_str("\x1b]8;;\x1b\\"); }
        out.push_str(&role.map_or_else(crate::color256::muted_prefix, crate::color256::role));
        from = range.end;
    }
    if from == 0 { return line.to_owned(); }
    out.push_str(&line[from..]); out.push_str("\x1b[39m"); out
}

