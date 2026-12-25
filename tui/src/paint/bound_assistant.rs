use super::Transcript;
use serde_json::Value;

pub(crate) struct BoundAssistantReplacement {
    origin: super::OriginLineAnchor,
    painter: Box<Transcript>,
    from: usize,
    end: usize,
    old_len: usize,
    old_answer: String,
}

fn same_body_context(old: &Value, next: &Value) -> bool {
    use super::bound_replace::same_except;
    if old["type"]!="message" || next["type"]!="message"
        || old["message"]["role"]!="assistant" || next["message"]["role"]!="assistant"
        || !same_except(old,next,&["message"])
        || !same_except(&old["message"],&next["message"],&["content"]) {return false;}
    match (&old["message"]["content"],&next["message"]["content"]) {
        (Value::String(_),Value::String(_))=>true,
        (Value::Array(old),Value::Array(next)) if !old.is_empty() && old.len()==next.len()=>
            old.iter().zip(next).all(|(old,next)| match old["type"].as_str() {
                Some("text")=>next["type"]=="text" && old["text"].is_string() && next["text"].is_string()
                    && same_except(old,next,&["text"]),
                Some("thinking")=>next["type"]=="thinking" && old["thinking"].is_string() && next["thinking"].is_string()
                    && same_except(old,next,&["thinking"]),
                _=>false,
            }),
        _=>false,
    }
}

impl Transcript {
    fn assistant_span_at(&self, start: usize) -> Option<(usize,usize)> {
        let end=self.origins.range((std::ops::Bound::Excluded(start),std::ops::Bound::Unbounded))
            .next().map_or(self.lines.len(),|(line,_)|*line);
        if start>=end || self.tool_spans.values().any(|(a,b)|*a<end && start<*b) {return None;}
        Some((start,end))
    }

    fn assistant_shadow(&self, entry: &Value, before: Option<usize>) -> (Box<Transcript>,usize) {
        let mut painter=Box::new(Transcript::default());painter.take_look(self);painter.cwd.clone_from(&self.cwd);
        if let Some(line)=before {
            painter.record([if self.lines[line].is_empty(){String::new()}else{"before".into()}]);
            if let Some(prefix)=self.line_prefixes.get(&line){painter.line_prefixes.insert(0,prefix.clone());}
        }
        let from=painter.lines.len();painter.replay_appended([entry]);(painter,from)
    }

    pub(crate) fn prepare_bound_assistant(&self, origin: &str, old: &Value, next: &Value)
        -> Option<BoundAssistantReplacement> {
        if !same_body_context(old,next){return None;}
        let mut prepared=None;
        for (&start,_) in self.origins.iter().filter(|(_,value)|value.as_ref()==origin) {
            let Some((start,end))=self.assistant_span_at(start) else {continue;};
            let Some(replacement)=self.prepare_bound_assistant_at(start,end,old,next) else {continue;};
            if prepared.is_some(){return None;}
            prepared=Some(replacement);
        }
        prepared
    }

    fn prepare_bound_assistant_at(&self, origin_start: usize, end: usize, old: &Value, next: &Value)
        -> Option<BoundAssistantReplacement> {
        let (previous,old_from)=self.assistant_shadow(old,origin_start.checked_sub(1));
        let (painter,from)=self.assistant_shadow(next,origin_start.checked_sub(1));
        for candidate in [&previous,&painter] {
            if !candidate.tool_spans.is_empty() || !candidate.card_snapshots.is_empty()
                || !candidate.replay_users.is_empty() {return None;}
        }
        let old_len=previous.lines.len().checked_sub(old_from)?;
        let start=end.checked_sub(old_len)?;
        if old_len==0 || start<origin_start || painter.lines.len()<=from
            || previous.lines[old_from..]!=self.lines[start..end] {return None;}
        for offset in 0..old_len {
            if previous.line_prefixes.get(&(old_from+offset))!=self.line_prefixes.get(&(start+offset)){return None;}
        }
        for (&source_start,(source_end,source)) in previous.response_sources.range(old_from..) {
            let at=start+source_start-old_from;
            if self.response_sources.get(&at)!=Some(&(start+source_end-old_from,source.clone()))
                || self.response_originals.get(&at)!=previous.response_originals.get(&source_start) {return None;}
        }
        if self.response_sources.range(start..end).count()!=previous.response_sources.range(old_from..).count(){return None;}
        let old_parts=super::messages::parts_of(&serde_json::json!({"message":old["message"]}));
        let next_parts=super::messages::parts_of(&serde_json::json!({"message":next["message"]}));
        if old_parts.0.trim().is_empty()!=next_parts.0.trim().is_empty()
            || old_parts.1.trim().is_empty()!=next_parts.1.trim().is_empty(){return None;}
        let next_end=painter.lines.len();
        Some(BoundAssistantReplacement {origin:self.capture_origin_line(origin_start)?,painter,from,end:next_end,old_len,
            old_answer:previous.last_assistant_source.clone()})
    }

    pub(crate) fn apply_bound_assistant(&mut self, replacement: BoundAssistantReplacement) {
        let BoundAssistantReplacement {origin,painter,from,end:next_end,old_len,old_answer}=replacement;
        let origin_start=self.resolve_origin_line(&origin).expect("prepared assistant keeps its origin occurrence");
        let (_,old_end)=self.assistant_span_at(origin_start).expect("prepared assistant keeps its span");
        let old_start=old_end-old_len;
        let latest=!old_answer.is_empty() && self.last_assistant_source==old_answer
            && self.response_sources.keys().next_back().is_some_and(|start|*start>=old_start && *start<old_end);
        let retained: Vec<_>=self.response_sources.range(old_start..old_end).map(|(start,(_,source))|
            (source.clone(),self.response_originals.get(start).cloned())).collect();
        let cached=self.capture_bound_rows(old_start,old_end);
        let mut span=Some((old_start,old_end));self.replace_span(&mut span,painter.lines[from..next_end].to_vec());
        let (start,end)=span.expect("prepared assistant has a body");
        for (line,prefix) in painter.line_prefixes.range(from..next_end){self.line_prefixes.insert(start+line-from,prefix.clone());}
        for (index,(&source_start,(source_end,source))) in painter.response_sources.range(from..next_end).enumerate(){
            let original=painter.response_originals.get(&source_start);
            let kept=retained.get(index).filter(|(old,old_original)|old==source && old_original.as_ref()==original);
            let source=kept.map_or_else(||source.clone(),|(source,_)|source.clone());
            self.response_sources.insert(start+source_start-from,(start+source_end-from,source));
            if let Some(original)=kept.and_then(|(_,original)|original.as_ref()).or(original){
                self.response_originals.insert(start+source_start-from,original.clone());
            }
        }
        if latest {self.last_assistant_source.clone_from(&painter.last_assistant_source);}
        self.restore_bound_rows(cached,start,end);
    }
}
