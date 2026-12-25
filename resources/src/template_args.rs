use regex::Regex;
use std::sync::LazyLock;

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"\$\{([0-9]+|ARGUMENTS|@):-([^}]*)\}|\$\{@:([0-9]+)(?::([0-9]+))?\}|\$(ARGUMENTS|@|[0-9]+)"
).expect("constant template grammar")
});

pub fn whitespace(ch: char) -> bool {
    matches!(ch, '\u{0009}'..='\u{000d}' | ' ' | '\u{a0}' | '\u{1680}' |
        '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' |
        '\u{205f}' | '\u{3000}' | '\u{feff}')
}

pub fn parse(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for ch in input.chars() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if whitespace(ch) {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

pub fn substitute(template: &str, args: &[String]) -> String {
    let all = args.join(" ");
    let positional = |number: &str| {
        number
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| args.get(n))
            .map(String::as_str)
            .unwrap_or("")
    };
    let mut output = String::new();
    let mut consumed = 0;
    for capture in PLACEHOLDER.captures_iter(template) {
        let matched = capture.get(0).expect("whole match");
        output.push_str(&template[consumed..matched.start()]);
        if let Some(target) = capture.get(1) {
            let value = if matches!(target.as_str(), "@" | "ARGUMENTS") {
                &all
            } else {
                positional(target.as_str())
            };
            output.push_str(if value.is_empty() {
                capture.get(2).unwrap().as_str()
            } else {
                value
            });
        } else if let Some(start) = capture.get(3) {
            let start = start
                .as_str()
                .parse::<usize>()
                .unwrap_or(usize::MAX)
                .saturating_sub(1)
                .min(args.len());
            let count = capture.get(4).map_or(args.len(), |v| {
                v.as_str().parse::<usize>().unwrap_or(usize::MAX)
            });
            for (index, argument) in args[start..].iter().take(count).enumerate() {
                if index > 0 {
                    output.push(' ');
                }
                output.push_str(argument);
            }
        } else {
            let target = capture.get(5).unwrap().as_str();
            output.push_str(if matches!(target, "@" | "ARGUMENTS") {
                &all
            } else {
                positional(target)
            });
        }
        consumed = matched.end();
    }
    output.push_str(&template[consumed..]);
    output
}
