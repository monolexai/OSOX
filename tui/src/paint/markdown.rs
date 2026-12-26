pub(super) fn flatten_md(text: &str) -> Vec<String> {
    ox_output::render_markdown_source_with_blocks(text, std::path::Path::new(""))
        .lines.iter().map(crate::ui::markdown_output::linked_text).collect()
}

pub(super) fn layout_verbatim(text: &str) -> Vec<crate::ui::layout::Line> {
    let clean: String = super::ansi::strip(text)
        .chars()
        .filter(|ch| !ch.is_control() || matches!(*ch, '\n' | '\t'))
        .collect();
    let body = clean.trim_end_matches('\n');
    if body.is_empty() {
        return Vec::new();
    }
    body.split('\n').map(crate::ui::layout::Line::plain).collect()
}
