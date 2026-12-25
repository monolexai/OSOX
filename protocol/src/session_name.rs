#[must_use]
pub fn normalize(raw: &str) -> String {
    let mut normalized = String::new();
    let mut newline = false;
    for ch in raw.chars() {
        if matches!(ch, '\r' | '\n') {
            if !newline {
                normalized.push(' ');
            }
            newline = true;
        } else {
            normalized.push(ch);
            newline = false;
        }
    }
    normalized.trim().to_owned()
}
