use super::*;
use crate::sidebar::SessionId;
use crate::terminal_source::PastQuestion;

pub(super) const QUESTIONS: &str = "Questions…";
pub(super) const SCOPE: &str = "past-questions";
pub(super) const ANSWERS: &str = "open-question";

const TITLE: &str = "Questions";
const ANSWER: &str = "/question-answer ";
const OWN: &str = "own";
const GO: &str = "go";
const AWAY: &str = "away";

#[derive(Default)]
pub(super) struct Screen {
    pub(super) waiting: bool,
    rows: Vec<PastQuestion>,
}

fn one_line(text: &str) -> String {
    text.chars().map(|ch| if ch.is_control() { ' ' } else { ch }).collect::<String>().trim().to_owned()
}

fn span(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h", seconds / 3600),
    }
}

fn outcome(question: &PastQuestion) -> String {
    if question.open.is_some() { return "not answered yet".to_owned(); }
    let took = format!("after {}", span(question.took_ms));
    match &question.by {
        None => format!("went on {took}"),
        Some(by) => format!("{} · {} · {took}", one_line(question.answer.as_deref().unwrap_or("answered")), one_line(by)),
    }
}

fn row(index: usize, question: &PastQuestion, now: chrono::DateTime<chrono::Utc>) -> Item {
    let (title, outcome) = (one_line(&question.title), outcome(question));
    Item {
        value: if question.session.is_some() || question.open.is_some() { index.to_string() } else { String::new() },
        label: one_line(&question.words),
        description: format!("{outcome} · {title} · {}", recent_sessions::age(question.at, now)),
        help: format!("{}\n{outcome}\n{title}\n{}", question.words,
            question.at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")),
        ..Item::default()
    }
}

impl UiLoop {
    fn questions_menu(&mut self, items: Vec<Item>) {
        let mut menu = Overlay::value_menu(TITLE, items).headed(("Question", "Answer")).scoped_to(SCOPE);
        menu.highlight(0);
        self.overlay = Some(menu);
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }

    pub(super) fn read_questions(&mut self) {
        if !self.questions.waiting {
            if let Err(why) = self.terminals.read_questions() {
                self.questions_menu(vec![menu_row(&why, "")]);
                return;
            }
            self.questions.waiting = true;
        }
        self.questions_menu(vec![menu_row("Reading the questions…", "")]);
    }

    pub(super) fn poll_questions(&mut self) {
        if let Some(answered) = self.terminals.poll_answered() {
            match answered {
                Ok(said) => self.transcript.show_status(&said),
                Err(why) => self.transcript.show_warning(&why),
            }
            self.dirty = true;
        }
        let Some(answer) = self.terminals.poll_questions() else { return };
        self.questions.waiting = false;
        self.dirty = true;
        if !self.overlay.as_ref().is_some_and(|menu| menu.in_scope(SCOPE)) { return; }
        match answer {
            Ok(mut rows) => {
                rows.sort_by_key(|question| question.open.is_none());
                let now = chrono::Utc::now();
                let items = rows.iter().enumerate().map(|(index, question)| row(index, question, now)).collect::<Vec<_>>();
                self.questions.rows = rows;
                self.questions_menu(if items.is_empty() { vec![menu_row("No terminal has asked anything yet.", "")] } else { items });
            }
            Err(why) => self.questions_menu(vec![menu_row(&why, "")]),
        }
    }

    pub(super) fn pick_question(&mut self, value: &str) {
        let Some(question) = self.question_at(value) else { return };
        if question.open.is_some() {
            let answer = |label: &str, what: &str| Item { label: one_line(label), value: format!("{value} {what}"), ..Item::default() };
            let mut items = question.choices.iter().enumerate().map(|(at, choice)| answer(choice, &at.to_string())).collect::<Vec<_>>();
            items.extend([answer("Something else…", OWN), answer("Go to the terminal", GO), answer("Put it away", AWAY)]);
            self.overlay = Some(Overlay::value_menu(&one_line(&question.words), items).scoped_to(ANSWERS));
            self.dirty = true;
            return;
        }
        let session = question.session.clone();
        self.go_to_question(session);
    }

    fn question_at(&self, value: &str) -> Option<&PastQuestion> {
        self.questions.rows.get(value.parse::<usize>().ok()?)
    }

    fn go_to_question(&mut self, session: Option<SessionId>) {
        let Some(session) = session else { return };
        self.overlay = None;
        self.dirty = true;
        self.bind(session);
    }

    pub(super) fn pick_answer(&mut self, value: &str) {
        let Some((question, what)) = value.split_once(' ').and_then(|(index, what)| Some((self.question_at(index)?, what))) else { return };
        let Some(open) = question.open.clone() else { return };
        match what {
            OWN => {
                self.overlay = Some(Overlay::input(&one_line(&question.words), &format!("{ANSWER}{open} "), "", "your answer goes to the terminal as a message"));
                self.dirty = true;
            }
            GO => {
                let session = question.session.clone();
                self.go_to_question(session);
            }
            AWAY => self.answer_question(&open, None),
            at => if let Some(choice) = at.parse::<usize>().ok().and_then(|at| question.choices.get(at).cloned()) {
                self.answer_question(&open, Some(&choice));
            },
        }
    }

    pub(super) fn question_command(&mut self, command: &str) -> bool {
        let Some((open, answer)) = command.strip_prefix(ANSWER).and_then(|rest| rest.split_once(' ')) else { return false };
        if answer.trim().is_empty() { self.transcript.show_warning("Write an answer"); } else { self.answer_question(open, Some(answer.trim())); }
        true
    }

    fn answer_question(&mut self, open: &str, answer: Option<&str>) {
        self.overlay = None;
        self.dirty = true;
        match self.terminals.answer_question(open, answer) {
            Ok(()) => self.transcript.show_status(if answer.is_some() { "Sending the answer…" } else { "Putting the question away…" }),
            Err(why) => self.transcript.show_warning(&why),
        }
    }

    pub(super) fn report_looking(&mut self) {
        let session = self.active_session().filter(|_| self.outer_focus != Some(false) && !self.covers(Menu::Sidebar));
        self.terminals.looking(session.as_ref());
    }
}
