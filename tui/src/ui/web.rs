use super::layout::Line;
use serde_json::Value;

pub(crate) fn header(name: &str, args: &Value, running: bool) -> (&'static str, String) {
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(|value| value.replace(['\n', '\r', '\t'], " "))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    match name {
        "WebFetch" => match (text("find"), text("url")) {
            (Some(pattern), Some(url)) => (
                if running { "Searching for" } else { "Searched for" },
                format!(" '{pattern}' in {url}"),
            ),
            (Some(pattern), None) => (if running { "Searching for" } else { "Searched for" }, format!(" '{pattern}'")),
            (None, Some(url)) => (if running { "Opening" } else { "Opened" }, format!(" {url}")),
            (None, None) => (if running { "Opening page" } else { "Opened page" }, String::new()),
        },
        _ => match text("query") {
            Some(query) => (
                if running { "Searching the web" } else { "Searched the web" },
                format!(" for {query}"),
            ),
            None if running => ("Browsing the web", String::new()),
            None => ("Searched the web", String::new()),
        },
    }
}

pub(crate) fn words(name: &str, args: &Value, running: bool) -> String {
    let (verb, rest) = header(name, args, running);
    format!("{verb}{rest}")
}

pub(crate) fn lines(name: &str, args: &Value, body: &[String], running: bool, failed: bool, row_limit: Option<usize>) -> Vec<Line> {
    let color = super::execution::color();
    let (verb, rest) = header(name, args, running);
    let header = if color { format!("\x1b[1m{verb}\x1b[22m{rest}") } else { format!("{verb}{rest}") };
    let bullet = super::execution::badge(running, failed, None, color);
    super::blocks::folded_card(header, body, Some(bullet), super::blocks::Body::Result, row_limit)
}

