use super::*;
use crate::sidebar::runtimes::Runtimes;
use crate::sidebar::SessionId;
use crate::terminal_source::{RecentSession, RecentSessions, SaidSession, SaidSessions, RECENT_MAX};

pub(super) const RESUME_AI_SESSION: &str = "Resume AI session…";

pub(super) const SESSIONS: &str = "Sessions…";

const RESUME_ROWS: u16 = 12;

const RESUME_TITLE: &str = "Resume AI session";
const SESSIONS_TITLE: &str = "Sessions";
const CLOSED_TITLE: &str = "Recently closed";

const CLOSED_ROWS: usize = 5;

const NO_RESUMABLE: &str = "No resumable sessions in the corpus.";
const SESSIONS_PICKER_SCOPE: &str = "recent-sessions-picker";
const RESUME_PICKER_SCOPE: &str = "recent-resume-picker";
const CLOSED_PICKER_SCOPE: &str = "recent-closed-picker";
const NO_SESSIONS: &str = "No recent sessions.";
const NO_CLOSED: &str = "No recently closed sessions.";

const READING: &str = "Reading the recent sessions…";
const STILL_READING: &str = "The recent sessions are still being read; ask again once they are shown";

const NAME_ONE: &str = "say which session: /sidebar resume-session <provider/flavor:id>";

pub(super) const MORE_NAMED: &str = "/sidebar more-named";
const IN_WHAT_WAS_SAID: &str = "In what was said";
const NAMED_ROWS: usize = 5;
const SAID_ROWS: u16 = 20;
const SAID_WAIT: Duration = Duration::from_secs(1);
const SAID_SOON: Duration = Duration::from_secs(1);
const SAID_AGAIN: Duration = Duration::from_secs(3);
const SAID_LEAD: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum List {
    Resume,
    Sessions,
    Closed,
}

impl List {
    fn title(self) -> &'static str {
        match self {
            Self::Resume => RESUME_TITLE,
            Self::Sessions => SESSIONS_TITLE,
            Self::Closed => CLOSED_TITLE,
        }
    }

    fn limit(self) -> u16 {
        match self {
            Self::Resume => RESUME_ROWS,
            Self::Sessions | Self::Closed => RECENT_MAX,
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::Resume => "resume-ai",
            Self::Sessions => "sessions",
            Self::Closed => "closed",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Resume => RESUME_PICKER_SCOPE,
            Self::Sessions => SESSIONS_PICKER_SCOPE,
            Self::Closed => CLOSED_PICKER_SCOPE,
        }
    }

    fn none_of(self, label: &str) -> String {
        match self {
            Self::Resume => format!("No resumable {label} sessions."),
            Self::Sessions => format!("No recent {label} sessions."),
            Self::Closed => format!("No recently closed {label} sessions."),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    id: String,
    label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reading {
    list: List,
    scope: Option<Scope>,
    request_id: u64,
    more: bool,
    search: Option<String>,
}

struct Updating {
    request_id: u64,
    list: List,
    scope: Option<Scope>,
    recent: RecentSessions,
    pending: bool,
    query: String,
    found: Option<RecentSessions>,
    said: Said,
}

#[derive(Default)]
struct Said {
    found: Option<SaidSessions>,
    asked: Option<Instant>,
    more: bool,
    again: Option<Instant>,
    all_named: bool,
    shown: bool,
}

#[derive(Default)]
pub(super) struct Recent {
    reading: Option<Reading>,
    updating: Option<Updating>,
    next_request_id: u64,
    reopening: bool,
}

impl Recent {
    pub(super) fn owes_a_reply(&self) -> bool {
        self.reading.is_some() || self.updating.as_ref().is_some_and(|updating| updating.pending
            || updating.said.asked.is_some() || updating.said.again.is_some())
    }
}

pub(super) fn age(last_at: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) -> String {
    let ms = (now - last_at).num_milliseconds();
    if ms < 0 {
        return String::new();
    }
    let minutes = ms / 60_000;
    if minutes < 1 {
        return "now".to_owned();
    }
    if minutes < 60 {
        return format!("{minutes}m");
    }
    let hours = minutes / 60;
    if hours < 48 {
        return format!("{hours}h");
    }
    format!("{}d", hours / 24)
}

pub(super) fn last_folder(cwd: &str) -> Option<String> {
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return None;
    }
    Some(
        std::path::Path::new(cwd)
            .file_name()
            .map_or_else(|| cwd.to_owned(), |name| name.to_string_lossy().into_owned()),
    )
}

fn one_line(text: &str) -> String {
    text.chars().map(|ch| if ch.is_control() { ' ' } else { ch }).collect::<String>().trim().to_owned()
}

fn row_title(row: &RecentSession) -> String {
    [row.title.as_deref(), row.slug.as_deref()]
        .into_iter()
        .flatten()
        .map(one_line)
        .find(|named| !named.is_empty())
        .unwrap_or_else(|| one_line(&row.short))
}

fn row_words(row: &RecentSession, now: chrono::DateTime<chrono::Utc>) -> String {
    let folder = row.cwd.as_deref().and_then(last_folder).map(|folder| one_line(&folder));
    let when = row.closed_at.map(|closed_at| format!("closed {}", age(closed_at, now)))
        .or_else(|| row.last_at.map(|last_at| age(last_at, now)));
    [Some(one_line(&row.provider)), when, folder]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn list_items(list: List, recent: &RecentSessions, now: chrono::DateTime<chrono::Utc>) -> Vec<Item> {
    let rows: Vec<&RecentSession> = match list {
        List::Resume => recent.rows.iter().filter(|row| row.resumable().is_ok()).collect(),
        List::Sessions | List::Closed => recent.rows.iter().collect(),
    };
    if rows.is_empty() {
        let empty = match list {
            List::Resume => NO_RESUMABLE,
            List::Sessions => NO_SESSIONS,
            List::Closed => NO_CLOSED,
        };
        return vec![menu_row(empty, "")];
    }
    rows.iter().copied()
        .map(|row| {
            let value = match list {
                List::Resume | List::Closed => row.resumable().ok().map(|session| format!("/sidebar resume-session {}", session.selector())),
                List::Sessions => row.session.as_ref().and_then(|session| match (&row.source_token, &row.source_identity) {
                    (Some(token), Some(identity)) =>
                        Some(format!("/sidebar open-session-source {token} {identity} {}", session.selector())),
                    (None, None) => Some(format!("/sidebar open-session {}", session.selector())),
                    _ => None,
                }),
            };
            let mut description = row_words(row, now);
            if let Some(identity) = row.source_identity.as_deref().filter(|identity| valid_source_token(identity)) {
                let width = (12..=64).find(|width| rows.iter().filter_map(|other| other.source_identity.as_deref())
                    .filter(|other| *other != identity && valid_source_token(other))
                    .all(|other| other.get(..*width) != identity.get(..*width))).unwrap_or(64);
                let native: String = one_line(&row.native_id).chars().take(48).collect();
                description.push_str(&format!(" · source {} · native {native}", &identity[..width]));
            } else if row.source_token.is_none() && row.session.is_some()
                && rows.iter().any(|other| other.session == row.session && other.source_token.is_some()) {
                description.push_str(" · source not identified");
            }
            if list == List::Sessions {
                if let Err(why) = row.resumable() {
                    description.push_str(&format!(" · not resumable: {}", one_line(why)));
                }
            }
            let mode=match list {
                List::Resume | List::Closed => "Resume this session without sending a message",
                List::Sessions if row.source_token.is_some() => "Open the recorded history at this source",
                List::Sessions => "Open this conversation at its original location",
            };
            let help=format!("{mode}\n{description}\nProject  {}\nSession  {}",
                row.cwd.as_deref().map(one_line).unwrap_or_else(||"Unknown".into()),one_line(&row.native_id));
            Item { value: value.unwrap_or_default(), label: row_title(row), description, help, ..Item::default() }
        })
        .collect()
}

fn valid_source_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn arranged(list: List, recent: &RecentSessions) -> (RecentSessions, usize, usize) {
    let kept = |row: &&RecentSession| list != List::Resume || row.resumable().is_ok();
    let runtime = |row: &RecentSession| if row.provider == "ox" { "oxv1".to_owned() } else { row.provider.clone() };
    let same = |left: &RecentSession, right: &RecentSession| left.native_id == right.native_id && runtime(left) == runtime(right);
    let closed: Vec<RecentSession> = recent.closed.iter().filter(kept).cloned().collect();
    if list == List::Closed {
        return (RecentSessions { rows: closed, ..RecentSessions::default() }, 0, 0);
    }
    let top = closed.len().min(CLOSED_ROWS);
    let mut rows = closed[..top].to_vec();
    rows.extend(recent.rows.iter().filter(kept).filter(|row| !closed[..top].iter().any(|closed| same(closed, row))).cloned());
    (RecentSessions { rows, ..RecentSessions::default() }, top, recent.closed.len() - top)
}

pub(super) fn items(list: List, scope: Option<&Scope>, recent: &RecentSessions, runtimes: &Runtimes,
    now: chrono::DateTime<chrono::Utc>) -> Vec<Item> {
    let (listed, top, hidden) = arranged(list, recent);
    let mut items = list_items(list, &listed, now);
    if hidden > 0 {
        let runtime = scope.map(|scope| format!(" {}", scope.id)).unwrap_or_default();
        items.insert(top, menu_row(&format!("{hidden} more closed…"), &format!("/sidebar {}{runtime}", List::Closed.verb())));
    }
    match scope {
        Some(scope) if listed.rows.is_empty() => vec![menu_row(&list.none_of(&scope.label), "")],
        Some(_) => items,
        None => {
            items.extend(runtime_rows(list, recent, runtimes));
            items
        }
    }
}

fn found_items(list: List, found: &RecentSessions, query: &str, now: chrono::DateTime<chrono::Utc>) -> Vec<Item> {
    let mut items = list_items(list, found, now);
    for item in &mut items { item.search = query.to_owned(); }
    items
}

fn around(text: &str, query: &str) -> String {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let places: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let found = places.iter().position(|at| words.iter().any(|word| {
        let mut rest = text[*at..].chars().flat_map(char::to_lowercase);
        word.chars().all(|ch| rest.next() == Some(ch))
    }));
    let Some(found) = found.filter(|found| *found > 2 * SAID_LEAD) else { return text.to_owned() };
    let lead = &text[places[found - SAID_LEAD]..places[found]];
    format!("… {}{}", lead.split_once(' ').map_or("", |(_, lead)| lead), &text[places[found]..])
}

fn said_item(list: List, found: &SaidSession, query: &str, now: chrono::DateTime<chrono::Utc>) -> Option<Item> {
    let session = match list {
        List::Resume => found.row.resumable().ok(),
        List::Sessions | List::Closed => found.row.session.as_ref(),
    }?;
    let (verb, mode) = match list {
        List::Resume => ("resume-said".to_owned(), "Resume this session without sending a message"),
        List::Sessions | List::Closed => (format!("open-said {}", found.turn), "Open this conversation at these words"),
    };
    let text = format!("{}{}", if found.person { "You: " } else { "" }, one_line(&found.text));
    let when = found.row.last_at.map(|last_at| age(last_at, now)).filter(|when| !when.is_empty())
        .map_or_else(String::new, |when| format!("{when} · "));
    Some(Item {
        value: format!("/sidebar {verb} {}", session.selector()),
        label: row_title(&found.row),
        description: format!("{when}{}", around(&text, query)),
        help: format!("{mode}\n{text}\n{}\nProject  {}\nSession  {}", row_words(&found.row, now),
            found.row.cwd.as_deref().map(one_line).unwrap_or_else(|| "Unknown".into()), one_line(&found.row.native_id)),
        search: query.to_owned(),
        ..Item::default()
    })
}

fn found_row(label: &str, value: &str, query: &str) -> Item {
    Item { search: query.to_owned(), ..menu_row(label, value) }
}

fn said_note(said: &SaidSessions, query: &str, now: chrono::DateTime<chrono::Utc>) -> Option<Item> {
    use chrono::Datelike;
    let back = said.read_to.filter(|_| said.reading)?.with_timezone(&chrono::Local);
    let day = back.format(if back.year() == now.with_timezone(&chrono::Local).year() { "%B %-d" } else { "%B %-d, %Y" });
    Some(Item { description: format!("older conversations, so far back to {day}"), ..found_row("Still reading", "", query) })
}

fn last_value(list: List, recent: &RecentSessions) -> String {
    let last = RecentSessions { rows: arranged(list, recent).0.rows.pop().into_iter().collect(), ..RecentSessions::default() };
    list_items(list, &last, chrono::Utc::now()).pop().map(|item| item.value).unwrap_or_default()
}

pub(super) fn runtime_rows(list: List, recent: &RecentSessions, runtimes: &Runtimes) -> Vec<Item> {
    if list == List::Closed { return Vec::new(); }
    let listed = arranged(list, recent).0;
    let on_list: std::collections::BTreeSet<&str> = listed.rows.iter().map(|row| row.provider.as_str()).collect();
    let unread: std::collections::BTreeSet<&str> = recent.unavailable.iter().map(|entry| entry.provider.as_str()).collect();
    runtimes.listed().into_iter()
        .filter(|runtime| runtime.lists_recent && (list == List::Sessions || runtime.resumable))
        .filter(|runtime| !on_list.contains(runtime.id.as_str()) && !unread.contains(runtime.id.as_str()))
        .map(|runtime| menu_row(&format!("{} sessions…", runtime.label), &format!("/sidebar {} {}", list.verb(), runtime.id)))
        .collect()
}

pub(super) fn unavailable_words(recent: &RecentSessions) -> Option<String> {
    if recent.unavailable.is_empty() {
        return None;
    }
    let named: Vec<String> = recent
        .unavailable
        .iter()
        .map(|entry| format!("{} ({})", one_line(&entry.provider), one_line(&entry.status)))
        .collect();
    Some(format!("Not read here: {}", named.join(", ")))
}

impl UiLoop {
    pub(super) fn recent_verb(&mut self, verb: &str, text: &str) -> bool {
        match verb {
            "session-family" => self.ask_family(text),
            "resume-ai" => self.ask_recent(List::Resume, text),
            "sessions" => self.ask_recent(List::Sessions, text),
            "closed" => self.ask_recent(List::Closed, text),
            "reopen-closed" => self.reopen_closed(),
            "resume-session" | "open-session" => self.pick_recent(verb, text),
            "open-session-source" => self.pick_recent_source(text),
            "resume-said" => self.pick_recent("resume-session", text),
            "open-said" => self.pick_said(text),
            _ => return false,
        }
        true
    }

    fn scope_of(&self, word: &str) -> Result<Option<Scope>, String> {
        let word = word.trim();
        if word.is_empty() {
            return Ok(None);
        }
        let runtimes = self.runtimes();
        let runtime = runtimes.named(word).ok_or_else(|| format!("no runtime is named {word}"))?;
        Ok(Some(Scope { id: runtime.id.clone(), label: runtime.label.clone() }))
    }

    pub(super) fn reopen_closed(&mut self) {
        self.ask_recent(List::Closed, "");
        self.recent.reopening = self.recent.reading.as_ref().is_some_and(|reading| reading.list == List::Closed && !reading.more && reading.search.is_none());
    }

    fn ask_recent(&mut self, list: List, word: &str) {
        self.dirty = true;
        if self.recent.reading.is_some() {
            self.transcript.show_status(STILL_READING);
            return;
        }
        let scope = match self.scope_of(word) {
            Ok(scope) => scope,
            Err(why) => {
                self.transcript.show_status(&format!("{}: {why}", list.title()));
                return;
            }
        };
        self.cancel_recent_updates();
        self.recent.next_request_id = self.recent.next_request_id.wrapping_add(1).max(1);
        let request_id = self.recent.next_request_id;
        let provider = scope.as_ref().map(|scope| scope.id.as_str());
        let started = if list == List::Sessions {
            self.terminals.begin_recent_with_updates(list.limit(), provider, request_id)
        } else { self.terminals.begin_recent(list.limit(), provider) };
        match started {
            Ok(()) => {
                self.recent.reading = Some(Reading { list, scope, request_id, more: false, search: None });
                self.recent.reopening = false;
                self.transcript.show_status(READING);
            }
            Err(error) => self
                .transcript
                .show_status(&format!("{}: {}", list.title(), bound_controller::reason_words(&error))),
        }
    }

    fn pick_recent(&mut self, verb: &str, text: &str) {
        self.dirty = true;
        let Some(session) = SessionId::from_selector(text) else {
            self.transcript.show_warning(NAME_ONE);
            return;
        };
        if verb == "resume-session" {
            if !self.terminals.reviews_resume(&session) && self.terminals.runs(&session) {
                self.bind(session);
            } else {
                self.begin_resume(session);
            }
        } else if self.terminals.owns(&session) {
            self.bind(session);
        } else {
            self.bind_stored(session);
        }
    }

    fn pick_recent_source(&mut self, text: &str) {
        self.dirty = true;
        let Some((token, remainder)) = text.split_once(' ') else {
            self.transcript.show_warning(NAME_ONE); return;
        };
        let Some((identity, selector)) = remainder.split_once(' ') else {
            self.transcript.show_warning(NAME_ONE); return;
        };
        let Some(session) = SessionId::from_selector(selector) else {
            self.transcript.show_warning(NAME_ONE); return;
        };
        if !valid_source_token(token) || !valid_source_token(identity) { self.transcript.show_warning(NAME_ONE); return; }
        self.bind_stored_with_source(session, Some((token.to_owned(), identity.to_owned())));
    }

    fn pick_said(&mut self, text: &str) {
        self.dirty = true;
        let Some((turn, session)) = text.split_once(' ')
            .and_then(|(turn, selector)| Some((turn, SessionId::from_selector(selector)?))) else {
            self.transcript.show_warning(NAME_ONE); return;
        };
        self.read_stored(session.clone(), None);
        self.reach_in(&session, turn);
    }

    pub(super) fn poll_recent(&mut self) -> Result<(), String> {
        self.poll_said();
        let Some(Reading { list, scope, request_id, more, search }) = self.recent.reading.clone() else {
            self.poll_recent_updates();
            self.ask_recent_search();
            self.ask_more_recent();
            return Ok(());
        };
        let Some(answer) = self.terminals.poll_recent() else {
            return Ok(());
        };
        self.recent.reading = None;
        self.dirty = true;
        if let Some(query) = search {
            self.found_recent(&query, more, answer);
            return Ok(());
        }
        if more {
            self.more_recent(answer);
            return Ok(());
        }
        let (mut recent, warning) = match answer {
            Ok(recent) => (recent, None),
            Err(error) => {
                let warning = format!("{}: {}", list.title(), bound_controller::reason_words(&error));
                if list != List::Sessions || !self.terminals.recent_updates_pending(request_id) {
                    if list == List::Sessions { self.terminals.cancel_recent_updates(request_id); }
                    self.transcript.show_status(&warning);
                    return Ok(());
                }
                (RecentSessions::default(), Some(warning))
            }
        };
        if std::mem::take(&mut self.recent.reopening) {
            let latest = recent.closed.iter().find_map(|row| row.resumable().ok()).map(SessionId::selector);
            match latest {
                Some(latest) => {
                    self.transcript.show_status("");
                    self.pick_recent("resume-session", &latest);
                }
                None => self.transcript.show_status(NO_CLOSED),
            }
            return Ok(());
        }
        if list == List::Closed { recent.next_cursor = None; }
        let had_overlay = self.overlay.is_some();
        let status = warning.or_else(|| unavailable_words(&recent)).unwrap_or_default();
        self.transcript.show_status(&status);
        let title = scope.as_ref().map_or_else(|| list.title().to_owned(), |scope| format!("{} · {}", list.title(), scope.label));
        let rows = items(list, scope.as_ref(), &recent, &self.runtimes(), chrono::Utc::now());
        self.overlay = Some(Overlay::value_menu(&title, rows).scoped_to(list.scope()));
        let pending = list == List::Sessions && self.terminals.recent_updates_pending(request_id);
        self.recent.updating = Some(Updating { request_id, list, scope, recent, pending, query: String::new(), found: None, said: Said::default() });
        self.menu_object = None;
        self.sides.focus(None);
        if !had_overlay && self.device.is_scroll() {
            self.overlay_from_scroll = true;
            self.park_device()?;
        }
        Ok(())
    }

    fn more_recent(&mut self, answer: Result<RecentSessions, String>) {
        let Some(mut updating) = self.recent.updating.take() else { return; };
        match answer {
            Ok(page) => {
                let before = updating.recent.rows.len();
                for row in page.rows {
                    if !updating.recent.rows.iter().any(|old| old.session == row.session && old.source_token == row.source_token
                        && old.provider == row.provider && old.native_id == row.native_id) {
                        updating.recent.rows.push(row);
                    }
                }
                for entry in page.unavailable {
                    if !updating.recent.unavailable.contains(&entry) { updating.recent.unavailable.push(entry); }
                }
                let added = updating.recent.rows.len() > before;
                updating.recent.next_cursor = page.next_cursor.filter(|_| added);
                let rows = items(updating.list, updating.scope.as_ref(), &updating.recent, &self.runtimes(), chrono::Utc::now());
                if let Some(overlay) = self.overlay.as_mut() { overlay.refresh_scoped_rows(updating.list.scope(), rows); }
            }
            Err(error) => {
                updating.recent.next_cursor = None;
                self.transcript.show_status(&format!("{}: {}", updating.list.title(), bound_controller::reason_words(&error)));
            }
        }
        self.recent.updating = Some(updating);
    }

    fn ask_recent_search(&mut self) {
        let Some(updating) = self.recent.updating.as_mut().filter(|updating| updating.list != List::Closed) else { return; };
        let Some(overlay) = self.overlay.as_ref().filter(|overlay| overlay.in_scope(updating.list.scope())) else { return; };
        let query = overlay.filter_text().to_owned();
        if query == updating.query { return; }
        updating.query = query.clone();
        updating.found = None;
        updating.said = Said::default();
        self.dirty = true;
        if query.trim().is_empty() {
            self.show_recent();
            return;
        }
        let (list, scope, request_id) = (updating.list, updating.scope.clone(), updating.request_id);
        let provider = scope.as_ref().map(|scope| scope.id.clone());
        match self.terminals.begin_recent_search(list.limit(), provider.as_deref(), query.trim(), None) {
            Ok(()) => self.recent.reading = Some(Reading { list, scope, request_id, more: false, search: Some(query) }),
            Err(error) => self.transcript.show_status(&format!("{}: {}", list.title(), bound_controller::reason_words(&error))),
        }
        self.ask_said(SAID_ROWS, None);
    }

    fn ask_said(&mut self, limit: u16, before: Option<i64>) {
        let Some(updating) = self.recent.updating.as_mut() else { return; };
        let provider = updating.scope.as_ref().map(|scope| scope.id.as_str());
        if self.terminals.begin_said(limit, provider, updating.query.trim(), before).is_ok() {
            updating.said.asked = Some(Instant::now());
            updating.said.more = before.is_some();
        }
    }

    fn poll_said(&mut self) {
        let Some(updating) = self.recent.updating.as_mut() else { return; };
        let said = &mut updating.said;
        if said.asked.is_some() {
            if let Some(answer) = self.terminals.poll_said() {
                said.asked = None;
                match (answer, said.found.as_mut().filter(|_| said.more)) {
                    (Ok(page), Some(found)) => {
                        let fresh: Vec<_> = page.rows.into_iter()
                            .filter(|row| !found.rows.iter().any(|old| old.row.session == row.row.session)).collect();
                        found.rows.extend(fresh);
                        found.before = page.before;
                    }
                    (Ok(page), None) => said.found = Some(page),
                    (Err(_), Some(found)) => found.before = None,
                    (Err(_), None) => {}
                }
                said.again = said.found.as_ref().filter(|found| found.reading)
                    .map(|found| Instant::now() + if found.read_to.is_some() { SAID_AGAIN } else { SAID_SOON });
                said.shown = false;
            }
        } else if said.again.is_some_and(|again| Instant::now() >= again) {
            said.again = None;
            let shown = said.found.as_ref().map_or(0, |found| u16::try_from(found.rows.len()).unwrap_or(u16::MAX));
            self.ask_said(shown.max(SAID_ROWS), None);
        } else if let Some((found, before)) = said.found.as_ref().and_then(|found| Some((found, found.before?))) {
            let last = found.rows.iter().rev().find_map(|row| said_item(updating.list, row, "", chrono::Utc::now()));
            if last.is_some_and(|last| self.overlay.as_ref().is_some_and(|overlay|
                overlay.in_scope(updating.list.scope()) && overlay.selected_value() == last.value)) {
                self.ask_said(SAID_ROWS, Some(before));
            }
        }
        self.show_found();
    }

    fn show_found(&mut self) {
        let named = self.recent.reading.as_ref().is_some_and(|reading| reading.search.is_some() && !reading.more);
        let Some(updating) = self.recent.updating.as_mut().filter(|updating| !updating.query.trim().is_empty()) else { return; };
        let waits = !updating.said.more && updating.said.asked.is_some_and(|asked| asked.elapsed() < SAID_WAIT);
        if named || waits || updating.said.shown { return; }
        self.show_recent();
    }

    pub(super) fn show_all_named(&mut self) {
        let Some(updating) = self.recent.updating.as_mut() else { return; };
        updating.said.all_named = true;
        let next = updating.found.as_ref()
            .and_then(|found| list_items(updating.list, found, chrono::Utc::now()).into_iter().nth(NAMED_ROWS));
        self.show_recent();
        if let Some((overlay, next)) = self.overlay.as_mut().zip(next) { overlay.select_value(&next.value); }
        self.dirty = true;
    }

    fn found_recent(&mut self, query: &str, more: bool, answer: Result<RecentSessions, String>) {
        let Some(updating) = self.recent.updating.as_mut().filter(|updating| updating.query == query) else { return; };
        match answer {
            Ok(page) if page.text.as_deref() == Some(query.trim()) => match updating.found.as_mut().filter(|_| more) {
                Some(found) => {
                    found.rows.extend(page.rows);
                    found.next_cursor = page.next_cursor;
                }
                None => updating.found = Some(RecentSessions { closed: Vec::new(), ..page }),
            },
            Ok(_) => {}
            Err(error) => {
                if let Some(found) = updating.found.as_mut() { found.next_cursor = None; }
                let title = updating.list.title();
                self.transcript.show_status(&format!("{title}: {}", bound_controller::reason_words(&error)));
            }
        }
        updating.said.shown = false;
        self.show_found();
    }

    fn show_recent(&mut self) {
        let runtimes = self.runtimes();
        let Some(updating) = self.recent.updating.as_mut() else { return; };
        let (list, query, now) = (updating.list, updating.query.as_str(), chrono::Utc::now());
        let said = updating.said.found.as_ref().filter(|_| !query.trim().is_empty());
        let words: Vec<Item> = said.map_or_else(Vec::new, |said|
            said.rows.iter().filter_map(|found| said_item(list, found, query, now)).collect());
        let looking = updating.said.asked.is_some() || said.is_some_and(|said| said.reading);
        let mut rows = match &updating.found {
            Some(found) => found_items(list, found, query, now),
            None => items(list, updating.scope.as_ref(), &updating.recent, &runtimes, now),
        };
        if updating.found.is_some() {
            if (looking || !words.is_empty()) && rows.iter().all(|row| row.value.is_empty()) { rows.clear(); }
            updating.said.all_named |= words.is_empty() && !looking;
            if !updating.said.all_named && rows.len() > NAMED_ROWS {
                let hidden = rows.len() - NAMED_ROWS;
                rows.truncate(NAMED_ROWS);
                rows.push(found_row(&format!("Show {hidden} more"), MORE_NAMED, query));
            }
        }
        if !words.is_empty() {
            rows.push(found_row(IN_WHAT_WAS_SAID, "", query));
            rows.extend(words);
        } else if looking {
            rows.push(Item { description: "what was said…".into(), ..found_row("Searching", "", query) });
        }
        rows.extend(said.and_then(|said| said_note(said, query, now)));
        updating.said.shown = true;
        if let Some(overlay) = self.overlay.as_mut() { overlay.refresh_scoped_rows(list.scope(), rows); }
        self.dirty = true;
    }

    fn ask_more_recent(&mut self) {
        if self.recent.reading.is_some() { return; }
        let Some(updating) = self.recent.updating.as_ref() else { return; };
        let source = updating.found.as_ref().unwrap_or(&updating.recent);
        let Some(cursor) = source.next_cursor.clone() else { return; };
        if !self.overlay.as_ref().is_some_and(|overlay| overlay.in_scope(updating.list.scope())
            && overlay.selected_value() == last_value(updating.list, source)) { return; }
        let (list, scope, request_id) = (updating.list, updating.scope.clone(), updating.request_id);
        let provider = scope.as_ref().map(|scope| scope.id.clone());
        let search = updating.found.as_ref().map(|_| updating.query.clone());
        let asked = match search.as_deref() {
            Some(query) => self.terminals.begin_recent_search(list.limit(), provider.as_deref(), query.trim(), Some(&cursor)),
            None => self.terminals.begin_recent_after(list.limit(), provider.as_deref(), &cursor),
        };
        match asked {
            Ok(()) => self.recent.reading = Some(Reading { list, scope, request_id, more: true, search }),
            Err(error) => {
                if let Some(updating) = self.recent.updating.as_mut() {
                    updating.found.as_mut().unwrap_or(&mut updating.recent).next_cursor = None;
                }
                self.transcript.show_status(&format!("{}: {}", list.title(), bound_controller::reason_words(&error)));
            }
        }
        self.dirty = true;
    }

    fn poll_recent_updates(&mut self) {
        let Some(mut updating) = self.recent.updating.take() else { return; };
        if !self.overlay.as_ref().is_some_and(|overlay| overlay.in_scope(updating.list.scope())) {
            self.terminals.cancel_recent_updates(updating.request_id);
            return;
        }
        if updating.pending {
            if let Some(rows) = self.terminals.poll_recent_update(updating.request_id) {
                for row in rows {
                    if !updating.recent.rows.iter().any(|old| old.session == row.session && old.source_token == row.source_token) {
                        updating.recent.rows.push(row);
                    }
                }
                let rows = items(List::Sessions, updating.scope.as_ref(), &updating.recent, &self.runtimes(), chrono::Utc::now());
                if let Some(overlay) = self.overlay.as_mut() { overlay.refresh_scoped_rows(SESSIONS_PICKER_SCOPE, rows); }
                self.dirty = true;
            }
            updating.pending = self.terminals.recent_updates_pending(updating.request_id);
        }
        self.recent.updating = Some(updating);
    }

    pub(super) fn cancel_recent_updates(&mut self) {
        if let Some(updating) = self.recent.updating.take() {
            self.terminals.cancel_recent_updates(updating.request_id);
        }
    }
    pub(super) fn cancel_recent_on_shutdown(&mut self) {
        self.cancel_recent_updates();
        if let Some(reading) = self.recent.reading.take() {
            if reading.list == List::Sessions { self.terminals.cancel_recent_updates(reading.request_id); }
        }
    }
}

