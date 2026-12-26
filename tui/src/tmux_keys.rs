use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub(crate) key: String,
    pub(crate) command: String,
    pub(crate) action: Option<&'static str>,
    pub(crate) keys: Option<String>,
    pub(crate) why: Option<String>,
}

pub(crate) fn config() -> Option<(PathBuf, String)> {
    let home = crate::home::directory()?;
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    [home.join(".tmux.conf"), xdg.join("tmux").join("tmux.conf")]
        .into_iter()
        .find_map(|path| std::fs::read_to_string(&path).ok().map(|text| (path, text)))
}

pub(crate) fn read(text: &str) -> Vec<Binding> {
    let mut rows = Vec::new();
    let mut other = 0;
    for line in lines(text) {
        let words = words(&line);
        match (words.first().map(String::as_str), words.iter().position(|word| word == "prefix" || word == "prefix2")) {
            (Some("set" | "set-option"), Some(at)) => {
                rows.push(Binding {
                    key: words.get(at + 1).cloned().unwrap_or_default(),
                    command: line.clone(),
                    action: None,
                    keys: None,
                    why: Some("the prefix: 02's leader is its own setting".into()),
                });
            }
            (Some("bind" | "bind-key"), _) => rows.push(binding(&words[1..])),
            _ => other += 1,
        }
    }
    if other > 0 {
        rows.push(Binding {
            key: other.to_string(),
            command: if other == 1 { "other line" } else { "other lines" }.into(),
            action: None,
            keys: None,
            why: Some("not key bindings 02 takes; left as they are".into()),
        });
    }
    rows
}

pub(crate) fn action_words(action: &str) -> &'static str {
    match action {
        "split_right" => "split right",
        "split_down" => "split down",
        "new" => "new",
        "next_session" => "next session",
        "previous_session" => "previous session",
        "last_session" => "last session",
        "copy_mode" => "copy mode",
        "help" => "help",
        "focus_sidebar" => "sidebar",
        _ => "",
    }
}

fn binding(words: &[String]) -> Binding {
    let mut at = 0;
    let mut root = false;
    let mut table = None;
    while let Some(word) = words.get(at) {
        match word.as_str() {
            "-n" => { root = true; at += 1; }
            "-r" => at += 1,
            "-T" => { table = words.get(at + 1).cloned(); at += 2; }
            "-N" => at += 2,
            _ => break,
        }
    }
    let key = words.get(at).cloned().unwrap_or_default();
    let command = words.get(at + 1..).map(<[String]>::to_vec).unwrap_or_default();
    let mut row = Binding { key: key.clone(), command: command.join(" "), action: None, keys: None, why: None };
    if root {
        row.why = Some("no prefix: 02's keys follow the leader".into());
        return row;
    }
    if let Some(table) = table.filter(|table| table != "prefix") {
        row.why = Some(format!("tmux's {table} table"));
        return row;
    }
    let Some(action) = action_of(&command) else {
        row.why = Some("outside 02's built-in actions".into());
        return row;
    };
    row.action = Some(action);
    match key_text(&key).filter(|text| crate::keymap::parse(text).is_some()) {
        Some(text) => row.keys = Some(text),
        None => row.why = Some("a key 02 does not read".into()),
    }
    row
}

fn action_of(command: &[String]) -> Option<&'static str> {
    let has = |flag: &str| command.iter().any(|word| word == flag);
    match command.first()?.as_str() {
        "split-window" | "splitw" => Some(if has("-h") { "split_right" } else { "split_down" }),
        "new-window" | "neww" => Some("new"),
        "next-window" | "next" => Some("next_session"),
        "previous-window" | "prev" => Some("previous_session"),
        "last-window" | "last" => Some("last_session"),
        "copy-mode" => Some("copy_mode"),
        "list-keys" | "lsk" => Some("help"),
        "choose-tree" | "choose-session" | "choose-window" => Some("focus_sidebar"),
        _ => None,
    }
}

fn key_text(key: &str) -> Option<String> {
    let mut held = Vec::new();
    let mut rest = key;
    loop {
        if let Some(tail) = rest.strip_prefix("C-") { held.push("ctrl"); rest = tail; }
        else if let Some(tail) = rest.strip_prefix("M-") { held.push("alt"); rest = tail; }
        else if let Some(tail) = rest.strip_prefix("S-") { held.push("shift"); rest = tail; }
        else { break; }
    }
    let name = match rest {
        "" => return None,
        "Up" | "Down" | "Left" | "Right" | "Tab" | "Space" | "Enter" | "Escape" | "Home" | "End" => rest.to_ascii_lowercase(),
        "BSpace" => "backspace".into(),
        "DC" => "delete".into(),
        "IC" => "insert".into(),
        "PPage" | "PageUp" => "pageup".into(),
        "NPage" | "PageDown" => "pagedown".into(),
        "BTab" => "backtab".into(),
        name if name.len() > 1 && name.starts_with('F') && name[1..].parse::<u8>().is_ok() => name.to_ascii_lowercase(),
        name => name.to_owned(),
    };
    held.push(&name);
    Some(held.join("+"))
}

fn lines(text: &str) -> Vec<String> {
    let mut joined = Vec::new();
    let mut carry = String::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(head) = line.strip_suffix('\\') {
            carry.push_str(head);
            carry.push(' ');
            continue;
        }
        carry.push_str(line);
        let whole = std::mem::take(&mut carry);
        let kept = whole.trim();
        if !kept.is_empty() && !kept.starts_with('#') {
            joined.push(kept.to_owned());
        }
    }
    joined
}

fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut chars = line.chars();
    let mut started = false;
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Some(open), ch) if ch == open => quote = None,
            (Some(_), ch) => word.push(ch),
            (None, '\'' | '"') => { quote = Some(ch); started = true; }
            (None, '\\') => { if let Some(next) = chars.next() { word.push(next); started = true; } }
            (None, '#') if !started => break,
            (None, ch) if ch.is_whitespace() => {
                if started { words.push(std::mem::take(&mut word)); started = false; }
            }
            (None, ch) => { word.push(ch); started = true; }
        }
    }
    if started { words.push(word); }
    words
}
