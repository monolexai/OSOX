use super::draft;
use crate::paint::{cells, truncate_cells};
use crate::palette::{styled, Style};
use crate::status_style::Role;
use std::time::{Duration, Instant};
#[path = "transient.rs"]
mod transient;
#[path = "child.rs"]
mod child;
pub(crate) use child::{Key as ChildKey, Row as ChildRow};
pub(crate) use transient::Outcome;

const STATE_ROWS: usize = 1;
const BOARD_MAX: usize = 8;
const NOTICE_TTL: Duration = Duration::from_secs(4);
const FOOTER_ROWS: usize = 1;

pub(crate) fn overlay_capacity(budget: usize, footer_rows: usize) -> usize {
    budget.saturating_sub(footer_rows.min(FOOTER_ROWS))
}

pub(crate) struct RawPlan {
    separator: usize,
    state: usize,
    height: usize,
}

impl RawPlan {
    pub(crate) fn new(width: usize, budget: usize, footer_count: usize, has_separator: bool) -> Self {
        let footer_rows = budget - overlay_capacity(budget, footer_count);
        let state = usize::from(budget > footer_rows);
        let separator = usize::from(has_separator && width > 0 && budget > state + footer_rows);
        Self { separator, state, height: (separator + state + footer_rows).min(budget) }
    }

    pub(crate) fn height(&self) -> usize { self.height }

    fn footer_start(&self) -> usize { self.separator + self.state }
}

const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const COUNTDOWN: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row(String);

impl Row {
    pub(crate) fn text(&self) -> &str {
        &self.0
    }
}

pub(crate) struct Slot<'a> {
    row: &'a mut Row,
    width: usize,
}

impl Slot<'_> {
    pub(crate) fn set(&mut self, text: &str) {
        self.row.0 = truncate_cells(&crate::paint::safe_row(text), self.width);
    }
}

pub(crate) fn slots<'a>(rows: &'a mut [Row], width: usize) -> Vec<Slot<'a>> {
    rows.iter_mut().map(|row| Slot { row, width }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Live {
    Working,
    Compaction {
        reason: String,
    },
    Retry {
        attempt: u64,
        reason: String,
        until: Option<Instant>,
    },
    BranchSummary,
}

impl Live {
    fn text(&self) -> String {
        match self {
            Self::Working => "Working...".into(),
            Self::Compaction { reason } => {
                if reason == "manual" {
                    "Compacting context".into()
                } else if reason == "overflow" {
                    "Context overflow · auto-compacting".into()
                } else {
                    "Auto-compacting context".into()
                }
            }
            Self::Retry {
                attempt,
                reason,
                until,
            } => {
                let mut text = match until {
                    None => format!("Retry {attempt}"),
                    Some(until) => {
                        let ms = until.saturating_duration_since(Instant::now()).as_millis();
                        format!("Retry {attempt} in {}s", u64::try_from((ms + 999) / 1000).unwrap_or(0))
                    }
                };
                if !reason.is_empty() {
                    text.push_str(&format!("{}{reason}", crate::glyphs::separator()));
                }
                text
            }
            Self::BranchSummary => "Summarizing branch".into(),
        }
    }

    fn next_frame(&self) -> Duration {
        let spinner = crate::settings::spinner_interval();
        match self {
            Self::Retry { .. } => spinner.min(COUNTDOWN),
            _ => spinner,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Queue {
    steer: Vec<String>,
    follow: Vec<String>,
    revision: u64,
}

impl Queue {
    pub(crate) fn accept(&mut self, revision: Option<u64>, steer: Vec<String>, follow: Vec<String>) -> bool {
        if let Some(revision) = revision {
            if revision < self.revision {
                return false;
            }
            self.revision = revision;
        }
        self.steer = steer;
        self.follow = follow;
        true
    }

    pub(crate) fn clear(&mut self) {
        self.steer.clear();
        self.follow.clear();
    }

    pub(crate) fn preview(&mut self, text: &str, follow_up: bool) {
        if follow_up {
            self.follow.push(text.to_string());
        } else {
            self.steer.push(text.to_string());
        }
    }

    pub(crate) fn drop_preview(&mut self, text: &str, follow_up: bool) {
        let list = if follow_up {
            &mut self.follow
        } else {
            &mut self.steer
        };
        if let Some(at) = list.iter().rposition(|item| item == text) {
            list.remove(at);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.steer.is_empty() && self.follow.is_empty()
    }

    fn line(&self, width: usize) -> Option<String> {
        let steer = self.steer.len();
        let follow = self.follow.len();
        if steer + follow == 0 {
            return None;
        }
        let arrow = crate::glyphs::pick("↳", "↳", ">");
        let separator = crate::glyphs::separator();
        let editor = crate::glyphs::pick("Alt+↑", "Alt+↑", "Alt+Up");
        let follow_up = if follow == 1 { "follow-up" } else { "follow-ups" };
        let detail = match (steer, follow) {
            (0, _) => format!("{follow} {follow_up}"),
            (_, 0) => format!("{steer} steering"),
            _ => format!("{steer} steering{separator}{follow} {follow_up}"),
        };
        let hint = format!("{separator}{editor}");
        let mut label = format!("{arrow} {detail}");
        if cells(&label) + cells(&hint) > width {
            label = format!("{arrow} Queue {}", steer + follow);
        }
        let hint = if cells(&label) + cells(&hint) <= width { styled(&hint, Style::Metadata) } else { String::new() };
        Some(format!("{}{hint}", styled(&label, Style::Dim)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Board {
    height: usize,
    rows: Vec<String>,
}

impl Board {
    pub(crate) fn new(height: usize) -> Self {
        Self { height: height.min(BOARD_MAX), rows: Vec::new() }
    }

    pub(crate) fn set_rows(&mut self, rows: Vec<String>) {
        self.rows = rows;
    }

    pub(crate) fn height(&self) -> usize {
        self.height
    }
}

#[derive(Debug)]
struct Notice {
    text: String,
    since: Instant,
    style: Style,
}

#[derive(Debug, Default)]
pub(crate) struct Work {
    board: Option<Board>,
    notice: Option<Notice>,
    notice_forms: Vec<String>,
    transient: transient::Transients,
    live_outcome: Option<Outcome>,
    live: Option<Live>,
    activity: Option<crate::status_style::Line>,
    attention: Option<crate::status_style::Line>,
    nerd_icons: bool,
    task_badge: Option<String>,
    children: child::Rows,
    compact_children: bool,
    agents: Option<AgentCount>,
    task_clocks: std::collections::BTreeMap<ChildKey, child::Clock>,
    projected_task_clock: bool,
    prediction:Option<String>,
    loop_state:Option<(u64,u64,Option<String>)>,
    queue: Queue,
    since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AgentCount {
    pub(crate) running: usize,
    pub(crate) attention: usize,
    pub(crate) total: usize,
}

impl Work {
    fn live_elapsed(&self) -> Duration {
        self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    pub(crate) fn notify(&mut self, message: &str) {
        self.notify_styled(message, Style::Dim);
    }

    pub(crate) fn notify_attention(&mut self, message: &str) {
        self.notify_styled(message, Style::Status(Role::Attention));
    }

    fn notify_styled(&mut self, message: &str, style: Style) {
        let message = message.trim_end();
        if message.is_empty() {self.clear_transients();}
        self.notice_forms.clear();
        self.notice = if message.is_empty() {
            None
        } else {
            Some(Notice { text: message.to_string(), since: Instant::now(), style })
        };
    }

    pub(crate) fn notify_forms(&mut self, message: &str, shorter: Vec<String>) {
        self.notify(message);
        if self.notice.is_some() { self.notice_forms = shorter; }
    }

    fn state_fit(&self, hint: Option<&str>, width: usize) -> Option<String> {
        let room = width.saturating_sub(self.transient.reserve());
        if let Some(state) = self.action_marker(room) {
            return self.transient.decorate(Some(self.with_task_badge(state)), width);
        }
        let gap = crate::glyphs::separator();
        let state = if let Some(notice) = self.notice_entry() {
            let forms = || std::iter::once(notice.text.as_str()).chain(self.notice_forms.iter().map(String::as_str));
            let beside = hint.map(|hint| room.saturating_sub(cells(hint) + cells(gap)));
            let text = beside.and_then(|width| forms().find(|form| cells(form) <= width))
                .or_else(|| forms().find(|form| cells(form) <= room))
                .or_else(|| forms().last())
                .unwrap_or_default();
            Some(styled(text, notice.style))
        } else if let Some(activity) = self.transient.active_text().filter(|_| matches!(self.live(), Some(Live::Working))) {
            let marker = styled(self.working_glyph(), Style::Status(Role::Working));
            Some(format!("{marker} {}", styled(&activity, Style::Dim)))
        } else {
            self.live_marker(room).or_else(|| self.transient.text())
        };
        let text = match (hint, state) {
            (Some(hint), Some(state)) if cells(hint) + cells(gap) + cells(&state) <= room => {
                Some(format!("{}{}{state}", styled(hint, Style::Metadata), styled(gap, Style::Metadata)))
            }
            (Some(hint), None) => Some(styled(hint, Style::Metadata)),
            (_, state) => state,
        };
        self.transient.decorate(text, width)
    }

    pub(crate) fn withdraw(&mut self, message: &str, at: Instant) {
        if self.notice.as_ref().is_some_and(|notice| notice.text == message.trim_end() && notice.since == at) {
            self.notice = None;
        }
    }

    pub(crate) fn notice_said_at(&self) -> Option<Instant> {
        self.notice_entry().map(|notice| notice.since)
    }

    pub(crate) fn notice(&self) -> Option<&str> {
        self.notice_entry().map(|notice| notice.text.as_str())
    }

    fn notice_entry(&self) -> Option<&Notice> {
        self.notice.as_ref().filter(|notice| notice.since.elapsed() < NOTICE_TTL)
    }

    fn working_glyph(&self) -> &'static str {
        if self.nerd_mark() { "\u{ea77}" } else { self.spinner() }
    }

    fn visible_live(&self) -> Option<&Live> {
        self.live().filter(|_| self.since.is_some() && self.live_elapsed() >= transient::REVEAL)
    }

    fn render_live(&self, live: &Live, width: usize) -> String {
        let role = match live {
            Live::Retry { .. } => Role::Attention,
            Live::Compaction { reason } if reason == "overflow" => Role::Attention,
            _ => Role::Working,
        };
        let marker = self.working_glyph();
        let label = live.text();
        let working = matches!(live, Live::Working);
        let detail = if working {
            format!("{}{}s", crate::glyphs::separator(), self.live_elapsed().as_secs())
        } else {
            format!("{}Esc", crate::glyphs::separator())
        };
        let available = width.saturating_sub(cells(marker) + 1);
        let needed = if working { cells(&label) } else { cells(&label).min(6) };
        let detail = if available >= needed + cells(&detail) { detail.as_str() } else { "" };
        let label = truncate_cells(&label, available.saturating_sub(cells(detail)));
        let label_style = if role == Role::Attention { Style::Status(role) } else { Style::Dim };
        let detail_style = if role == Role::Attention { Style::Status(role) } else { Style::Metadata };
        format!("{} {}{}", styled(marker, Style::Status(role)), styled(&label, label_style), styled(detail, detail_style))
    }

    fn action_marker(&self, width: usize) -> Option<String> {
        if let Some(notice) = self.notice_entry().filter(|notice| notice.style == Style::Status(Role::Attention)) {
            return Some(styled(&notice.text, notice.style));
        }
        if let Some(attention) = &self.attention {
            return Some(attention.render());
        }
        self.visible_live()
            .filter(|live| !matches!(live, Live::Working))
            .map(|live| self.render_live(live, width))
    }

    fn with_task_badge(&self, mut line: String) -> String {
        if let Some(badge) = &self.task_badge {
            line.push_str(&styled(&format!("{}{badge}", crate::glyphs::separator()), Style::Dim));
        }
        line
    }

    pub(crate) fn live_marker(&self, width: usize) -> Option<String> {
        self.action_marker(width)
            .or_else(|| self.visible_live().map(|live| self.render_live(live, width)))
            .map(|line| self.with_task_badge(line))
            .or_else(|| self.task_badge.as_ref().map(|badge| styled(badge, Style::Dim)))
    }

    fn state_text_at(&self,width:usize)->Option<String> {self.state_fit(None,width)}

    pub(crate) fn start_transient(&mut self,key:&str,label:&str) {self.transient.start(key,label);}
    pub(crate) fn finish_transient(&mut self,key:&str,outcome:Outcome) {self.transient.finish(key,outcome);}
    pub(crate) fn discard_transient(&mut self,key:&str) {self.transient.discard(key);}
    pub(crate) fn note_live_outcome(&mut self,outcome:Option<Outcome>) {self.live_outcome=outcome;}
    pub(crate) fn finish_live(&mut self,outcome:Option<Outcome>) {
        self.transient.finish("live",outcome.or(self.live_outcome.take()).unwrap_or(Outcome::Unknown));
    }
    pub(crate) fn clear_transients(&mut self) {self.transient.clear();self.live_outcome=None;}

    pub(crate) fn activity_line(&self) -> Option<&crate::status_style::Line> {
        self.activity.as_ref()
    }

    pub(crate) fn set_attention(&mut self, attention: Option<crate::status_style::Line>) -> bool {
        if self.attention == attention { return false; }
        self.attention = attention;
        true
    }

    pub(crate) fn set_activity(&mut self, activity: Option<crate::status_style::Line>) -> bool {
        if self.activity == activity { return false; }
        self.activity = activity;
        true
    }

    pub(crate) fn set_status_icons(&mut self, nerd: bool) -> bool {
        if self.nerd_icons == nerd { return false; }
        self.nerd_icons = nerd;
        true
    }
    pub(crate) fn set_task_badge(&mut self, badge:Option<String>) {self.task_badge=badge;}
    pub(crate) fn clear_task_state(&mut self) {
        self.clear_task_projection();self.task_clocks.clear();
    }
    pub(crate) fn clear_task_projection(&mut self) {
        self.children=child::Rows::default();self.task_badge=None;self.projected_task_clock=false;
    }
    pub(crate) fn copy_task_projection(&mut self,source:&Self) {
        self.children=source.children.clone();
        self.projected_task_clock=source.task_clocks.values().any(child::Clock::running);
        self.task_badge.clone_from(&source.task_badge);
    }
    pub(crate) fn set_children(&mut self, rows: Vec<ChildRow>) {
        self.children.replace(rows);
    }
    pub(crate) fn child_rows(&self) -> &[ChildRow] { self.children.rows() }
    pub(crate) fn selected_child_key(&self)->Option<&ChildKey> {self.children.selected()}
    pub(crate) fn retain_task_state(&mut self,before:&Self,keys:&std::collections::BTreeSet<ChildKey>) {
        let incoming=self.children.rows().to_vec();
        self.children=before.children.clone();
        self.children.replace(incoming);
        for (key,clock) in &before.task_clocks {
            if !keys.contains(key) {continue;}
            if let Some(current)=self.task_clocks.get_mut(key) {current.retain_before(clock);}
            else {self.task_clocks.insert(key.clone(),clock.clone());}
        }
    }
    pub(crate) fn select_child(&mut self, key: &ChildKey) -> bool { self.children.select(key) }
    pub(crate) fn selected_child_target(&self) -> Option<&crate::sidebar::SessionId> { self.children.target() }
    pub(crate) fn observe_task_clock(&mut self, key: ChildKey, running: bool, recorded_age_ms: Option<u64>, initial_age_ms:Option<u64>, duration_ms: Option<u64>) {
        self.task_clocks.retain(|old,_|old.task_id!=key.task_id||old==&key);
        if let Some(clock)=self.task_clocks.get_mut(&key) {
            if running {clock.observe_recorded_age(recorded_age_ms);}
            else {clock.settle(duration_ms.or(recorded_age_ms));}
        } else if let Some(age)=if running {initial_age_ms.or(recorded_age_ms)} else {duration_ms.or(recorded_age_ms)} {
            self.task_clocks.insert(key,child::Clock::new(age,running,recorded_age_ms));
        }
    }
    pub(crate) fn set_compact_children(&mut self, compact: bool) { self.compact_children = compact; }
    pub(crate) fn task_age_ms(&self,key:&ChildKey)->Option<u64> {self.task_clocks.get(key).map(child::Clock::milliseconds)}
    pub(crate) fn set_agents(&mut self, agents: Option<AgentCount>) -> bool {
        if self.agents == agents { return false; }
        self.agents = agents;
        true
    }
    fn agents_line(&self, count: AgentCount) -> String {
        let AgentCount {running,attention,total}=count;
        let sep=crate::glyphs::separator();
        let lead=crate::glyphs::pick("↳","↳",">");
        let hint=if self.compact_children {format!("{sep}] Agents")}else{String::new()};
        let summary=if attention>0 {
            format!("  {lead} {attention} agent{} you{sep}/tasks{sep}{total} total{hint}", if attention==1 {" needs"}else{"s need"})
        } else if running>0 {
            format!("  {lead} {running} agent{} running{sep}{total} total{hint}", if running==1 {""}else{"s"})
        } else {
            format!("  {lead} {total} child agent{}{hint}", if total==1 {""}else{"s"})
        };
        styled(&summary, if attention > 0 { Style::Status(Role::Attention) } else { Style::Dim })
    }
    fn child_lines(&self) -> Vec<String> {
        if let Some(count)=self.agents {
            return if count.running+count.attention>0 {vec![self.agents_line(count)]} else {Vec::new()};
        }
        let rows=self.children.rows();
        if rows.is_empty() { return Vec::new(); }
        if self.compact_children {
            return vec![self.agents_line(AgentCount {
                running: rows.iter().filter(|row|row.running).count(),
                attention: rows.iter().filter(|row|row.needs_attention || row.failed).count(),
                total: rows.len(),
            })];
        }
        let rows: Vec<_> = rows.iter().filter(|row| !row.completed).collect();
        let selected=self.children.selected();
        let start=selected.and_then(|key|rows.iter().position(|row|&row.key==key))
            .map_or(0,|at|at.saturating_sub(BOARD_MAX-2));
        let visible=if rows.len()>BOARD_MAX {BOARD_MAX-1} else {BOARD_MAX};
        let mut lines=rows.iter().skip(start).take(visible).map(|row| {
            let style = if row.needs_attention || row.failed { Style::Status(Role::Attention) } else { Style::Dim };
            if selected == Some(&row.key) {
                format!("{}{text}", styled("> ", Style::Accent), text = styled(row.text.trim_start(), style))
            } else {
                styled(&row.text, style)
            }
        }).collect::<Vec<_>>();
        let hidden=rows.len().saturating_sub(lines.len());
        if hidden>0 {lines.push(styled(&format!("  {} {hidden} more child tasks",crate::glyphs::pick("↳","↳",">")), Style::Metadata));}
        lines
    }
    pub(crate) fn set_prediction(&mut self,text:Option<String>) {self.prediction=text;}
    pub(crate) fn take_prediction(&mut self)->Option<String> {self.prediction.take()}
    pub(crate) fn set_loop_state(&mut self,value:&serde_json::Value,generation:u64)->bool {
        if value["sessionGeneration"].as_u64()!=Some(generation){return false;}
        let Some(revision)=value["revision"].as_u64() else{return false;};
        if self.loop_state.as_ref().is_some_and(|(old_generation,old_revision,_)|*old_generation==generation&&*old_revision>=revision){return false;}
        let row=if value["active"]==true {
            let mut text=format!("Loop: {}",value["iterations"].as_u64().unwrap_or(0));
            if let Some(count)=value["count"].as_u64(){text.push_str(&format!("/{count}"));}
            text.push_str(" continuations");
            if let Some(seconds)=value["durationSeconds"].as_u64(){text.push_str(&format!("; {seconds}s limit"));}
            if let Some(mode)=value["condition"]["mode"].as_str().filter(|mode|matches!(*mode,"while"|"until")){
                let command=value["condition"]["command"].as_str().unwrap_or("").chars()
                    .map(|character|if character.is_control(){' '}else{character}).take(120).collect::<String>();
                text.push_str(&format!("; {mode} {command}"));
            }
            text.push_str("; /loop stop");Some(text)
        }else{None};
        self.loop_state=Some((generation,revision,row));
        true
    }
    pub(crate) fn clear_loop_state(&mut self) {self.loop_state=None;}
    fn loop_row(&self)->Option<&String> {self.loop_state.as_ref().and_then(|(_,_,row)|row.as_ref())}

    pub(crate) fn set_board(&mut self, board: Option<Board>) {
        self.board = board;
    }

    pub(crate) fn board(&self) -> Option<&Board> {
        self.board.as_ref()
    }

    pub(crate) fn set_live(&mut self, live: Option<Live>) {
        if live.is_none() {
            self.since = None;
            self.transient.discard("live");self.live_outcome=None;
        } else if self.since.is_none() || self.live.as_ref().map(std::mem::discriminant)!=live.as_ref().map(std::mem::discriminant) {
            self.since = Some(Instant::now());
            self.transient.discard("live");self.live_outcome=None;
            let label=match live.as_ref().expect("live state") {Live::Working=>"Work",Live::Compaction {..}=>"Compaction",
                Live::Retry {..}=>"Retry",Live::BranchSummary=>"Branch summary"};
            self.transient.start("live",label);
        }
        self.live = live;
    }

    pub(crate) fn live(&self) -> Option<&Live> {
        self.live.as_ref()
    }

    pub(crate) fn is_live(&self) -> bool {
        self.live.is_some()
    }

    pub(crate) fn queue_mut(&mut self) -> &mut Queue {
        &mut self.queue
    }

    fn spinner(&self) -> &'static str {
        let elapsed = self.live_elapsed();
        let interval = crate::settings::spinner_interval().as_millis().max(1);
        let step = usize::try_from(elapsed.as_millis() / interval).unwrap_or(0);
        if crate::glyphs::ascii(){crate::glyphs::ascii_spinner(step)}else{SPINNER_FRAMES[step % SPINNER_FRAMES.len()]}
    }

    fn nerd_mark(&self)->bool {crate::glyphs::mode()==crate::glyphs::Mode::Nerd||self.nerd_icons&&!crate::glyphs::ascii()}

    pub(crate) fn view(&self, input: &Input<'_>, width: usize, budget: usize) -> View {
        View::compose(self, input, width, budget)
    }

    pub(crate) fn expire_notice(&mut self) -> bool {
        if self.notice.as_ref().is_some_and(|notice| notice.since.elapsed() >= NOTICE_TTL) {
            self.notice = None;
            self.notice_forms.clear();
            return true;
        }
        false
    }

    pub(crate) fn cadence_frame(&self) -> Option<Duration> {
        let live = self.live.as_ref().and_then(|live| {
            if let Some(left)=self.since.and_then(|_|transient::REVEAL.checked_sub(self.live_elapsed())).filter(|left|!left.is_zero()) {
                return Some(left);
            }
            if self.nerd_mark() {
                matches!(live, Live::Working | Live::Retry { .. }).then_some(COUNTDOWN)
            } else { Some(live.next_frame()) }
        });
        let tasks=(self.projected_task_clock||self.task_clocks.values().any(child::Clock::running)).then_some(Duration::from_secs(1));
        [live,self.transient.next_frame(),tasks].into_iter().flatten().min()
    }

    pub(crate) fn next_frame(&self) -> Option<Duration> {
        let expiry = self
            .notice
            .as_ref()
            .and_then(|notice| NOTICE_TTL.checked_sub(notice.since.elapsed()))
            .filter(|left| !left.is_zero());
        [expiry, self.cadence_frame()].into_iter().flatten().min()
    }

    pub(crate) fn state_rows(&self, width: usize, include_live: bool) -> Vec<String> {
        let mut rows = Vec::new();
        if let Some(board) = &self.board {
            rows.extend(board.rows.iter().take(board.height).cloned());
        }
        if let Some(queue) = self.queue.line(width) {
            rows.push(queue);
        }
        if include_live {
            if let Some(marker)=self.state_text_at(width) {rows.push(marker);}
        } else if let Some(notice) = self.notice_entry() {
            rows.push(styled(&notice.text, notice.style));
        }
        if include_live {rows.extend(self.loop_row().into_iter().map(|line| styled(line, Style::Dim)).chain(self.child_lines()));}
        rows.into_iter()
            .map(|row| {
                let mut clean = Row::default();
                Slot { row: &mut clean, width }.set(&row);
                clean.0
            })
            .collect()
    }
}

pub(crate) struct Input<'a> {
    pub(crate) separator: Option<String>,
    pub(crate) draft: &'a str,
    pub(crate) cursor: usize,
    pub(crate) placeholder: Option<&'a str>,
    pub(crate) palette: Option<Vec<String>>,
    pub(crate) footer: Footer,
    pub(crate) context_gauge: Option<ContextGauge>,
    pub(crate) overlay: Option<Vec<String>>,
    pub(crate) bordered: bool,
    pub(crate) runtime_row: bool,
    pub(crate) raw: bool,
    pub(crate) marks: &'a [crate::composer_notes::Mark],
    pub(crate) note: Option<&'a str>,
}

#[derive(Clone, Default)]
pub(crate) struct Footer {
    pub(crate) rows: Vec<String>,
    pub(crate) composer: Option<ComposerStatus>,
}

#[derive(Clone)]
pub(crate) struct ComposerStatus {
    pub(crate) top: String,
    pub(crate) below: String,
    pub(crate) band: String,
}

pub(crate) struct ContextGauge {
    pub(crate) usage: super::context::ContextUsage,
    pub(crate) footer: Footer,
}

pub(crate) struct View {
    pub(crate) areas: Areas,
    pub(crate) rows: Vec<Row>,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) height: usize,
    pub(crate) composer_rows: Vec<usize>,
    pub(crate) footer_rows: Vec<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Areas {
    pub(crate) board: (usize,usize),
    pub(crate) draft: (usize,usize),
    pub(crate) footer: (usize,usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cursor {
    pub(crate) row: usize,
    pub(crate) col: usize,
}

struct Plan {
    separator: usize,
    board: usize,
    state: usize,
    children: usize,
    queue: usize,
    draft: usize,
    palette: usize,
    prediction: usize,
    note: usize,
    footer: usize,
    borders: usize,
}

impl Plan {
    fn height(&self) -> usize {
        self.separator + self.board + self.state + self.children + self.queue + self.draft + self.palette + self.prediction + self.note + self.footer + self.borders
    }

    fn fit(&mut self, budget: usize, footer_max: usize) {
        self.note=self.note.saturating_sub(self.height().saturating_sub(budget));
        self.prediction=self.prediction.saturating_sub(self.height().saturating_sub(budget));
        for step in 0..8 {
            if self.height() <= budget {
                return;
            }
            let over = self.height() - budget;
            match step {
                0 => self.separator = self.separator.saturating_sub(over),
                1 => self.palette = self.palette.saturating_sub(over),
                2 => self.queue = self.queue.saturating_sub(over),
                3 => self.board = self.board.saturating_sub(over),
                4 => self.children = self.children.saturating_sub(over),
                5 => self.draft = self.draft.saturating_sub(over).max(1),
                6 => self.state = self.state.saturating_sub(over),
                _ => self.borders = self.borders.saturating_sub(over),
            }
        }
        if self.height() > budget {
            self.draft = 1;
            self.separator = 0;
            self.board = 0;
            self.state = 0;
            self.children = 0;
            self.queue = 0;
            self.palette = 0;
            self.prediction = 0;
            self.note = 0;
            self.borders = 0;
            self.footer = budget.saturating_sub(self.draft).min(footer_max);
        }
    }
}

impl View {
    fn compose(work: &Work, input: &Input<'_>, width: usize, budget: usize) -> Self {
        if !input.bordered&&crate::composer_style::current().is_some() {
            return crate::composer_style::preview(None,||Self::compose(work,input,width,budget));
        }
        let footer_rows = budget - overlay_capacity(budget, input.footer.rows.len());
        if let Some(overlay) = input.overlay.as_ref() {
            let height = overlay.len().saturating_add(footer_rows).min(budget);
            let mut rows = vec![Row::default(); height];
            let overlay_rows = height.saturating_sub(footer_rows);
            for (slot, line) in slots(&mut rows[..overlay_rows], width)
                .iter_mut()
                .zip(overlay.iter())
            {
                slot.set(line);
            }
            for (slot, line) in slots(&mut rows[overlay_rows..], width)
                .iter_mut()
                .zip(input.footer.rows.iter())
            {
                slot.set(line);
            }
            return Self {
                areas: Areas { footer:(overlay_rows,height-overlay_rows),..Default::default() },
                rows,
                cursor: None,
                height,
                composer_rows: Vec::new(),
                footer_rows: (overlay_rows..height).collect(),
            };
        }

        if input.raw {
            let plan = RawPlan::new(width, budget, input.footer.rows.len(), input.separator.is_some());
            let RawPlan { separator, state, height } = plan;
            let mut rows = vec![Row::default(); height];
            if separator > 0 {
                slots(&mut rows[..1], width)[0].set(input.separator.as_deref().unwrap_or_default());
            }
            if state > 0 {
                let text = work
                    .state_text_at(width)
                    .or_else(|| input.placeholder.map(|hint| styled(hint, Style::Metadata)))
                    .unwrap_or_default();
                if let Some(slot) = slots(&mut rows[separator..separator + state], width).first_mut() {
                    slot.set(&text);
                }
            }
            let footer_start = plan.footer_start();
            for (slot, line) in slots(&mut rows[footer_start..], width)
                .iter_mut()
                .zip(input.footer.rows.iter())
            {
                slot.set(line);
            }
            return Self {
                areas: Areas { footer: (footer_start, height - footer_start), ..Default::default() },
                rows,
                cursor: None,
                height,
                composer_rows: Vec::new(),
                footer_rows: (footer_start..height).collect(),
            };
        }

        let layout = draft::layout_marked(input.draft, width, input.marks);
        let composer=crate::composer_style::chrome();
        let caret = layout.caret(input.cursor);
        let end_caret=caret.row==layout.len().saturating_sub(1);
        let top_cap = if input.bordered && composer.is_none() { composer_half_cap(width, true) } else { None };
        let top_chrome = if input.bordered && composer.is_some() {
            crate::composer_style::top_rows()
        } else {
            usize::from(top_cap.is_some())
        };
        let bottom_chrome=if input.bordered {crate::composer_style::bottom_rows(end_caret)}else{0};
        let gap=if input.bordered {crate::composer_style::gap()}else{0};
        let seat=if input.bordered {crate::composer_style::seat()}else{lib_presentation::composer::StatusSeat::Legacy};
        let status_on_top=input.bordered&&(seat==lib_presentation::composer::StatusSeat::OnRule||crate::composer_style::band());
        let status_above=seat==lib_presentation::composer::StatusSeat::Above&&!status_on_top;
        let footer_count=if status_on_top {0}else{footer_rows};
        let cursor;
        let draft_cap = draft::max_rows(budget);
        let gauge = input.context_gauge.as_ref()
            .and_then(|gauge| gauge.usage.render(width).map(|line| (line, &gauge.footer)));
        let mut plan = Plan {
            separator: usize::from(width > 0 && (input.separator.is_some() || gauge.is_some())),
            board: work.board.as_ref().map_or(0, Board::height),
            state: if input.runtime_row { STATE_ROWS } else { 0 },
            children: work.child_lines().len()+usize::from(work.loop_row().is_some()),
            queue: usize::from(!work.queue.is_empty()),
            draft: layout.len().min(draft_cap).max(composer.as_ref().map_or(1,|chrome|usize::from(chrome.min_rows))),
            palette: input.palette.as_ref().map_or(0, Vec::len),
            prediction: usize::from(input.draft.is_empty()&&work.prediction.is_some()),
            note: usize::from(input.note.is_some()),
            footer: footer_count,
            borders: top_chrome+bottom_chrome+gap,
        };
        plan.fit(budget, footer_count);
        let gauge = gauge.as_ref().filter(|_| plan.separator > 0);
        let footer = gauge.map_or(&input.footer, |(_, footer)| *footer);
        let first = footer.rows.first().map(String::as_str).unwrap_or_default();
        let status = if crate::composer_style::band() {
            footer.composer.as_ref().map_or(first.trim(), |parts| parts.band.as_str())
        } else if seat == lib_presentation::composer::StatusSeat::Split {
            footer.composer.as_ref().map_or(first, |parts| parts.top.as_str())
        } else {
            first
        };
        let height = plan.height().min(budget);
        let mut rows = vec![Row::default(); height];
        let mut at = 0;
        let mut areas = Areas::default();
        let mut composer_rows = Vec::new();
        let mut footer_rows = Vec::new();

        if plan.separator > 0 {
            let line = gauge.map(|(line, _)| line.as_str()).or(input.separator.as_deref());
            slots(&mut rows[..1], width)[0].set(line.unwrap_or_default());
            at = 1;
        }

        if plan.queue > 0 && at < height {
            if let Some(line) = work.queue.line(width) {
                slots(&mut rows[at..at + 1], width)[0].set(&line);
            }
            at += 1;
        }

        if plan.board > 0 {
            let end = (at + plan.board).min(height);
            areas.board = (at,end-at);
            let mut zone = slots(&mut rows[at..end], width);
            if let Some(board) = &work.board {
                for (slot, line) in zone.iter_mut().zip(board.rows.iter()) {
                    slot.set(line);
                }
            }
            at = end;
        }

        if plan.state > 0 {
            let end = (at + plan.state).min(height);
            if let Some(slot) = slots(&mut rows[at..end], width).first_mut() {
                let hint=input.placeholder.filter(|_|input.draft.is_empty()&&composer.as_ref().is_none_or(|chrome|chrome.hints));
                if let Some(text)=work.state_fit(hint,width) {slot.set(&text);}
            }
            at = end;
        }

        if plan.children > 0 {
            let end=(at+plan.children).min(height);
            for (slot,line) in slots(&mut rows[at..end],width).iter_mut().zip(work.loop_row().into_iter().map(|line| styled(line, Style::Dim)).chain(work.child_lines())) {slot.set(&line);}
            at=end;
        }

        if status_above&&plan.footer>0 {
            let end=(at+plan.footer).min(height);
            areas.footer=(at,end-at);
            for (offset,(slot,line)) in slots(&mut rows[at..end],width).iter_mut().zip(footer.rows.iter()).enumerate() {slot.set(line);footer_rows.push(at+offset);}
            at=end;
        }
        let painted_top=top_chrome.min(plan.borders);
        let painted_bottom=bottom_chrome.min(plan.borders.saturating_sub(painted_top));
        let painted_gap=gap.min(plan.borders.saturating_sub(painted_top+painted_bottom));
        if painted_top > 0 && at < height {
            if let Some(border) = crate::composer_style::top_row(width, status) {
                slots(&mut rows[at..at + 1], width)[0].set(&border);
                if status_on_top { footer_rows.push(at); areas.footer = (at, 1); }
                else { composer_rows.push(at); }
            } else if status_on_top {
                footer_rows.push(at);
                areas.footer = (at, 1);
            } else if let Some(cap) = top_cap {
                slots(&mut rows[at..at + 1], width)[0].set(&cap);
            } else {
                composer_rows.push(at);
            }
            at += 1;
        }
        {
            let zone_start = at;
            let end = (at + plan.draft).min(height);
            areas.draft = (at,end-at);
            composer_rows.extend(at..end);
            let (start, draft_rows) = layout.visible(plan.draft, caret);
            let mut zone = slots(&mut rows[at..end], width);
            for (index,(slot, line)) in zone.iter_mut().zip(draft_rows.iter()).enumerate() {
                slot.set(&crate::composer_style::frame_row(line.clone(),width,index+1==plan.draft,caret.row==start+index));
            }
            if crate::composer_style::right_cells()>0||crate::composer_style::extended() {
                let empty=crate::composer_style::finish_row(crate::composer_style::continuation(layout.origin()),width);
                for (index,slot) in zone.iter_mut().enumerate().skip(draft_rows.len()) {slot.set(&crate::composer_style::frame_row(empty.clone(),width,index+1==plan.draft,false));}
            }
            cursor = Some(Cursor {
                row: zone_start + (caret.row - start),
                col: caret.col,
            });
            at = end;
        }
        if painted_bottom > 0 && at < height {
            if let Some(border) = crate::composer_style::bottom_row(width) {
                slots(&mut rows[at..at + 1], width)[0].set(&border);
                composer_rows.push(at);
            } else if let Some(cap) = composer_half_cap(width, false) {
                slots(&mut rows[at..at + 1], width)[0].set(&cap);
            } else {
                composer_rows.push(at);
            }
            at += 1;
        }
        at=(at+painted_gap).min(height);
        if plan.prediction>0&&at<height {
            slots(&mut rows[at..at+1],width)[0].set(&format!("Tab / Right to use: {}",work.prediction.as_deref().unwrap_or("")));
            at+=1;
        }
        if plan.note>0&&at<height {
            let pad=" ".repeat(layout.origin());
            let note=kept_end(input.note.unwrap_or_default(),width.saturating_sub(layout.origin()));
            slots(&mut rows[at..at+1],width)[0].set(&styled(&format!("{pad}{note}"),Style::Metadata));
            at+=1;
        }
        if plan.palette > 0 {
            let end = (at + plan.palette).min(height);
            let mut zone = slots(&mut rows[at..end], width);
            if let Some(lines) = input.palette.as_ref() {
                for (slot, line) in zone.iter_mut().zip(lines.iter()) {
                    slot.set(line);
                }
            }
            at = end;
        }
        if plan.footer > 0 && !status_above {
            let end = (at + plan.footer).min(height);
            areas.footer = (at,end-at);
            let mut zone = slots(&mut rows[at..end], width);
            for (offset, (slot, line)) in zone.iter_mut().zip(footer.rows.iter()).enumerate() {
                let line = if seat == lib_presentation::composer::StatusSeat::Split {
                    footer.composer.as_ref().map_or(line.as_str(), |parts| parts.below.as_str())
                } else {
                    line
                };
                slot.set(line);
                footer_rows.push(at + offset);
            }
        }

        Self {
            areas,
            rows,
            cursor,
            height,
            composer_rows,
            footer_rows,
        }
    }

}

fn kept_end(note: &str, room: usize) -> String {
    match note.rfind("   _ ") {
        Some(at) if cells(note) > room => {
            let end = &note[at..];
            format!("{}…{end}", truncate_cells(&note[..at], room.saturating_sub(cells(end) + 1)))
        }
        _ => note.to_string(),
    }
}

fn composer_half_cap(width: usize, top: bool) -> Option<String> {
    if width == 0 || !crate::palette::colour_allowed() || crate::glyphs::ascii() {
        return None;
    }
    let bg = crate::theme::composer_background();
    if bg == crate::theme::Colour::Default {
        return None;
    }
    let ink = crate::palette::foreground(bg);
    if ink.is_empty() {
        return None;
    }
    let glyph = if top { "▄" } else { "▀" };
    Some(format!(
        "{}{ink}{}{}",
        crate::palette::RESET,
        glyph.repeat(width),
        crate::palette::RESET
    ))
}

