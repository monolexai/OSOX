use super::{
    add_delta, skill_card_lines,
    BranchCard, CompactionCard, SkillCard, Transcript,
};

#[derive(Debug)]
pub(crate) struct OriginLineAnchor {
    origin: std::sync::Arc<str>,
    occurrence: usize,
    relative_line: usize,
}

#[derive(Debug)]
pub(crate) enum SearchPosition {
    Origin(OriginLineAnchor),
    TextOccurrence(usize),
}

pub(super) fn compaction_detail(summary: &str, before: u64, facts: &serde_json::Value) -> (String, String) {
    let method = facts["method"].as_str().unwrap_or("");
    let mut title = match method {
        "handoff" => "Handed off".into(),
        "remote" => "Remote-compacted".into(),
        "soft" => "Soft-compacted".into(),
        "snapcompact" => "Snapcompact-compacted".into(),
        "shake" => "Shake-compacted".into(),
        _ => "Compacted".to_owned(),
    };
    if let Some(after) = facts["tokensAfter"].as_u64().filter(|_| before > 0) {
        title.push_str(&format!(" · {} → {} tokens", super::group_u64(before), super::group_u64(after)));
    }
    let warning = facts["warning"].as_str().filter(|warning| !warning.trim().is_empty());
    if warning.is_some() { title = format!("{} {title}", crate::glyphs::pick("⚠", "⚠", "!")); }
    let mut detail = String::new();
    if warning.is_some() || !summary.trim().is_empty() {
        detail.push_str(if method == "handoff" { "Handoff document" } else { "Summary of the earlier conversation" });
        if let Some(warning) = warning { detail.push_str(&format!("\n{warning}")); }
        if !summary.is_empty() { detail.push_str(&format!("\n{summary}")); }
    }
    (super::safe_output(&title), super::safe_output(&detail))
}

impl Transcript {
    pub(crate) fn native_user_at(&self,line:usize)->Option<&str> {
        if !self.native_turn_source {return None;}
        if self.last_user_start.is_some_and(|start|line>=start&&!self.origins.get(&start)
            .is_some_and(|origin|origin.starts_with("__native_user:"))) {return None;}
        self.origin_at(line)?.1.strip_prefix("__native_user:")
    }

    pub(crate) fn native_user_turns(&self)->Vec<(String,usize,String)> {
        let mut seen=std::collections::BTreeSet::new();
        self.origins.iter().filter_map(|(&line,origin)| {
            let id=origin.strip_prefix("__native_user:")?;
            if !seen.insert(id) {return None;}
            let label=self.lines[line..].iter().map(|line|super::ansi_strip(line).trim().to_owned())
                .find(|line|!line.is_empty()).unwrap_or_default();
            Some((id.to_owned(),line,super::truncate_cells(&label,96)))
        }).collect()
    }

    pub(crate) fn has_native_user(&self,id:&str)->bool {
        let wanted=format!("__native_user:{id}");self.origins.values().any(|origin|origin.as_ref()==wanted)
    }

    pub(crate) fn set_turn_outline(&mut self,origins:std::collections::BTreeSet<String>)->bool {
        if self.turn_outline_origins==origins {return false;}
        self.turn_outline_origins=origins;true
    }

    pub(crate) fn turn_line_outlined(&self,line:usize)->bool {
        if self.turn_outline_origins.is_empty(){return false;}
        let origin=if self.native_turn_source {
            return self.native_user_at(line).is_some_and(|id|self.turn_outline_origins.contains(&format!("__native_user:{id}")));
        }else{self.origin_at(line).map(|(_,origin)|origin)};
        origin.is_some_and(|origin|self.turn_outline_origins.contains(origin))
    }

    pub(crate) fn has_turn_outline(&self)->bool {!self.turn_outline_origins.is_empty()}

    pub(crate) fn origin_line(&self,wanted:&str)->Option<usize> {
        self.origins.iter().find_map(|(&line,origin)|(origin.as_ref()==wanted).then_some(line))
    }

    pub(crate) fn capture_origin_line(&self, line: usize) -> Option<OriginLineAnchor> {
        if line >= self.lines.len() { return None; }
        let (&start, origin) = self.origins.range(..=line).next_back()?;
        let occurrence = self.origins.range(..start).filter(|(_, value)| value.as_ref() == origin.as_ref()).count();
        Some(OriginLineAnchor { origin: origin.clone(), occurrence, relative_line: line - start })
    }

    pub(crate) fn resolve_origin_line(&self, anchor: &OriginLineAnchor) -> Option<usize> {
        let (&start, _) = self.origins.iter().filter(|(_, origin)| origin.as_ref() == anchor.origin.as_ref())
            .nth(anchor.occurrence)?;
        let end = self.origins.range((std::ops::Bound::Excluded(start), std::ops::Bound::Unbounded))
            .next().map_or(self.lines.len(), |(line, _)| *line).min(self.lines.len());
        (start < end).then(|| start + anchor.relative_line.min(end - start - 1))
    }

    pub(crate) fn live_turn_start(&self) -> usize {
        self.last_user.as_ref().map_or(0, |(_, end)| *end)
    }

    pub(crate) fn live_tool_ranges(&self, committed: usize) -> Vec<(usize, usize, bool)> {
        if self.hide_tool_activity { return Vec::new(); }
        use crate::ui::card_design::Body;
        use lib_presentation::cards::Family;
        let mut ranges: Vec<_> = self.tool_spans.iter().filter(|(id, (start, end))| {
            *end > committed && *start < *end && !id.starts_with("__observation_plan-")
                && self.card_snapshots.get(*id).map_or_else(
                    || self.tool_names.contains_key(*id) || id.starts_with("__arguments_"),
                    |snapshot| !matches!(snapshot.body, Body::Execution { user: true, .. })
                        && matches!(snapshot.family(), Family::Execution | Family::Observation
                            | Family::FileChange | Family::Tool | Family::Web | Family::Task | Family::Diagnostics))
        }).map(|(id, &(start, end))| {
            let start = if start > committed && self.lines.get(start - 1).is_some_and(String::is_empty)
                && !self.line_prefixes.get(&(start - 1)).is_some_and(|prefix| prefix.prompt) { start - 1 } else { start };
            let running = self.card_snapshots.get(id).map_or_else(
                || self.tool_states.get(id).is_some_and(|(running, _)| *running),
                |snapshot| snapshot.state == crate::ui::card_design::State::Running);
            (start.max(committed), end, running)
        }).collect();
        ranges.sort_unstable();
        ranges
    }

    fn searchable_line(&self, index: usize, line: &str) -> String {
        let source = self.line_prefixes.get(&index)
            .and_then(|prefix| line.strip_prefix(&prefix.first)).unwrap_or(line);
        super::ansi::strip(source).into_owned()
    }

    pub(crate) fn search_rows(&self) -> Vec<(String, SearchPosition)> {
        let mut origins = self.origins.iter().peekable();
        let mut current = None;
        let mut origin_counts = std::collections::HashMap::<&str, usize>::new();
        let mut text_counts = std::collections::HashMap::<String, usize>::new();
        let mut rows = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            if let Some((&start, origin)) = origins.next_if(|(start, _)| **start == index) {
                let count = origin_counts.entry(origin.as_ref()).or_default();
                current = Some((start, origin, *count));
                *count += 1;
            }
            let text = self.searchable_line(index, line);
            if text.trim().is_empty() {
                continue;
            }
            let position = if let Some((start, origin, occurrence)) = current {
                SearchPosition::Origin(OriginLineAnchor {
                    origin: origin.clone(),
                    occurrence,
                    relative_line: index - start,
                })
            } else {
                let count = text_counts.entry(text.clone()).or_default();
                let position = SearchPosition::TextOccurrence(*count);
                *count += 1;
                position
            };
            rows.push((text, position));
        }
        rows
    }

    pub(crate) fn resolve_search(&self, position: &SearchPosition, text: &str) -> Option<usize> {
        match position {
            SearchPosition::Origin(anchor) => self.resolve_origin_line(anchor),
            SearchPosition::TextOccurrence(occurrence) => self.lines.iter().enumerate()
                .filter(|(index, line)| self.searchable_line(*index, line) == text)
                .nth(*occurrence)
                .map(|(index, _)| index),
        }
    }
    fn tool_copy_source(&self, id: &str) -> Option<std::sync::Arc<str>> {
        let source = self.tool_sources.get(id)?;
        if self.output_view == "original" { return Some(self.tool_originals.get(id).cloned().unwrap_or_else(||source.clone())); }
        crate::ui::tool_output_reading::read(self.tool_originals.get(id).unwrap_or(source))
            .map(|text|std::sync::Arc::from(super::ansi_strip(&super::safe_output(&text)).into_owned()))
            .or_else(||Some(source.clone()))
    }
    pub(crate) fn response_history(&self) -> Vec<std::sync::Arc<str>> {
        let mut entries: Vec<_> = self.response_sources.iter()
            .map(|(start, (_, source))| (*start, std::sync::Arc::clone(self.response_originals.get(start).unwrap_or(source)))).collect();
        entries.extend(self.tool_spans.iter().filter_map(|(id, (start, _))|
            self.tool_copy_source(id).map(|source| (*start, source))));
        entries.sort_by_key(|(start, _)| *start);
        entries.into_iter().map(|(_, source)| source).collect()
    }
    pub(crate) fn response_source_at(&self, line: usize) -> Option<std::sync::Arc<str>> {
        self.response_sources.range(..=line).next_back()
            .filter(|(_, (end, _))| line < *end)
            .map(|(start, (_, source))| std::sync::Arc::clone(self.response_originals.get(start).unwrap_or(source)))
            .or_else(|| self.tool_spans.iter().find_map(|(id, (start, end))|
                (*start <= line && line < *end).then(|| self.tool_copy_source(id)).flatten()))
    }
    pub(crate) fn load_code_theme(&mut self) {
        self.code_highlighter.set_theme(crate::settings::code_theme());
    }

    pub(crate) fn set_code_theme(&mut self, theme: crate::ui::syntax::CodeTheme) {
        self.output_truecolor = crate::color256::truecolor();
        self.code_highlighter.set_theme(theme);
    }

    pub(crate) fn refresh_code_theme(&mut self) {
        self.output_truecolor = crate::color256::truecolor();
        self.load_code_theme();
        let sources: Vec<_> = self.response_sources.iter()
            .map(|(start, (end, source))| (*start, *end, std::sync::Arc::clone(source))).collect();
        for (start, end, source) in sources.into_iter().rev() {
            let original = self.response_originals.get(&start).cloned();
            let rendering = ox_output::MarkdownRendering { mermaid: self.mermaid_mode != "off", math: !self.math_source };
            let layout: Vec<_> = crate::ui::markdown_output::logical(&source, std::path::Path::new(&self.cwd), false,
                rendering, self.code_highlighter.theme())
                .into_iter().map(|line| line.padded(self.output_pad)).collect();
            if layout.len() != end - start || !layout.iter().zip(&self.lines[start..end])
                .all(|(new, old)| super::ansi::strip(&new.display()) == super::ansi::strip(old)) { continue; }
            let mut span = Some((start, end));
            self.replace_layout_span(&mut span, layout);
            self.response_sources.insert(start, (end, source));
            if let Some(original) = original { self.response_originals.insert(start, original); }
        }
        self.refresh_tool_layouts();
        self.forget_rows();
    }

    #[must_use]
    pub(crate) fn has_conversation(&self) -> bool {
        self.last_user_start.is_some() || !self.response_sources.is_empty() || !self.origins.is_empty()
    }

    pub fn has_header(&self) -> bool {
        self.header_span.is_some()
    }

    pub fn replace_header(&mut self, lines: Vec<String>) {
        let mut span = self.header_span;
        self.replace_span(&mut span, lines);
        self.header_span = span;
    }

    pub(crate) fn clear_header(&mut self) {
        let mut span = self.header_span;
        self.clear_span(&mut span);
        self.header_span = span;
    }

    #[must_use]
    pub fn has_resources(&self) -> bool {
        self.resource_span.is_some()
    }

    pub fn replace_resources(&mut self, lines: Vec<String>) {
        let mut span = self.resource_span;
        self.replace_span(&mut span, lines);
        self.resource_span = span;
    }

    pub fn toggle_tools_expanded(&mut self) {
        self.tools_expanded = !self.tools_expanded;
        self.refresh_tool_cards();
    }

    pub(crate) fn set_tools_hidden(&mut self,hidden:bool) {
        if self.hide_tool_activity!=hidden {
            self.hide_tool_activity=hidden;
            self.forget_rows();
        }
    }

    fn hidden_tool_line(&self,index:usize)->bool {
        if !self.hide_tool_activity {return false;}
        if self.hidden_tool_ranges.borrow().is_none() {
            use crate::ui::card_design::Body;
            use lib_presentation::cards::Family;
            let mut ranges:Vec<_>=self.tool_spans.iter().filter(|(id,_)| {
                if id.starts_with("__observation_plan-") {return false;}
                self.card_snapshots.get(*id).map_or_else(||self.tool_names.contains_key(*id)||id.starts_with("__arguments_"),|snapshot| {
                    !matches!(snapshot.body,Body::Execution{user:true,..}) && matches!(snapshot.family(),
                        Family::Execution|Family::Observation|Family::FileChange|Family::Tool|Family::Web|Family::Plan|Family::Task|Family::Diagnostics)
                })
            }).map(|(_, &(start,end))| {
                let start=if start>0&&self.lines.get(start-1).is_some_and(String::is_empty)&&!self.line_prefixes.get(&(start-1)).is_some_and(|prefix|prefix.prompt) {start-1}else{start};
                (start,end)
            }).collect();
            ranges.sort_unstable();
            let mut merged:Vec<(usize,usize)>=Vec::new();
            for (start,end) in ranges {
                if let Some(last)=merged.last_mut().filter(|last|start<=last.1) {last.1=last.1.max(end);}
                else {merged.push((start,end));}
            }
            *self.hidden_tool_ranges.borrow_mut()=Some(merged);
        }
        let ranges=self.hidden_tool_ranges.borrow();
        let ranges=ranges.as_ref().expect("initialized ranges");
        let after=ranges.partition_point(|(start,_)|*start<=index);
        after>0&&index<ranges[after-1].1
    }

    pub fn refresh_tool_cards(&mut self) {
        self.refresh_tool_layouts();
        self.rebuild_compaction_cards();
        self.rebuild_skill_cards();
        self.rebuild_branch_cards();
        self.rebuild_bash_card();
        self.forget_rows();
    }

    pub(crate) fn is_tools_expanded(&self) -> bool {
        self.tools_expanded || self.tool_output_limit == crate::settings::ToolOutputLimit::All
    }

    pub(crate) fn card_expanded(&self,id:&str)->bool {
        self.card_expansion.get(&self.card_fold_identity(id)).copied().unwrap_or_else(||self.is_tools_expanded())
    }

    pub(super) fn card_fold_identity(&self,id:&str)->(Option<&'static str>,String) {
        let kind=if id.starts_with("__summary_compaction_"){Some("compaction")}
            else if id.starts_with("__summary_branch_"){Some("branch")}
            else if id.starts_with("__user_bash_"){Some("human-shell")}else{None};
        match kind.zip(self.card_origins.get(id)) {
            Some((kind,origin))=>(Some(kind),origin.clone()),None=>(None,id.into()),
        }
    }

    pub(super) fn remember_card_origin(&mut self,id:&str) {
        if self.card_origins.contains_key(id){return;}
        let origin=self.origin_at(self.lines.len()).map(|(_,origin)|origin.to_owned());
        if let Some(origin)=origin {
            self.card_origins.insert(id.into(),origin);
        }
    }

    pub(crate) fn retain_card_folds(&mut self,before:&Self) {
        self.card_expansion.clone_from(&before.card_expansion);
    }

    pub(crate) fn toggle_card_fold(&mut self,id:&str)->bool {
        if !self.card_snapshots.contains_key(id)&&!self.bash_snapshot.as_ref().is_some_and(|snapshot|snapshot.id()==id){return false;}
        let identity=self.card_fold_identity(id);
        let expanded=!self.card_expanded(id);
        self.card_expansion.insert(identity,expanded);
        self.refresh_tool_cards();
        true
    }

    pub(crate) fn fold_choices(&self)->Vec<(String,String,bool)> {
        self.card_boundaries().into_iter().filter_map(|(_,boundary)| {
            let id=boundary.split_once(':')?.1;
            let snapshot=self.card_snapshots.get(id).or_else(||self.bash_snapshot.as_ref().filter(|snapshot|snapshot.id()==id))?;
            use crate::ui::card_design::Body;
            if matches!(&snapshot.body,Body::Observation(_))
                ||matches!(&snapshot.body,Body::Structured{source,..} if source.text().is_empty()) {return None;}
            let label=snapshot.subject.as_ref().map(|subject|subject.text().chars().take(100).collect::<String>())
                .unwrap_or_else(||id.chars().take(100).collect());
            Some((id.to_owned(),super::safe_output(&label),self.card_expanded(id)))
        }).collect()
    }

    pub(crate) fn tool_output_rows(&self) -> Option<usize> {
        match self.tool_output_limit {
            crate::settings::ToolOutputLimit::Rows(n) => Some(n),
            crate::settings::ToolOutputLimit::All => None,
        }
    }

    fn refresh_tool_layouts(&mut self) {
        let ids: std::collections::BTreeSet<String> = self.tool_full.keys()
            .chain(self.card_snapshots.keys()).cloned().collect();
        for id in ids {
            if id.starts_with("__summary_") {continue;}
            let full = self.tool_full.get(&id).cloned().unwrap_or_default();
            let layout = self.tool_layout(&id, &full);
            let mut span = self.tool_spans.get(&id).copied();
            self.replace_layout_span(&mut span, layout);
            if let Some(span) = span {
                self.tool_spans.insert(id, span);
            }
        }
    }

    pub(super) fn paint_compaction_facts(&mut self, summary: &str, tokens_before: u64, facts: &serde_json::Value) {
        self.live.compaction(summary);
        self.blank_before();
        let id=format!("__summary_compaction_{}",self.compaction_cards.len());
        let (title, detail) = compaction_detail(summary, tokens_before, facts);
        self.remember_card(crate::ui::card_design::CardSnapshot::lifecycle(&id,
            lib_presentation::cards::LifecycleSubtype::Compaction,&title,&detail));
        let full=vec![title.clone(), detail.clone()];
        let lines = self.compaction_layout(&id, &title, &detail);
        let start = self.lines.len();
        self.append_layout_lines(lines);
        self.tool_full.insert(id.clone(),full);
        self.tool_spans.insert(id,(start,self.lines.len()));
        self.compaction_cards.push(CompactionCard {
            summary: summary.to_string(),
            tokens_before,
            facts: facts.clone(),
            span: Some((start, self.lines.len())),
        });
    }

    fn rebuild_compaction_cards(&mut self) {
        let cards: Vec<(String, u64, serde_json::Value)> = self
            .compaction_cards
            .iter()
            .map(|card| (card.summary.clone(), card.tokens_before, card.facts.clone()))
            .collect();
        for (index, (summary, tokens, facts)) in cards.into_iter().enumerate() {
            let id=format!("__summary_compaction_{index}");
            let (title, detail) = compaction_detail(&summary, tokens, &facts);
            let full=vec![title.clone(), detail.clone()];
            let lines = self.compaction_layout(&id,&title,&detail);
            let mut span = self.compaction_cards.get(index).and_then(|card| card.span);
            self.replace_layout_span(&mut span, lines);
            if let Some(card) = self.compaction_cards.get_mut(index) {
                card.span = span;
            }
            self.tool_full.insert(id.clone(),full);
            if let Some(span)=span {self.tool_spans.insert(id,span);}
        }
    }

    pub(super) fn compaction_layout(&mut self, id: &str, title: &str, detail: &str) -> Vec<crate::ui::layout::Line> {
        if self.card_design.as_ref().is_some_and(|pack| pack.supports(lib_presentation::cards::Family::Divider)) {
            return self.tool_layout(id, &[title.to_owned(), detail.to_owned()]);
        }
        let key = crate::composer_keys::primary(crate::composer_keys::Action::ExpandTools);
        let label = if detail.is_empty() || key == "Unbound" {
            title.to_owned()
        } else {
            format!("{title} · {key}")
        };
        let mut lines = vec![crate::ui::layout::Line::rule(Some(label)).padded(self.output_pad)];
        if self.card_expanded(id) && !detail.is_empty() {
            lines.extend(self.card_lines(detail.lines().map(str::to_owned).collect()));
            lines.push(crate::ui::layout::Line::plain(String::new()));
        }
        lines
    }

    pub(super) fn paint_skill_card(&mut self, name: &str, content: &str) {
        self.blank_before();
        let lines = self.card_lines(skill_card_lines(name, content, self.is_tools_expanded()));
        let start = self.lines.len();
        self.append_layout_lines(lines);
        self.skill_cards.push(SkillCard {
            name: name.to_string(),
            content: content.to_string(),
            span: Some((start, self.lines.len())),
        });
    }

    fn rebuild_skill_cards(&mut self) {
        let cards: Vec<(String, String)> = self
            .skill_cards
            .iter()
            .map(|card| (card.name.clone(), card.content.clone()))
            .collect();
        let expanded = self.is_tools_expanded();
        for (index, (name, content)) in cards.into_iter().enumerate() {
            let lines = self.card_lines(skill_card_lines(&name, &content, expanded));
            let mut span = self.skill_cards.get(index).and_then(|card| card.span);
            self.replace_layout_span(&mut span, lines);
            if let Some(card) = self.skill_cards.get_mut(index) {
                card.span = span;
            }
        }
    }

    pub fn paint_branch_summary(&mut self, summary: &str) {
        self.live.branch_summary(summary);
        self.blank_before();
        let id=format!("__summary_branch_{}",self.branch_cards.len());
        self.remember_card(crate::ui::card_design::CardSnapshot::lifecycle(&id,
            lib_presentation::cards::LifecycleSubtype::BranchSummary,"Branch summarized",summary));
        let full=vec!["Branch summarized".into(), summary.to_owned()];
        let lines = self.compaction_layout(&id,"Branch summarized",summary);
        let start = self.lines.len();
        self.append_layout_lines(lines);
        self.tool_full.insert(id.clone(),full);
        self.tool_spans.insert(id,(start,self.lines.len()));
        self.branch_cards.push(BranchCard {
            summary: summary.to_string(),
            span: Some((start, self.lines.len())),
        });
    }

    fn rebuild_branch_cards(&mut self) {
        let summaries: Vec<String> = self
            .branch_cards
            .iter()
            .map(|card| card.summary.clone())
            .collect();
        for (index, summary) in summaries.into_iter().enumerate() {
            let id=format!("__summary_branch_{index}");
            let full=vec!["Branch summarized".into(), summary.clone()];
            let lines = self.compaction_layout(&id,"Branch summarized",&summary);
            let mut span = self.branch_cards.get(index).and_then(|card| card.span);
            self.replace_layout_span(&mut span, lines);
            if let Some(card) = self.branch_cards.get_mut(index) {
                card.span = span;
            }
            self.tool_full.insert(id.clone(),full);
            if let Some(span)=span {self.tool_spans.insert(id,span);}
        }
    }

    pub(super) fn card_lines(&self, rows: Vec<String>) -> Vec<crate::ui::layout::Line> {
        let pad = " ".repeat(self.output_pad);
        let mut lines = Vec::with_capacity(rows.len());
        for row in rows {
            if row.is_empty() {
                lines.push(crate::ui::layout::Line::plain(row));
                continue;
            }
            let visible = super::ansi::strip(&row);
            let leading = visible.len() - visible.trim_start_matches([' ', '\t']).len();
            let hang = format!("{pad}{}", " ".repeat(super::cells(&visible[..leading])));
            for (index, source) in row.split('\n').enumerate() {
                let first = if index == 0 { pad.clone() } else { hang.clone() };
                lines.push(crate::ui::layout::Line::prefixed(source, first, hang.clone()));
            }
        }
        lines
    }

    pub(super) fn blank_before(&mut self) {
        let Some(last) = self.lines.last() else {
            return;
        };
        let prefix = self.line_prefixes.get(&(self.lines.len() - 1));
        let rule = prefix.is_some_and(|prefix| prefix.rule);
        let band = prefix.is_some_and(|prefix| prefix.prompt);
        if (!last.is_empty() || band) && !rule {
            self.lines.push(String::new());
        }
    }

    pub(super) fn replace_span(&mut self, span: &mut Option<(usize, usize)>, lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        self.replace_span_contents(span, lines);
    }

    pub(super) fn clear_span(&mut self, span: &mut Option<(usize, usize)>) {
        if span.is_some() { self.replace_span_contents(span, Vec::new()); }
    }

    fn replace_span_contents(&mut self, span: &mut Option<(usize, usize)>, lines: Vec<String>) {
        self.hidden_tool_ranges.get_mut().take();
        match *span {
            Some((start, end)) => {
                self.forget_rows_from(start);
                self.response_sources.retain(|source_start, (source_end, _)|
                    *source_end <= start || *source_start >= end);
                self.response_originals.retain(|source_start, _| self.response_sources.contains_key(source_start));
                let old_len = end.saturating_sub(start);
                let new_len = lines.len();
                self.root_navigation.remove_replaced(start, end, new_len);
                let old_end = end;
                let tail = self.line_prefixes.split_off(&end);
                self.line_prefixes.split_off(&start);
                for (index, prefix) in tail {
                    self.line_prefixes.insert(index - old_len + new_len, prefix);
                }
                let after = self.origins.split_off(&end);
                let inside = self.origins.split_off(&(start + 1));
                drop(inside);
                if new_len == 0 { self.origins.remove(&start); }
                for (index, origin) in after {
                    self.origins.insert(index - old_len + new_len, origin);
                }
                self.lines.splice(start..end, lines);
                *span = (new_len > 0).then_some((start, start + new_len));
                let delta =
                    i32::try_from(new_len).unwrap_or(0) - i32::try_from(old_len).unwrap_or(0);
                self.nudge_spans(old_end, delta);
            }
            None => {
                self.blank_before();
                let start = self.lines.len();
                self.lines.extend(lines);
                *span = Some((start, self.lines.len()));
            }
        }
    }

    pub(super) fn replace_layout_span(&mut self, span: &mut Option<(usize, usize)>, lines: Vec<crate::ui::layout::Line>) {
        let display = lines.iter().map(crate::ui::layout::Line::display).collect();
        self.replace_span(span, display);
        if let Some((start, _)) = *span {
            for (offset, line) in lines.into_iter().enumerate() {
                self.line_prefixes.insert(start + offset, line.prefix);
            }
        }
    }

    pub(super) fn append_layout_lines(&mut self, lines: Vec<crate::ui::layout::Line>) {
        let start = self.lines.len();
        for (offset, line) in lines.into_iter().enumerate() {
            self.lines.push(line.display());
            self.line_prefixes.insert(start + offset, line.prefix);
        }
    }

    pub(super) fn forget_rows(&mut self) {
        self.hidden_tool_ranges.get_mut().take();
        self.row_cache.get_mut().clear();
        let offsets = self.row_offsets.get_mut();
        offsets.width = None;
        offsets.rows.clear();
    }

    pub(super) fn forget_rows_from(&mut self, line: usize) {
        let offsets = self.row_offsets.get_mut();
        if offsets.rows.len() > line + 1 {
            offsets.rows.truncate(line + 1);
        }
    }

    fn ensure_row_offsets(&self, width: usize) {
        let known = {
            let offsets = self.row_offsets.borrow();
            let past_the_end = offsets.rows.len() > self.lines.len() + 1;
            debug_assert!(
                !past_the_end,
                "a write shortened the transcript without forgetting its rows"
            );
            if offsets.width == Some(width) && !past_the_end {
                offsets.rows.len()
            } else {
                0
            }
        };
        if known == self.lines.len() + 1 {
            return;
        }
        let mut total = if known == 0 {
            0
        } else {
            self.row_offsets.borrow().rows[known - 1]
        };
        let mut grown = Vec::with_capacity(self.lines.len() + 1 - known.max(1));
        for index in known.saturating_sub(1)..self.lines.len() {
            total += self.layout_line_shared(index, width).len();
            grown.push(total);
        }
        let offsets = &mut *self.row_offsets.borrow_mut();
        if known == 0 {
            offsets.width = Some(width);
            offsets.rows.clear();
            offsets.rows.push(0);
        } else {
            offsets.rows.truncate(known);
        }
        offsets.rows.extend(grown);
    }

    pub(crate) fn indexed_lines(&self, width: usize) -> Option<usize> {
        let offsets = self.row_offsets.borrow();
        (offsets.width == Some(width) && !offsets.rows.is_empty()
            && offsets.rows.len() <= self.lines.len() + 1).then(|| offsets.rows.len() - 1)
    }

    pub(crate) fn row_total(&self, width: usize) -> usize {
        self.ensure_row_offsets(width);
        self.row_offsets.borrow().rows.last().copied().unwrap_or(0)
    }

    pub(crate) fn rows_before(&self, line: usize, width: usize) -> usize {
        self.ensure_row_offsets(width);
        let offsets = self.row_offsets.borrow();
        offsets
            .rows
            .get(line.min(self.lines.len()))
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn line_at_row(&self, row: usize, width: usize) -> usize {
        self.ensure_row_offsets(width);
        let offsets = self.row_offsets.borrow();
        offsets.rows.partition_point(|start| *start <= row).saturating_sub(1)
    }

    pub(crate) fn line_past_row(&self, row: usize, width: usize) -> usize {
        self.ensure_row_offsets(width);
        let offsets = self.row_offsets.borrow();
        offsets.rows.partition_point(|start| *start < row).min(self.lines.len())
    }

    pub(crate) fn layout_line(&self, index: usize, width: usize) -> Vec<crate::ui::layout::Row> {
        self.layout_line_shared(index, width).as_ref().clone()
    }

    pub fn rendered_lines(&self, width: usize) -> Vec<String> {
        let width = width.clamp(1, 4096);
        let mut lines = Vec::new();
        for index in 0..self.lines.len() {
            lines.extend(self.layout_line_shared(index, width).iter().map(|row| row.display(width)));
        }
        lines
    }

    pub(crate) fn output_lines(&self, width: usize) -> std::borrow::Cow<'_, [String]> {
        if self.hide_tool_activity || self.line_prefixes.values().any(|prefix| prefix.card_design.is_some()) {
            std::borrow::Cow::Owned(self.rendered_lines(width))
        } else {
            std::borrow::Cow::Borrowed(&self.lines)
        }
    }

    pub(crate) fn layout_line_shared(&self, index: usize, width: usize) -> std::sync::Arc<Vec<crate::ui::layout::Row>> {
        if self.hidden_tool_line(index) {return std::sync::Arc::new(Vec::new());}
        let Some(line) = self.lines.get(index) else { return std::sync::Arc::new(Vec::new()); };
        let prefix = self.line_prefixes.get(&index);
        if let Some(rows) = self.row_cache.borrow().get(index, line, prefix, width) { return rows; }
        let rows = std::sync::Arc::new(self.compute_layout_line(index, width));
        self.row_cache.borrow_mut().insert(index, line, prefix, width, std::sync::Arc::clone(&rows));
        rows
    }

    fn compute_layout_line(&self, index: usize, width: usize) -> Vec<crate::ui::layout::Row> {
        let Some(line) = self.lines.get(index) else { return Vec::new(); };
        if let Some(projection) = self.line_prefixes.get(&index).and_then(|prefix| prefix.card_design.as_deref()) {
            return self.render_card_projection(projection, width);
        }
        if let Some(prefix) = self.line_prefixes.get(&index) {
            if prefix.rule {
                let rule=crate::glyphs::pick("─","─","-");
                let padding = super::truncate_cells(&prefix.first, width);
                let available = width.saturating_sub(super::cells(&padding));
                let label = prefix.rule_label.as_ref().map(|label| {
                    let key = crate::composer_keys::primary(crate::composer_keys::Action::ExpandTools);
                    let hint = format!(" · {key}");
                    let label = if key != "Unbound" && label.ends_with(&hint) && super::cells(label).saturating_add(6) > available {
                        label.split(" · ").next().unwrap_or(label)
                    } else { label.as_str() };
                    format!("{rule} {label} {rule}")
                }).unwrap_or_default();
                let mut text = padding;
                text.push_str(&super::truncate_cells(&label, available));
                text.push_str(&rule.repeat(width.saturating_sub(super::cells(&text))));
                if std::env::var_os("NO_COLOR").is_none() && std::env::var("TERM").as_deref() != Ok("dumb") {
                    text = format!("\x1b[2m{text}\x1b[22m");
                }
                return vec![crate::ui::layout::Row { text, background: None, soft: false, prefix_cells: width,
                    source_suffix: String::new(), tabs: Vec::new(), source_map: None }];
            }
            if let Some(top) = prefix.band_cap {
                let surface = crate::theme::prompt_background();
                if width > 0 && crate::palette::colour_allowed() && !crate::glyphs::ascii() && surface != crate::theme::Colour::Default {
                    let ink = crate::palette::foreground(surface);
                    if !ink.is_empty() {
                        let glyph = if top { "▄" } else { "▀" };
                        let text = format!("{}{ink}{}{}", crate::palette::RESET, glyph.repeat(width), crate::palette::RESET);
                        return vec![crate::ui::layout::Row { text, background: None, soft: false, prefix_cells: width,
                            source_suffix: String::new(), tabs: Vec::new(), source_map: None }];
                    }
                }
                return banded(vec![crate::ui::layout::Row { text: String::new(), background: None, soft: false, prefix_cells: width,
                    source_suffix: String::new(), tabs: Vec::new(), source_map: None }], surface);
            }
            if let Some(donor_change) = &prefix.donor_file_change {
                if let Some(rows) = self.render_donor_diff_change(donor_change, width, prefix) {
                    return rows;
                }
            }
            if let Some(content) = line.strip_prefix(&prefix.first) {
                let rows = if let Some(mapped) = prefix.mapped.as_deref() {
                    let rows = super::layout::wrap_source_rows(content, width, &prefix.first, &prefix.continuation,
                        prefix.word_wrap, Some(mapped));
                    let mut rows = crate::ui::execution::limit_rows(rows, prefix, width);
                    for row in &mut rows { row.source_map.get_or_insert_with(Default::default); }
                    rows
                } else if prefix.donor_block {
                    let available = width.saturating_sub(super::cells(&prefix.first)).max(1);
                    ox_output::render_markdown_with_blocks_and_theme(content, available, std::path::Path::new(&self.cwd),
                        crate::ui::markdown_output::donor_theme(self.code_highlighter.theme()))
                        .lines.into_iter().enumerate().flat_map(|(row_index, line)| {
                            let text = crate::ui::markdown_output::linked_text(&line);
                            let first = if row_index == 0 { &prefix.first } else { &prefix.continuation };
                            super::layout::wrap_prefixed_rows(&text, width, first, &prefix.continuation, false)
                        }).collect()
                } else {
                    let cols = if prefix.prompt { width.saturating_sub(1).max(1) } else { width };
                    let rows = super::layout::wrap_prefixed_rows(content, cols, &prefix.first, &prefix.continuation, prefix.word_wrap);
                    crate::ui::execution::limit_rows(rows, prefix, width)
                };
                return if prefix.prompt { banded(rows, crate::theme::prompt_background()) } else { rows };
            }
        }
        let visible = super::ansi::strip(line);
        let leading = visible.len() - visible.trim_start_matches([' ', '\t']).len();
        let continuation = " ".repeat(super::cells(&visible[..leading]));
        super::layout::wrap_prefixed_rows(line, width, "", &continuation, true)
    }

    fn render_donor_diff_change(
        &self,
        donor_change: &serde_json::Value,
        width: usize,
        prefix: &crate::ui::layout::Prefix,
    ) -> Option<Vec<crate::ui::layout::Row>> {
        let (path, diff_change) = crate::ui::file_changes::to_diff_change(donor_change)?;
        let pad = &prefix.first;
        let pad_cells = super::cells(pad);
        let options = ox_output::DiffRenderOptions {
            theme: crate::ui::markdown_output::donor_theme(self.code_highlighter.theme()),
            background: Some(crate::color256::surface()),
            color_level: if std::env::var_os("NO_COLOR").is_none() && std::env::var("TERM").as_deref() != Ok("dumb") {
                if crate::color256::truecolor() { ox_output::ColorLevel::TrueColor } else { ox_output::ColorLevel::Ansi256 }
            } else {
                ox_output::ColorLevel::Unknown
            },
            repo_root: None,
            home: None,
        };
        let available = width.saturating_sub(pad_cells).max(1);
        let cwd = std::path::Path::new(&self.cwd);
        let rendered = if crate::ui::file_changes::unnumbered(donor_change) {
            ox_output::render_diff_detailed_unnumbered([(path, diff_change)], cwd, available, options)
        } else {
            ox_output::render_diff_detailed([(path, diff_change)], cwd, available, options)
        };
        if !rendered.iter().any(|l| l.source_line.is_some()) {
            return None;
        }
        let continues: Vec<bool> = rendered
            .iter()
            .skip(1)
            .map(|line| line.soft_wrapped == Some(true))
            .chain(std::iter::once(false))
            .collect();
        let rows: Vec<crate::ui::layout::Row> = rendered
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                let text = format!("{pad}{}", crate::ui::markdown_output::styled_text(&line.line));
                crate::ui::layout::Row {
                    text,
                    background: line.line.style.bg,
                    soft: continues.get(index).copied().unwrap_or(false),
                    prefix_cells: pad_cells + line.prefix_cells.unwrap_or(0),
                    source_suffix: String::new(),
                    tabs: Vec::new(),
                    source_map: None,
                }
            })
            .collect();
        Some(crate::ui::execution::limit_rows(rows, prefix, width))
    }

    fn nudge_spans(&mut self, from: usize, delta: i32) {
        if delta == 0 {
            return;
        }
        self.root_navigation.nudge(from, delta);
        if let Some((_, end)) = self.last_user.as_mut().filter(|(_, end)| *end >= from) {
            *end = add_delta(*end, delta);
        }
        if let Some(start)=self.last_user_start.as_mut().filter(|start|**start>=from) {
            *start=add_delta(*start,delta);
        }
        let tail = self.response_sources.split_off(&from);
        for (start, (end, source)) in tail {
            self.response_sources.insert(add_delta(start, delta), (add_delta(end, delta), source));
        }
        let originals = self.response_originals.split_off(&from);
        for (start, source) in originals {
            self.response_originals.insert(add_delta(start, delta), source);
        }
        let bump = |span: &mut Option<(usize, usize)>| {
            if let Some((start, end)) = span.as_mut() {
                if *start >= from {
                    *start = add_delta(*start, delta);
                    *end = add_delta(*end, delta);
                }
            }
        };
        bump(&mut self.header_span);
        bump(&mut self.resource_span);
        bump(&mut self.thinking_span);
        bump(&mut self.assistant_span);
        bump(&mut self.bash_span);
        for span in self.tool_spans.values_mut() {
            if span.0 >= from {
                span.0 = add_delta(span.0, delta);
                span.1 = add_delta(span.1, delta);
            }
        }
        for card in &mut self.compaction_cards {
            if let Some((start, end)) = card.span.as_mut() {
                if *start >= from {
                    *start = add_delta(*start, delta);
                    *end = add_delta(*end, delta);
                }
            }
        }
        for card in &mut self.skill_cards {
            if let Some((start, end)) = card.span.as_mut() {
                if *start >= from {
                    *start = add_delta(*start, delta);
                    *end = add_delta(*end, delta);
                }
            }
        }
        for card in &mut self.branch_cards {
            if let Some((start, end)) = card.span.as_mut() {
                if *start >= from {
                    *start = add_delta(*start, delta);
                    *end = add_delta(*end, delta);
                }
            }
        }
    }
}

pub(super) fn banded(mut rows: Vec<crate::ui::layout::Row>, surface: crate::theme::Colour) -> Vec<crate::ui::layout::Row> {
    let Some(background) = surface.output().filter(|_| crate::palette::colour_allowed()) else { return rows };
    for row in &mut rows {
        let (marked, text) = super::prompt_mark_first(&row.text);
        let tinted = crate::palette::tinted(text, surface);
        row.text = if marked { format!("{}{tinted}", super::OSC133_A) } else { tinted };
        row.background = Some(background);
    }
    rows
}
