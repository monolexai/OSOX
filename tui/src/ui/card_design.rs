use std::sync::Arc;
use lib_presentation::cards::{Alignment, AssociatedSection, BodyPrimitive, Emphasis, Family, LifecycleSubtype, MarkProfile, RowRecipe, Slot, SlotRecipe, ValidatedPack};
use super::{execution::Metadata, exploration, layout::Line, mapped_text::{Segment, Source}, syntax::Highlighter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State { Running, Complete, Failed, Cancelled, Interrupted, TimedOut, Background, Unknown }

impl State {
    pub fn failed(self) -> bool { matches!(self, Self::Failed | Self::Cancelled | Self::Interrupted | Self::TimedOut) }
    pub(crate) fn word(self) -> &'static str {
        match self { Self::Running => "Running", Self::Complete => "Completed", Self::Failed => "Failed",
            Self::Cancelled => "Cancelled", Self::Interrupted => "Interrupted",
            Self::TimedOut => "Timed out", Self::Background => "Background", Self::Unknown => "Outcome unknown" }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Completeness { Complete, Partial, Truncated(String), Unavailable(String) }

impl Completeness {
    pub(crate) fn label(&self) -> Option<String> {
        match self { Self::Complete => None, Self::Partial => Some("[Partial output]".into()),
            Self::Truncated(reason) => Some(if reason.is_empty() { "[Output truncated]".into() } else { format!("[Output truncated: {reason}]") }),
            Self::Unavailable(reason) => Some(if reason.is_empty() { "[Output unavailable]".into() } else { format!("[Output unavailable: {reason}]") }) }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Body {
    Execution { command: Source, output: Source, display_output: Arc<str>, reading_output: Option<Source>, original_output: Source, source_available: bool, user: bool, excluded: bool },
    Observation(exploration::State),
    FileChange { change: Arc<serde_json::Value>, classic: Vec<String>, source: Source, source_available: bool },
    Structured { family: Family, verb: String, source: Source,
        diagnostics: Option<crate::paint::diagnostics::Association>, task_label_bytes:Option<usize>,
        task: Option<TaskPresentation> },
}

#[derive(Clone, Debug)]
pub(crate) struct TaskField<T> {
    pub value: T,
    pub bytes: std::ops::Range<usize>,
    pub omit: std::ops::Range<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TaskPresentation {
    pub model: Option<TaskField<String>>,
    pub direct_usage: Option<TaskField<(u64, u64)>>,
    pub age: Option<TaskField<(u64, bool)>>,
}

impl TaskPresentation {
    fn ranges(&self) -> Vec<std::ops::Range<usize>> {
        let mut ranges = Vec::new();
        if let Some(field) = &self.model { ranges.push(field.omit.clone()); }
        if let Some(field) = &self.direct_usage { ranges.push(field.omit.clone()); }
        if let Some(field) = &self.age { ranges.push(field.omit.clone()); }
        ranges.sort_by_key(|range|range.start);
        ranges
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AssociatedDiagnostics {
    pub parent_id: Arc<str>,
    pub expanded: bool,
    pub sections: Vec<Arc<CardSnapshot>>,
}

impl AssociatedDiagnostics {
    pub fn lines(&self, inset: usize) -> Vec<Line> {
        let mut lines = Vec::new();
        for snapshot in &self.sections {
            let Body::Structured {family: Family::Diagnostics, source, diagnostics: Some(_),..} = &snapshot.body else {continue};
            let first = source.text().find('\n').unwrap_or(source.text().len());
            lines.push(Line::mapped(vec![Segment::label("Diagnostics · "),
                Segment::source_range(source.clone(),0..first)]).padded(inset));
            if first == source.text().len() {continue;}
            let mut line = Line::mapped(vec![Segment::source_range(source.clone(),first+1..source.text().len())]).padded(inset+2);
            line.prefix.row_limit = if self.expanded {None} else {Some(5)};
            line.prefix.head_tail = true;
            lines.push(line);
        }
        lines
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CardSnapshot {
    pub id: Arc<str>,
    pub state: State,
    pub completeness: Completeness,
    pub subject: Option<Source>,
    pub move_target: Option<Source>,
    pub metadata: Metadata,
    pub body: Body,
    pub associated: Option<AssociatedDiagnostics>,
    pub subtype: Option<LifecycleSubtype>,
}

pub(crate) fn task_body_lines(snapshot:&CardSnapshot,expanded:bool,pad:usize,width:Option<usize>)->Option<Vec<Line>> {
    let Body::Structured {family:Family::Task,source,task_label_bytes:Some(label_bytes),..}=&snapshot.body else{return None;};
    let label=source.text().get(..*label_bytes)?;
    if expanded {return Some(vec![Line::mapped(vec![Segment::source(source.clone())]).padded(pad)]);}
    let cap=width.map_or(56,|width|width.saturating_sub(pad).min(56));
    let mut shown=crate::paint::truncate_cells(label,cap);
    let hidden=shown.len()<label.len();
    if hidden&&cap>0 {shown=crate::paint::truncate_cells(label,cap-1);}
    let mut label_segments=vec![Segment::source_range(source.clone(),0..shown.len())];
    if hidden&&cap>0 {label_segments.push(Segment::decoration(crate::glyphs::decoration("…")));}
    let mut label_line=Line::mapped(label_segments).padded(pad);
    label_line.prefix.row_limit=Some(1);
    let mut lines=vec![label_line];
    let metadata=label_bytes.saturating_add(1);
    if metadata<source.text().len() {
        let mut line=Line::mapped(vec![Segment::source_range(source.clone(),metadata..source.text().len())]).padded(pad);
        line.prefix.row_limit=Some(2);line.prefix.head_tail=true;lines.push(line);
    }
    Some(lines)
}

impl CardSnapshot {
    pub fn lifecycle(id:&str,subtype:LifecycleSubtype,subject:&str,text:&str)->Self {
        let verb=match subtype {LifecycleSubtype::Compaction=>"Compaction",LifecycleSubtype::BranchSummary=>"Branch"};
        let mut snapshot=Self::structured(id,Family::Divider,verb,subject,text,State::Complete,Completeness::Complete,None);
        snapshot.subtype=Some(subtype);
        snapshot
    }
    pub fn id(&self) -> &str { &self.id }
    pub fn family(&self) -> Family {
        match self.body { Body::Execution {..} => Family::Execution, Body::Observation(_) => Family::Observation, Body::FileChange {..} => Family::FileChange,
            Body::Structured {family,..}=>family }
    }

    pub fn never_ran(&self) -> bool {
        matches!(self.state, State::Failed | State::Cancelled) && self.metadata.exit_code.is_none()
            && matches!(&self.body, Body::Execution {output,..} if output.text().starts_with("Not executed: "))
    }

    fn verb(&self) -> &str {
        match &self.body {
            Body::Execution {..} if self.never_ran() => "Not run",
            Body::Execution {..} if self.state==State::Unknown => "Command",
            Body::Execution {user:true,..} => if self.state == State::Running { "Run" } else { "You ran" },
            Body::Execution {..} => if self.state == State::Running { "Run" } else { "Ran" },
            Body::Observation(_) => if self.state == State::Running { "Exploring" } else { "Explored" },
            Body::FileChange {..} if self.state!=State::Complete => "File change",
            Body::FileChange {change,..} => match change["kind"].as_str() { Some("add") => "Added", Some("delete") => "Deleted", _ => "Edited" },
            Body::Structured {verb,..}=>verb,
        }
    }

    pub fn structured(id:&str,family:Family,verb:&str,subject:&str,text:&str,state:State,
        completeness:Completeness,before:Option<&Self>)->Self {
        let subject=Self::source(before.and_then(|old|old.subject.as_ref()),subject);
        let old=before.and_then(|old|match &old.body {Body::Structured{source,..}=>Some(source),_=>None});
        Self{id:Arc::from(id),state,completeness,subject:Some(subject),move_target:None,
            metadata:Metadata::default(),associated:None,subtype:None,body:Body::Structured{family,verb:verb.into(),source:Self::source(old,text),
                diagnostics:None,task_label_bytes:None,task:None}}
    }

    pub fn admitted_text(text:&str) -> String {
        let safe = text.split("\r\n").map(crate::paint::safe_output).collect::<Vec<_>>().join("\r\n");
        crate::paint::strip_ansi(&safe).into_owned()
    }

    pub fn source(previous: Option<&Source>, text: &str) -> Source {
        let plain = Self::admitted_text(text);
        if let Some(previous) = previous.filter(|previous| previous.text() == plain) { return previous.clone(); }
        if let Some(extended)=previous.and_then(|previous|previous.updated_if_prefix(Arc::<str>::from(plain.as_str()))) {return extended;}
        Source::new(Arc::<str>::from(plain))
    }

    pub fn execution(id: &str, command: &str, output: &str, state: State, completeness: Completeness,
        metadata: Metadata, user: bool, excluded: bool, before: Option<&Self>) -> Self {
        let old_command = before.and_then(|old| old.subject.as_ref());
        let old_output = before.and_then(|old| match &old.body { Body::Execution {output,..} => Some(output), _ => None });
        let command = Self::source(old_command, command);
        let display_output=Arc::from(crate::paint::safe_output(output));
        let reading_text = super::tool_output_reading::read(output);
        let old_reading = before.and_then(|old| match &old.body { Body::Execution {reading_output,..} => reading_output.as_ref(), _ => None });
        let reading_output = reading_text.as_deref().map(|text| Self::source(old_reading, text));
        let original_output = Self::source(before.and_then(|old| match &old.body { Body::Execution {original_output,..} => Some(original_output), _ => None }), &super::tool_output_reading::original(output));
        let output = Self::source(old_output, output);
        Self { id: Arc::from(id), state, completeness, subject: Some(command.clone()), move_target: None, metadata, associated:None, subtype:None,
            body: Body::Execution {command,output,display_output,reading_output,original_output,source_available:true,user,excluded} }
    }

    pub fn file_change(id: &str, change: Arc<serde_json::Value>, classic: Vec<String>, source: &str,
        state: State, evidence: Completeness, source_available: bool, before: Option<&Self>) -> Self {
        let path = change["displayPath"].as_str().or_else(|| change["path"].as_str()).unwrap_or("");
        let subject = Self::source(before.and_then(|old| old.subject.as_ref()), path);
        let move_target = change["movePath"].as_str().map(|path| Self::source(before.and_then(|old| old.move_target.as_ref()), path));
        let old_source = before.and_then(|old| match &old.body { Body::FileChange {source,..} => Some(source), _ => None });
        let source = Self::source(old_source, source);
        let omitted = change["diffOmittedReason"].as_str();
        let completeness = if evidence!=Completeness::Complete {evidence}
            else if !source_available {Completeness::Unavailable("file source not captured".into())}
            else if let Some(reason) = omitted { Completeness::Unavailable(reason.into()) }
            else if change["contentTruncated"] == true || change["addedLines"].as_u64().is_none() || change["removedLines"].as_u64().is_none() {
                Completeness::Truncated("file preview".into())
            } else { Completeness::Complete };
        Self { id: Arc::from(id), state, completeness, subject: Some(subject), move_target,
            metadata: Metadata::default(), associated:None, subtype:None, body: Body::FileChange {change,classic,source,source_available} }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Projection {
    pub snapshot: Arc<CardSnapshot>,
    pub pack: Arc<ValidatedPack>,
    pub expanded: bool,
    pub output_limit: Option<usize>,
    pub format: String,
    pub view: String,
    pub pad: usize,
}

impl PartialEq for Projection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.snapshot,&other.snapshot) && Arc::ptr_eq(&self.pack,&other.pack)
            && self.expanded == other.expanded && self.output_limit == other.output_limit
            && self.view == other.view && self.format == other.format && self.pad == other.pad
    }
}
impl Eq for Projection {}

impl Projection {
    fn options(&self)->lib_presentation::cards::Options {
        self.pack.options_for(self.snapshot.family(),self.snapshot.subtype)
    }

    pub fn places_associated(&self, width: usize) -> bool {
        self.pack.recipe_for(self.snapshot.family(),self.snapshot.subtype,width.saturating_sub(self.pad).max(1))
            .is_some_and(|rows|rows.iter().any(|row|matches!(row,RowRecipe::AssociatedSection {..})))
    }

    fn places_task_metadata(&self, width:usize) -> bool {
        self.pack.recipe_for(self.snapshot.family(),self.snapshot.subtype,width).is_some_and(|rows|rows.iter().any(|row|
            matches!(row,RowRecipe::Fields {slots,..} if slots.iter().any(|field|field.slot.is_task_metadata()))))
    }
    pub fn line(self) -> Line {
        let mut line = Line::plain("");
        line.prefix.card_design = Some(Arc::new(self));
        line
    }

    pub fn lines(&self, width: usize, highlighter: &mut Highlighter) -> Vec<Line> {
        let available = width.saturating_sub(self.pad).max(1);
        let Some(recipe) = self.pack.recipe_for(self.snapshot.family(),self.snapshot.subtype, available) else { return Vec::new() };
        let mut result = Vec::new();
        for row in recipe {
            match row {
                RowRecipe::Fields {slots,gap,inset} => result.extend(self.fields(slots,*gap as usize,*inset as usize,available)),
                RowRecipe::Body {primitive,inset} => {
                    let mut lines = self.body(*primitive,(*inset as usize).min(available.saturating_sub(1)),available,highlighter);
                    if self.options().body_connector == lib_presentation::cards::BodyConnector::Elbow && available > 2 {
                        if let Some(first) = lines.first_mut() {
                            first.prefix.first.insert_str(0, &crate::glyphs::decoration("╰ "));
                            first.prefix.continuation.insert_str(0, "  ");
                        }
                    }
                    result.extend(lines);
                }
                RowRecipe::Separator {} => result.push(Line::rule(None)),
                RowRecipe::Gap {} => result.push(Line::mapped(Vec::new())),
                RowRecipe::AssociatedSection {section: AssociatedSection::Diagnostics,inset} => {
                    if let Some(scene) = &self.snapshot.associated {
                        if scene.parent_id == self.snapshot.id {
                            result.extend(scene.lines((*inset as usize).min(available.saturating_sub(1))));
                        }
                    }
                }
            }
        }
        if !self.places_associated(width) {
            if let Some(scene)=&self.snapshot.associated {
                if scene.parent_id==self.snapshot.id {result.extend(scene.lines(2));}
            }
        }
        result.into_iter().map(|line| line.padded(self.pad.min(width.saturating_sub(1)))).collect()
    }

    fn value(&self, slot: &SlotRecipe) -> Option<(Vec<Segment>,usize)> {
        let facts = &self.snapshot;
        let (text, source, protected) = match slot.slot {
            Slot::State => {
                let mark = if crate::glyphs::mode()==crate::glyphs::Mode::Nerd {
                    match facts.state {State::Running=>"\u{ea77}",State::Complete=>"\u{eab2}",State::Unknown=>"\u{ea74}",_=>"\u{ead7}"}
                } else {match (if crate::glyphs::ascii(){MarkProfile::Ascii}else{self.pack.marks()},facts.state) {
                    (MarkProfile::Ascii,State::Running) => "~", (MarkProfile::Ascii,State::Complete) => "+",
                    (MarkProfile::Ascii,State::Unknown) => "?", (MarkProfile::Ascii,_) => "!",
                    (MarkProfile::Quiet,_) => "·", (MarkProfile::Standard,_) => "•",
                    (MarkProfile::Robin,_)=>"●",
                }};
                let text=if facts.state == State::Complete && self.options().state_words == lib_presentation::cards::StateWords::ExceptSuccess {
                    mark.to_owned()
                } else {format!("{mark} {}",if self.pack.marks()==MarkProfile::Robin&&facts.state==State::Interrupted {"INTERRUPTED"}else{facts.state.word()})};
                (text,None,true)
            }
            Slot::Verb => (if matches!(facts.body,Body::Execution {excluded:true,..}) {format!("{} [not sent]",facts.verb())} else {facts.verb().into()},None,false),
            Slot::Subject => { let source=facts.subject.as_ref()?; (source.text().into(),Some(source.clone()),false) }
            Slot::Completeness => {
                let mut label = facts.completeness.label()?;
                if self.options().notice == lib_presentation::cards::Notice::Line {
                    label = label.trim_start_matches('[').trim_end_matches(']').into();
                }
                (label,None,true)
            }
            Slot::ExitCode => (format!("exit {}",facts.metadata.exit_code?),None,false),
            Slot::Duration => { let ms=facts.metadata.duration_ms?; (if ms<1000 {format!("{ms} ms")} else {format!("{:.2} s",ms as f64/1000.0)},None,false) }
            Slot::ChangeCounts => {
                let Body::FileChange {change,..}=&facts.body else {return None};
                (format!("+{} -{}",change["addedLines"].as_u64()?,change["removedLines"].as_u64()?),None,false)
            }
            Slot::MoveTarget => { let source=facts.move_target.as_ref()?; (source.text().into(),Some(source.clone()),false) }
            Slot::TaskModel | Slot::TaskUsage | Slot::TaskAge => {
                let Body::Structured {family:Family::Task,source,task:Some(task),..} = &facts.body else {return None};
                let bytes = match slot.slot {
                    Slot::TaskModel => task.model.as_ref()?.bytes.clone(),
                    Slot::TaskUsage => task.direct_usage.as_ref()?.bytes.clone(),
                    Slot::TaskAge => task.age.as_ref()?.bytes.clone(),
                    _=> unreachable!(),
                };
                source.text().get(bytes.clone())?;
                let segment = Segment::source_range(source.clone(),bytes);
                let text = match slot.slot {
                    Slot::TaskModel => format!("model: {}",task.model.as_ref()?.value),
                    Slot::TaskUsage => {let (input,output)=task.direct_usage.as_ref()?.value;format!("{input} in · {output} out · direct usage")},
                    Slot::TaskAge => {let (ms,running)=task.age.as_ref()?.value;format!("{} for {}s",if running {"running"}else{"ran"},ms/1000)},
                    _=>unreachable!(),
                };
                let style = match slot.emphasis.unwrap_or(Emphasis::Primary) {
                    Emphasis::Primary=>crate::palette::Style::Normal,Emphasis::Secondary=>crate::palette::Style::Dim,
                    Emphasis::Tertiary=>crate::palette::Style::Metadata,Emphasis::Key=>crate::palette::Style::Key,
                };
                return Some((vec![segment.styled(crate::palette::styled(&text,style))],crate::paint::cells(&text)));
            }
        };
        let width=crate::paint::cells(&text);
        let styled=if protected {
            let role=if slot.slot==Slot::Completeness {match facts.completeness {
                    Completeness::Unavailable(_)=>crate::status_style::Role::Unavailable,
                    _=>crate::status_style::Role::Attention,
                }}
                else if facts.state.failed() {crate::status_style::Role::Interrupted}
                else if facts.state==State::Running {crate::status_style::Role::Working}
                else if facts.state==State::Complete {crate::status_style::Role::Complete}
                else {crate::status_style::Role::Unavailable};
            crate::palette::styled(&text,crate::palette::Style::Status(role))
        } else {
            let style=match slot.emphasis.unwrap_or(Emphasis::Primary) {
                Emphasis::Primary=>crate::palette::Style::Normal, Emphasis::Secondary=>crate::palette::Style::Dim,
                Emphasis::Tertiary=>crate::palette::Style::Metadata, Emphasis::Key=>crate::palette::Style::Key,
            };
            crate::palette::styled(&text,style)
        };
        let mut segments=vec![match source {Some(source)=>Segment::source(source).styled(styled),None=>Segment::metadata(styled)}];
        if slot.slot==Slot::MoveTarget {segments.insert(0,Segment::label("→ "));}
        Some((segments,width+if slot.slot==Slot::MoveTarget {2} else {0}))
    }

    fn fields(&self, slots: &[SlotRecipe], gap: usize, inset: usize, width: usize) -> Vec<Line> {
        let options = self.options();
        let metadata = slots.iter().all(|slot| slot.slot.is_task_metadata() || matches!(slot.slot, Slot::ExitCode | Slot::Duration | Slot::ChangeCounts));
        let separator = if metadata && options.metadata_separator == lib_presentation::cards::MetadataSeparator::Dot { crate::glyphs::separator().to_owned() } else { " ".repeat(gap) };
        let gap = crate::paint::cells(&separator);
        let fields:Vec<_>=slots.iter().filter_map(|slot| self.value(slot).map(|value|(slot.align,value))).collect();
        if fields.is_empty() { return Vec::new(); }
        let inset=inset.min(width.saturating_sub(1));
        let fit=fields.iter().map(|(_,(_,width))|width).sum::<usize>()+gap*fields.len().saturating_sub(1);
        let available=width.saturating_sub(inset).max(1);
        if fit>available {
            if options.narrow == lib_presentation::cards::Narrow::Wrap && !metadata {
                let mut segments = Vec::new();
                for (index, (_, (field, _))) in fields.into_iter().enumerate() {
                    if index > 0 { segments.push(Segment::decoration(separator.clone())); }
                    segments.extend(field);
                }
                let mut line = Line::mapped(segments).padded(inset);
                line.prefix.continuation.push_str("  ");
                return vec![line];
            }
            return fields.into_iter().map(|(_, (segments,_))|Line::mapped(segments).padded(inset)).collect();
        }
        let end=fields.iter().position(|(align,_)|*align==Alignment::End);
        let mut segments=Vec::new();
        for (index,(_, (segment,_))) in fields.into_iter().enumerate() {
            if index>0 {segments.push(Segment::decoration(if Some(index)==end {format!("{}{separator}", " ".repeat(available-fit))} else {separator.clone()}));}
            else if end==Some(0) {segments.push(Segment::decoration(" ".repeat(available-fit)));}
            segments.extend(segment);
        }
        vec![Line::mapped(segments).padded(inset)]
    }

    fn body(&self, primitive: BodyPrimitive, inset: usize, width:usize, highlighter: &mut Highlighter) -> Vec<Line> {
        match (&self.snapshot.body,primitive) {
            (Body::Execution {command,output,display_output,reading_output,original_output,source_available,user,..},BodyPrimitive::ExecutionOutput) => {
                if !source_available {return Vec::new();}
                if output.text().is_empty() {
                    return if self.snapshot.state==State::Running || self.snapshot.completeness!=Completeness::Complete {Vec::new()}
                        else {vec![Line::mapped(vec![Segment::label(super::execution::dim("(no output)",super::execution::color()))]).padded(inset)]};
                }
                let shown = if self.view == "original" { original_output } else { reading_output.as_ref().unwrap_or(output) };
                let styled=super::tool_output::render_view(display_output,command.text(),&self.format,&self.view,self.snapshot.state.failed(),highlighter);
                let mut line=Line::mapped(vec![Segment::source(shown.clone()).styled(styled)]).padded(inset);
                line.prefix.word_wrap=false;
                line.prefix.row_limit=super::execution::output_row_limit(self.expanded,self.output_limit,*user);
                line.prefix.head_tail=true;
                vec![line]
            }
            (Body::Observation(state),BodyPrimitive::ObservationItems) => state.mapped_body().into_iter().map(|line|line.padded(inset)).collect(),
            (Body::FileChange {change,classic,source_available,..},BodyPrimitive::FileChangeDiff) => {
                if !source_available || self.snapshot.state!=State::Complete || matches!(self.snapshot.completeness,Completeness::Unavailable(_)) {return Vec::new();}
                let mut line=Line::plain(classic.get(1..).unwrap_or_default().join("\n")).padded(inset);
                line.prefix.donor_file_change=Some(change.clone());
                line.prefix.row_limit=super::execution::output_row_limit(self.expanded,self.output_limit,false);
                line.prefix.head_tail=true;
                vec![line]
            }
            (Body::Structured{source,..},BodyPrimitive::StructuredRows)=>{
                if self.places_task_metadata(width) {
                    if let Some(lines)=self.task_body(inset,width) {return lines;}
                }
                if let Some(lines)=task_body_lines(&self.snapshot,self.expanded,inset,Some(width)) {return lines;}
                if source.text().is_empty(){return Vec::new();}
                let mut line=Line::mapped(vec![Segment::source(source.clone())]).padded(inset);
                line.prefix.row_limit=super::execution::output_row_limit(self.expanded,self.output_limit,false);
                line.prefix.head_tail=true;
                vec![line]
            }
            _=>Vec::new(),
        }
    }

    fn task_body(&self, inset:usize, width:usize) -> Option<Vec<Line>> {
        let Body::Structured {family:Family::Task,source,task:Some(task),..} = &self.snapshot.body else {return None};
        if task.ranges().iter().any(|range|source.text().get(range.clone()).is_none()) {return None;}
        let mut lines=task_body_lines(&self.snapshot,false,inset,Some(width))?;
        if self.expanded {
            let Body::Structured {task_label_bytes:Some(end),..}=&self.snapshot.body else {return None};
            lines=vec![Line::mapped(vec![Segment::source_range(source.clone(),0..*end)]).padded(inset)];
        }
        lines.truncate(1);
        let Body::Structured {task_label_bytes:Some(label),..}=&self.snapshot.body else {return None};
        let mut cursor=label.saturating_add(1).min(source.text().len());
        let mut ranges=Vec::new();
        for range in task.ranges() {
            if cursor<range.start {ranges.push(cursor..range.start);}
            cursor=cursor.max(range.end);
        }
        if cursor<source.text().len() {ranges.push(cursor..source.text().len());}
        while let Some(range)=ranges.first_mut() {
            let text=&source.text()[range.clone()];
            range.start+=text.len()-text.trim_start_matches(['\r','\n']).len();
            if range.is_empty() {ranges.remove(0);} else {break;}
        }
        while let Some(range)=ranges.last_mut() {
            range.end=range.start+source.text()[range.clone()].trim_end_matches(['\r','\n']).len();
            if range.is_empty() {ranges.pop();} else {break;}
        }
        let segments=ranges.into_iter().map(|range|Segment::source_range(source.clone(),range)).collect::<Vec<_>>();
        if !segments.is_empty() {
            let mut line=Line::mapped(segments).padded(inset);
            line.prefix.row_limit=if self.expanded {None}else{Some(2)};
            line.prefix.head_tail=true;
            lines.push(line);
        }
        Some(lines)
    }
}

