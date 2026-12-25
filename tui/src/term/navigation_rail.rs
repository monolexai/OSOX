use super::compose::{ContentView, PaintFrame};
use crate::{paint::Transcript, palette::{styled, Style}};

#[derive(Clone, Debug)]
pub(super) struct Prompt {
    pub id: String,
    pub origin: String,
    pub label: String,
    pub preview: Option<String>,
    pub line: Option<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target { Prompt(usize), Previous, Next }
#[derive(Clone, Debug, Default)]
pub(super) struct Rail {
    pub expanded: bool,
    pub prompts: Vec<Prompt>,
    pub active: Option<usize>,
    pub hover: Option<Target>,
    pub rows: Vec<Option<Target>>,
}
impl Rail {
    pub fn visible(&self) -> bool {
        !self.expanded && self.rows.iter().any(Option::is_some)
    }
    pub fn layout(&mut self, body: usize, active: Option<usize>) {
        self.active = active.filter(|i| *i < self.prompts.len());
        self.rows = vec![None; body];
        if self.expanded || body < 3 || self.prompts.is_empty() { return; }
        let count = self.prompts.len().min(body - 2);
        let first = self.active.unwrap_or(self.prompts.len()-1)
            .saturating_sub(count/2).min(self.prompts.len()-count);
        let top = (body-count-2)/2;
        self.rows[top] = Some(Target::Previous);
        for i in 0..count { self.rows[top+1+i] = Some(Target::Prompt(first+i)); }
        self.rows[top+1+count] = Some(Target::Next);
    }
    pub fn prepare(&mut self, frame: &mut PaintFrame, transcript: &Transcript, content: Option<ContentView<'_>>) {
        let source = match content {
            Some(ContentView::Native(_) | ContentView::Document(_)) => None,
            _ => {
                let text = match content { Some(ContentView::Conversation(t,_) | ContentView::TurnPreview(t)) => t, _ => transcript };
                let geometry = frame.geometry();
                geometry.line_sources.as_ref().and_then(|s|s.iter().flatten().next().copied())
                    .or_else(|| geometry.source_row(geometry.top).map(|row|text.line_at_row(row,geometry.width)))
            }
        };
        let active = source.and_then(|line|self.prompts.iter().enumerate()
            .filter(|(_,p)|p.line.is_some_and(|start|start<=line)).map(|(i,_)|i).last()
            .or_else(||self.prompts.iter().position(|p|p.line.is_some())));
        self.layout(frame.body, active);
        if self.visible() {
            frame.scrollbar = None;
        }
    }
    pub fn target(&self, row: usize) -> Option<Target> { self.rows.get(row).copied().flatten() }
    pub fn destination(&self, target: Target) -> Option<usize> {
        match target {
            Target::Prompt(i) => (i<self.prompts.len()).then_some(i),
            Target::Previous => self.active.and_then(|i|i.checked_sub(1)),
            Target::Next => {let i=self.active?.checked_add(1)?;(i<self.prompts.len()).then_some(i)},
        }
    }
    pub fn cell(&self, row: usize) -> String {
        if self.expanded { return styled("│", Style::Border); }
        let Some(target)=self.target(row) else {return " ".into();};
        let glyph=match target {
            Target::Previous=>crate::glyphs::pick("▴", "▴", "^"),
            Target::Next=>crate::glyphs::pick("▾", "▾", "v"),
            Target::Prompt(i) if Some(i)==self.active && !crate::palette::colour_allowed() => crate::glyphs::pick("●", "●", "*"),
            Target::Prompt(_)=>crate::glyphs::pick("·", "·", "."),
        };
        let style=if self.destination(target).is_none(){Style::Metadata}
            else if matches!(target,Target::Prompt(i) if Some(i)==self.active){Style::Accent}
            else if self.hover==Some(target){Style::Normal}else{Style::Dim};
        styled(glyph,style)
    }
}
