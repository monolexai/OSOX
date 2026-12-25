use crate::{CodeTheme, Style};
use std::{borrow::Cow, sync::OnceLock};
use syntect::{easy::ScopeRangeIterator, highlighting::{HighlightState, Highlighter, RangedHighlightIterator, ScopeSelectors},
    parsing::{ParseState, ScopeStack}};

pub(crate) const SELECTORS: [&str;7] = [
    "comment, punctuation.definition.comment", "keyword, storage, constant.language", "string",
    "constant.numeric, constant.character", "entity.name.function, support.function",
    "entity.name.type, entity.name.class, support.type",
    "entity.other.attribute-name, variable.other.member, variable.other.property, support.type.property-name, meta.mapping.key string, meta.structure.dictionary.key string",
];
static SCOPES: OnceLock<Vec<ScopeSelectors>> = OnceLock::new();

fn role(path: &ScopeStack) -> usize {
    SCOPES.get_or_init(|| SELECTORS.iter().map(|value| value.parse().expect("static role selector")).collect())
        .iter().enumerate().filter_map(|(index, selector)| selector.does_match(path.as_slice()).map(|power| (power,index+1)))
        .max_by_key(|&(power,index)| (power,index)).map_or(0, |(_,index)| index)
}

pub struct CodeHighlighter {
    theme: CodeTheme,
    resolved: Cow<'static,syntect::highlighting::Theme>,
    parser: ParseState,
    state: HighlightState,
}

impl CodeHighlighter {
    pub fn new(language: &str, theme: CodeTheme) -> Option<Self> {
        let syntax = crate::donor::highlight::syntax_for(language)?;
        let resolved = theme.syntect_theme();
        let state = HighlightState::new(&Highlighter::new(&resolved),ScopeStack::new());
        Some(Self { theme,resolved,parser:ParseState::new(syntax),state })
    }

    pub fn line<'a>(&mut self, line: &'a str) -> Option<Vec<(Style,&'a str)>> {
        let syntaxes = crate::donor::highlight::syntax_set();
        let operations = self.parser.parse_line(line,syntaxes).ok()?;
        let mut path = self.state.path.clone();
        let highlighter = Highlighter::new(&self.resolved);
        let ranges: Vec<_> = RangedHighlightIterator::new(&mut self.state,&operations,line,&highlighter).collect();
        let CodeTheme::Overlay(overlay) = self.theme else {
            return Some(ranges.into_iter().map(|(style,text,_)| (crate::donor::highlight::convert_style(style),text)).collect());
        };
        let mut classified = Vec::new();
        for (range,operation) in ScopeRangeIterator::new(&operations,line) {
            path.apply(operation).ok()?;
            if !range.is_empty() { classified.push((range,role(&path))); }
        }
        let mut result = Vec::new();
        let mut index = 0;
        for (legacy,_,range) in ranges {
            while index < classified.len() && classified[index].0.end <= range.start { index += 1; }
            let mut slot = index;
            while let Some((semantic,class)) = classified.get(slot).filter(|(part,_)| part.start < range.end) {
                let start = range.start.max(semantic.start);
                let end = range.end.min(semantic.end);
                if start < end {
                    let mut style = crate::donor::highlight::convert_style(legacy);
                    if let Some(color) = overlay.foregrounds[*class] { style = crate::exact_foreground(style,color); }
                    if let Some(color) = overlay.background { style.bg = Some(color); }
                    result.push((style,&line[start..end]));
                }
                slot += 1;
            }
        }
        Some(result)
    }
}

