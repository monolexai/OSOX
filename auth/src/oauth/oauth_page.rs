fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn page(title: &str, heading: &str, message: &str, details: Option<&str>) -> String {
    let details = details
        .map(|d| format!("<pre>{}</pre>", escape_html(d)))
        .unwrap_or_default();
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"/><title>{}</title></head><body><h1>{}</h1><p>{}</p>{}</body></html>",
        escape_html(title),
        escape_html(heading),
        escape_html(message),
        details
    )
}

pub fn oauth_success_html(message: &str) -> String {
    page("ok", "ok", message, None)
}

pub fn oauth_error_html(message: &str, details: Option<&str>) -> String {
    page("oauth error", "error", message, details)
}

