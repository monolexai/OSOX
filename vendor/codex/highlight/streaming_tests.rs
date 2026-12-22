// Adapted from original/highlight_streaming_tests.rs (OpenAI, Apache-2.0).
// Same four contracts; explicit Syntect fixtures replace donor theme globals
// and fragment comparison replaces Ratatui line comparison.
use super::*;
use std::sync::OnceLock;
use syntect::highlighting::ThemeSet;

fn context(lang: &str) -> Context<'static> {
    static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let syntaxes = SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
    Context {
        syntaxes, syntax: syntaxes.find_syntax_by_token(lang),
        theme: &THEMES.get_or_init(ThemeSet::load_defaults).themes["base16-ocean.dark"],
        revision: 0, max_bytes: 65536, max_lines: 2048, max_line_bytes: 4096,
    }
}

fn full(code: &str, context: &Context<'_>) -> Fragments {
    let Some(syntax) = context.syntax else { return vec![(None, code.into())]; };
    let mut parser = HighlightLines::new(syntax, context.theme);
    LinesWithEndings::from(code).flat_map(|line| parser.highlight_line(line, context.syntaxes)
        .unwrap().into_iter().map(|(style, text)| (Some(style), text.into())).collect::<Fragments>())
        .collect()
}

#[test]
fn appended_lines_preserve_multiline_syntax_state() {
    let context = context("rust");
    let first = "fn main() {\n    /* comment\n";
    let appended = "       continues */\n    println!(\"界 e\u{301}\");\n}\n";
    let initial_fragments = full(first, &context).len();
    let h = StreamingCodeHighlighter::new(first, &context).unwrap();
    let (_, fragments) = h.append(appended, &context).unwrap();
    assert_eq!(fragments, full(&format!("{first}{appended}"), &context)[initial_fragments..]);
}

#[test]
fn empty_and_unknown_language_fences_append() {
    for lang in ["rust", "unknown-language"] {
        let context = context(lang);
        let h = StreamingCodeHighlighter::new("", &context).unwrap();
        let (_, fragments) = h.append("fn main() {}\n\n", &context).unwrap();
        assert_eq!(fragments, full("fn main() {}\n\n", &context));
    }
}

#[test]
fn incomplete_lines_and_theme_changes_discard_state() {
    let mut context = context("rust");
    let h = StreamingCodeHighlighter::new("fn first() {}\n", &context).unwrap();
    assert!(h.append("fn partial()", &context).is_none());
    let h = StreamingCodeHighlighter::new("fn first() {}\n", &context).unwrap();
    context.revision += 1;
    assert!(h.append("fn second() {}\n", &context).is_none());
}

#[test]
fn crossing_each_highlighting_limit_requires_a_canonical_render() {
    let context = context("rust");
    for (initial, appended) in [
        (String::new(), format!("{}\n", "x".repeat(context.max_line_bytes + 1))),
        ("x\n".repeat(context.max_lines), "x\n".into()),
        (format!("{}\n", "x".repeat(1023)).repeat(context.max_bytes / 1024), "x\n".into()),
    ] {
        let h = StreamingCodeHighlighter::new(&initial, &context).unwrap();
        assert!(h.state.is_some());
        assert!(h.append(&appended, &context).is_none());
        let h = StreamingCodeHighlighter::new(&format!("{initial}{appended}"), &context).unwrap();
        assert!(h.state.is_none());
        let (_, fragments) = h.append("next\n", &context).unwrap();
        assert_eq!(fragments, vec![(None, "next\n".into())]);
    }
}
