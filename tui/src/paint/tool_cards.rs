use super::{bash_card_lines, fold_lines, tool_header, tool_result_lines, Transcript};
use ox_protocol::ui::ToolEndPayload;
use serde_json::Value;
use std::sync::Arc;
use crate::ui::card_design::{Body as NativeCardBody, CardSnapshot, Completeness, Projection, State as CardState};

fn donor_draws(change: &Value) -> bool {
    use ox_output::DiffChange;
    match crate::ui::file_changes::to_diff_change(change) {
        Some((_, DiffChange::Add { content } | DiffChange::Delete { content })) => content.lines().next().is_some(),
        Some((_, DiffChange::Update { unified_diff } | DiffChange::Move { unified_diff, .. })) =>
            ox_output::diffy::Patch::from_str(&unified_diff)
                .is_ok_and(|patch| patch.hunks().iter().any(|hunk| !hunk.lines().is_empty())),
        None => false,
    }
}

fn task_status(task: &Value) -> &str {
    let outcome = task["outcome"].as_str()
        .or_else(|| task.pointer("/outcome/kind").and_then(Value::as_str))
        .filter(|outcome| *outcome != "none");
    let status = task["status"].as_str();
    if task["phase"] == "terminal" {
        return outcome.or_else(|| status.filter(|status|
            !matches!(*status, "running" | "registered" | "progress"))).unwrap_or("unknown");
    }
    status.or(outcome).or_else(|| task["phase"].as_str()).unwrap_or("unknown")
}

fn task_running(task: &Value) -> bool {
    matches!(task_status(task), "running" | "registered" | "progress")
}

fn task_state_word(task:&Value)->&'static str {
    match task_status(task) {
        "registered"|"running"|"progress"=>"Running",
        "succeeded"|"completed"=>"Completed","failed"=>"Failed","cancelled"=>"Cancelled",
        "stopped"=>"Stopped","interrupted"=>"Interrupted","timed_out"=>"Timed out",_=>"Outcome unknown",
    }
}

fn task_kind_word(kind:&str)->&'static str {
    match kind {"background_command"=>"Background task","monitor"=>"Monitor task","agent_run"=>"Agent task",_=>"Async task"}
}

fn task_key(id: &str, task: &Value) -> crate::work::zone::ChildKey {
    crate::work::zone::ChildKey { task_id:id.into(), attempt_id:task["attempt_id"].as_str().map(str::to_owned) }
}

fn task_field<'a>(task:&'a Value,key:&str)->Option<&'a Value> {
    task.get(key).filter(|value|!value.is_null())
        .or_else(||task.get("context")?.get(key).filter(|value|!value.is_null()))
}

fn task_initial_age(task:&Value,wall_now_ms:Option<u64>)->Option<u64> {
    let start=task_field(task,"started_at_ms")?.as_u64()?;
    let observed=task_field(task,"observed_at_ms")?.as_u64()?;
    let age=observed.checked_sub(start)?;
    Some(age.saturating_add(wall_now_ms.and_then(|now|now.checked_sub(observed)).unwrap_or(0)))
}

fn task_model(task: &Value) -> Option<String> {
    if let Some(model)=task.pointer("/context/model") {
        let provider=model["provider"].as_str()?;
        let id=model["model"].as_str()?;
        return Some(format!("{provider}/{id}"));
    }
    task["model"].as_str().map(str::to_owned)
}

fn task_direct_tokens(task: &Value) -> Option<(u64,u64)> {
    if let Some(usage)=task.pointer("/context/usage") {
        if usage["supported"]!=true || usage["includes_descendants"]!=false {return None;}
        return Some((usage["input"].as_u64()?,usage["output"].as_u64()?));
    }
    let usage=task.get("usage")?;
    if usage.get("supported").is_some() {
        if usage["supported"]!=true||usage["includes_descendants"]!=false{return None;}
        return Some((usage["input"].as_u64()?,usage["output"].as_u64()?));
    }
    if task["includesDescendants"]!=false {return None;}
    Some((usage.pointer("/tokens/input")?.as_u64()?,usage.pointer("/tokens/output")?.as_u64()?))
}

fn card_state(tool: &ToolEndPayload, done: bool) -> CardState {
    use ox_protocol::ui::ToolCardState;
    match tool.card_state {
        Some(ToolCardState::TimedOut)=>CardState::TimedOut,
        Some(ToolCardState::Background)=>CardState::Background,
        Some(ToolCardState::Pending)=>CardState::Running,
        Some(ToolCardState::Success)=>CardState::Complete,
        Some(ToolCardState::Error)=>CardState::Failed,
        Some(ToolCardState::Cancelled)=>CardState::Cancelled,
        Some(ToolCardState::Interrupted)=>CardState::Interrupted,
        Some(ToolCardState::SettledUnknown)=>CardState::Unknown,
        None if !done=>CardState::Running,
        None if tool.is_error==Some(true) || tool.result_is_error || tool.exit_code.is_some_and(|code|code!=0)=>CardState::Failed,
        None if tool.is_error==Some(false) || tool.exit_code==Some(0)=>CardState::Complete,
        None=>CardState::Unknown,
    }
}

fn card_completeness(tool: &ToolEndPayload, done: bool) -> Completeness {
    use ox_protocol::ui::ToolCardCompleteness;
    let reason=tool.card_completeness_reason.as_deref().unwrap_or("");
    let reason=super::ansi_strip(&super::safe_output(reason)).into_owned();
    match tool.card_completeness {
        Some(ToolCardCompleteness::Complete)=>Completeness::Complete,
        Some(ToolCardCompleteness::Partial)=>Completeness::Partial,
        Some(ToolCardCompleteness::Truncated)=>Completeness::Truncated(reason),
        Some(ToolCardCompleteness::Unavailable)=>Completeness::Unavailable(reason),
        None if !done && tool.result.is_some()=>Completeness::Partial,
        None=>Completeness::Complete,
    }
}

impl Transcript {
    pub(super) fn observation_card(&mut self,event:&Value) {
        use lib_presentation::cards::Family;
        let Some(id)=event["id"].as_str().filter(|id|!id.is_empty()) else{return;};
        let Ok(family)=serde_json::from_value::<Family>(event["family"].clone()) else{return;};
        if Family::V1.contains(&family) {return;}
        let (Some(verb),Some(subject),Some(body))=(event["verb"].as_str(),event["subject"].as_str(),event["body"].as_str()) else{return;};
        let state=match event["state"].as_str() {
            Some("complete")=>CardState::Complete,Some("failed")=>CardState::Failed,
            Some("interrupted")=>CardState::Interrupted,Some("running")=>CardState::Running,
            _=>CardState::Unknown,
        };
        let anchor=format!("__observation_{id}");
        let before=self.card_snapshots.get(&anchor).cloned();
        let mut snapshot=CardSnapshot::structured(&anchor,family,&super::safe_output(verb),subject,body,state,
            Completeness::Complete,before.as_deref());
        if let NativeCardBody::Structured {diagnostics,..}=&mut snapshot.body {
            *diagnostics=super::diagnostics::association(event);
        }
        self.remember_card(snapshot);
        if let Some(target)=self.inline_diagnostic_target(&anchor) {
            self.hide_inline_diagnostic(&anchor);
            if let Some(full)=self.tool_full.get(&target).cloned() {
                let lines=self.tool_layout(&target,&full);
                let mut span=self.tool_spans.get(&target).copied();
                self.replace_layout_span(&mut span,lines);
                if let Some(span)=span {self.tool_spans.insert(target,span);}
            }
            return;
        }
        let full=vec![format!("{} {}",super::safe_output(verb),super::safe_output(subject)),super::safe_output(body)];
        let lines=self.tool_layout(&anchor,&full);
        let mut span=self.tool_spans.get(&anchor).copied();
        self.replace_layout_span(&mut span,lines);
        if let Some(span)=span {self.tool_spans.insert(anchor.clone(),span);}
        self.tool_full.insert(anchor,full);
    }

    pub(crate) fn retain_deferred_execution_output(&mut self,id:&str,text:&str)->bool {
        let Some(before)=self.card_snapshots.get(id).cloned() else{return false;};
        if before.state==CardState::Running||before.completeness==Completeness::Complete{return false;}
        let NativeCardBody::Execution{command,user,excluded,source_available,display_output,..}=&before.body else{return false;};
        let text=super::safe_output(text);
        if display_output.as_ref()==text {return true;}
        let mut snapshot=CardSnapshot::execution(id,command.text(),&text,before.state,Completeness::Partial,
            before.metadata,*user,*excluded,Some(&before));
        if let NativeCardBody::Execution{source_available:available,..}=&mut snapshot.body {*available=*source_available;}
        self.remember_card(snapshot);
        let full=vec![format!("$ {}",command.text()),text.clone()];
        if *source_available {self.tool_sources.insert(id.into(),Arc::from(super::ansi_strip(&text).into_owned()));}
        self.tool_full.insert(id.into(),full.clone());
        let lines=self.tool_layout(id,&full);
        let mut span=self.tool_spans.get(id).copied();
        self.replace_layout_span(&mut span,lines);
        if let Some(span)=span {self.tool_spans.insert(id.into(),span);}
        true
    }

    pub(super) fn remember_card(&mut self, snapshot: CardSnapshot) {
        self.hidden_tool_ranges.get_mut().take();
        self.remember_card_origin(snapshot.id());
        let snapshot=Arc::new(snapshot);
        if !snapshot.id().is_empty() {self.card_snapshots.insert(snapshot.id().into(),snapshot.clone());}
        self.latest_card_snapshot=Some(self.freeze_card_associations(snapshot));
    }

    pub(crate) fn card_design(&self) -> Option<&Arc<lib_presentation::cards::ValidatedPack>> {self.card_design.as_ref()}

    pub(crate) fn card_snapshot(&self) -> Option<Arc<CardSnapshot>> {
        let snapshot=self.latest_card_snapshot.clone()?;
        let expanded=self.card_expanded(snapshot.id());
        if snapshot.associated.as_ref().is_some_and(|scene|scene.expanded==expanded) {return Some(snapshot);}
        let mut frozen=(*self.freeze_card_associations(snapshot)).clone();
        if let Some(scene)=&mut frozen.associated {scene.expanded=expanded;}
        Some(Arc::new(frozen))
    }

    pub(super) fn freeze_card_associations(&self, snapshot:Arc<CardSnapshot>) -> Arc<CardSnapshot> {
        if snapshot.associated.is_some() {return snapshot;}
        let mut frozen=(*snapshot).clone();
        frozen.associated=Some(crate::ui::card_design::AssociatedDiagnostics {
            parent_id:snapshot.id.clone(),expanded:self.card_expanded(snapshot.id()),
            sections:self.inline_diagnostic_sections(snapshot.id()).into_iter().map(|(_,section)|section).collect(),
        });
        Arc::new(frozen)
    }

    pub(crate) fn card_boundary_at_line(&self, line: usize) -> Option<(usize,String)> {
        if let (Some((start,end)),Some(snapshot))=(self.bash_span,self.bash_snapshot.as_ref()) {
            if start<=line && line<end {return Some((start,format!("bash:{}",snapshot.id())));}
        }
        self.tool_spans.iter().filter(|(_, (start,end))|*start<=line && line<*end)
            .max_by_key(|(_, (start,_))|*start).map(|(id,(start,_))| {
                let user=self.card_snapshots.get(id).is_some_and(|snapshot|matches!(snapshot.body,NativeCardBody::Execution {user:true,..}));
                (*start,format!("{}:{id}",if user {"bash"} else {"tool"}))
            })
    }

    pub(crate) fn card_boundaries(&self) -> Vec<(usize,String)> {
        let mut boundaries:Vec<_>=self.tool_spans.iter().map(|(id,(start,_))| {
            let user=self.card_snapshots.get(id).is_some_and(|snapshot|matches!(snapshot.body,NativeCardBody::Execution {user:true,..}));
            (*start,format!("{}:{id}",if user {"bash"} else {"tool"}))
        }).collect();
        if let (Some((start,_)),Some(snapshot))=(self.bash_span,self.bash_snapshot.as_ref()) {
            boundaries.push((start,format!("bash:{}",snapshot.id())));
        }
        boundaries.sort_by(|left,right|left.0.cmp(&right.0).then_with(||left.1.cmp(&right.1)));
        boundaries
    }

    pub(crate) fn line_for_card_boundary(&self, boundary: &str) -> Option<usize> {
        if let Some(id)=boundary.strip_prefix("bash:") {
            if self.bash_snapshot.as_ref().is_some_and(|snapshot|snapshot.id()==id) {
                return self.bash_span.map(|span|span.0);
            }
            return self.tool_spans.get(id).map(|span|span.0);
        }
        boundary.strip_prefix("tool:").and_then(|id|self.tool_spans.get(id)).map(|span|span.0)
    }

    pub(crate) fn set_card_design(&mut self, pack: Option<Arc<lib_presentation::cards::ValidatedPack>>) {
        let same=match (&self.card_design,&pack) {(None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false};
        if same {return;}
        self.card_design=pack;
        let latest=self.latest_card_snapshot.clone();
        self.refresh_tool_cards();
        self.latest_card_snapshot=latest;
        self.forget_rows();
    }

    fn card_projection_line(&self, snapshot: Arc<CardSnapshot>) -> Option<crate::ui::layout::Line> {
        let pack=self.card_design.as_ref()?.clone();
        if !pack.supports(snapshot.family()) {return None;}
        let snapshot=self.freeze_card_associations(snapshot);
        let expanded=self.card_expanded(snapshot.id());
        let output_limit=if snapshot.family()==lib_presentation::cards::Family::Diagnostics {Some(5)}else{self.tool_output_rows()};
        Some(Projection {snapshot,pack,expanded,output_limit,
            view:self.output_view.clone(),format:self.output_format.clone(),pad:self.output_pad}.line())
    }

    pub(crate) fn render_card_snapshot(&self, snapshot: Arc<CardSnapshot>, pack: Option<Arc<lib_presentation::cards::ValidatedPack>>,
        width: usize) -> Vec<crate::ui::layout::Row> {
        let sections=snapshot.associated.as_ref().map(|scene|scene.lines(self.output_pad+2)).unwrap_or_default();
        if let Some(pack)=pack.filter(|pack|pack.supports(snapshot.family())) {
            let expanded=snapshot.associated.as_ref().map_or_else(||self.card_expanded(snapshot.id()),|scene|scene.expanded);
            let output_limit=if snapshot.family()==lib_presentation::cards::Family::Diagnostics {Some(5)}else{self.tool_output_rows()};
            let projection=Projection {snapshot,pack,expanded,
                output_limit,view:self.output_view.clone(),format:self.output_format.clone(),pad:self.output_pad};
            return self.render_card_projection(&projection,width);
        }
        let mut lines=self.classic_card_lines(&snapshot);
        lines.extend(sections);
        self.render_card_lines(lines,width,false)
    }

    pub(super) fn render_card_projection(&self, projection: &Projection, width: usize) -> Vec<crate::ui::layout::Row> {
        let mut highlighter=crate::ui::syntax::Highlighter::default();
        highlighter.set_theme(self.code_highlighter.theme());
        self.render_card_lines(projection.lines(width,&mut highlighter),width,true)
    }

    fn classic_card_lines(&self, snapshot: &CardSnapshot) -> Vec<crate::ui::layout::Line> {
        use crate::ui::layout::Line;
        let expanded=snapshot.associated.as_ref().map_or_else(||self.card_expanded(snapshot.id()),|scene|scene.expanded);
        let lines=match &snapshot.body {
            NativeCardBody::Execution {command,display_output,user,excluded,..}=>{
                let header=format!("{} {}",if *excluded {"!! $"} else {"$"},command.text());
                let mut body:Vec<String>=display_output.lines().map(str::to_owned).collect();
                if *user {
                    if snapshot.state==CardState::Cancelled {body.push("(cancelled)".into());}
                    else if let Some(code)=snapshot.metadata.exit_code.filter(|code|*code!=0) {body.push(format!("(exit {code})"));}
                }
                let mut highlighter=crate::ui::syntax::Highlighter::default();
                highlighter.set_theme(self.code_highlighter.theme());
                crate::ui::execution::lines(crate::ui::execution::Card {header:&header,body:&body,
                    running:snapshot.state==CardState::Running,failed:snapshot.state.failed(),never_ran:snapshot.never_ran(),user:*user,
                    expanded,output_limit:self.tool_output_rows(),view:&self.output_view,format:&self.output_format,
                    metadata:snapshot.metadata},&mut highlighter)
                    .into_iter().map(|line|line.padded(self.output_pad)).collect()
            }
            NativeCardBody::Observation(state)=>state.lines().into_iter().map(|line|line.padded(self.output_pad)).collect(),
            NativeCardBody::Structured{source,verb,family,..}=>{
                use crate::ui::mapped_text::Segment;
                let mut lines=Vec::new();
                if let Some(subject)=&snapshot.subject {
                    lines.push(if *family==lib_presentation::cards::Family::Divider {Line::rule(Some(subject.text().into())).padded(self.output_pad)}
                        else {Line::mapped(vec![Segment::label(format!("{verb} ")),Segment::source(subject.clone())]).padded(self.output_pad)});
                }
                if let Some(body)=crate::ui::card_design::task_body_lines(snapshot,expanded,self.output_pad+2,None) {
                    lines.extend(body);
                } else if !source.text().is_empty() {
                    let mut line=Line::mapped(vec![Segment::source(source.clone())]).padded(self.output_pad+2);
                    let limit=if *family==lib_presentation::cards::Family::Diagnostics {Some(5)}else{self.tool_output_rows()};
                    line.prefix.row_limit=crate::ui::execution::output_row_limit(expanded,limit,false);
                    line.prefix.head_tail=true;lines.push(line);
                }
                lines
            }
            NativeCardBody::FileChange {change,classic,..}=>{
                if donor_draws(change) {
                    let mut line=Line::plain(classic.join("\n")).padded(self.output_pad);
                    line.prefix.donor_file_change=Some(change.clone());
                    line.prefix.row_limit=crate::ui::execution::output_row_limit(expanded,self.tool_output_rows(),false);
                    vec![line]
                } else {
                    let mut header=classic.first().cloned().unwrap_or_default();
                    if crate::ui::execution::color() {
                        let verb=header.split(' ').next().unwrap_or("").to_owned();
                        if !verb.is_empty() {header.replace_range(..verb.len(),&format!("\x1b[1m{verb}\x1b[22m"));}
                    }
                    crate::ui::blocks::folded_card(header,classic.get(1..).unwrap_or_default(),
                        Some(crate::ui::execution::badge(false,false,None,crate::ui::execution::color())),crate::ui::blocks::Body::Change,
                        crate::ui::execution::output_row_limit(expanded,self.tool_output_rows(),false))
                        .into_iter().map(|line|line.padded(self.output_pad)).collect()
                }
            }
        };
        self.classic_evidence(snapshot,lines)
    }

    fn classic_evidence(&self, snapshot: &CardSnapshot, mut lines: Vec<crate::ui::layout::Line>) -> Vec<crate::ui::layout::Line> {
        use crate::ui::{layout::Line,mapped_text::Segment};
        let mut completeness_equivalent=false;
        let mut state_equivalent=match &snapshot.body {
            NativeCardBody::Execution {..}=>matches!(snapshot.state,CardState::Running|CardState::Complete) || snapshot.never_ran()
                || snapshot.state==CardState::Failed && snapshot.metadata.exit_code.is_some_and(|code|code!=0),
            NativeCardBody::Observation(state)=>state.classic_state_equivalent(),
            NativeCardBody::FileChange {..}=>snapshot.state==CardState::Complete,
            NativeCardBody::Structured{..}=>matches!(snapshot.state,CardState::Running|CardState::Complete|CardState::Failed),
        };
        if let NativeCardBody::Execution {display_output,source_available,..}=&snapshot.body {
            if display_output.is_empty() && snapshot.state!=CardState::Running && snapshot.completeness!=Completeness::Complete
                && lines.get(1).is_some_and(|line|line.content.is_empty()) {
                lines.remove(1);
            }
            if !source_available {
                for line in lines.iter_mut().skip(1) {
                    line.prefix.mapped=Line::mapped(vec![Segment::label(line.content.clone())]).prefix.mapped;
                }
            }
        }
        if let NativeCardBody::Observation(state)=&snapshot.body {
            if !state_equivalent {
                let mut typed=lines.first().cloned().into_iter().collect::<Vec<_>>();
                typed.extend(state.mapped_body().into_iter().enumerate().map(|(index,mut line)| {
                    line.prefix.first=if index==0 {crate::ui::execution::dim("  ╰ ",crate::ui::execution::color())} else {"    ".into()};
                    line.prefix.continuation="    ".into();
                    line.padded(self.output_pad)
                }));
                lines=typed;
            }
        }
        if let NativeCardBody::FileChange {change,source_available,..}=&snapshot.body {
            completeness_equivalent=snapshot.state==CardState::Complete && *source_available && !donor_draws(change)
                && match &snapshot.completeness {
                    Completeness::Unavailable(reason)=>change["diffOmittedReason"].as_str()==Some(reason.as_str())
                        && change["diff"].as_str().is_none_or(str::is_empty) && change["patch"].as_str().is_none_or(str::is_empty),
                    Completeness::Truncated(_)=>change["contentTruncated"]==true && change["content"].as_str().is_none_or(str::is_empty),
                    _=>false,
                };
            if snapshot.state!=CardState::Complete || !source_available || matches!(snapshot.completeness,Completeness::Unavailable(_)) && !completeness_equivalent {
                let role=if snapshot.state.failed() {crate::status_style::Role::Interrupted} else {crate::status_style::Role::Unavailable};
                let mut segments=vec![Segment::metadata(crate::palette::styled(&format!("{} File change ",snapshot.state.word()),crate::palette::Style::Status(role)))];
                if let Some(subject)=&snapshot.subject {segments.push(Segment::source(subject.clone()));}
                if let Some(destination)=&snapshot.move_target {
                    segments.push(Segment::label(" → "));
                    segments.push(Segment::source(destination.clone()));
                }
                if let (Some(added),Some(removed))=(change["addedLines"].as_u64(),change["removedLines"].as_u64()) {
                    segments.push(Segment::metadata(format!(" (+{added} -{removed})")));
                }
                lines=vec![Line::mapped(segments).padded(self.output_pad)];
                state_equivalent=true;
            }
        }
        let mut notices=Vec::new();
        if !state_equivalent && !matches!(snapshot.state,CardState::Running|CardState::Complete) {
            let role=if snapshot.state.failed() {crate::status_style::Role::Interrupted} else {crate::status_style::Role::Unavailable};
            notices.push(Line::mapped(vec![Segment::metadata(crate::palette::styled(snapshot.state.word(),crate::palette::Style::Status(role)))]).padded(self.output_pad+2));
        }
        if let Some(label)=snapshot.completeness.label().filter(|_|!completeness_equivalent) {
            let role=if matches!(snapshot.completeness,Completeness::Unavailable(_)) {crate::status_style::Role::Unavailable} else {crate::status_style::Role::Attention};
            notices.push(Line::mapped(vec![Segment::metadata(crate::palette::styled(&label,crate::palette::Style::Status(role)))]).padded(self.output_pad+2));
        }
        let before_body=if lines.first().is_some_and(|line|line.prefix.donor_file_change.is_some()) {0}
            else {usize::from(!lines.is_empty())};
        lines.splice(before_body..before_body,notices);
        if let NativeCardBody::FileChange {change,..}=&snapshot.body {
            let expanded=snapshot.associated.as_ref().map_or_else(||self.card_expanded(snapshot.id()),|scene|scene.expanded);
            let row_limit=crate::ui::execution::output_row_limit(expanded,self.tool_output_rows(),false);
            lines.extend(change["remarks"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|remark| {
                let mut line=crate::ui::execution::output_line(&[super::safe_output(remark)],row_limit).padded(self.output_pad);
                line.prefix.word_wrap=true;
                line
            }));
        }
        lines
    }

    fn render_card_lines(&self, lines: Vec<crate::ui::layout::Line>, width: usize, donor_body_only: bool) -> Vec<crate::ui::layout::Row> {
        use crate::ui::{layout::Row,mapped_text::RowMap};
        let width=width.max(1);
        let mut result=Vec::new();
        for line in lines {
            let prefix=&line.prefix;
            if prefix.rule {
                result.push(Row {text:crate::palette::styled(&crate::glyphs::pick("─","─","-").repeat(width),crate::palette::Style::Border),background:None,
                    soft:false,prefix_cells:width,source_suffix:String::new(),tabs:Vec::new(),source_map:Some(RowMap::default())});
                continue;
            }
            if let Some(change)=prefix.donor_file_change.as_deref() {
                if donor_draws(change) {
                    if let Some(rows)=self.card_diff_rows(change,width,prefix,donor_body_only) {result.extend(rows);continue;}
                }
            }
            let mut rows=super::wrap_source_rows(&line.content,width,&prefix.first,&prefix.continuation,prefix.word_wrap,prefix.mapped.as_deref());
            rows=crate::ui::execution::limit_rows(rows,prefix,width);
            if prefix.mapped.is_some() {for row in &mut rows {row.source_map.get_or_insert_with(Default::default);}}
            result.extend(rows);
        }
        result
    }

    fn card_diff_rows(&self, change: &Value, width: usize, prefix: &crate::ui::layout::Prefix, body_only: bool) -> Option<Vec<crate::ui::layout::Row>> {
        let unnumbered=crate::ui::file_changes::unnumbered(change);
        let (path,change)=crate::ui::file_changes::to_diff_change(change)?;
        let pad=&prefix.first;
        let cells=super::cells(pad);
        let options=ox_output::DiffRenderOptions {theme:crate::ui::markdown_output::donor_theme(self.code_highlighter.theme()),
            background:Some(crate::color256::surface()),color_level:if crate::ui::execution::color() {if crate::color256::truecolor() {ox_output::ColorLevel::TrueColor} else {ox_output::ColorLevel::Ansi256}}
                else {ox_output::ColorLevel::Unknown},repo_root:None,home:None};
        let (cwd,columns)=(std::path::Path::new(&self.cwd),width.saturating_sub(cells).max(1));
        let rendered=if unnumbered {ox_output::render_diff_detailed_unnumbered([(path,change)],cwd,columns,options)}
            else {ox_output::render_diff_detailed([(path,change)],cwd,columns,options)};
        let rendered:Vec<_>=rendered.into_iter().skip(usize::from(body_only)).collect();
        let continues:Vec<_>=rendered.iter().skip(1).map(|line|line.soft_wrapped==Some(true)).chain(std::iter::once(false)).collect();
        let rows=rendered.into_iter().enumerate().map(|(index,line)|crate::ui::layout::Row {
            text:format!("{pad}{}",crate::ui::markdown_output::styled_text(&line.line)),background:line.line.style.bg,
            soft:continues.get(index).copied().unwrap_or(false),prefix_cells:cells+line.prefix_cells.unwrap_or(0),
            source_suffix:String::new(),tabs:Vec::new(),source_map:None,
        }).collect();
        Some(crate::ui::execution::limit_rows(rows,prefix,width))
    }

    pub fn paint_user_bash(&mut self, command: &str, excluded: bool) {
        if let (Some(snapshot),Some(span))=(self.bash_snapshot.take(),self.bash_span.take()) {
            self.tool_spans.insert(snapshot.id().into(),span);
            self.card_snapshots.insert(snapshot.id().into(),snapshot);
        }
        self.bash_card_serial=self.bash_card_serial.wrapping_add(1);
        self.bash_outcome=None;
        self.bash_completeness=None;
        self.live.bash(command);
        self.bash_cmd = command.to_string();
        self.bash_excluded = excluded;
        self.bash_output.clear();
        self.bash_exit = None;
        self.bash_duration_ms = None;
        self.bash_cancelled = false;
        self.bash_running = true;
        if let Some(head) = self.bash_cmd.lines().next().filter(|head| !head.trim().is_empty()) {
            self.work.start_transient(&format!("user-bash:{}", self.bash_card_serial), &format!("Running {}", head.trim()));
        }
        self.bash_span = None;
        self.rebuild_bash_card();
    }

    pub(super) fn rebuild_bash_card(&mut self) {
        if self.bash_cmd.is_empty() {
            return;
        }
        let state=if self.bash_running {CardState::Running} else if let Some(state)=self.bash_outcome {state}
            else if self.bash_cancelled {CardState::Cancelled}
            else if self.bash_exit.is_some_and(|exit|exit!=0) {CardState::Failed}
            else if self.bash_exit==Some(0) {CardState::Complete} else {CardState::Unknown};
        let snapshot=CardSnapshot::execution(&format!("__user_bash_{}",self.bash_card_serial),
            &self.bash_cmd,&self.bash_output,state,self.bash_completeness.clone().unwrap_or(Completeness::Complete),
            crate::ui::execution::Metadata {exit_code:self.bash_exit,duration_ms:self.bash_duration_ms},true,self.bash_excluded,
            self.bash_snapshot.as_deref());
        let snapshot = Arc::new(snapshot);
        self.remember_card_origin(snapshot.id());
        self.bash_snapshot=Some(snapshot.clone());
        self.latest_card_snapshot=Some(self.freeze_card_associations(snapshot.clone()));
        if let Some(line)=self.card_projection_line(snapshot.clone()) {
            let mut span=self.bash_span;
            self.replace_layout_span(&mut span,vec![line]);
            self.bash_span=span;
            return;
        }
        let lines = bash_card_lines(
            &self.bash_cmd,
            self.bash_excluded,
            false,
            &self.bash_output,
            self.bash_exit,
            self.bash_cancelled,
            true,
        );
        let mut span = self.bash_span;
        let lines: Vec<_> = crate::ui::execution::lines(
            crate::ui::execution::Card {
                header: &lines[0],
                body: &lines[1..],
                running: self.bash_running,
                failed: self.bash_cancelled || self.bash_exit.is_some_and(|exit| exit != 0),
                never_ran: snapshot.never_ran(),
                user: true,
                expanded: self.card_expanded(snapshot.id()),
                output_limit: self.tool_output_rows(),
                view: &self.output_view,
                format: &self.output_format,
                metadata: crate::ui::execution::Metadata {exit_code:self.bash_exit,duration_ms:self.bash_duration_ms},
            },
            &mut self.code_highlighter,
        )
        .into_iter()
        .map(|line| line.padded(self.output_pad))
        .collect();
        let lines=self.classic_evidence(&snapshot,lines);
        self.replace_layout_span(&mut span, lines);
        self.bash_span = span;
    }

    pub(super) fn paint_tool_update(&mut self, event: &Value) {
        if let (Some(id), Some(delta)) = (
            event.get("toolCallId").and_then(Value::as_str),
            event.get("delta").and_then(Value::as_str),
        ) {
            if self.exploration.contains(id) {
                return;
            }
            if !self.tool_states.get(id).is_some_and(|(running,_)|*running) {return;}
            if let Some(full) = self.tool_full.get_mut(id) {
                if full.len() == 1 {
                    full.push(String::new());
                }
                for ch in delta.chars() {
                    if ch == '\n' {
                        full.push(String::new());
                    } else if ch != '\r' {
                        full.last_mut().expect("tool body").push(ch);
                    }
                }
                let full = full.clone();
                if let Some(before)=self.card_snapshots.get(id).cloned() {
                    if let NativeCardBody::Execution {command,display_output,user,excluded,..}=&before.body {
                        let mut text=display_output.to_string();
                        text.push_str(delta);
                        let completeness=if before.state==CardState::Running && !matches!(before.completeness,Completeness::Truncated(_)) {
                            Completeness::Partial
                        } else {before.completeness.clone()};
                        let snapshot=CardSnapshot::execution(id,command.text(),&text,before.state,completeness,before.metadata,*user,*excluded,Some(&before));
                        self.remember_card(snapshot);
                    }
                }
                let lines = self.tool_layout(id, &full);
                let mut span = self.tool_spans.get(id).copied();
                self.replace_layout_span(&mut span, lines);
                if let Some(span) = span {
                    self.tool_spans.insert(id.into(), span);
                }
            }
            return;
        }
        let mut event = event.clone();
        if let Some(partial) = event.get("partialResult").cloned() {
            event["result"] = partial;
        }
        self.paint_tool(&ToolEndPayload::from_value(&event), false);
    }

    pub(super) fn paint_tool(&mut self, tool: &ToolEndPayload, done: bool) {
        let id = tool.tool_call_id.clone().unwrap_or_default();
        self.start_tool_arguments(&id);
        if !id.is_empty() {
            self.output_separator_pending = true;
        }
        if !done && self.tool_states.get(&id).is_some_and(|(running, _)| !running) {
            return;
        }
        let name = tool.tool_name.as_deref().unwrap_or("tool");
        let incoming = tool.args.clone();
        if !id.is_empty() && incoming != Value::Null {
            self.tool_args.insert(id.clone(), incoming);
        }
        let stored = self.tool_args.get(&id).cloned().unwrap_or(Value::Null);
        let args = if stored == Value::Null {
            tool.args.clone()
        } else {
            stored
        };
        let result = tool.result();
        let err = tool.is_error.unwrap_or(false);
        let failed = err || tool.result_is_error || card_state(tool,done).failed();
        if tool.tool_name.as_deref().or_else(||self.tool_names.get(&id).map(String::as_str)) == Some("todo_write") && !failed {
            let steps: Vec<Value> = args["todos"].as_array().into_iter().flatten()
                .map(|todo| serde_json::json!({"step":todo["content"],"status":todo["status"]})).collect();
            if !done {
                self.tool_names.insert(id, "todo_write".into());
                return;
            }
            if let Some(lines) = crate::ui::output_lifecycle::plan_lines(&serde_json::json!({"type":"plan_update","plan":steps})) {
                self.close_exploration();
                self.show_output_lines(lines, false);
                return;
            }
        }
        if tool.exit_code.is_some() || tool.duration_ms.is_some() {
            self.tool_metadata.insert(id.clone(), crate::ui::execution::Metadata { exit_code: tool.exit_code, duration_ms: tool.duration_ms });
        }
        let admitted_execution=matches!(tool.tool_name.as_deref().or_else(||self.tool_names.get(&id).map(String::as_str)),Some("bash"|"powershell"));
        if admitted_execution {
            if let Some(command)=args.get("command").and_then(Value::as_str) {
                let state=card_state(tool,done);
                let completeness=card_completeness(tool,done);
                let before=self.card_snapshots.get(&id).cloned();
                let source_available=tool.card_source_available!=Some(false) && !matches!(completeness,Completeness::Unavailable(_));
                let completeness=if !source_available && completeness==Completeness::Complete {
                    Completeness::Unavailable("output not captured".into())
                } else {completeness};
                let output=if done || tool.result.is_some() {super::cards::result_text(result)}
                    else {before.as_deref().and_then(|old|match &old.body {NativeCardBody::Execution {display_output,..}=>Some(display_output.to_string()),_=>None}).unwrap_or_default()};
                let mut snapshot=CardSnapshot::execution(&id,command,&output,state,completeness,
                    self.tool_metadata.get(&id).copied().unwrap_or_default(),false,false,before.as_deref());
                if let NativeCardBody::Execution {source_available:available,..}=&mut snapshot.body {*available=source_available;}
                self.remember_card(snapshot);
            }
        }

        if !self.exploration.contains(&id) {
            let old_group = self.closed_explorations.iter()
                .find(|(_, group)| group.contains(&id)).map(|(anchor, _)| anchor.clone());
            if let Some(anchor) = old_group {
                let group = self.closed_explorations.remove(&anchor).unwrap();
                let current = std::mem::replace(&mut self.exploration, group);
                if done && self.exploration.complete(&id, failed, tool.result_has_image, super::cards::result_text(result)) {
                    self.exploration.evidence(&id, card_state(tool,done), card_completeness(tool,done), tool.card_source_available);
                    self.tool_states.insert(id.clone(), (false,failed));
                }
                self.rebuild_exploration();
                let group = std::mem::replace(&mut self.exploration, current);
                self.closed_explorations.insert(anchor, group);
                return;
            }
        }
        if !done && !id.is_empty() && !self.exploration.contains(&id) && self.exploration.begin(&id, name, &args) {
            self.exploration.evidence(&id,card_state(tool,done),card_completeness(tool,done),tool.card_source_available);
            self.tool_states.insert(id, (true, false));
            self.rebuild_exploration();
            return;
        }
        if !id.is_empty() && self.exploration.contains(&id) {
            if done {
                let source = super::cards::result_text(result);
                if !self.exploration.complete(&id, failed, tool.result_has_image, source) { return; }
                self.exploration.evidence(&id,card_state(tool,done),card_completeness(tool,done),tool.card_source_available);
                self.tool_states.insert(id, (false, failed));
                self.rebuild_exploration();
            } else {
                self.exploration.evidence(&id,card_state(tool,done),card_completeness(tool,done),tool.card_source_available);
                self.rebuild_exploration();
            }
            return;
        }
        self.close_exploration();
        self.tool_states.insert(id.clone(), (!done, failed));
        let mut full = if id.is_empty() {
            Vec::new()
        } else {
            self.tool_full.get(&id).cloned().unwrap_or_default()
        };
        if full.is_empty() {
            full.push(if name.starts_with("ext_") {
                name.to_string()
            } else {
                tool_header(name, &args)
            });
            self.tool_names.insert(id.clone(), name.to_string());
        }
        let file_change = done
            .then(|| crate::ui::file_changes::render(result))
            .flatten()
            .filter(|_| !failed);
        if let Some(change)=file_change.as_ref().filter(|_|!card_state(tool,done).failed()) {
            let before=self.card_snapshots.get(&id).cloned();
            self.remember_card(CardSnapshot::file_change(&id,Arc::new(change.file_change.clone()),change.lines.clone(),&change.source,
                card_state(tool,done),card_completeness(tool,done),tool.card_source_available!=Some(false),before.as_deref()));
        } else if (done || tool.result.is_some()) && self.card_snapshots.get(&id).is_some_and(|snapshot|matches!(snapshot.body,NativeCardBody::FileChange {..})) {
            self.card_snapshots.remove(&id);
            if self.latest_card_snapshot.as_ref().is_some_and(|snapshot|snapshot.id()==id) {self.latest_card_snapshot=None;}
        }
        if done {
            if !id.is_empty() {
                let source = file_change
                    .as_ref()
                    .map(|change| change.source.clone())
                    .unwrap_or_else(|| {
                        let safe_result = super::redact(result);
                        ["/details/diff", "/details/tool/diff", "/diff"]
                            .iter()
                            .find_map(|path| safe_result.pointer(path).and_then(Value::as_str))
                            .map(str::to_string)
                            .unwrap_or_else(|| super::cards::result_text(result))
                    });
                self.tool_originals.insert(id.clone(), std::sync::Arc::from(source.as_str()));
                self.tool_sources
                    .insert(id.clone(), std::sync::Arc::from(super::ansi_strip(&super::safe_output(&source)).into_owned()));
            }
        }
        if done || tool.result.is_some() {
            full.truncate(1);
            if let Some(change) = file_change {
                full = change.lines;
                if let Some(args) = self.tool_args.get_mut(&id).and_then(Value::as_object_mut) {
                    args.insert("__oxDiffPath".into(), Value::String(change.language_path));
                }
                self.tool_diff_ids.insert(id.clone());
                if !id.is_empty() {
                    let retained=self.card_snapshots.get(&id).and_then(|snapshot|match &snapshot.body {
                        NativeCardBody::FileChange {change,..}=>Some(change.clone()),_=>None});
                    self.tool_file_changes.insert(id.clone(), retained.unwrap_or_else(||Arc::new(change.file_change)));
                }
            } else {
                self.tool_file_changes.remove(&id);
                if let Some(process_tool) = tool.process_tool.as_deref() {
                    full.clear();
                    full.push(process_tool.to_string());
                    self.tool_names.insert(id.clone(), process_tool.to_string());
                }
                full.extend(tool_result_lines(name, result, err));
                if name == "edit" && !failed && tool.result_diff.is_some() {
                    self.tool_diff_ids.insert(id.clone());
                } else {
                    self.tool_diff_ids.remove(&id);
                }
            }
        }
        if !id.is_empty() {
            if self.card_snapshots.get(&id).is_none_or(|snapshot|matches!(snapshot.body,NativeCardBody::Structured{..})) {
                use lib_presentation::cards::Family;
                let (family,verb)=match name {
                    "WebSearch"|"WebFetch"=>(Family::Web,"Web"),
                    "todo"|"TodoWrite"|"update_plan"=>(Family::Plan,"Plan"),
                    _=>(Family::Tool,"Tool"),
                };
                let before=self.card_snapshots.get(&id).cloned();
                self.remember_card(CardSnapshot::structured(&id,family,verb,full.first().map(String::as_str).unwrap_or(name),
                    &full.get(1..).unwrap_or_default().join("\n"),card_state(tool,done),card_completeness(tool,done),before.as_deref()));
            }
            self.tool_full.insert(id.clone(), full.clone());
        }
        let layout = self.tool_layout(&id, &full);
        let mut span = if id.is_empty() {
            None
        } else {
            self.tool_spans.get(&id).copied()
        };
        self.replace_layout_span(&mut span, layout);
        if !id.is_empty() {
            if let Some(span) = span {
                self.tool_spans.insert(id, span);
            }
        }
    }

    fn inline_diagnostic_target(&self, section: &str) -> Option<String> {
        let snapshot=self.card_snapshots.get(section)?;
        let NativeCardBody::Structured {diagnostics:Some(association),..}=&snapshot.body else{return None;};
        if !association.inline {return None;}
        let id=association.tool_call_id.as_deref()?;
        let file=self.card_snapshots.get(id)?;
        let NativeCardBody::FileChange {..}=&file.body else{return None;};
        Some(id.to_owned())
    }

    fn hide_inline_diagnostic(&mut self, section: &str) {
        if let Some(span)=self.tool_spans.remove(section) {
            let mut span=Some(span);
            self.clear_span(&mut span);
        }
        self.tool_full.remove(section);
    }

    fn inline_diagnostic_sections(&self,id:&str)->Vec<(String,Arc<CardSnapshot>)> {
        let mut sections:Vec<_>=self.card_snapshots.iter().filter_map(|(key,snapshot)|
            (self.inline_diagnostic_target(key).as_deref()==Some(id)).then(||(key.clone(),snapshot.clone())))
            .collect();
        sections.sort_by(|left,right|match (&left.1.body,&right.1.body) {
            (NativeCardBody::Structured {diagnostics:Some(left_origin),..},
                NativeCardBody::Structured {diagnostics:Some(right_origin),..})=>
                left_origin.origin.cmp(&right_origin.origin).then_with(||left.0.cmp(&right.0)),
            _=>left.0.cmp(&right.0),
        });
        sections
    }

    fn inline_diagnostic_lines(&self,id:&str)->Vec<crate::ui::layout::Line> {
        crate::ui::card_design::AssociatedDiagnostics {
            parent_id:Arc::from(id),expanded:self.card_expanded(id),
            sections:self.inline_diagnostic_sections(id).into_iter().map(|(_,section)|section).collect(),
        }.lines(self.output_pad+2)
    }

    pub(super) fn tool_layout(
        &mut self,
        id: &str,
        full: &[String],
    ) -> Vec<crate::ui::layout::Line> {
        if self.inline_diagnostic_target(id).is_some() {return Vec::new();}
        for (key,_) in self.inline_diagnostic_sections(id) {self.hide_inline_diagnostic(&key);}
        let mut lines=self.tool_layout_card(id,full);
        if !lines.iter().any(|line|line.prefix.card_design.is_some()) {
            lines.extend(self.inline_diagnostic_lines(id));
        }
        lines
    }

    fn tool_layout_card(
        &mut self,
        id: &str,
        full: &[String],
    ) -> Vec<crate::ui::layout::Line> {
        if let Some(snapshot)=self.card_snapshots.get(id).cloned() {
            if let Some(line)=self.card_projection_line(snapshot) {return vec![line];}
        }
        if id.starts_with("__observation_") {
            if let Some(snapshot)=self.card_snapshots.get(id) {return self.classic_card_lines(snapshot);}
        }
        if id.starts_with("__summary_") {return self.card_lines(full.to_vec());}
        if id.starts_with("__task_") {
            if let Some(snapshot)=self.card_snapshots.get(id) {
                if let Some(body)=crate::ui::card_design::task_body_lines(snapshot,self.card_expanded(id),self.output_pad,None) {
                    let mut lines=self.card_lines(full.first().into_iter().cloned().collect());lines.extend(body);return lines;
                }
            }
            return self.card_lines(fold_lines(full, if self.card_expanded(id){None}else{Some(3)}));
        }
        if let Some(lines) = self.tool_argument_lines(id, full) { return lines; }
        if id.starts_with("__turn_error_") {
            return self.card_lines(fold_lines(full, if self.card_expanded(id) { None } else { Some(4) }));
        }
        if let Some(snapshot)=self.card_snapshots.get(id).cloned() {
            if let Some(line)=self.card_projection_line(snapshot.clone()) {return vec![line];}
            match &snapshot.body {
                NativeCardBody::Observation(_)=>return self.classic_card_lines(&snapshot),
                NativeCardBody::Execution {user:true,..}=>return self.classic_card_lines(&snapshot),
                _=>{},
            }
            let lines=self.tool_layout_native(id,full);
            return self.classic_evidence(&snapshot,lines);
        }
        self.tool_layout_native(id,full)
    }

    fn tool_layout_native(&mut self, id: &str, full: &[String]) -> Vec<crate::ui::layout::Line> {
        let expanded=self.card_expanded(id);
        if full.first().is_some_and(|line| line.starts_with("$ ") || line.starts_with("!! $ ") || line.starts_with(" $ ")) {
            let (running, failed) = self.tool_states.get(id).copied().unwrap_or((false, false));
            return crate::ui::execution::lines(
                crate::ui::execution::Card {
                    header: &full[0],
                    body: &full[1..],
                    running,
                    failed,
                    never_ran: self.card_snapshots.get(id).is_some_and(|snapshot| snapshot.never_ran()),
                    user: false,
                    expanded,
                    output_limit: self.tool_output_rows(),
                    view: &self.output_view,
                format: &self.output_format,
                    metadata: self.tool_metadata.get(id).copied().unwrap_or_default(),
                },
                &mut self.code_highlighter,
            )
            .into_iter()
            .map(|line| line.padded(self.output_pad))
            .collect();
        }
        let row_limit = crate::ui::execution::output_row_limit(expanded, self.tool_output_rows(), false);
        if let Some(donor_change) = self.tool_file_changes.get(id) {
            if !donor_draws(donor_change) {
                let (running, failed) = self.tool_states.get(id).copied().unwrap_or((false, false));
                let color = crate::ui::execution::color();
                let mut header = full.first().cloned().unwrap_or_default();
                if color {
                    let verb = header.split(' ').next().unwrap_or("").to_string();
                    if !verb.is_empty() { header.replace_range(..verb.len(), &format!("\x1b[1m{verb}\x1b[22m")); }
                }
                let badge = crate::ui::execution::badge(running, failed, None, color);
                return crate::ui::blocks::folded_card(header, full.get(1..).unwrap_or_default(), Some(badge), crate::ui::blocks::Body::Change, row_limit)
                    .into_iter()
                    .map(|line| line.padded(self.output_pad))
                    .collect();
            }
            let mut line = crate::ui::layout::Line::prefixed(
                full.join("\n"),
                "",
                "",
            )
            .padded(self.output_pad);
            line.prefix.donor_file_change = Some(std::sync::Arc::clone(donor_change));
            line.prefix.row_limit = crate::ui::execution::output_row_limit(expanded,self.tool_output_rows(),false);
            return vec![line];
        }
        let (running, failed) = self.tool_states.get(id).copied().unwrap_or((false, false));
        let mut formatted=Vec::new();
        if !self.tool_diff_ids.contains(id) && full.len()>1 {
            let output=crate::ui::tool_output::render_view(&full[1..].join("\n"), "", &self.output_format, &self.output_view, failed, &mut self.code_highlighter);
            formatted.push(full[0].clone());
            formatted.extend(super::styled_lines(&output));
        }
        let shown = if formatted.is_empty() { full } else { &formatted };
        let color = crate::ui::execution::color();
        let body = shown.get(1..).unwrap_or_default();
        if let Some(name) = self.tool_names.get(id).filter(|name| matches!(name.as_str(), "WebSearch" | "WebFetch")) {
            let args = self.tool_args.get(id).cloned().unwrap_or(Value::Null);
            return crate::ui::web::lines(name, &args, body, running, failed, row_limit)
                .into_iter()
                .map(|line| line.padded(self.output_pad))
                .collect();
        }
        let card = if self.tool_diff_ids.contains(id) {
            let path = self
                .tool_args
                .get(id)
                .and_then(|args| {
                    args["__oxDiffPath"]
                        .as_str()
                        .or_else(|| args["path"].as_str())
                })
                .unwrap_or("");
            let lines = fold_lines(full, row_limit);
            let mut card = crate::ui::diff::tool_card(lines, path, &mut self.code_highlighter);
            if let Some(header) = card.first_mut() { header.prefix.first = crate::ui::execution::badge(running, failed, None, color); }
            card
        } else {
            let mut header = full.first().cloned().unwrap_or_default();
            let name = self.tool_names.get(id).map(String::as_str)
                .filter(|name| !name.is_empty() && header.starts_with(name));
            let call = name.is_some_and(|name| !super::cards::has_header_arm(name));
            let verb = call.then_some(if running { "Calling" } else if failed { "Failed" } else { "Called" });
            if let (true, Some(name)) = (color, name) {
                let open = if call { crate::color256::role(crate::status_style::Role::Working) } else { "\x1b[1m".into() };
                let close = if call { "\x1b[39m" } else { "\x1b[22m" };
                header.replace_range(..name.len(), &format!("{open}{name}{close}"));
            }
            let badge = crate::ui::execution::badge(running, failed, verb, color);
            crate::ui::blocks::folded_card(header, body, Some(badge), crate::ui::blocks::Body::Result, row_limit)
        };
        card.into_iter()
            .map(|line| line.padded(self.output_pad))
            .collect()
    }

    fn rebuild_exploration(&mut self) {
        let Some(anchor) = self.exploration.anchor_id().map(str::to_owned) else {
            return;
        };
        if let Some(snapshot)=self.exploration.snapshot() {self.remember_card(snapshot);}
        let lines=self.card_snapshots.get(&anchor).cloned().map(|snapshot|self.card_projection_line(snapshot.clone())
            .map(|line|vec![line]).unwrap_or_else(||self.classic_card_lines(&snapshot)))
            .unwrap_or_else(||self.exploration.lines().into_iter().map(|line|line.padded(self.output_pad)).collect());
        let source = std::sync::Arc::<str>::from(self.exploration.source());
        let mut span = self.tool_spans.get(&anchor).copied();
        self.replace_layout_span(&mut span, lines);
        if let Some(span) = span {
            self.tool_spans.insert(anchor.clone(), span);
        }
        if self.exploration.is_closed() {
            self.closed_explorations.insert(anchor.clone(), self.exploration.clone());
        }
        self.tool_sources.insert(anchor, source);
    }

    pub(crate) fn close_exploration(&mut self) {
        if self.exploration.close() {
            if let Some(anchor) = self.exploration.anchor_id() {
                self.closed_explorations.insert(anchor.to_owned(), self.exploration.clone());
            }
            self.rebuild_exploration();
        }
    }

    pub(super) fn task_observation(&mut self,event:&Value) {
        let Some(id)=event["task_id"].as_str().or_else(||event["child_id"].as_str()).filter(|id|!id.is_empty()) else{return;};
        if !self.task_rows.contains_key(id) {self.task_order.push(id.into());}
        let mut value=self.task_rows.get(id).cloned().unwrap_or_else(||serde_json::json!({}));
        if let Some(attempt)=task_field(event,"attempt_id").and_then(Value::as_str).filter(|attempt|!attempt.is_empty()) {
            let current=value["attempt_id"].as_str();
            if current!=Some(attempt) {
                let mut retired=value["__retired_attempts"].as_array().cloned().unwrap_or_default();
                if retired.iter().any(|old|old.as_str()==Some(attempt)) {return;}
                if self.task_rows.contains_key(id)&&!event["status"].is_string()&&!event["phase"].is_string() {return;}
                if let Some(current)=current {retired.push(Value::String(current.into()));}
                value=serde_json::json!({"__retired_attempts":retired});
            }
        } else if value["attempt_id"].is_string() {
            return;
        }
        let old_terminal=value["phase"]=="terminal" || matches!(task_status(&value),
            "completed"|"succeeded"|"failed"|"cancelled"|"interrupted"|"stopped"|"timed_out");
        let incoming_running=task_running(event);
        if old_terminal && incoming_running {return;}
        for key in ["kind","phase","outcome","status","summary","task","model","effort","parent_id","child_id","parent_task_id","context","usage","includesDescendants","duration_ms","attempt_id","started_at_ms","observed_at_ms","exit_code","output_ref","source_ref","truncated","session"] {
            if old_terminal&&matches!(key,"phase"|"outcome"|"status") {continue;}
            if key=="context" {
                if let Some(context)=event["context"].as_object() {
                    if !value["context"].is_object(){value["context"]=serde_json::json!({});}
                    for (name,field) in context.iter().filter(|(_,field)|!field.is_null()) {value["context"][name]=field.clone();}
                }
                continue;
            }
            if let Some(field)=event.get(key).filter(|field|!field.is_null()){value[key]=field.clone();}
        }
        if let Some(attempt)=task_field(event,"attempt_id").and_then(Value::as_str) {value["attempt_id"]=serde_json::json!(attempt);}
        let status=task_status(&value);
        let running=task_running(&value);
        let key=task_key(id,&value);
        let wall_now=running.then(||std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()
            .map(|duration|duration.as_millis().min(u128::from(u64::MAX)) as u64)).flatten();
        let recorded_age=task_initial_age(&value,None);
        let initial_age=task_initial_age(&value,wall_now);
        self.work.observe_task_clock(key.clone(),running,recorded_age,initial_age,task_field(&value,"duration_ms").and_then(Value::as_u64));
        let kind=value["kind"].as_str().unwrap_or("agent_run");
        let label=value["summary"].as_str().or_else(||value["task"].as_str()).unwrap_or("");
        let mut full=vec![format!("{} · {} · {id}",task_state_word(&value),task_kind_word(kind)),super::safe_output(label)];
        use crate::ui::card_design::{TaskField,TaskPresentation};
        let mut presentation=TaskPresentation::default();
        let age_ms=self.work.task_age_ms(&key);
        let mut facts=Vec::new();
        if let Some(ms)=age_ms {
            facts.push(format!("{} for {}s",if running {"running"} else {"ran"},ms/1000));
        }
        if let Some(code)=task_field(&value,"exit_code").and_then(Value::as_i64) {facts.push(format!("exit {code}"));}
        if task_field(&value,"truncated")==Some(&Value::Bool(true)) {
            let pointer=value.pointer("/output_ref/artifact_id").and_then(Value::as_str);
            facts.push(pointer.map_or_else(||"output truncated".into(),|artifact|format!("output truncated · {}",super::safe_output(artifact))));
            if let Some(source)=task_field(&value,"source_ref") {
                if let (Some(path),Some(native))=(source["journal_path"].as_str(),source["native_id"].as_str()) {
                    facts.push(format!("native journal: {} [{}]",super::safe_output(path),super::safe_output(native)));
                }
            }
        }
        if !facts.is_empty() {
            if let Some(ms)=age_ms {
                let start=CardSnapshot::admitted_text(&full[1]).len()+1;
                let end=start+facts[0].len();
                let omit=end+if facts.len()>1 {crate::glyphs::separator().len()}else{1};
                presentation.age=Some(TaskField {value:(ms,running),bytes:start..end,omit:start..omit});
            }
            full.push(facts.join(crate::glyphs::separator()));
        }
        if let Some(reason)=value.pointer("/outcome/reason").and_then(Value::as_str).filter(|reason|!reason.is_empty()&&*reason!=label) {
            full.push(super::safe_output(reason));
        }
        if let Some(model)=task_model(&value){
            let model=super::ansi_strip(&super::safe_output(&model)).into_owned();
            let start=full[1..].iter().map(|line|CardSnapshot::admitted_text(line).len()+1).sum::<usize>();
            let text=format!("model: {model}");
            let end=start+text.len();
            presentation.model=Some(TaskField {value:model,bytes:start..end,omit:start..end+1});
            full.push(text);
        }
        if let Some((input,output))=task_direct_tokens(&value) {
            let start=full[1..].iter().map(|line|CardSnapshot::admitted_text(line).len()+1).sum::<usize>();
            let text=format!("{input} in · {output} out · direct usage");
            let end=start+text.len();
            presentation.direct_usage=Some(TaskField {value:(input,output),bytes:start..end,omit:start..end+1});
            full.push(text);
        }
        if let Some(parent)=value.pointer("/context/parent_task_id").and_then(Value::as_str).or_else(||value["parent_id"].as_str()) {
            full.push(format!("parent task: {}",super::safe_output(parent)));
        }
        if let Some(role)=value.pointer("/context/model/role").and_then(Value::as_str) {full.push(format!("role: {}",super::safe_output(role)));}
        let anchor=format!("__task_{id}");
        let state=if running {CardState::Running} else {match status {
            "completed"|"succeeded"=>CardState::Complete,"failed"=>CardState::Failed,
            "cancelled"=>CardState::Cancelled,"interrupted"|"stopped"=>CardState::Interrupted,
            "timed_out"=>CardState::TimedOut,_=>CardState::Unknown,
        }};
        let before=self.card_snapshots.get(&anchor).cloned();
        let mut snapshot=CardSnapshot::structured(&anchor,lib_presentation::cards::Family::Task,task_kind_word(kind),id,
            &full[1..].join("\n"),state,Completeness::Complete,before.as_deref());
        if let NativeCardBody::Structured {source,task_label_bytes,task,..}=&mut snapshot.body {
            *task_label_bytes=Some(CardSnapshot::admitted_text(&full[1]).len());
            let end=source.text().len();
            if let Some(field)=&mut presentation.model {field.omit.end=field.omit.end.min(end);}
            if let Some(field)=&mut presentation.direct_usage {field.omit.end=field.omit.end.min(end);}
            if let Some(field)=&mut presentation.age {field.omit.end=field.omit.end.min(end);}
            *task=Some(presentation);
        }
        self.remember_card(snapshot);
        let lines=self.tool_layout(&anchor,&full);
        let mut span=self.tool_spans.get(&anchor).copied();
        self.replace_layout_span(&mut span,lines);
        if let Some(span)=span {self.tool_spans.insert(anchor.clone(),span);}
        self.tool_full.insert(anchor,full);
        if let Some(ms)=age_ms {value["__painted_age_s"]=serde_json::json!(ms/1000);}
        self.task_rows.insert(id.into(),value);
        self.refresh_task_workzone();
    }

    pub(super) fn refresh_task_workzone(&mut self) {
        let mut counts=std::collections::BTreeMap::<String,usize>::new();
        for task in self.task_rows.values() {
            if task_running(task) {*counts.entry(task["kind"].as_str().unwrap_or("agent_run").into()).or_default()+=1;}
        }
        let badge=counts.into_iter().map(|(kind,count)| {
            let word=match kind.as_str(){"agent_run"=>"agent","background_command"=>"command","monitor"=>"monitor",_=>"task"};
            format!("{count} {word}{}",if count==1 {""}else{"s"})
        }).collect::<Vec<_>>().join(crate::glyphs::separator());
        let badge=if badge.is_empty(){badge}else{format!("{badge} running")};
        self.work.set_task_badge((!badge.is_empty()).then_some(badge));
        let children=self.task_order.iter().filter_map(|id| {
            let task=self.task_rows.get(id)?;
            if !task["child_id"].is_string()&&!task["parent_task_id"].is_string()
                &&!task.pointer("/context/parent_task_id").is_some_and(Value::is_string){return None;}
            let status=task_state_word(task);
            let label=task["task"].as_str().or_else(||task["summary"].as_str()).unwrap_or(id);
            let sep=crate::glyphs::separator();
            let short_id:String=id.chars().take(8).collect();
            let lead=crate::glyphs::pick("↳","↳",">");
            let mut row=if label==id {
                format!("  {lead} {status}{sep}{short_id}")
            } else {
                format!("  {lead} {status}{sep}{}{sep}{short_id}",super::safe_output(label))
            };
            if let Some(model)=task_model(task) {row.push_str(&format!("{sep}{}",super::safe_output(&model)));}
            if let Some((input,output))=task_direct_tokens(task) {
                row.push_str(&format!("{sep}{input} in / {output} out direct"));
            }
            let direct=task["includesDescendants"]==false || (task.pointer("/usage/supported")==Some(&Value::Bool(true))
                &&task.pointer("/usage/includes_descendants")==Some(&Value::Bool(false)))
                ||(task.pointer("/context/usage/supported")==Some(&Value::Bool(true))
                    &&task.pointer("/context/usage/includes_descendants")==Some(&Value::Bool(false)));
            if direct && task.pointer("/usage/costAvailable")==Some(&Value::Bool(true)) {
                if let Some(cost)=task.pointer("/usage/cost").and_then(Value::as_f64).filter(|cost|cost.is_finite()&&*cost>=0.0) {
                    row.push_str(&format!("{sep}${cost:.3}"));
                }
            }
            let target=task_field(task,"session").and_then(|session| {
                let target:crate::sidebar::SessionId=serde_json::from_value(session.clone()).ok()?;
                Some(target)
            });
            let journal = task_field(task, "source_ref")
                .and_then(|source| source["journal_path"].as_str()).map(std::path::PathBuf::from);
            let key=task_key(id,task);
            let running=task_running(task);
            let raw_status=task_status(task);
            let failed=matches!(raw_status,"failed"|"timed_out"|"error");
            let needs_attention=matches!(raw_status,"waiting"|"needs_input"|"needs_you"|"approval");
            let activity=task.pointer("/outcome/reason").and_then(Value::as_str)
                .or_else(||task["summary"].as_str())
                .filter(|value|!value.is_empty() && *value!=label)
                .map(super::safe_output);
            Some(crate::work::zone::ChildRow {
                age_ms:self.work.task_age_ms(&key),
                key,
                text:row,
                target,
                journal,
                label:super::safe_output(label),
                status:status.to_owned(),
                running,
                completed: matches!(raw_status, "completed" | "succeeded"),
                failed,
                needs_attention,
                model:task_model(task).map(|m|super::ansi_strip(&super::safe_output(&m)).into_owned()),
                tokens:task_direct_tokens(task),
                activity,
            })
        }).collect();
        self.work.set_children(children);
    }

    pub(crate) fn task_child_rows(&self)->&[crate::work::zone::ChildRow] {self.work.child_rows()}
    pub(crate) fn set_compact_children(&mut self, compact: bool) {self.work.set_compact_children(compact);}
    pub(crate) fn set_agents(&mut self, agents: Option<crate::work::zone::AgentCount>)->bool {self.work.set_agents(agents)}
    pub(crate) fn task_settled_prefix(&self)->usize {
        self.task_order.iter().filter(|id|self.task_rows.get(*id).is_some_and(task_running))
            .filter_map(|id|self.tool_spans.get(&format!("__task_{id}")).map(|(start,_)|*start))
            .min().unwrap_or(self.lines.len()).min(self.lines.len())
    }
    pub(crate) fn clear_task_workzone(&mut self) {self.work.clear_task_projection();}
    pub(crate) fn restore_task_workzone(&mut self) {self.work.clear_task_projection();self.refresh_task_workzone();}
    pub(crate) fn copy_task_workzone(&mut self,source:&Self) {self.work.copy_task_projection(&source.work);}
    pub(crate) fn select_task_child(&mut self,key:&crate::work::zone::ChildKey)->bool {self.work.select_child(key)}
    pub(crate) fn selected_task_child_target(&self)->Option<&crate::sidebar::SessionId> {self.work.selected_child_target()}
    pub(crate) fn selected_task_child_key(&self)->Option<&crate::work::zone::ChildKey> {self.work.selected_child_key()}
    pub(crate) fn retain_task_state(&mut self,before:&Self) {
        let keys=self.task_rows.iter().map(|(id,task)|task_key(id,task)).collect();
        self.work.retain_task_state(&before.work,&keys);
        let observations=self.task_order.iter().filter_map(|id|self.task_rows.get(id).map(|task| {
            let mut event=task.clone();event["task_id"]=Value::String(id.clone());event
        })).collect::<Vec<_>>();
        for event in observations {self.task_observation(&event);}
    }

    pub(crate) fn refresh_task_clocks(&mut self)->bool {
        let running=self.task_order.iter().filter_map(|id|self.task_rows.get(id).map(|task|(id,task)))
            .filter(|(id,task)|task_running(task)&&self.work.task_age_ms(&task_key(id,task))
                .is_some_and(|ms|task["__painted_age_s"].as_u64()!=Some(ms/1000)))
            .map(|(id,task)| {let mut event=task.clone();event["task_id"]=Value::String(id.clone());event}).collect::<Vec<_>>();
        let changed=!running.is_empty();
        for event in running {self.task_observation(&event);}
        changed
    }

    pub(crate) fn finish_exploration(&mut self) {
        if self.exploration.finish() {
            self.rebuild_exploration();
        }
        let current_anchor = self.exploration.anchor_id().map(str::to_owned);
        let anchors: Vec<_> = self.closed_explorations.keys().cloned().collect();
        for anchor in anchors {
            if current_anchor.as_ref() == Some(&anchor) {
                self.closed_explorations.insert(anchor, self.exploration.clone());
                continue;
            }
            let group = self.closed_explorations.remove(&anchor).unwrap();
            let current = std::mem::replace(&mut self.exploration, group);
            if self.exploration.finish() { self.rebuild_exploration(); }
            let group = std::mem::replace(&mut self.exploration, current);
            self.closed_explorations.insert(anchor, group);
        }
    }

    pub(crate) fn clear_exploration(&mut self) {
        self.exploration.clear();
        self.closed_explorations.clear();
    }

    pub(super) fn append_bash_delta(&mut self, delta: &str) {
        if !self.bash_running {
            return;
        }
        self.bash_output.push_str(delta);
        self.rebuild_bash_card();
    }
}

