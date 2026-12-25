use super::layout::Line;
use serde_json::Value;

const MAX_GROUP_SOURCE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    Read(String),
    List(String),
    Search { query: String, path: Option<String> },
}

impl Action {
    fn from_tool(name: &str, args: &Value) -> Option<Self> {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        };
        match name {
            "read" => text("path").map(Self::Read),
            "ls" => Some(Self::List(text("path").unwrap_or_else(|| ".".to_string()))),
            "find" => text("pattern").map(|query| Self::Search {
                query,
                path: text("path"),
            }),
            "grep" => text("pattern").map(|query| Self::Search {
                query,
                path: text("path"),
            }),
            _ => None,
        }
    }

    fn parts(&self) -> (&'static str, String) {
        match self {
            Self::Read(path) => ("Read", path.clone()),
            Self::List(path) => ("List", path.clone()),
            Self::Search {
                query,
                path: Some(path),
            } => ("Search", format!("{query} in {path}")),
            Self::Search { query, path: None } => ("Search", query.clone()),
        }
    }

    fn label(&self) -> String {
        let (verb, rest) = self.parts();
        format!("{verb} {rest}")
    }
}

#[derive(Clone, Debug)]
struct Call {
    id: String,
    action: Action,
    range: Option<(u64, u64)>,
    running: bool,
    failed: bool,
    viewed_image: bool,
    source: String,
    subjects: Vec<super::mapped_text::Source>,
    interrupted: bool,
    card_state: super::card_design::State,
    completeness: super::card_design::Completeness,
    source_available: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    calls: Vec<Call>,
    sealed: bool,
    closed: bool,
}

impl State {
    pub(crate) fn begin(&mut self, id: &str, name: &str, args: &Value) -> bool {
        let Some(action) = Action::from_tool(name, args) else {
            return false;
        };
        let range = if matches!(action, Action::Read(_)) {
            args["limit"].as_u64().filter(|limit| *limit > 0).and_then(|limit| {
                let start = args["offset"].as_u64().unwrap_or(1).max(1);
                start.checked_add(limit - 1).map(|end| (start,end))
            }).or_else(|| args["command"].as_str().and_then(sed_read).and_then(|(path, range)|
                matches!(&action, Action::Read(expected) if *expected == path).then_some(range)))
        } else { None };
        if self.closed {
            self.calls.clear();
            self.sealed = false;
            self.closed = false;
        }
        let previous=self.calls.iter().find(|call|call.id==id);
        let texts:Vec<&str>=match &action {
            Action::Read(path)|Action::List(path)=>vec![path],
            Action::Search {query,path}=>std::iter::once(query.as_str()).chain(path.as_deref()).collect(),
        };
        let subjects=texts.into_iter().enumerate().map(|(index,text)|super::card_design::CardSnapshot::source(
            previous.and_then(|call|call.subjects.get(index)),text)).collect();
        if let Some(call) = self.calls.iter_mut().find(|call| call.id == id) {
            call.action = action;
            call.range = range;
            call.running = true;
            call.failed = false;
            call.viewed_image = false;
            call.source.clear();
            call.subjects = subjects;
            call.interrupted = false;
            call.card_state=super::card_design::State::Running;
            call.completeness=super::card_design::Completeness::Complete;
            call.source_available=None;
        } else {
            self.calls.push(Call {
                id: id.to_string(),
                action,
                range,
                running: true,
                failed: false,
                viewed_image: false,
                source: String::new(),
                subjects,
                interrupted: false,
                card_state:super::card_design::State::Running,
                completeness:super::card_design::Completeness::Complete,
                source_available:None,
            });
        }
        true
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.calls.iter().any(|call| call.id == id)
    }

    pub(crate) fn complete(
        &mut self,
        id: &str,
        failed: bool,
        viewed_image: bool,
        source: String,
    ) -> bool {
        if self.sealed {
            return false;
        }
        let Some(call) = self.calls.iter_mut().find(|call| call.id == id) else {
            return false;
        };
        call.running = false;
        call.failed = failed;
        call.viewed_image = viewed_image && !failed;
        call.source = source;
        call.card_state=if failed {super::card_design::State::Failed} else {super::card_design::State::Complete};
        call.completeness=super::card_design::Completeness::Complete;
        call.source_available=Some(true);
        true
    }

    pub(crate) fn evidence(&mut self, id: &str, state: super::card_design::State,
        completeness: super::card_design::Completeness, source_available: Option<bool>) {
        if let Some(call)=self.calls.iter_mut().find(|call|call.id==id) {
            call.card_state=state;
            call.completeness=completeness;
            call.source_available=source_available;
        }
    }

    pub(crate) fn close(&mut self) -> bool {
        if self.calls.is_empty() || self.closed { return false; }
        self.closed = true;
        true
    }

    pub(crate) fn is_closed(&self) -> bool { self.closed }

    pub(crate) fn finish(&mut self) -> bool {
        if self.calls.is_empty() || self.sealed {
            return false;
        }
        for call in &mut self.calls {
            if call.running {
                call.running = false;
                call.failed = true;
                call.interrupted = true;
                if call.card_state==super::card_design::State::Running {
                    call.card_state=super::card_design::State::Interrupted;
                    call.completeness=super::card_design::Completeness::Unavailable("call ended without a result".into());
                    call.source_available=Some(false);
                }
            }
        }
        self.sealed = true;
        self.closed = true;
        true
    }

    pub(crate) fn clear(&mut self) {
        self.calls.clear();
        self.sealed = false;
        self.closed = false;
    }

    pub(crate) fn anchor_id(&self) -> Option<&str> {
        self.calls.first().map(|call| call.id.as_str())
    }

    pub(crate) fn classic_state_equivalent(&self) -> bool {
        self.calls.iter().all(|call|call.card_state==if call.running {super::card_design::State::Running}
            else if call.failed {super::card_design::State::Failed} else {super::card_design::State::Complete})
    }

    pub(crate) fn snapshot(&self) -> Option<super::card_design::CardSnapshot> {
        use super::card_design::{Body,CardSnapshot,Completeness,State};
        let id=self.anchor_id()?;
        let state=[State::Failed,State::TimedOut,State::Running,State::Background,State::Interrupted,State::Cancelled,State::Unknown,State::Complete]
            .into_iter().find(|state|self.calls.iter().any(|call|call.card_state==*state)).unwrap_or(State::Unknown);
        let completeness=self.calls.iter().find_map(|call|matches!(call.completeness,Completeness::Unavailable(_)).then(||call.completeness.clone()))
            .or_else(||self.calls.iter().any(|call|call.source_available==Some(false)).then(||Completeness::Unavailable("observation output not captured".into())))
            .or_else(||self.calls.iter().find_map(|call|matches!(call.completeness,Completeness::Truncated(_)).then(||call.completeness.clone())))
            .or_else(||self.calls.iter().any(|call|call.completeness==Completeness::Partial).then_some(Completeness::Partial)).unwrap_or(Completeness::Complete);
        let mut native=self.clone();
        for call in &mut native.calls {
            call.source=if call.failed {call.source.lines().find(|line|!line.trim().is_empty())
                .unwrap_or("").chars().take(1024).collect()} else {String::new()};
        }
        Some(CardSnapshot {id:std::sync::Arc::from(id),state,completeness,
            subject:None,move_target:None,metadata:super::execution::Metadata::default(),associated:None,subtype:None,body:Body::Observation(native)})
    }

    pub(crate) fn mapped_body(&self) -> Vec<Line> {
        use super::mapped_text::Segment;
        let mut lines=Vec::new();
        let mut consumed=vec![false;self.calls.len()];
        for (index, first) in self.calls.iter().enumerate() {
            if consumed[index] { continue; }
            let members: Vec<_> = self.calls.iter().enumerate().filter(|(candidate_index,candidate)|
                *candidate_index==index || (first.range.is_some() && matches!(first.action,Action::Read(_))
                    && !first.viewed_image && !candidate.viewed_image && candidate.range.is_some()
                    && candidate.action==first.action)).collect();
            for (member,_) in &members {consumed[*member]=true;}
            let call=members.iter().map(|(_,call)|*call).min_by_key(|call| match call.card_state {
                super::card_design::State::Failed=>0,super::card_design::State::TimedOut=>1,
                super::card_design::State::Running=>2,super::card_design::State::Background=>3,
                super::card_design::State::Interrupted=>4,super::card_design::State::Cancelled=>5,
                super::card_design::State::Unknown=>6,super::card_design::State::Complete=>7,
            }).unwrap();
            let viewed_image=call.viewed_image && call.card_state==super::card_design::State::Complete;
            let verb=if viewed_image {"Viewed Image"} else {call.action.parts().0};
            let color=super::execution::color();
            let verb=if color {format!("{}{verb}\x1b[39m",crate::color256::role(crate::status_style::Role::Working))} else {verb.into()};
            let mut segments=vec![Segment::label(format!("{verb} "))];
            if matches!(call.action,Action::Read(_)) && call.range.is_some() && !viewed_image {
                let ranges=members.iter().filter_map(|(_,call)|call.range).collect();
                segments.push(Segment::source(first.subjects[0].clone()));
                segments.push(Segment::metadata(format!(":{}", range_label(ranges))));
            } else {
                for (i,source) in call.subjects.iter().enumerate() {
                    if i>0 {segments.push(Segment::label(" in "));}
                    segments.push(Segment::source(source.clone()));
                }
            }
            let status=match call.card_state {
                super::card_design::State::Running=>" (running)",super::card_design::State::Failed=>" (failed)",
                super::card_design::State::Cancelled=>" (cancelled)",super::card_design::State::Interrupted=>" (interrupted)",
                super::card_design::State::TimedOut=>" (timed out)",super::card_design::State::Background=>" (background)",
                super::card_design::State::Unknown=>" (outcome unknown)",super::card_design::State::Complete=>"",
            };
            if !status.is_empty() {
                let status=if color {format!("{}{status}\x1b[39m",crate::color256::role(
                    if call.failed {crate::status_style::Role::Interrupted} else {crate::status_style::Role::Working}))} else {status.into()};
                segments.push(Segment::metadata(status));
            }
            if call.failed {
                if let Some(reason) = call.source.lines().find(|line| !line.trim().is_empty()) {
                    segments.push(Segment::metadata(format!("{}{}",crate::glyphs::separator(), crate::paint::safe_output(reason))));
                }
            }
            lines.push(Line::mapped(segments));
        }
        lines
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        if self.calls.is_empty() {
            return Vec::new();
        }
        let active = self.calls.iter().any(|call| call.running);
        let failed = self.calls.iter().any(|call| call.failed);
        let color = super::execution::color();
        let title = if active { "Exploring" } else { "Explored" };
        let mut lines = vec![Line::prefixed(
            if color { crate::palette::styled(title,crate::palette::Style::Key) } else { title.to_string() },
            super::execution::badge(active, failed, None, color),
            "  ",
        )];
        lines.extend(self.mapped_body().into_iter().enumerate().map(|(index,mut line)| {
            line.prefix.first=if index==0 {super::execution::dim(&crate::glyphs::decoration("  ╰ "),color)} else {"    ".into()};
            line.prefix.continuation="    ".into();
            line
        }));
        lines
    }

    pub(crate) fn source(&self) -> String {
        let mut source = String::new();
        for call in &self.calls {
            let mut part = call.action.label();
            if call.viewed_image {
                part = match &call.action {
                    Action::Read(path) => format!("Viewed Image {path}"),
                    _ => part,
                };
            }
            if call.failed {
                part.push_str(" (failed)");
            }
            if !call.source.is_empty() {
                part.push('\n');
                part.push_str(&call.source);
            }
            if !source.is_empty() {
                source.push_str("\n\n");
            }
            push_bounded(&mut source, &part);
            if source.len() >= MAX_GROUP_SOURCE_BYTES {
                break;
            }
        }
        source
    }
}

pub(crate) fn parsed_read_args(step: &Value, path: Option<String>) -> Value {
    let command=step["cmd"].as_str();
    let parsed=command.and_then(sed_read);
    let path=path.or_else(||parsed.as_ref().map(|(path,_)|path.clone()))
        .or_else(||command.map(str::to_owned)).unwrap_or_default();
    let mut args=serde_json::json!({"path":path});
    if let Some((_,(start,end)))=parsed.filter(|(parsed_path,_)|*parsed_path==path) {
        args["offset"]=start.into();args["limit"]=(end-start+1).into();
    } else if let Some(limit)=step["limit"].as_u64().filter(|limit|*limit>0) {
        args["offset"]=step["offset"].as_u64().unwrap_or(1).max(1).into();args["limit"]=limit.into();
    }
    args
}

fn sed_read(command: &str) -> Option<(String,(u64,u64))> {
    if command.len()>16*1024 {return None;}
    let mut words=Vec::new();let mut word=String::new();let mut quote=None;let mut started=false;
    for ch in command.chars() {
        if ch.is_control() || matches!(ch,'$'|'`'|'\\'|'|'|'&'|';'|'<'|'>'|'('|')'|'*'|'?'|'['|']'|'{'|'}'|'~'|'#') {return None;}
        if let Some(open)=quote {if ch==open {quote=None;} else {word.push(ch);} started=true;}
        else if matches!(ch,'\''|'"') {if started {return None;} quote=Some(ch);started=true;}
        else if ch.is_whitespace() {if started {words.push(std::mem::take(&mut word));started=false;}}
        else {word.push(ch);started=true;}
    }
    if quote.is_some() {return None;} if started {words.push(word);}
    let [sed,flag,range,path]=&words[..] else {return None;};
    if sed!="sed" || flag!="-n" || path.is_empty() || path.starts_with('-') {return None;}
    let (start,end)=range.strip_suffix('p')?.split_once(',')?;
    if start.is_empty() || end.is_empty() || !start.bytes().all(|c|c.is_ascii_digit()) || !end.bytes().all(|c|c.is_ascii_digit()) {return None;}
    let (start,end)=(start.parse::<u64>().ok()?,end.parse::<u64>().ok()?);
    (start>0 && end>=start).then(||(path.clone(),(start,end)))
}

fn range_label(mut ranges: Vec<(u64,u64)>) -> String {
    ranges.sort_unstable();
    let mut merged: Vec<(u64,u64)> = Vec::new();
    for (start,end) in ranges {
        if let Some(last) = merged.last_mut().filter(|last| start <= last.1.saturating_add(1)) {
            last.1 = last.1.max(end);
        } else { merged.push((start,end)); }
    }
    let labels: Vec<_> = merged.iter().map(|(start,end)|format!("{start}-{end}")).collect();
    if labels.len() > 3 { format!("{}, {}, …, {}",labels[0],labels[1],labels.last().unwrap()) }
    else { labels.join(",") }
}

fn push_bounded(output: &mut String, value: &str) {
    let remaining = MAX_GROUP_SOURCE_BYTES.saturating_sub(output.len());
    if value.len() <= remaining {
        output.push_str(value);
        return;
    }
    let marker = "\n[Exploration source truncated at 1 MiB]";
    let mut end = remaining.saturating_sub(marker.len()).min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    output.push_str(&value[..end]);
    if remaining >= marker.len() {
        output.push_str(marker);
    }
}

