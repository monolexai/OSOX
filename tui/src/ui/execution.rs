use super::{layout::{Line, Prefix, Row}, syntax::Highlighter};

#[path = "../../../vendor/codex/exec/layout.rs"]
mod donor;

pub(crate) fn color() -> bool {
    std::env::var_os("NO_COLOR").is_none() && std::env::var("TERM").as_deref() != Ok("dumb")
}

pub(crate) fn dim(text: &str, color: bool) -> String {
    if color { crate::color256::muted(text) } else { text.to_string() }
}

pub(crate) fn badge(running: bool, failed: bool, title: Option<&str>, color: bool) -> String {
    let role = if failed { crate::status_style::Role::Interrupted } else if running { crate::status_style::Role::Working } else { crate::status_style::Role::Complete };
    let mark=if failed {crate::glyphs::pick("•","\u{ead7}","!")}
        else if running {crate::glyphs::pick("•","\u{ea77}","~")}else{crate::glyphs::pick("•","\u{eab2}","+")};
    let bullet = if color { format!("{}{mark}\x1b[39m ",crate::color256::role(role)) } else { format!("{mark} ") };
    match title {
        Some(title) if color => format!("{bullet}{} ",crate::palette::styled(title,crate::palette::Style::Key)),
        Some(title) => format!("{bullet}{title} "),
        None => bullet,
    }
}

pub(crate) struct Card<'a> {
    pub header: &'a str,
    pub body: &'a [String],
    pub running: bool,
    pub failed: bool,
    pub never_ran: bool,
    pub user: bool,
    pub expanded: bool,
    pub output_limit: Option<usize>,
    pub format: &'a str,
    pub view: &'a str,
    pub metadata: Metadata,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Metadata {
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
}

pub(crate) fn lines(card: Card<'_>, highlighter: &mut Highlighter) -> Vec<Line> {
    let header = card.header;
    let (command, excluded) = if let Some(cmd) = header.strip_prefix("!! $ ") { (cmd, true) }
        else { (header.strip_prefix("$ ").unwrap_or(header), false) };
    let mut styled = String::new();
    let color = color();
    if color {
        for span in highlighter.highlight("bash", command).iter() {
            if span.foreground.is_some() {
                styled.push_str(&span.prefix(None));
                if span.bold { styled.push_str("\x1b[1m"); }
                styled.push_str(&span.text);
                styled.push_str("\x1b[22;39m");
                if span.background.is_some() { styled.push_str("\x1b[49m"); }
            } else { styled.push_str(&span.text); }
        }
    } else { styled.push_str(command); }
    let title = if card.running { "Running" } else if card.never_ran { "Not run" } else if card.user { "You ran" } else { "Ran" };
    let badge = badge(card.running, card.failed, Some(title), color);
    let mut command_line = Line::prefixed(styled, format!("{badge}{}", if excluded { "[not sent] " } else { "" }), dim(&crate::glyphs::decoration(donor::COMMAND_PREFIX), color));
    command_line.prefix.word_wrap = false;
    command_line.prefix.row_limit = (!card.expanded).then_some(1 + donor::COMMAND_CONTINUATIONS);
    let mut result = vec![command_line];
    let output = card.body.join("\n");
    if !output.is_empty() {
        let output = super::tool_output::render_view(&output, command, card.format, card.view, card.failed, highlighter);
        let mut line = Line::prefixed(output, dim(&crate::glyphs::decoration(donor::OUTPUT_FIRST), color), donor::OUTPUT_NEXT);
        line.prefix.word_wrap = false;
        line.prefix.row_limit = output_row_limit(card.expanded, card.output_limit, card.user);
        line.prefix.head_tail = true;
        result.push(line);
    } else if !card.running {
        result.push(Line::prefixed("", dim(&format!("{}(no output)", crate::glyphs::decoration(donor::OUTPUT_FIRST)), color), donor::OUTPUT_NEXT));
    }
    let mut metadata = Vec::new();
    if let Some(code) = card.metadata.exit_code {
        let label=format!("exit {code}");
        metadata.push(if color && card.failed { crate::palette::styled(&label,crate::palette::Style::Stopped) }
            else { dim(&label,color) });
    }
    if let Some(ms) = card.metadata.duration_ms {
        let label=if ms < 1000 { format!("{ms} ms") } else { format!("{:.2} s", ms as f64 / 1000.0) };
        metadata.push(dim(&label,color));
    }
    if !metadata.is_empty() {
        let shown = metadata.join(&dim(" · ",color));
        result.push(Line::prefixed("", format!("    {shown}"), "    "));
    }
    result
}

pub(crate) fn output_row_limit(expanded: bool, output_limit: Option<usize>, user: bool) -> Option<usize> {
    let default_limit = if user { donor::USER_OUTPUT_ROWS } else { donor::OUTPUT_ROWS };
    (!expanded).then(|| output_limit.unwrap_or(default_limit))
}

pub(crate) fn output_line(body: &[String], row_limit: Option<usize>) -> Line {
    let color = color();
    let output = body.join("\n");
    let mut line = Line::prefixed(dim(&output, color), dim(&crate::glyphs::decoration(donor::OUTPUT_FIRST), color), donor::OUTPUT_NEXT);
    line.prefix.word_wrap = false;
    line.prefix.row_limit = row_limit;
    line.prefix.head_tail = true;
    line
}

pub(crate) fn head_tail(total: usize, limit: usize) -> (usize, usize) {
    donor::head_tail(total, limit, 1)
}

pub(crate) fn limit_rows(mut rows: Vec<Row>, prefix: &Prefix, width: usize) -> Vec<Row> {
    let Some(limit) = prefix.row_limit else { return rows; };
    if rows.len() <= limit { return rows; }
    if !prefix.head_tail {
        let omitted = rows.len() - limit;
        rows.truncate(limit);
        if let Some(last) = rows.last_mut() { last.soft = false; }
        let label = dim(&format!("… +{omitted} lines"), color());
        let mut marker = crate::paint::wrap_prefixed_rows(&label, width, &prefix.continuation, &prefix.continuation, false);
        for row in &mut marker {
            row.prefix_cells = crate::paint::cells(&row.text);
            row.soft = false;
            row.tabs.clear();
            row.source_suffix.clear();
        }
        rows.extend(marker);
        return rows;
    }
    let omission = |count| {
        let label = dim(&format!("… +{count} lines ({})", crate::composer_keys::expand_hint()), color());
        let mut omitted = crate::paint::wrap_prefixed_rows(&label, width, &prefix.continuation, &prefix.continuation, false);
        for row in &mut omitted {
            row.prefix_cells = crate::paint::cells(&row.text);
            row.soft = false;
            row.tabs.clear();
            row.source_suffix.clear();
        }
        omitted
    };
    let marker_rows = omission(rows.len()).len();
    let (head, tail) = donor::head_tail(rows.len(), limit, marker_rows);
    let mut marker = omission(rows.len() - head - tail);
    marker.truncate(limit);
    let mut end = rows.split_off(rows.len() - tail);
    rows.truncate(head);
    if let Some(last) = rows.last_mut() { last.soft = false; }
    rows.extend(marker);
    rows.append(&mut end);
    rows
}

