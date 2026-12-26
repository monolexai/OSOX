use base64::Engine as _;
use std::sync::{Mutex, MutexGuard};

const CLEAR: &str = "\x1b]7501;state=clear\x07";
const WORDS: usize = 200;

static STANDING: Mutex<Option<Conversation>> = Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) kind: &'static str,
    pub(crate) words: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Conversation {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) working: bool,
    pub(crate) question: Option<Question>,
}

fn standing() -> MutexGuard<'static, Option<Conversation>> {
    STANDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn shows(conversation: Option<Conversation>) {
    let mut said = standing();
    if *said == conversation {
        return;
    }
    let other = said.as_ref().map(|said| &said.id) != conversation.as_ref().map(|shown| &shown.id);
    let mut words = if other { CLEAR.to_owned() } else { String::new() };
    words.extend(conversation.as_ref().map(report));
    crate::notify::emit(words.as_bytes());
    *said = conversation;
}

pub(crate) fn prompt_start() -> String {
    format!("{}{}", crate::paint::PROMPT_START, standing().as_ref().map(report).unwrap_or_default())
}

pub(crate) fn led(line: &str) -> std::borrow::Cow<'_, str> {
    match crate::paint::prompt_mark_first(line) {
        (true, rest) => format!("{}{rest}", prompt_start()).into(),
        (false, line) => line.into(),
    }
}

fn report(shown: &Conversation) -> String {
    let (state, asks) = match &shown.question {
        Some(question) => ("blocked", format!(":kind={}{}", question.kind, field("msg", &question.words))),
        None if shown.working => ("working", String::new()),
        None => ("idle", String::new()),
    };
    let id: String = shown.id.chars().filter(|ch| !ch.is_control()).collect();
    format!("\x1b]7501;id={id}:state={state}:app=ox{}{asks}\x07", field("title", &shown.name))
}

fn field(name: &str, words: &str) -> String {
    let words: String = words
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|ch| !ch.is_control())
        .take(WORDS)
        .collect();
    if words.is_empty() {
        String::new()
    } else {
        format!(":{name}={}", base64::engine::general_purpose::STANDARD.encode(words))
    }
}
