use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencedCode {
    pub block: Range<usize>,
    pub code: Range<usize>,
    pub language: String,
    pub closed: bool,
}

pub fn fenced_code_blocks(source: &str) -> Vec<FencedCode> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    let mut found = Vec::new();
    let mut depth = 0_usize;
    let mut open: Option<(Range<usize>, String, Option<Range<usize>>)> = None;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) if depth == 0 => {
                let language = info.split_whitespace().next().unwrap_or("").to_owned();
                open = Some((range, language, None));
                depth += 1;
            }
            Event::Text(_) if open.is_some() => {
                if let Some((_, _, code)) = open.as_mut() {
                    *code = Some(code.as_ref().map_or(range.clone(), |code| code.start..range.end));
                }
            }
            Event::End(TagEnd::CodeBlock) if depth == 1 && open.is_some() => {
                depth -= 1;
                let Some((block, language, code)) = open.take() else { continue };
                let Some(code) = code else { continue };
                let closed = !source[code.end..block.end].trim().is_empty();
                found.push(FencedCode { block, code, language, closed });
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    found
}

pub fn has_syntax(language: &str) -> bool {
    !language.is_empty() && crate::donor::highlight::syntax_for(language).is_some()
}

