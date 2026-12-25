use super::layout::Line;
use serde_json::Value;

fn styled(code: &str, text: impl AsRef<str>) -> String {
    format!("\x1b[{code}m{}\x1b[0m", text.as_ref())
}

fn glyph_led(content: String) -> Line {
    Line::hanging(content, 2)
}

fn donor_title(title: impl AsRef<str>) -> Line {
    glyph_led(format!("{}{}", styled("2", "• "), styled("1", title)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Turn {
    pub id: String,
    pub had_work: bool,
}

fn recorded_turn(event: &Value) -> bool {
    event["source"] == "live" || event["source"] == "window"
}

pub(crate) fn start_turn(event: &Value) -> Option<Turn> {
    if event["type"] != "output_turn_started"
        || !recorded_turn(event)
    {
        return None;
    }
    Some(Turn {
        id: event["turn_id"].as_str()?.to_string(),
        had_work: false,
    })
}

pub(crate) fn note_work(turn: &mut Turn) {
    turn.had_work = true;
}

pub(crate) fn completed_turn_rule(event: &Value, turn: &Turn) -> Option<Line> {
    if event["type"] != "output_turn_completed"
        || !recorded_turn(event)
        || event["status"] != "completed"
        || event["turn_id"].as_str()? != turn.id.as_str()
        || !turn.had_work
    {
        return None;
    }
    let label = work_label(event["duration_ms"].as_u64()?);
    Some(Line::rule((!label.is_empty()).then_some(label)))
}

pub(crate) fn work_label(duration_ms: u64) -> String {
    let seconds = duration_ms / 1_000;
    if seconds <= 60 {
        return String::new();
    }
    let elapsed = if seconds < 3_600 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}h {:02}m {:02}s",
            seconds / 3_600,
            (seconds % 3_600) / 60,
            seconds % 60
        )
    };
    format!("Worked for {elapsed}")
}

pub(crate) fn notice_lines(event: &Value) -> Option<Vec<Line>> {
    if event["type"] == "info" && event["presentation"] == "turn_usage" {
        return Some(vec![turn_usage_rule(event["usage"]["input"].as_u64()?,
            event["usage"]["output"].as_u64()?)]);
    }
    let (line, details) = match event["type"].as_str()? {
        "warning" => (
            glyph_led(styled("33", format!("{} {}",crate::glyphs::pick("⚠","\u{f071}","!"), event["message"].as_str()?))),
            event["details"].as_str(),
        ),
        "info" => {
            let mut text = format!("{}{}", styled("2", crate::glyphs::pick("· ","· ","* ")), event["message"].as_str()?);
            if let Some(hint) = event["hint"].as_str().filter(|value| !value.is_empty()) {
                text.push(' ');
                text.push_str(&styled("90", hint));
            }
            (glyph_led(text), event["details"].as_str())
        }
        "error" => (
            glyph_led(styled("31", format!("{} {}",crate::glyphs::pick("■","\u{f00d}","!"), event["message"].as_str()?))),
            event["details"].as_str(),
        ),
        "response" if event["success"] == false => (
            glyph_led(styled("31", format!("{} {}",crate::glyphs::pick("■","\u{f00d}","!"), event["error"].as_str()?))),
            event["details"].as_str(),
        ),
        "deprecation_notice" => (
            glyph_led(format!(
                "{}{}",
                styled("1;31", crate::glyphs::pick("⚠ ","\u{f071} ","! ")),
                styled("31", event["summary"].as_str()?)
            )),
            event["details"].as_str(),
        ),
        _ => return None,
    };
    let mut lines = vec![line];
    if let Some(details) = details.filter(|value| !value.is_empty()) {
        lines.extend(details.lines().map(|line| Line::plain(styled("2", line))));
    }
    Some(lines)
}

pub(crate) fn turn_usage_rule(input: u64, output: u64) -> Line {
    Line::rule(Some(turn_usage_label(input, output)))
}

pub(crate) fn turn_usage_label(input: u64, output: u64) -> String {
    format!("{} in · {} out", crate::paint::format_tokens(input), crate::paint::format_tokens(output))
}

pub(crate) fn plan_lines(event: &Value) -> Option<Vec<Line>> {
    if event["type"] != "plan_update" {
        return None;
    }
    let plan = event["plan"].as_array()?;
    let mut validated = Vec::with_capacity(plan.len());
    for item in plan {
        let step = item["step"].as_str()?;
        let (glyph, style) = match item["status"].as_str()? {
            "completed" => (crate::glyphs::pick("✔ ","\u{eab2} ","+ "), "2;9"),
            "in_progress" | "inProgress" => (crate::glyphs::pick("□ ","\u{ea77} ","~ "), "1;36"),
            "pending" => (crate::glyphs::pick("□ ","\u{f28c} ","- "), "2"),
            _ => return None,
        };
        validated.push((step, glyph, style));
    }
    let mut lines = vec![donor_title("Updated Plan")];
    let mut first_detail = true;
    if let Some(explanation) = event["explanation"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        lines.push(Line::prefixed(
            styled("2;3", explanation),
            styled("2", "  ╰ "),
            "    ",
        ));
        first_detail = false;
    }
    if validated.is_empty() {
        lines.push(Line::prefixed(
            styled("2;3", "(no steps provided)"),
            if first_detail { styled("2", "  ╰ ") } else { "    ".into() },
            "    ",
        ));
    }
    for (step, glyph, style) in validated {
        let tree = if first_detail { styled("2", "  ╰ ") } else { "    ".into() };
        lines.push(Line::prefixed(
            styled(style, step),
            format!("{tree}{glyph}"),
            "      ",
        ));
        first_detail = false;
    }
    Some(lines)
}

pub(crate) fn approval_words(event: &Value) -> String {
    let tool = event["tool"].as_str().unwrap_or("tool");
    let (tool, arguments) = ox_protocol::ui::server_call(tool, &event["arguments"]).unwrap_or_else(|| (tool.to_owned(), event["arguments"].clone()));
    let what = ["command", "path", "file_path"].iter().find_map(|key| arguments[*key].as_str())
        .map_or_else(|| arguments.to_string(), str::to_owned);
    format!("approve {tool}: {what}")
}

pub(crate) fn approval_request_lines(event: &Value, only: bool) -> Option<Vec<Line>> {
    if event["type"] != "execution_approval_requested" {
        return None;
    }
    let id = event["id"].as_str()?;
    let tool = event["tool"].as_str().unwrap_or("tool");
    let (tool, arguments) = ox_protocol::ui::server_call(tool, &event["arguments"]).unwrap_or_else(|| (tool.to_owned(), event["arguments"].clone()));
    let cwd = event["cwd"].as_str().unwrap_or("");
    let sandbox = event["sandbox"].as_str().unwrap_or("");
    let origin = event["approval_path"]
        .as_array()
        .map(|path| {
            path.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" → ")
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "current agent".into());
    Some(vec![
        Line::plain(format!("Approve {tool} in {cwd} ({sandbox})?")),
        Line::prefixed(origin, "Agent: ", "       "),
        Line::prefixed(arguments.to_string(), "Arguments: ", "           "),
        Line::plain(if only { "/approve  or  /deny".into() } else { format!("/approve {id}  or  /deny {id}") }),
    ])
}

pub(crate) fn approval_result_lines(event: &Value) -> Option<Vec<Line>> {
    if event["type"] != "execution_approval_resolved" {
        return None;
    }
    let id = event["id"].as_str()?;
    let (symbol, result, detail) = if event["uncertain"] == true {
        (
            styled("33", "⚠ "),
            "Approval delivery outcome uncertain",
            Some("Inspect the child session before retrying"),
        )
    } else if event["allowed"] == true {
        (styled("32", "✔ "), "Execution approved", None)
    } else {
        (styled("31", "✗ "), "Execution denied or interrupted", None)
    };
    let mut lines = vec![glyph_led(format!(
        "{symbol}{} {}",
        styled("1", result),
        styled("2", format!("(approval {id})"))
    ))];
    let mut has_detail = false;
    if let Some(detail) = detail {
        lines.push(Line::prefixed(styled("2", detail), styled("2", "  ╰ "), "    "));
        has_detail = true;
    }
    if let Some(reason) = event["reason"].as_str().filter(|value| !value.is_empty()) {
        lines.push(Line::prefixed(
            styled("2", format!("Reason: {reason}")),
            if has_detail { "    ".into() } else { styled("2", "  ╰ ") },
            "    ",
        ));
    }
    Some(lines)
}

pub(crate) fn child_status_lines(event: &Value) -> Option<Vec<Line>> {
    if event["type"] != "subagent_status" && event["type"] != "agent_descendant" {
        return None;
    }
    let child = event["child_id"].as_str()?;
    let status = event["status"].as_str()?;
    let verb = match status {
        "running" => "Running".to_string(),
        "completed" => "Completed".to_string(),
        "failed" => "Failed".to_string(),
        "cancelled" | "canceled" => "Cancelled".to_string(),
        "interrupted" => "Interrupted".to_string(),
        other => format!("Status {other}"),
    };
    let mut lines = vec![glyph_led(format!(
        "{}{} {}",
        styled("2", "• "),
        styled("1", verb),
        styled("36", format!("`{child}`"))
    ))];
    if let Some(outcome) = event.get("outcome").filter(|value| !value.is_null()) {
        let source = outcome
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| outcome.to_string());
        lines.push(Line::prefixed(
            styled("2", source),
            styled("2", "  ╰ "),
            "    ",
        ));
    }
    Some(lines)
}

pub(crate) fn hook_card_lines(event: &Value) -> Option<Vec<Line>> {
    let typ = event["type"].as_str()?;
    if typ != "hook_start" && typ != "hook_completed" && typ != "hook_error" {
        return None;
    }
    let hook_name = event["hook_name"].as_str()?;
    let status = event["status"]
        .as_str()
        .unwrap_or(if typ == "hook_error" { "error" } else { "completed" });

    let (outcome_str, is_failure) = match status {
        "completed" => {
            if let Some(code) = event["exit_code"].as_i64() {
                if code != 0 {
                    (format!(" (failed: {code})"), true)
                } else {
                    (" (completed)".to_string(), false)
                }
            } else {
                (" (completed)".to_string(), false)
            }
        }
        "failed" => {
            let code = event["exit_code"]
                .as_i64()
                .map(|c| format!(": {c}"))
                .unwrap_or_default();
            (format!(" (failed{code})"), true)
        }
        "timed_out" => (" (timed out)".to_string(), true),
        "cancelled" => (" (cancelled)".to_string(), true),
        "error" => {
            if let Some(err) = event["error"].as_str().filter(|s| !s.is_empty()) {
                (format!(" (error: {err})"), true)
            } else {
                (" (error)".to_string(), true)
            }
        }
        "running" | "started" => (" (running)".to_string(), false),
        other => (format!(" ({other})"), false),
    };

    let style = if is_failure { "31" } else { "2" };
    let line = glyph_led(format!(
        "{}{}{}",
        styled("2", "• Hook "),
        styled("1", hook_name),
        styled(style, outcome_str)
    ));
    let mut lines = vec![line];
    if let Some(details) = event["details"].as_str().filter(|s| !s.is_empty()) {
        lines.push(Line::prefixed(
            styled("2", details),
            styled("2", "  ╰ "),
            "    ",
        ));
    } else if let Some(error) = event["error"].as_str().filter(|s| !s.is_empty() && status != "error") {
        lines.push(Line::prefixed(
            styled("31", error),
            styled("2", "  ╰ "),
            "    ",
        ));
    }
    Some(lines)
}

