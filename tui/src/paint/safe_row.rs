pub(crate) fn safe_row(text: &str) -> String {
    thread_local! {
        static SAFE_ROWS: std::cell::RefCell<super::memo::Memo<String>> = std::cell::RefCell::new(super::memo::Memo::new());
    }
    super::memo::through(&SAFE_ROWS, text, 0, || filter(text, false))
}

pub(crate) fn safe_output(text: &str) -> String {
    filter(text, true)
}

fn filter(text: &str, multiline: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut link_active = false;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            let Some(end) = super::ansi::sequence_end(text, i) else { break; };
            let code = &text[i..end];
            if sgr(code) {
                out.push_str(code);
            } else {
                match safe_osc8(code) {
                    Some(true) => { push_terminated(&mut out, code); link_active = true; }
                    Some(false) if link_active => { push_terminated(&mut out, code); link_active = false; }
                    Some(false) | None => {}
                }
            }
            i = end;
        } else {
            let ch = text[i..].chars().next().expect("UTF-8 boundary");
            if !ch.is_control() || (multiline && matches!(ch, '\n' | '\t')) { out.push(ch); }
            i += ch.len_utf8();
        }
    }
    if link_active { out.push_str("\x1b]8;;\x1b\\"); }
    out
}

fn sgr(code: &str) -> bool {
    code.len() <= 129
        && code.strip_prefix("\x1b[").and_then(|body| body.strip_suffix('m'))
            .is_some_and(|params| params.bytes().all(|b| b.is_ascii_digit() || matches!(b, b';' | b':')))
}

fn push_terminated(out: &mut String, code: &str) {
    out.push_str(code);
    if !(code.ends_with('\x07') || code.ends_with("\x1b\\")) {
        out.push_str("\x1b\\");
    }
}

pub(crate) const HEADING_MARK: &str = "monolex-heading:v1:";

pub(crate) fn heading_marks() -> bool {
    static SHOWN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var("TERM_PROGRAM").is_ok_and(|name| name == "Monolex")
    });
    *SHOWN
}

fn safe_osc8(code: &str) -> Option<bool> {
    let destination = super::ansi::osc8_uri(code)?;
    if destination.is_empty() { return Some(false); }
    let params = code.strip_prefix("\x1b]8;")?.split_once(';')?.0;
    ((destination.starts_with("https://") || destination.starts_with("http://")
        || (destination.starts_with(HEADING_MARK) && heading_marks()))
        && destination.len() <= 2048
        && !params.chars().any(|ch| ch.is_control())
        && !destination.chars().any(|ch| ch.is_control() || ch.is_whitespace())).then_some(true)
}

