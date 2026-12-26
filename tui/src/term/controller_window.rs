use super::*;
use crate::sidebar::source::GroupChange;
use crate::sidebar::{SessionId, WindowEdit};

pub(super) const MOVE_TERMINAL_UP: &str = "Move terminal up";
pub(super) const MOVE_TERMINAL_DOWN: &str = "Move terminal down";
pub(super) const HIDE_TERMINAL: &str = "Hide";
pub(super) const HIDDEN_TERMINALS_TITLE: &str = "Hidden terminals";

pub(super) const GROUP_CHANGE_TITLE: &str = "group change";

pub(super) const ADD_REFERENCE: &str = "Add collaboration reference";
pub(super) const MOVE_REFERENCE_UP: &str = "Move reference up";
pub(super) const MOVE_REFERENCE_DOWN: &str = "Move reference down";
pub(super) const REMOVE_REFERENCE: &str = "Remove reference from this window";
pub(super) const PARTICIPANT_TITLE: &str = "participant";
const ADD_REFERENCE_HINT: &str = "Database path, then Topic ID · Enter: Add reference · Esc cancels";
const NO_DATABASE: &str = "Enter the collaboration database path.";
const NO_TOPIC: &str = "Enter an exact collaboration topic ID.";

const PARTICIPANT_READ_ONLY: &str =
    "A reference participant is read-only: it opens its Chat, and no group, move, hide, rename or close reaches it";
const REFERENCE_READ_ONLY: &str =
    "A collaboration reference is read-only: it folds, moves and is removed from this window, and nothing else";
const GONE_TERMINAL_ROW: &str = "The terminal's row has moved or gone since this menu opened; nothing was changed";
const NOT_RUN: &str = "Move terminal is a loose row's that a terminal of this window runs; a grouped row moves in its group";
const KEPT_MOVES_IN_ITS_LIST: &str = "a saved entry moves in the window's list of them: Move session up/down";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct HistoryShown {
    pub(super) group: String,
    rows: Vec<String>,
    revisions: Vec<Option<u64>>,
    older: Option<u64>,
}

impl HistoryShown {
    pub(super) fn of(group: String) -> Self {
        Self { group, ..Self::default() }
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn take_page(&mut self, page: crate::sidebar::HistoryPage) {
        let named = page.revisions.len() == page.rows.len();
        self.revisions
            .extend((0..page.rows.len()).map(|at| named.then(|| page.revisions[at])));
        self.rows.extend(page.rows);
        self.older = page.older;
    }

    pub(super) fn overlay(&self) -> Overlay {
        let mut items: Vec<Item> = self
            .rows
            .iter()
            .zip(&self.revisions)
            .map(|(row, revision)| {
                let line = revision.map_or_else(String::new, |revision| format!("/sidebar history-change {} {revision}", self.group));
                menu_row(row, &line)
            })
            .collect();
        if let Some(older) = self.older {
            items.push(menu_row("Older changes", &format!("/sidebar history-older {} {older}", self.group)));
        }
        Overlay::menu(GROUP_HISTORY_TITLE, items)
    }

    fn row_of(&self, revision: u64) -> Option<usize> {
        self.revisions.iter().position(|named| *named == Some(revision))
    }
}

fn change_lines(change: &GroupChange, panel: &crate::sidebar::panel::SidebarPanel) -> Vec<String> {
    let at = chrono::DateTime::from_timestamp_millis(change.at_ms).map_or_else(
        || change.at_ms.to_string(),
        |at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string(),
    );
    let mut lines = vec![format!("r{} · {} · {at}", change.revision, change.kind)];
    if !change.surface.trim().is_empty() {
        lines.push(format!("made in {}", change.surface.trim()));
    }
    if let Some(actor) = change.actor.as_deref().map(str::trim).filter(|actor| !actor.is_empty()) {
        lines.push(format!("claimed by {actor}"));
    }
    if let Some(proposal) = change.proposal.as_deref().map(str::trim).filter(|proposal| !proposal.is_empty()) {
        lines.push(format!("proposal {proposal}"));
    }
    lines.extend(panel.change_rows(&change.group));
    lines
}

fn reference_words(text: &str) -> (String, String) {
    let text = text.trim();
    match text.rsplit_once(char::is_whitespace) {
        Some((db, topic)) => (db.trim().to_owned(), topic.to_owned()),
        None if text.starts_with("top_") => (String::new(), text.to_owned()),
        None => (text.to_owned(), String::new()),
    }
}

impl UiLoop {
    pub(super) fn window_verb(&mut self, verb: &str, text: &str) -> bool {
        match verb {
            "hidden-terminals" => self.hidden_terminals_list(),
            "show-terminal" => self.show_terminal(text),
            "history-change" => {
                let asked = text
                    .trim()
                    .rsplit_once(char::is_whitespace)
                    .and_then(|(group, revision)| Some((group.trim().to_owned(), revision.parse::<u64>().ok()?)))
                    .filter(|(group, _)| !group.is_empty());
                match asked {
                    Some((group, revision)) => self.read_change(group, revision),
                    None => self
                        .transcript
                        .show_warning("say which change: /sidebar history-change <group id> <revision>"),
                }
            }
            "add-reference" => self.add_reference(text),
            _ => return false,
        }
        self.dirty = true;
        true
    }

    fn hidden_terminals_list(&mut self) {
        let Some(panel) = self.sidebar.as_ref() else {
            self.transcript.show_warning("the sidebar is not open");
            return;
        };
        let hidden = panel.hidden_terminals();
        if hidden.is_empty() {
            self.transcript.show_status("No hidden terminals");
            return;
        }
        let items = hidden
            .iter()
            .map(|id| {
                let session = panel
                    .tree()
                    .session(id)
                    .cloned()
                    .unwrap_or_else(|| crate::sidebar::Session { id: id.clone(), ..crate::sidebar::Session::default() });
                Item {
                    value: format!("/sidebar show-terminal {}", id.selector()),
                    label: crate::sidebar::title_of(&session),
                    description: crate::sidebar::path_of(&session),
                    ..Item::default()
                }
            })
            .collect();
        self.overlay = Some(Overlay::menu(HIDDEN_TERMINALS_TITLE, items));
        self.menu_object = None;
        self.sides.focus(None);
        self.refocus_sidebar = true;
    }

    fn show_terminal(&mut self, text: &str) {
        let Some(session) = SessionId::from_selector(text) else {
            self.transcript
                .show_warning("say which terminal: /sidebar show-terminal <provider/flavor:id>");
            return;
        };
        let hidden = self.sidebar.as_ref().is_some_and(|panel| panel.hidden_terminals().contains(&session));
        if !hidden {
            self.transcript
                .show_warning(&format!("no hidden terminal {}: {HIDDEN_TERMINALS_TITLE} lists them", session.selector()));
            return;
        }
        self.apply_sidebar_edit(&crate::sidebar::Edit::Window(WindowEdit::ShowTerminal { session }));
    }

    pub(super) fn terminal_window_rows(&self, row: Option<&SessionId>) -> Vec<Item> {
        let mut items = Vec::new();
        let Some(panel) = self.sidebar.as_ref() else {
            return items;
        };
        if self.source.read_only() {
            return items;
        }
        let Some(row) = row.filter(|row| panel.loose_rows().contains(row)) else {
            return items;
        };
        if !panel.filtering() && !panel.tree().kept.contains(row) {
            if panel.terminal_step(row, true).is_ok() {
                items.push(menu_row(MOVE_TERMINAL_UP, "/sidebar move-terminal-up"));
            }
            if panel.terminal_step(row, false).is_ok() {
                items.push(menu_row(MOVE_TERMINAL_DOWN, "/sidebar move-terminal-down"));
            }
        }
        items.push(menu_row(HIDE_TERMINAL, "/sidebar hide"));
        items
    }

    pub(super) fn refused_on_reference(&mut self, verb: &str, target: &crate::sidebar::panel::Target) -> bool {
        use crate::sidebar::panel::Target;
        let said = match target {
            Target::Participant { .. } if verb != "open" => PARTICIPANT_READ_ONLY,
            Target::Reference { .. } if !matches!(verb, "move-up" | "move-down" | "remove-reference") => REFERENCE_READ_ONLY,
            _ => return false,
        };
        self.transcript.show_warning(said);
        self.dirty = true;
        true
    }

    pub(super) fn reference_move(&self, target: &crate::sidebar::panel::Target, up: bool) -> Option<Result<WindowEdit, &'static str>> {
        let crate::sidebar::panel::Target::Reference { id, .. } = target else {
            return None;
        };
        Some(self.sidebar.as_ref()?.reference_step(id, up))
    }

    pub(super) fn terminal_move(&self, target: &crate::sidebar::panel::Target, up: bool) -> Result<WindowEdit, &'static str> {
        use crate::sidebar::panel::Target;
        let Target::Session { group: None, session, .. } = target else {
            return Err(NOT_RUN);
        };
        let panel = self.sidebar.as_ref().ok_or(GONE_TERMINAL_ROW)?;
        if !panel.loose_rows().contains(session) {
            return Err(GONE_TERMINAL_ROW);
        }
        if panel.tree().kept.contains(session) {
            return Err(KEPT_MOVES_IN_ITS_LIST);
        }
        panel.terminal_step(session, up)
    }

    pub(super) fn terminal_hide(&self, target: &crate::sidebar::panel::Target) -> Option<Result<WindowEdit, &'static str>> {
        use crate::sidebar::panel::Target;
        let Target::Session { group: None, session, .. } = target else {
            return None;
        };
        let standing = self.sidebar.as_ref().is_some_and(|panel| panel.loose_rows().contains(session));
        Some(if standing { Ok(WindowEdit::HideTerminal { session: session.clone() }) } else { Err(GONE_TERMINAL_ROW) })
    }

    fn read_change(&mut self, group: String, revision: u64) {
        self.list_history_at(&group, revision);
        if let Some((_, reading)) = &self.change_reading {
            self.transcript
                .show_status(&format!("Group change r{reading} is being read; one at a time"));
            return;
        }
        match self.source.begin_group_at(&group, revision) {
            Ok(token) => {
                self.source_actions.push_back(Asked { token, marks: false, memo: None });
                self.change_reading = Some((group, revision));
                self.transcript.show_status(&format!("Group change r{revision} loading"));
            }
            Err(error) => self.transcript.show_warning(&error),
        }
    }

    fn list_history_at(&mut self, group: &str, revision: u64) {
        let Some(shown) = self.history_shown.as_ref().filter(|shown| shown.group == group) else {
            return;
        };
        let mut overlay = shown.overlay();
        if let Some(at) = shown.row_of(revision) {
            overlay.highlight(at);
        }
        self.overlay = Some(overlay);
        self.menu_object = None;
        self.sides.focus(None);
        self.refocus_sidebar = true;
    }

    pub(super) fn change_landed(&mut self, group: String, revision: u64, result: Result<GroupChange, String>) {
        self.change_reading = None;
        let change = match result {
            Ok(change) => change,
            Err(error) => {
                self.transcript.show_warning(&error);
                return;
            }
        };
        let listed = self.overlay.as_ref().is_some_and(|overlay| overlay.title == GROUP_HISTORY_TITLE)
            && self.history_shown.as_ref().is_some_and(|shown| shown.group == group);
        if self.overlay.is_some() && !listed {
            return;
        }
        let Some(panel) = self.sidebar.as_ref() else {
            return;
        };
        let items = change_lines(&change, panel).iter().map(|line| menu_row(line, "")).collect();
        self.overlay = Some(Overlay::menu(GROUP_CHANGE_TITLE, items));
        self.change_shown = Some((group, revision));
        self.menu_object = None;
        self.sides.focus(None);
        self.refocus_sidebar = true;
        self.transcript
            .show_status(&format!("Group change r{revision} · read-only · Esc goes back to the history"));
    }

    pub(super) fn history_again(&mut self) {
        if let Some((group, revision)) = self.change_shown.take() {
            self.list_history_at(&group, revision);
        }
    }

    fn add_reference(&mut self, text: &str) {
        if self.source.read_only() {
            self.transcript.show_warning(crate::sidebar::source::READ_ONLY);
            return;
        }
        let Some(panel) = self.sidebar.as_ref() else {
            self.transcript.show_warning("the sidebar is not open");
            return;
        };
        if text.trim().is_empty() {
            self.overlay = Some(Overlay::input(ADD_REFERENCE, "/sidebar add-reference ", "", ADD_REFERENCE_HINT));
            self.menu_object = None;
            self.sides.focus(None);
            return;
        }
        let (db, topic) = reference_words(text);
        if db.is_empty() {
            self.transcript.show_warning(NO_DATABASE);
            return;
        }
        if !crate::sidebar::model::is_topic_id(&topic) {
            self.transcript.show_warning(NO_TOPIC);
            return;
        }
        let db = canonical_save::typed_path(&db, None).map_or(db, |path| path.to_string_lossy().into_owned());
        let mounted = panel.references().iter().any(|reference| reference.topic == topic && reference.db.as_deref() == Some(db.as_str()));
        if mounted {
            self.transcript
                .show_warning(&format!("reference_already_mounted: this window mounts {topic} from {db} already"));
            return;
        }
        let edit = WindowEdit::MountReference { id: crate::sidebar::source::fresh_id(), db, topic };
        self.apply_sidebar_edit(&crate::sidebar::Edit::Window(edit));
    }

    pub(super) fn reference_addable(&self) -> bool {
        !self.source.read_only() && self.sidebar.is_some()
    }
}

