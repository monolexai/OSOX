use super::*;
use crate::sidebar::SessionId;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError};

pub(super) const SAVE_CONVERSATION: &str = "Save conversation…";

pub(super) const SAVE_GROUP: &str = "Save group…";

pub(super) const SAVE_TURN: &str = "Save this turn…";

pub(super) const FULL_SESSION: &str = "Full session";

pub(super) const SECTION: &str = "Section";

pub(super) const TO_HINT: &str = "Enter saves it · ~ is your home, a relative path is the save folder's · Esc cancels";

const CONVERSATION_MENU: &str = "Save conversation";
const GROUP_MENU: &str = "Save group";
const TURN_MENU: &str = "Save this turn";

const READING: &str = "Reading the conversation…";
const READING_GROUP: &str = "Reading the group's conversations…";
const READING_OUTPUT: &str = "Reading the terminal's output…";

const STILL_READING: &str = "A conversation is still being read; ask again once it is saved";
const STILL_READING_OUTPUT: &str = "A terminal's output is still being read; ask again once it is saved";

const NO_HOME: &str = "no home to save it in";

const NO_JOURNAL: &str = "this OX root keeps no journal this painter reads; its host pages or pushes its history";

fn find_ox_journal(session_id: &str) -> Option<PathBuf> {
    use std::io::{BufRead, BufReader};
    let suffix = format!("_{session_id}.jsonl");
    let root = crate::sessions::sessions_root();
    let dirs = std::fs::read_dir(&root).ok()?;
    for project in dirs.flatten() {
        let Ok(files) = std::fs::read_dir(project.path()) else { continue };
        for entry in files.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else { continue };
            if !name.ends_with(&suffix) {
                continue;
            }
            let Ok(file) = std::fs::File::open(&path) else { continue };
            let mut first = String::new();
            if BufReader::new(file).read_line(&mut first).is_ok() && first.contains("session_opened") {
                return Some(path);
            }
        }
    }
    None
}

const JOURNAL_GONE: &str = "the journal read ended without an answer";

const NO_RECORD: &str = "_A terminal: it keeps no conversation record._";


pub(crate) enum GroupEntry {
    Written { title: String, body: String },
    Terminal { title: String },
    Unread { title: String, reason: String },
}

pub(crate) fn group_document(label: &str, entries: &[GroupEntry]) -> String {
    let mut out = format!("# {label}\n\n");
    for entry in entries {
        match entry {
            GroupEntry::Written { title, body } => out.push_str(&format!("## {title}\n\n{body}")),
            GroupEntry::Terminal { title } => out.push_str(&format!("## {title}\n\n{NO_RECORD}\n\n")),
            GroupEntry::Unread { title, reason } => {
                out.push_str(&format!("## {title}\n\n_Its conversation was not read: {reason}._\n\n"));
            }
        }
    }
    out
}

pub(crate) fn text_document(body: &str, terminal: &str, kind: Option<&str>, now: &chrono::DateTime<chrono::Local>) -> String {
    let mut lines = vec![
        "# Terminal Section Export".to_owned(),
        String::new(),
        "## Metadata".to_owned(),
        format!("- **Date**: {}", now.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        format!("- **Terminal**: {terminal}"),
    ];
    if let Some(kind) = kind {
        lines.push(format!("- **Type**: {kind}"));
    }
    lines.extend([
        format!("- **Timestamp**: {}", stamp(now)),
        String::new(),
        "## Content".to_owned(),
        String::new(),
        "::box:".to_owned(),
        body.to_owned(),
        ":box::".to_owned(),
        String::new(),
        "---".to_owned(),
        "*Exported from Monolex Terminal*".to_owned(),
        String::new(),
    ]);
    lines.join("\n")
}

pub(crate) fn export_folder() -> Option<PathBuf> {
    std::env::var_os("OX_EXPORT_DIR").map(PathBuf::from).or_else(|| {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support/Monolex/protocols/niia/onit/work"))
    })
}

pub(crate) fn stamp(now: &chrono::DateTime<chrono::Local>) -> String {
    now.format("%Y%m%d-%H%M%S").to_string()
}

fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|ch| if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() { '_' } else { ch })
        .take(80)
        .collect();
    if safe.is_empty() {
        "Terminal".to_owned()
    } else {
        safe
    }
}

pub(crate) fn default_path(folder: &Path, stamp: &str, name: &str) -> PathBuf {
    folder.join(format!("{stamp}-{}.md", file_name(name)))
}

pub(crate) fn write_markdown(folder: &Path, stamp: &str, name: &str, body: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let safe = file_name(name);
    let mut path = default_path(folder, stamp, name);
    let mut again = 1;
    loop {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => return file.write_all(body.as_bytes()).map(|()| path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                again += 1;
                path = folder.join(format!("{stamp}-{safe}-{again}.md"));
            }
            Err(error) => return Err(error),
        }
    }
}

pub(crate) fn typed_path(text: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let path = match text.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(std::env::var_os("HOME")?).join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(text),
    };
    if path.is_relative() {
        Some(folder?.join(path))
    } else {
        Some(path)
    }
}

pub(crate) fn write_at(path: &Path, body: &str, replace: bool) -> io::Result<()> {
    if let Some(folder) = path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = if replace {
        std::fs::File::create(path)?
    } else {
        std::fs::OpenOptions::new().write(true).create_new(true).open(path)?
    };
    file.write_all(body.as_bytes())
}

pub(super) fn written_text(lines: &str) -> String {
    let lines: Vec<&str> = lines.lines().map(|line| line.trim_end_matches(' ')).collect();
    let last = lines.iter().rposition(|line| !line.is_empty()).map_or(0, |at| at + 1);
    lines[..last].join("\n")
}

fn ox_markdown(session_id: &str, cwd: &str, journal: Option<&Path>, turn: Option<&str>, body: bool) -> Result<String, String> {
    let (flavor, executable) = match journal {
        Some(_) => ("ox-cli", "ox-runtime"),
        None => ("oxv1-cli", "oxv1-client"),
    };
    let fallback = crate::resolve_runtime_bin()
        .unwrap_or_else(|_| PathBuf::from(format!("{executable}{}", std::env::consts::EXE_SUFFIX)));
    let mut command = std::process::Command::new(crate::live::bin_for_flavor(flavor, &fallback));
    command.args(["export-markdown", session_id, cwd]).args(journal);
    if let Some(turn) = turn {
        command.args(["--turn", turn]);
    }
    if body {
        command.arg("--body");
    }
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(if detail.trim().is_empty() {
            format!("conversation export exited with {}", output.status)
        } else {
            detail.trim().to_owned()
        });
    }
    String::from_utf8(output.stdout).map_err(|error| error.to_string())
}

pub(crate) fn read_ox_conversation(session_id: &str, cwd: &str, journal: Option<&Path>) -> Result<serde_json::Value, String> {
    let (flavor, executable) = match journal {
        Some(_) => ("ox-cli", "ox-runtime"),
        None => ("oxv1-cli", "oxv1-client"),
    };
    let fallback = crate::resolve_runtime_bin()
        .unwrap_or_else(|_| PathBuf::from(format!("{executable}{}", std::env::consts::EXE_SUFFIX)));
    let output = std::process::Command::new(crate::live::bin_for_flavor(flavor, &fallback))
        .args(["read-conversation", session_id, cwd])
        .args(journal)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(if detail.trim().is_empty() {
            format!("conversation read exited with {}", output.status)
        } else {
            detail.trim().to_owned()
        });
    }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

fn ox_written(session_id: &str, cwd: &str, journal: Option<&Path>, turn: Option<&str>, body: bool) -> Result<String, String> {
    ox_markdown(session_id, cwd, journal, turn, body).or_else(|error| {
        let conversation = read_ox_conversation(session_id, cwd, journal).map_err(|read| format!("{error}; {read}"))?;
        let meta = &conversation["meta"];
        let header = ox_session_markdown::Header {
            id: session_id,
            provider: if journal.is_some() { "ox" } else { "oxv1" },
            title: meta["title"].as_str(),
            model: meta["model"].as_str(),
            cwd: meta["cwd"].as_str(),
            started_at: meta["started_at"].as_str(),
        };
        let scope = turn.map_or(ox_session_markdown::Scope::Session, ox_session_markdown::Scope::Turn);
        let form = if body { ox_session_markdown::Form::Body } else { ox_session_markdown::Form::Document };
        ox_session_markdown::document(&header, &ox_session_markdown::entries(&conversation), &scope, form)
    })
}

pub(crate) fn ox_document(session_id: &str, cwd: &str, journal: Option<&Path>) -> Result<String, String> {
    ox_written(session_id, cwd, journal, None, false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Finish {
    Save,
    Open,
    To { path: PathBuf, replace: bool },
    Copy,
}

enum Road {
    Source,
    Runtime(Receiver<Result<String, String>>),
}

struct GroupRead {
    label: String,
    done: Vec<GroupEntry>,
    left: VecDeque<(SessionId, String)>,
    reading: Option<(String, Road)>,
}

enum What {
    One { road: Road, turn: bool },
    Group(GroupRead),
}

struct Pending {
    finish: Finish,
    name: String,
    what: What,
}

#[derive(Default)]
pub(super) struct Saves {
    conversation: Option<Pending>,
    output: Option<String>,
    menu_turn: Option<canonical_core::record::CanonicalRecordIdV1>,
}

impl Saves {
    pub(super) fn owes_a_reply(&self) -> bool {
        self.conversation.is_some() || self.output.is_some()
    }
}

enum Subject {
    Chat(SessionId),
    Turn { session: SessionId, record: canonical_core::record::CanonicalRecordIdV1 },
    Group(String),
}

fn save_rows() -> Vec<crate::selector::Item> {
    vec![
        menu_row("Save as MD", "/sidebar save-md"),
        menu_row("Save as MD and open", "/sidebar save-md-open"),
        menu_row("Save as MD to…", "/sidebar save-md-to"),
        menu_row("Copy as MD", "/sidebar copy-md"),
    ]
}

impl UiLoop {
    pub(super) fn copy_native_selected_turn(&mut self,native:&str,journal:&Path) {
        if self.bound.is_some()||self.saves.conversation.is_some() {
            self.transcript.show_status(STILL_READING);return;
        }
        let (id,cwd,path,turn)=(self.transcript.session_id.clone(),self.transcript.cwd.clone(),journal.to_owned(),native.to_owned());
        let (send,receive)=std::sync::mpsc::channel();let wake=self.loop_wake.clone();
        match std::thread::Builder::new().name("ox-copy-selected-turn".into()).spawn(move|| {
            let _=send.send(ox_written(&id,&cwd,Some(&path),Some(&turn),false));if let Some(wake)=wake {wake();}
        }) {
            Ok(_)=>{
                self.saves.conversation=Some(Pending {finish:Finish::Copy,name:"Selected turn".into(),
                    what:What::One {road:Road::Runtime(receive),turn:true}});
                self.transcript.show_status(READING);
            },
            Err(error)=>self.transcript.show_status(&format!("Selected turn was not read: {error}")),
        }
    }

    pub(super) fn save_verb(&mut self, verb: &str, text: &str, object: Option<&MenuObject>) -> bool {
        const VERBS: [&str; 9] = [
            "save-conversation",
            "save-turn",
            "save-group",
            "save-md",
            "save-md-open",
            "save-md-to",
            "save-md-over",
            "copy-md",
            "save-output",
        ];
        if !VERBS.contains(&verb) {
            return false;
        }
        self.dirty = true;
        if verb == "save-turn" {
            self.open_turn_menu(object);
            return true;
        }
        let Some((subject, object)) = self.save_subject(object) else {
            return true;
        };
        match verb {
            "save-conversation" | "save-group" => self.open_save_menu(verb, &subject, object),
            "save-md" => self.begin_save(&subject, Finish::Save),
            "save-md-open" => self.begin_save(&subject, Finish::Open),
            "copy-md" => self.begin_save(&subject, Finish::Copy),
            "save-md-to" => self.save_to(&subject, text, object),
            "save-md-over" => match typed_path(text, None) {
                Some(path) => self.begin_save(&subject, Finish::To { path, replace: true }),
                None => self.transcript.show_warning("say which file: /sidebar save-md-over <path>"),
            },
            _ => self.begin_output_save(&subject),
        }
        true
    }

    fn save_subject(&mut self, object: Option<&MenuObject>) -> Option<(Subject, MenuObject)> {
        use crate::sidebar::panel::Target;
        let object = match object {
            Some(object) => object.clone(),
            None => {
                let Some(panel) = self.sidebar.as_ref() else {
                    self.transcript.show_warning("the sidebar is not open");
                    return None;
                };
                let Some(target) = panel.cursor_target() else {
                    self.transcript.show_warning("no row under the sidebar's cursor");
                    return None;
                };
                MenuObject::Row(target)
            }
        };
        let subject = match &object {
            MenuObject::Terminal { row, .. } => match row.clone() {
                Some(session) => Subject::Chat(session),
                None => {
                    self.transcript.show_warning(GONE_TERMINAL);
                    return None;
                }
            },
            MenuObject::Turn { row, record, .. } => match row.clone() {
                Some(session) => Subject::Turn { session, record: record.clone() },
                None => {
                    self.transcript.show_warning(GONE_TERMINAL);
                    return None;
                }
            },
            MenuObject::Row(target) => {
                match target {
                    Target::Session { session, .. } => Subject::Chat(session.clone()),
                    Target::Heading { group: Some(group), .. } => Subject::Group(group.clone()),
                    Target::Heading { group: None, .. } => {
                        self.transcript.show_warning("Ungrouped is not a group: its chats save from their own rows");
                        return None;
                    }
                    Target::Reference { .. } | Target::Participant { .. } => {
                        self.transcript.show_warning("a collaboration reference saves nothing here: its participants open read-only");
                        return None;
                    }
                }
            }
        };
        Some((subject, object))
    }

    fn open_save_menu(&mut self, verb: &str, subject: &Subject, object: MenuObject) {
        let title = match (verb, subject) {
            ("save-conversation", Subject::Chat(_)) => CONVERSATION_MENU,
            ("save-group", Subject::Group(_)) => GROUP_MENU,
            ("save-group", Subject::Chat(_) | Subject::Turn { .. }) => {
                self.transcript.show_warning("a chat saves its conversation: Save conversation…");
                return;
            }
            (_, Subject::Turn { .. }) => {
                self.transcript.show_warning("a turn saves from the Chat's own menu: Save this turn…");
                return;
            }
            _ => {
                self.transcript.show_warning("a heading saves its group: Save group…");
                return;
            }
        };
        self.overlay = Some(Overlay::menu(title, save_rows()));
        self.menu_object = Some(object);
        self.sides.focus(None);
    }

    pub(super) fn hold_turn(&mut self, at: Option<(u16, u16)>) -> bool {
        self.saves.menu_turn = at.and_then(|(row, _)| self.turn_record_at(row));
        self.saves.menu_turn.is_some()
    }

    fn turn_record_at(&self, row: u16) -> Option<canonical_core::record::CanonicalRecordIdV1> {
        let geometry = self.content_geometry.as_ref()?;
        let row = usize::from(row);
        if self.native.is_some() || row < geometry.top || row >= geometry.top + geometry.visible {
            return None;
        }
        let conversation = self.conversation.as_ref()?;
        let block_id = if let Some(lines) = &geometry.line_sources {
            conversation.block_at_line(lines.get(row - geometry.top).copied().flatten()?)?
        } else {
            conversation.block_at(geometry.source_row(row)?,if geometry.width>0 {geometry.width}else{self.view.main_width()})?
        };
        let window = self.display.as_ref()?.accepted_window()?;
        let block = window.blocks.iter().find(|block| block.id.as_str() == block_id)?;
        match &block.block {
            canonical_core::live_view::display_block::DisplayBlockKindV1::Turn { turn }
                if crate::display::is_conversation_turn(turn) =>
            {
                Some(block.evidence.record_id.clone())
            }
            _ => None,
        }
    }

    fn open_turn_menu(&mut self, object: Option<&MenuObject>) {
        let turn = self.saves.menu_turn.take();
        let Some(MenuObject::Terminal { key, row }) = object else {
            self.transcript.show_warning("a turn saves from the Chat's own menu: Save this turn…");
            return;
        };
        if row.is_none() {
            self.transcript.show_warning(GONE_TERMINAL);
            return;
        }
        let Some(record) = turn else {
            self.transcript.show_status("No turn here");
            return;
        };
        self.overlay = Some(Overlay::menu(TURN_MENU, save_rows()));
        self.menu_object = Some(MenuObject::Turn { key: key.clone(), row: row.clone(), record });
        self.sides.focus(None);
    }

    pub(super) fn has_record(&self, session: &SessionId) -> bool {
        if crate::sidebar::model::is_terminal(&session.provider) {
            return false;
        }
        if session.provider == "ox" {
            return self.journal_of(session).is_some();
        }
        if session.provider == "oxv1" {
            return true;
        }
        self.terminals.owns(session) || self.stored_session(session)
    }

    fn journal_of(&self, session: &SessionId) -> Option<(String, PathBuf, String)> {
        if session.provider != "ox" {
            return None;
        }
        if let Some(root) = self.sidebar.as_ref()?.live_root(session) {
            if !root.session_file.is_empty() {
                return Some((root.session_id.clone(), PathBuf::from(&root.session_file), root.cwd.clone()));
            }
        }
        if session.flavor != "ox-cli" {
            return None;
        }
        let path = find_ox_journal(&session.native_id)?;
        let cwd = self.sidebar.as_ref()
            .and_then(|panel| panel.tree().session(session))
            .map(|row| row.path.clone())
            .unwrap_or_default();
        Some((session.native_id.clone(), path, cwd))
    }

    fn chat_name(&self, session: &SessionId) -> String {
        self.sidebar
            .as_ref()
            .and_then(|panel| panel.session_title(session))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| format!("Session {}", session.native_id.chars().take(8).collect::<String>()))
    }

    fn subject_name(&self, subject: &Subject) -> String {
        match subject {
            Subject::Chat(session) => self.chat_name(session),
            Subject::Turn { session, .. } => format!("{} turn", self.chat_name(session)),
            Subject::Group(id) => self.group_chats(id).map_or_else(|| id.clone(), |(label, _)| label),
        }
    }

    fn group_chats(&self, id: &str) -> Option<(String, Vec<(SessionId, String)>)> {
        let panel = self.sidebar.as_ref()?;
        let label = panel.group(id)?.label.clone();
        let chats = panel
            .group_sessions(id)
            .into_iter()
            .map(|session| {
                let title = panel.session_title(&session).unwrap_or_else(|| session.native_id.clone());
                (session, title)
            })
            .collect();
        Some((label, chats))
    }

    fn begin_save(&mut self, subject: &Subject, finish: Finish) {
        if self.saves.conversation.is_some() {
            self.transcript.show_status(STILL_READING);
            return;
        }
        match subject {
            Subject::Chat(session) | Subject::Turn { session, .. } => {
                if crate::sidebar::model::is_terminal(&session.provider) {
                    self.transcript
                        .show_warning("a terminal keeps no conversation record; Save output as MD saves its text");
                    return;
                }
                let name = self.subject_name(subject);
                let turn = match subject {
                    Subject::Turn { record, .. } => Some(record.clone()),
                    _ => None,
                };
                match self.read_conversation(session, turn.as_ref(), false) {
                    Ok(road) => {
                        self.saves.conversation = Some(Pending { finish, name, what: What::One { road, turn: turn.is_some() } });
                        self.transcript.show_status(READING);
                    }
                    Err(error) => self.transcript.show_status(&format!("Conversation not read: {error}")),
                }
            }
            Subject::Group(id) => {
                let Some((label, chats)) = self.group_chats(id) else {
                    self.transcript.show_warning(&format!("no group {id:?} in the sidebar"));
                    return;
                };
                let mut group = GroupRead { label: label.clone(), done: Vec::new(), left: chats.into(), reading: None };
                if self.read_next_chat(&mut group) {
                    self.saves.conversation = Some(Pending { finish, name: label, what: What::Group(group) });
                    self.transcript.show_status(READING_GROUP);
                } else {
                    self.finish_group(&finish, &label, &group);
                }
            }
        }
    }

    fn read_conversation(&mut self, session: &SessionId, turn: Option<&canonical_core::record::CanonicalRecordIdV1>, body: bool) -> Result<Road, String> {
        let source_error = match self.terminals.begin_conversation(session, turn, body) {
            Ok(()) => return Ok(Road::Source),
            Err(error) => error,
        };
        if turn.is_none() && session.provider == "ox" {
            let Some((id, journal, cwd)) = self.journal_of(session) else {
                return Err(NO_JOURNAL.into());
            };
            let (answer, answered) = std::sync::mpsc::channel();
            let wake = self.loop_wake.clone();
            std::thread::Builder::new()
                .name("ox-save-journal".into())
                .spawn(move || {
                    let _ = answer.send(ox_written(&id, &cwd, Some(&journal), None, body));
                    if let Some(wake) = wake {
                        wake();
                    }
                })
                .map_err(|error| format!("the journal read did not start: {error}"))?;
            return Ok(Road::Runtime(answered));
        }
        if turn.is_none() && session.provider == "oxv1" {
            let id = session.native_id.clone();
            let cwd = self.sidebar.as_ref()
                .and_then(|panel| panel.tree().session(session))
                .map(|row| row.path.clone())
                .unwrap_or_default();
            let (answer, answered) = std::sync::mpsc::channel();
            let wake = self.loop_wake.clone();
            std::thread::Builder::new()
                .name("ox-save-oxv1".into())
                .spawn(move || {
                    let _ = answer.send(ox_written(&id, &cwd, None, None, body));
                    if let Some(wake) = wake {
                        wake();
                    }
                })
                .map_err(|error| format!("the conversation read did not start: {error}"))?;
            return Ok(Road::Runtime(answered));
        }
        Err(bound_controller::reason_words(&source_error))
    }

    fn read_next_chat(&mut self, group: &mut GroupRead) -> bool {
        while let Some((session, title)) = group.left.pop_front() {
            if crate::sidebar::model::is_terminal(&session.provider) {
                group.done.push(GroupEntry::Terminal { title });
                continue;
            }
            match self.read_conversation(&session, None, true) {
                Ok(road) => {
                    group.reading = Some((title, road));
                    return true;
                }
                Err(reason) => group.done.push(GroupEntry::Unread { title, reason }),
            }
        }
        false
    }

    fn save_to(&mut self, subject: &Subject, text: &str, object: MenuObject) {
        if self.saves.conversation.is_some() {
            self.transcript.show_status(STILL_READING);
            return;
        }
        let folder = export_folder();
        if text.is_empty() {
            let Some(folder) = folder else {
                self.transcript.show_warning(&format!("Not saved: {NO_HOME}"));
                return;
            };
            let name = self.subject_name(subject);
            let start = default_path(&folder, &stamp(&chrono::Local::now()), &name);
            self.ask_name("Save as MD to", "save-md-to", &start.to_string_lossy(), TO_HINT, object);
            return;
        }
        let Some(path) = self.save_path(text, folder.as_deref()) else {
            return;
        };
        if path.exists() {
            self.ask_to_replace(&path, "save-md-over", object);
            return;
        }
        self.begin_save(subject, Finish::To { path, replace: false });
    }

    pub(super) fn save_path(&mut self, text: &str, folder: Option<&Path>) -> Option<PathBuf> {
        let Some(path) = typed_path(text, folder) else {
            self.transcript.show_warning(&format!("Not saved: no file is named by {text:?}"));
            return None;
        };
        if path.is_dir() {
            self.transcript.show_warning(&format!("Not saved: {} is a folder; name a file in it", path.display()));
            return None;
        }
        Some(path)
    }

    pub(super) fn ask_to_replace(&mut self, path: &Path, verb: &str, object: MenuObject) {
        self.overlay = Some(Overlay::yes_no_status(
            "Replace file",
            &format!("Replace {}?", path.display()),
            &format!("/sidebar {verb} {}", path.display()),
            "Nothing saved",
        ));
        self.menu_object = Some(object);
        self.sides.focus(None);
        self.dirty = true;
    }

    fn begin_output_save(&mut self, subject: &Subject) {
        let Subject::Chat(session) = subject else {
            self.transcript.show_warning("a terminal's output is saved from its own row");
            return;
        };
        if !crate::sidebar::model::is_terminal(&session.provider) {
            self.transcript.show_warning("a chat saves its conversation: Save conversation…");
            return;
        }
        if !self.terminals.owns(session) {
            self.transcript.show_warning("no terminal of this window runs this row");
            return;
        }
        if self.saves.output.is_some() {
            self.transcript.show_status(STILL_READING_OUTPUT);
            return;
        }
        let name = self.terminal_name(Some(session));
        match self.terminals.begin_output(session) {
            Ok(()) => {
                self.saves.output = Some(name);
                self.transcript.show_status(READING_OUTPUT);
            }
            Err(error) => self
                .transcript
                .show_status(&format!("Output not saved: {}", bound_controller::reason_words(&error))),
        }
    }

    pub(super) fn poll_saves(&mut self) {
        if self.saves.output.is_some() {
            if let Some(answer) = self.terminals.poll_output() {
                self.output_landed(answer);
            }
        }
        while let Some(answer) = self.conversation_answer() {
            self.conversation_landed(answer);
        }
    }

    fn conversation_answer(&mut self) -> Option<Result<String, String>> {
        let road = match &self.saves.conversation.as_ref()?.what {
            What::One { road, .. } => road,
            What::Group(group) => &group.reading.as_ref()?.1,
        };
        match road {
            Road::Source => self.terminals.poll_conversation().map(|answer| {
                answer.map_err(|error| bound_controller::reason_words(&error))
            }),
            Road::Runtime(answer) => match answer.try_recv() {
                Ok(answer) => Some(answer),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(JOURNAL_GONE.into())),
            },
        }
    }

    fn conversation_landed(&mut self, answer: Result<String, String>) {
        let Some(Pending { finish, name, what }) = self.saves.conversation.take() else {
            return;
        };
        self.dirty = true;
        match what {
            What::One { turn: false, .. } => match answer {
                Ok(body) => self.write_save(&finish, &name, &body, 0),
                Err(error) => self.transcript.show_status(&format!("Conversation not saved: {error}")),
            },
            What::One { turn: true, .. } => match answer {
                Ok(body) => self.write_save(&finish, &name, &body, 0),
                Err(error) => self.transcript.show_status(&format!("Turn not saved: {error}")),
            },
            What::Group(mut group) => {
                let title = group.reading.take().map(|(title, _)| title).unwrap_or_default();
                group.done.push(match answer {
                    Ok(body) => GroupEntry::Written { title, body },
                    Err(reason) => GroupEntry::Unread { title, reason },
                });
                if self.read_next_chat(&mut group) {
                    self.saves.conversation = Some(Pending { finish, name, what: What::Group(group) });
                } else {
                    self.finish_group(&finish, &name, &group);
                }
            }
        }
    }

    fn finish_group(&mut self, finish: &Finish, name: &str, group: &GroupRead) {
        let unread = group.done.iter().filter(|entry| matches!(entry, GroupEntry::Unread { .. })).count();
        self.write_save(finish, name, &group_document(&group.label, &group.done), unread);
    }

    fn write_save(&mut self, finish: &Finish, name: &str, body: &str, unread: usize) {
        let unsaid = match unread {
            0 => String::new(),
            1 => " · one chat's conversation was not read".to_owned(),
            count => format!(" · {count} chats' conversations were not read"),
        };
        let written = match finish {
            Finish::Copy => {
                match crate::commands::write_clipboard(body).and_then(|request| self.device.copy(request)) {
                    Ok(crate::clipboard::CopyOutcome::Native) => self.transcript.show_status(&format!("Copied!{unsaid}")),
                    Ok(crate::clipboard::CopyOutcome::TerminalSent) => self.transcript.show_status(&format!("{}{unsaid}", crate::clipboard::TERMINAL_SENT)),
                    Err(error) => self.transcript.show_warning(&format!("Not copied: {error}")),
                }
                return;
            }
            Finish::To { path, replace } => match write_at(path, body, *replace) {
                Ok(()) => Ok(path.clone()),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(format!(
                    "{} is there now; Save as MD to… asks before it replaces a file",
                    path.display()
                )),
                Err(error) => Err(error.to_string()),
            },
            Finish::Save | Finish::Open => match export_folder() {
                Some(folder) => write_markdown(&folder, &stamp(&chrono::Local::now()), name, body)
                    .map_err(|error| error.to_string()),
                None => Err(NO_HOME.to_owned()),
            },
        };
        match written {
            Ok(path) => {
                if *finish == Finish::Open {
                    open_url(&path.to_string_lossy());
                }
                self.transcript.show_status(&format!("Saved to {}{unsaid}", path.display()));
            }
            Err(error) => self.transcript.show_warning(&format!("Not saved: {error}")),
        }
    }

    fn output_landed(&mut self, answer: Result<String, String>) {
        let Some(name) = self.saves.output.take() else {
            return;
        };
        self.dirty = true;
        match answer {
            Ok(text) => {
                self.save_text(&written_text(&text), &name, Some(FULL_SESSION), "Output");
            }
            Err(error) => self
                .transcript
                .show_status(&format!("Output not saved: {}", bound_controller::reason_words(&error))),
        }
    }

    pub(super) fn save_text(&mut self, body: &str, name: &str, kind: Option<&str>, what: &str) -> Option<PathBuf> {
        let Some(folder) = export_folder() else {
            self.transcript.show_warning(&format!("{what} not saved: {NO_HOME}"));
            return None;
        };
        let now = chrono::Local::now();
        let content = text_document(body, name, kind, &now);
        match write_markdown(&folder, &stamp(&now), name, &content) {
            Ok(path) => {
                self.transcript.show_status(&format!("Saved to {}", path.display()));
                Some(path)
            }
            Err(error) => {
                self.transcript.show_warning(&format!("{what} not saved: {error}"));
                None
            }
        }
    }
}

