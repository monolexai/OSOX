use std::{collections::{BTreeMap,VecDeque},time::{Duration,Instant}};
use crate::palette::{styled, Style};
use crate::status_style::Role;

pub(super) const REVEAL:Duration=Duration::from_millis(150);
const SUCCESS:Duration=Duration::from_millis(1500);
const FAILURE:Duration=Duration::from_secs(10);
const CAPACITY:usize=32;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Outcome { Success, Failure, Interrupted, Cancelled, Aborted, Truncated, Unknown }
impl Outcome {
    fn ttl(self)->Duration {if self==Self::Failure {FAILURE} else {SUCCESS}}
    fn word(self)->&'static str {match self {Self::Success=>"completed",Self::Failure=>"failed",
        Self::Interrupted=>"interrupted",Self::Cancelled=>"cancelled",Self::Aborted=>"aborted",
        Self::Truncated=>"truncated",Self::Unknown=>"settled · outcome unknown"}}
}
#[derive(Debug)]
struct Active {label:String,since:Instant,pending:u16,ambiguous:bool}
impl Active {
    fn text(&self) -> String {
        if self.label.starts_with("Running ") { format!("{} · {}s", self.label, self.since.elapsed().as_secs()) }
        else { format!("{}... ({}s)", self.label, self.since.elapsed().as_secs()) }
    }
}
#[derive(Debug)]
struct Settled {label:String,outcome:Outcome,at:Instant,count:usize}
#[derive(Debug,Default)]
pub(super) struct Transients {active:BTreeMap<String,Active>,settled:VecDeque<Settled>}

impl Transients {
    pub(super) fn start(&mut self,key:&str,label:&str) {
        self.prune();
        if let Some(active)=self.active.get_mut(key) {
            active.pending=active.pending.saturating_add(1);active.ambiguous=true;return;
        }
        let label=label.chars().filter(|character|!character.is_control()).take(160).collect::<String>();
        if label.is_empty() {return;}
        self.active.insert(key.into(),Active {label,since:Instant::now(),pending:1,ambiguous:false});
    }
    pub(super) fn finish(&mut self,key:&str,outcome:Outcome) {
        self.prune();
        if let Some(active)=self.active.get_mut(key).filter(|active|active.pending>1) {active.pending-=1;return;}
        let Some(active)=self.active.remove(key) else{return;};
        if active.ambiguous||active.since.elapsed()<REVEAL {return;}
        if self.settled.len()>=CAPACITY {
            if let Some(at)=self.settled.iter().position(|entry|entry.outcome!=Outcome::Failure) {self.settled.remove(at);}
            else {
                if outcome==Outcome::Failure {
                    let last=self.settled.back_mut().expect("full settled window");
                    last.label=active.label;last.count=last.count.saturating_add(1);last.at=Instant::now();
                }
                return;
            }
        }
        self.settled.push_back(Settled {label:active.label,outcome,at:Instant::now(),count:1});
    }
    pub(super) fn discard(&mut self,key:&str) {self.active.remove(key);}
    pub(super) fn clear(&mut self) {self.active.clear();self.settled.clear();}
    fn prune(&mut self) {self.settled.retain(|entry|entry.at.elapsed()<entry.outcome.ttl());}
    fn fresh(&self)->impl DoubleEndedIterator<Item=&Settled> {self.settled.iter().filter(|entry|entry.at.elapsed()<entry.outcome.ttl())}
    pub(super) fn active_text(&self)->Option<String> {
        self.active.iter().filter(|(key,entry)|key.as_str()!="live"&&!entry.ambiguous&&entry.since.elapsed()>=REVEAL)
            .max_by_key(|(_,entry)|entry.since).map(|(_,entry)|entry.text())
    }
    pub(super) fn text(&self)->Option<String> {
        let settled=self.fresh().rev().find(|entry|entry.outcome==Outcome::Failure).or_else(||self.fresh().next_back());
        settled.map(|entry| {
            let style = if entry.outcome == Outcome::Failure { Style::Status(Role::Attention) } else { Style::Dim };
            styled(&format!("{} {}", entry.label, entry.outcome.word()), style)
        })
            .or_else(||self.active.values().filter(|entry|!entry.ambiguous&&entry.since.elapsed()>=REVEAL)
                .max_by_key(|entry|entry.since).map(|entry| styled(&entry.text(), Style::Dim)))
    }
    fn failures(&self)->usize {
        self.fresh().filter(|entry|entry.outcome==Outcome::Failure)
            .map(|entry|entry.count).fold(0usize,usize::saturating_add)
    }
    pub(super) fn reserve(&self)->usize {
        match self.failures() {0=>0,failures=>crate::paint::cells(&format!("+{failures}!"))+3}
    }
    pub(super) fn decorate(&self,base:Option<String>,width:usize)->Option<String> {
        let failures=self.failures();
        if failures==0 {return base;}
        let warning = Style::Status(Role::Attention);
        let marker = styled(&format!("+{failures}!"), warning);
        if width<crate::paint::cells(&marker) {
            return Some(if width==0 {String::new()}else{styled("!", warning)});
        }
        let Some(base)=base else {return Some(marker);};
        if crate::paint::cells(&base)+3+crate::paint::cells(&marker)<=width {
            return Some(format!("{base}{}{marker}", styled(" · ", Style::Metadata)));
        }
        let room=width.saturating_sub(crate::paint::cells(&marker)+1);
        if room==0 {Some(marker)}else {Some(format!("{} {marker}",crate::paint::truncate_cells(&base,room)))}
    }
    pub(super) fn next_frame(&self)->Option<Duration> {
        self.active.values().filter(|entry|!entry.ambiguous).map(|entry| {
            let elapsed=entry.since.elapsed();
            REVEAL.checked_sub(elapsed).unwrap_or_else(||Duration::from_millis(1000-(elapsed.as_millis()%1000) as u64))
        })
            .chain(self.fresh().filter_map(|entry|entry.outcome.ttl().checked_sub(entry.at.elapsed())))
            .filter(|left|!left.is_zero()).min()
    }
}
