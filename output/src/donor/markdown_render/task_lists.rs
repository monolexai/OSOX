use super::Writer;
use pulldown_cmark::Event;
use ratatui::text::Span;
use std::ops::Range;

impl<'a, I> Writer<'a, '_, I>
where
    I: Iterator<Item = (Event<'a>, Range<usize>)>,
{
    pub(super) fn task_list_marker(&mut self, checked: bool) {
        let Some(context) = self
            .indent_stack
            .iter_mut()
            .rev()
            .find(|context| context.is_list)
        else {
            return;
        };
        if let Some(marker) = context.marker.as_mut()
            && let Some(span) = marker.last_mut()
        {
            let prefix = span.content.strip_suffix("• ").unwrap_or(&span.content);
            let checkbox = if checked { "☑" } else { "☐" };
            span.content = format!("{prefix}{checkbox} ").into();
            context.prefix = vec![Span::from(" ".repeat(Self::spans_display_width(marker)))];
        }
        if self.current_line_content.is_some() {
            self.current_initial_indent = self.prefix_spans(  true);
            self.current_subsequent_indent = self.prefix_spans(  false);
        }
    }
}
