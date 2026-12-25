use super::{
    parse_skill_block, strip_osc133, Transcript, OSC133_A, OSC133_B, OSC133_C,
    OSC133_D,
};

pub(super) const PROMPT_MARK: &str = "❯";
const PROMPT_HANG: usize = 2;

fn split_image_labels(text: &str) -> (Vec<&str>, &str) {
    let mut labels = Vec::new();
    let mut rest = text;
    while let Some(line) = rest.lines().next().filter(|line| *line == format!("[Image #{}]", labels.len() + 1)) {
        labels.push(line);
        rest = rest.get(line.len() + 1..).unwrap_or("");
    }
    if labels.is_empty() {
        return (labels, text);
    }
    (labels, rest.strip_prefix('\n').unwrap_or(rest))
}

fn image_label(label: &str) -> String {
    if !crate::palette::colour_allowed() {
        return label.to_owned();
    }
    format!("{}{label}{}", crate::palette::foreground(crate::theme::current().accent), crate::palette::RESET)
}

pub(super) fn prompt_mark() -> String {
    use lib_terminal_io::style::{Attribute, SetAttribute};
    if !crate::palette::colour_allowed() {
        return format!("{PROMPT_MARK} ");
    }
    format!("{}{}{PROMPT_MARK}{} ", SetAttribute(Attribute::Bold), SetAttribute(Attribute::Dim), crate::palette::RESET)
}

fn extract_user_query(text: &str) -> Option<&str> {
    let start_tag = "<user_query>\n";
    let end_tag = "\n</user_query>";
    let start = text.find(start_tag)? + start_tag.len();
    let end = text[start..].find(end_tag)? + start;
    Some(&text[start..end])
}

impl Transcript {
    pub fn paint_custom_message(&mut self, custom_type: &str, content: &str) {
        self.live.custom(custom_type, content);
        self.blank_before();
        let mut lines = vec![format!("[{custom_type}]"), String::new()];
        if self.tools_expanded {
            lines.extend(content.lines().map(str::to_string));
        } else {
            let preview: Vec<String> = content.lines().take(10).map(str::to_string).collect();
            let extra = content.lines().count().saturating_sub(preview.len());
            lines.extend(preview);
            if extra > 0 {
                lines.push(format!("... ({extra} more lines, {})", crate::composer_keys::expand_hint()));
            }
        }
        let lines = self.card_lines(lines);
        self.append_layout_lines(lines);
    }

    pub(super) fn flush_current(&mut self) {
        if self.current_role.as_deref() == Some("assistant") {
            self.upsert_thinking_finish();
            self.upsert_assistant_finish();
        }
        self.clear_tool_arguments();
        self.clear_current();
    }

    pub(super) fn clear_current(&mut self) {
        self.pending_text_paint = false;
        self.pending_thinking_paint = false;
        self.current_role = None;
        self.current_text.clear();
        self.current_thinking.clear();
        self.thinking_start = None;
        self.thinking_duration = None;
        self.thinking_settled.forget();
        self.assistant_settled.forget();
        self.thinking_span = None;
        self.assistant_span = None;
    }

    pub(super) fn upsert_thinking(&mut self) {
        self.write_thinking(true);
    }

    pub(super) fn upsert_thinking_finish(&mut self) {
        if self.thinking_duration.is_none() {
            self.thinking_duration = self.thinking_start.take().map(|s| s.elapsed());
        }
        self.write_thinking(false);
    }

    fn replace_tail(&mut self, span: &mut Option<(usize, usize)>, keep: usize, lines: Vec<crate::ui::layout::Line>) {
        let Some((start, end)) = span.filter(|_| keep > 0) else {
            self.replace_layout_span(span, lines);
            return;
        };
        if lines.is_empty() && start + keep == end { return; }
        let mut suffix = Some((start + keep, end));
        if lines.is_empty() {
            self.clear_span(&mut suffix);
        } else {
            self.replace_layout_span(&mut suffix, lines);
        }
        *span = Some((start, suffix.map_or(start + keep, |(_, end)| end)));
    }

    fn write_thinking(&mut self, incremental: bool) {
        if self.current_thinking.trim().is_empty() {
            return;
        }
        if self.thinking_span.is_none() {
            self.close_exploration();
        }
        let (keep, lines) = if self.hide_thinking {
            self.thinking_settled.forget();
            let duration = if incremental {
                self.thinking_start.map(|s| s.elapsed())
            } else {
                self.thinking_duration
            };
            let block = crate::ui::blocks::ThinkingBlock::new(incremental, duration);
            (0, vec![block.header_line().padded(self.output_pad)])
        } else {
            let theme = self.code_highlighter.theme();
            let mut settled = std::mem::take(&mut self.thinking_settled);
            let cwd = std::path::Path::new(&self.cwd);
            let rendering = ox_output::MarkdownRendering { mermaid: false, math: !self.math_source };
            let render = |segment: &str| crate::ui::markdown_output::logical(segment, cwd, true, rendering, theme);
            let (keep, lines) = if incremental {
                settled.project(&self.current_thinking, theme, rendering, self.output_pad, false, render)
            } else {
                settled.forget();
                (0, render(&self.current_thinking))
            };
            self.thinking_settled = settled;
            (keep, lines.into_iter().map(|line| line.padded(self.output_pad)).collect())
        };
        let mut span = self.thinking_span;
        self.replace_tail(&mut span, keep, lines);
        self.thinking_span = span;
    }

    pub(super) fn upsert_assistant(&mut self) {
        self.write_assistant(self.mermaid_mode != "final", true);
    }

    pub(super) fn upsert_assistant_finish(&mut self) {
        let projected = ox_output::project_assistant_text(&self.current_text, false);
        let incomplete = projected.incomplete;
        let visible = projected.text.into_owned();
        if (!visible.trim().is_empty() || self.assistant_span.is_some()) && self.last_assistant_source != visible {
            self.last_assistant_source.clone_from(&visible);
        }
        self.write_assistant(self.mermaid_mode != "off", false);
        if let Some((start, end)) = self.assistant_span {
            if !visible.trim().is_empty() || incomplete {
                let source = if incomplete { citation_recovery_notice(&visible) } else { visible };
                self.response_sources.insert(start, (end, std::sync::Arc::from(source)));
                if incomplete {
                    self.response_originals.insert(start, std::sync::Arc::from(self.current_text.as_str()));
                }
            }
        }
    }

    fn write_assistant(&mut self, render_mermaid: bool, incremental: bool) {
        if self.current_text.is_empty() {
            return;
        }
        let projection = ox_output::project_assistant_text(&self.current_text, incremental);
        let projected = if projection.incomplete && !incremental {
            Some(citation_recovery_notice(&projection.text))
        } else { match projection.text {
            std::borrow::Cow::Owned(text) => Some(text),
            std::borrow::Cow::Borrowed(_) => None,
        }};
        if projected.as_deref().unwrap_or(&self.current_text).trim().is_empty() {
            self.assistant_settled.forget();
            let mut span = self.assistant_span;
            self.clear_span(&mut span);
            self.assistant_span = span;
            return;
        }
        let filtered = projected.is_some();
        if self.assistant_span.is_none() {
            self.close_exploration();
            if std::mem::take(&mut self.output_separator_pending) {
                let already_rule = self.lines.last().is_some_and(|_| {
                    self.line_prefixes.get(&(self.lines.len().saturating_sub(1))).is_some_and(|p| p.rule)
                });
                if !already_rule {
                    self.append_layout_lines(vec![crate::ui::layout::Line::rule(None).padded(self.output_pad)]);
                }
            }
        }
        let expand = render_mermaid && self.mermaid_mode != "off";
        let theme = self.code_highlighter.theme();
        let mut settled = std::mem::take(&mut self.assistant_settled);
        if filtered { settled.forget(); }
        let visible = projected.as_deref().unwrap_or(&self.current_text);
        let cwd = std::path::Path::new(&self.cwd);
        let rendering = ox_output::MarkdownRendering { mermaid: expand, math: !self.math_source };
        let render = |segment: &str| crate::ui::markdown_output::logical(segment, cwd, false, rendering, theme);
        let prev_is_rule = match self.assistant_span {
            Some((start, _)) => start > 0 && self.line_prefixes.get(&(start - 1)).is_some_and(|p| p.rule),
            None => self.lines.last().is_some_and(|_| self.line_prefixes.get(&(self.lines.len().saturating_sub(1))).is_some_and(|p| p.rule)),
        };
        let (keep, mut lines) = if incremental {
            settled.project(visible, theme, rendering, self.output_pad, prev_is_rule, render)
        } else {
            settled.forget();
            (0, render(visible))
        };
        self.assistant_settled = settled;
        if keep == 0 && lines.is_empty() {
            return;
        }
        if keep == 0 && prev_is_rule && lines.first().is_some_and(|l| l.prefix.rule) {
            lines.remove(0);
        }
        let mut span = self.assistant_span;
        let lines = lines.into_iter().map(|line| line.padded(self.output_pad)).collect();
        self.replace_tail(&mut span, keep, lines);
        self.assistant_span = span;
    }

    pub(super) fn write_user_mode(&mut self,text:&str,deduplicate:bool) {
        self.last_error = None;
        self.finish_exploration();
        self.output_separator_pending = false;
        let text = extract_user_query(text).unwrap_or(text);
        if deduplicate&&self.last_user.as_ref().is_some_and(|(said, end)| said == text && *end == self.lines.len()) {
            return;
        }
        let start=self.lines.len();
        self.write_user_once(text,deduplicate);
        if self.lines.len()>start {self.last_user_start=Some(start);}
        self.last_user = Some((text.to_owned(), self.lines.len()));
    }

    fn write_user_once(&mut self, text: &str,deduplicate:bool) {
        if let Some(skill) = parse_skill_block(text) {
            self.paint_skill_card(&skill.name, &skill.content);
            if let Some(user) = skill.user_message {
                self.write_user_plain(&user,deduplicate);
            }
            return;
        }
        self.write_user_plain(text,deduplicate);
    }

    fn write_user_plain(&mut self, text: &str,deduplicate:bool) {
        let (labels, typed) = split_image_labels(text);
        let mark = prompt_mark();
        let pad = self.output_pad;
        let hang = |line: crate::ui::layout::Line, mark: Option<&str>| line.in_band(mark, PROMPT_HANG).padded(pad);
        let mut body: Vec<_> = labels.iter().map(|label| hang(crate::ui::layout::Line::plain(image_label(label)), None)).collect();
        let words: Vec<_> = super::markdown::layout_verbatim(typed)
            .into_iter()
            .enumerate()
            .map(|(index, line)| hang(line, (index == 0).then_some(mark.as_str())))
            .collect();
        if !body.is_empty() && !words.is_empty() {
            body.push(crate::ui::layout::Line::band_padding());
        }
        body.extend(words);
        if body.is_empty() {
            return;
        }
        if deduplicate&&self.user_block_already_written(&body.iter().map(crate::ui::layout::Line::display).collect::<Vec<_>>()) {
            return;
        }
        self.blank_before();
        let mut lines = Vec::with_capacity(body.len() + 2);
        lines.push(crate::ui::layout::Line::band_cap(true));
        if let Some(first) = body.first_mut() {
            first.prefix.first.insert_str(0, OSC133_A);
        }
        if let Some(last) = body.last_mut() {
            last.content.push_str(OSC133_B);
            last.content.push_str(OSC133_C);
            last.content.push_str(OSC133_D);
        }
        lines.extend(body);
        lines.push(crate::ui::layout::Line::band_cap(false));
        self.append_layout_lines(lines);
    }

    fn user_block_already_written(&self, body: &[String]) -> bool {
        self.user_block_already_written_before(self.lines.len(), body)
    }

    pub(super) fn user_block_already_written_before(&self, end: usize, body: &[String]) -> bool {
        let lines = &self.lines[..end];
        let n = body.len();
        if n == 0 || lines.len() < n + 1 {
            return false;
        }
        if !lines.last().is_some_and(String::is_empty) {
            return false;
        }
        let end = lines.len() - 1;
        lines[end - n..end]
            .iter()
            .zip(body)
            .all(|(have, want)| strip_osc133(have) == *want)
    }
}

fn citation_recovery_notice(visible: &str) -> String {
    format!("{visible}\n\n> Citation data was incomplete. Press F4 to inspect the original response.")
}

