use super::{Action, Answer, AnswerValue, Decision, QuestionKind, Response, ResponseForm};
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Edit,
    ReviewAnswers,
    ReviewRefusal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Stay,
    Close,
    Submit,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    form: ResponseForm,
    response_id: String,
    answers: BTreeMap<String, AnswerValue>,
    text: BTreeMap<String, String>,
    question: usize,
    option: usize,
    note_focus: bool,
    phase: Phase,
    scroll: usize,
    scroll_limit: usize,
    page_rows: usize,
    submitted: bool,
}
impl Draft {
    pub(crate) fn new(
        form: ResponseForm,
        response_id: String,
        request_id: &str,
    ) -> Result<Self, String> {
        form.validate().map_err(str::to_owned)?;
        if form.request_id != request_id {
            return Err("Form does not identify the captured request".into());
        }
        Ok(Self {
            form,
            response_id,
            answers: BTreeMap::new(),
            text: BTreeMap::new(),
            question: 0,
            option: 0,
            note_focus: false,
            phase: Phase::Edit,
            scroll: 0,
            scroll_limit: 0,
            page_rows: 0,
            submitted: false,
        })
    }
    pub(crate) fn reopen(&mut self) -> Result<(), String> {
        if self.submitted {
            return Err("This exact response was already dispatched; retained for reconciliation, not resent".into());
        }
        self.phase = Phase::Edit;
        self.scroll = 0;
        Ok(())
    }
    pub(crate) fn invalidate_view(&mut self) {
        self.page_rows = 0;
    }
    pub(crate) fn mark_submitted(&mut self) {
        self.submitted = true;
    }
    pub(crate) fn refused(&mut self, response_id: String) {
        self.response_id = response_id;
        self.submitted = false;
        self.phase = Phase::Edit;
    }
    pub(crate) fn rebind_unsent(&mut self,response_id:String)->Result<(),String> {
        if self.submitted {return Err("A dispatched response keeps its original receipt identity".into());}
        self.response_id=response_id;
        self.phase=Phase::Edit;
        Ok(())
    }
    fn response(&self, refuse: bool) -> Response {
        Response {
            schema: super::response_form::RESPONSE_SCHEMA.into(),
            request_id: self.form.request_id.clone(),
            response_id: self.response_id.clone(),
            decision: if refuse {
                Decision::Refuse
            } else {
                Decision::Answers {
                    answers: self
                        .form
                        .questions
                        .iter()
                        .filter_map(|q| {
                            self.answers.get(&q.id).map(|value| Answer {
                                question_id: q.id.clone(),
                                value: match value {
                                    AnswerValue::Choices { option_ids, .. } => AnswerValue::Choices {
                                        option_ids: option_ids.clone(),
                                        note: self.note(&q.id).map(str::to_owned),
                                    },
                                    other => other.clone(),
                                },
                            })
                        })
                        .collect(),
                }
            },
        }
    }
    fn note(&self, id: &str) -> Option<&str> {
        let question = self.form.questions.iter().find(|q| q.id == id)?;
        if !matches!(question.input, QuestionKind::Choices { note: Some(_), .. }) { return None; }
        self.text.get(id).map(String::as_str).filter(|text| !text.trim().is_empty())
    }
    pub(crate) fn payload(&self, now_ms: u64) -> Result<String, String> {
        if self.submitted {
            return Err("Response already dispatched; do not repeat".into());
        }
        let response = self.response(self.phase == Phase::ReviewRefusal);
        self.form
            .validate_response(&response, now_ms)
            .map_err(str::to_owned)?;
        response.encode().map_err(str::to_owned)
    }
    fn review(&mut self, refuse: bool, now_ms: u64) -> Result<(), String> {
        let response = self.response(refuse);
        self.form
            .validate_response(&response, now_ms)
            .map_err(str::to_owned)?;
        self.note_focus = false;
        self.phase = if refuse {
            Phase::ReviewRefusal
        } else {
            Phase::ReviewAnswers
        };
        self.scroll = 0;
        Ok(())
    }
    pub(crate) fn paste(&mut self, text: &str) -> Result<(), String> {
        if self.submitted {
            return Err("Return to editing before changing an answer".into());
        }
        let q = &self.form.questions[self.question];
        match &q.input {
            QuestionKind::Text { .. } => {}
            QuestionKind::Choices { note: Some(_), .. } if self.note_focus => {}
            QuestionKind::Choices { note: Some(_), .. } => {
                return Err("Select options with Space; F3 edits this question's note".into())
            }
            QuestionKind::Choices { .. } => {
                return Err("Select options with Space; this question does not accept text".into())
            }
        }
        self.text.entry(q.id.clone()).or_default().push_str(text);
        if matches!(q.input, QuestionKind::Text { .. }) {
            self.answers.remove(&q.id);
        }
        Ok(())
    }
    pub(crate) fn key(&mut self, key: KeyEvent, now_ms: u64) -> Result<Event, String> {
        if self.submitted {
            return Err("Response already dispatched; do not repeat".into());
        }
        if key.code == KeyCode::Esc && self.phase == Phase::Edit && self.note_focus {
            self.note_focus = false;
            return Ok(Event::Stay);
        }
        match key.code {
            KeyCode::PageDown => {
                self.scroll = self
                    .scroll
                    .saturating_add(self.page_rows)
                    .min(self.scroll_limit);
                return Ok(Event::Stay);
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(self.page_rows);
                return Ok(Event::Stay);
            }
            KeyCode::Esc => {
                if self.phase == Phase::Edit {
                    return Ok(Event::Close);
                }
                self.phase = Phase::Edit;
                self.scroll = 0;
                return Ok(Event::Stay);
            }
            KeyCode::F(2) => {
                self.review(false, now_ms)?;
                return Ok(Event::Stay);
            }
            KeyCode::F(4) => {
                self.review(true, now_ms)?;
                return Ok(Event::Stay);
            }
            KeyCode::F(3) if self.phase == Phase::Edit => {
                if !matches!(self.form.questions[self.question].input, QuestionKind::Choices { note: Some(_), .. }) {
                    return Err("This question accepts no note".into());
                }
                self.note_focus = !self.note_focus;
                return Ok(Event::Stay);
            }
            _ => {}
        }
        if self.phase == Phase::Edit && self.note_focus {
            return self.note_key(key);
        }
        if self.phase != Phase::Edit {
            return Ok(if key.code == KeyCode::Enter {
                self.payload(now_ms)?;
                Event::Submit
            } else {
                Event::Stay
            });
        }
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                let n = self.form.questions.len();
                self.question = if key.code == KeyCode::BackTab
                    || key.modifiers.contains(KeyModifiers::SHIFT)
                {
                    (self.question + n - 1) % n
                } else {
                    (self.question + 1) % n
                };
                self.option = 0;
                self.note_focus = false;
                self.scroll = 0;
            }
            KeyCode::Up | KeyCode::Down => {
                if let QuestionKind::Choices { options, .. } =
                    &self.form.questions[self.question].input
                {
                    self.option = if key.code == KeyCode::Up {
                        self.option.saturating_sub(1)
                    } else {
                        (self.option + 1).min(options.len() - 1)
                    };
                    self.scroll = 0;
                }
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => self.paste("\n")?,
            KeyCode::Enter => {
                let q = &self.form.questions[self.question];
                match &q.input {
                    QuestionKind::Text { .. } => {
                        let text = self.text.get(&q.id).cloned().unwrap_or_default();
                        self.answers
                            .insert(q.id.clone(), AnswerValue::Text { text });
                        self.question = (self.question + 1) % self.form.questions.len();
                        self.option = 0;
                        self.scroll = 0;
                    }
                    QuestionKind::Choices { .. } => self.select(),
                }
            }
            KeyCode::Char(' ')
                if matches!(
                    self.form.questions[self.question].input,
                    QuestionKind::Choices { .. }
                ) =>
            {
                self.select()
            }
            KeyCode::Delete => {
                let q = &self.form.questions[self.question];
                self.answers.remove(&q.id);
                self.text.remove(&q.id);
            }
            KeyCode::Backspace => {
                let q = &self.form.questions[self.question];
                if matches!(q.input, QuestionKind::Text { .. }) {
                    self.text.entry(q.id.clone()).or_default().pop();
                    self.answers.remove(&q.id);
                }
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) =>
            {
                self.paste(&ch.to_string())?
            }
            _ => {}
        }
        Ok(Event::Stay)
    }
    fn note_key(&mut self, key: KeyEvent) -> Result<Event, String> {
        let id = self.form.questions[self.question].id.clone();
        match key.code {
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => self.paste("\n")?,
            KeyCode::Enter => self.note_focus = false,
            KeyCode::Backspace => {
                self.text.entry(id).or_default().pop();
            }
            KeyCode::Delete => {
                self.text.remove(&id);
            }
            KeyCode::Char(ch)
                if !ch.is_control()
                    && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT) =>
            {
                self.paste(&ch.to_string())?
            }
            _ => {}
        }
        Ok(Event::Stay)
    }
    fn select(&mut self) {
        let q = &self.form.questions[self.question];
        let QuestionKind::Choices { options, multiple, .. } = &q.input else {
            return;
        };
        let selected = self
            .answers
            .entry(q.id.clone())
            .or_insert_with(|| AnswerValue::Choices { option_ids: vec![], note: None });
        let AnswerValue::Choices { option_ids, .. } = selected else {
            return;
        };
        let id = &options[self.option].id;
        if *multiple {
            if let Some(at) = option_ids.iter().position(|v| v == id) {
                option_ids.remove(at);
            } else {
                option_ids.push(id.clone());
            }
        } else {
            *option_ids = vec![id.clone()];
        }
    }
    pub(crate) fn rows(
        &mut self,
        action: &Action,
        notice: &str,
        width: usize,
        height: usize,
    ) -> Vec<String> {
        let mut lines = vec![
            format!(
                "Respond to {} / {} / {} / {}",
                action.target.owner,
                action.target.provider,
                action.target.flavor,
                action.target.session_id
            ),
            format!(
                "Request {} · response {} · {}",
                self.form.request_id,
                self.response_id,
                self.form
                    .deadline_ms()
                    .map_or_else(|| "no deadline".to_owned(), |ms| format!("expires {ms}"))
            ),
        ];
        if let Some(a) = &action.attention {
            lines.push(format!(
                "Request target {} / {} / {} / {}",
                a.target.owner, a.target.provider, a.target.flavor, a.target.session_id
            ));
            lines.push(format!(
                "Connection {} · turn {}",
                a.connection_id, a.turn_id.as_deref().unwrap_or("unknown")
            ));
        }
        let context = std::mem::take(&mut lines);
        if self.phase != Phase::Edit {
            lines.extend(context.clone());
        }
        match self.phase {
            Phase::Edit => {
                let q = &self.form.questions[self.question];
                lines.push(format!(
                    "Question {}/{} · {} · {}",
                    self.question + 1,
                    self.form.questions.len(),
                    q.id,
                    if q.required { "required" } else { "optional" }
                ));
                if let Some(header) = &q.header {
                    lines.push(format!("[{header}]"));
                }
                lines.push(q.prompt.clone());
                detail_lines(q, &mut lines);
                match &q.input {
                    QuestionKind::Choices { options, multiple, note } => {
                        lines.push(
                            if *multiple {
                                "Choose any applicable options; Space toggles"
                            } else {
                                "Choose one option; Space selects"
                            }
                            .into(),
                        );
                        lines.push(format!(
                            "Cursor: {} (highlight is not an answer)",
                            options[self.option].label
                        ));
                        for (i, option) in options.iter().enumerate() {
                            let checked = matches!(self.answers.get(&q.id), Some(AnswerValue::Choices { option_ids, .. }) if option_ids.contains(&option.id));
                            lines.push(format!(
                                "{} [{}] {}",
                                if i == self.option { ">" } else { " " },
                                if checked { "x" } else { " " },
                                option.label
                            ));
                            if let Some(description) = &option.description {
                                lines.push(format!("      {description}"));
                            }
                        }
                        if note.is_some() {
                            lines.push(format!(
                                "Note (optional, sent with the selection) · F3 {}",
                                if self.note_focus { "back to options · Shift+Enter newline" } else { "edit note" }
                            ));
                            lines.extend(
                                self.text.get(&q.id).map(String::as_str).unwrap_or("")
                                    .split('\n').map(|line| format!("│ {line}")),
                            );
                        }
                    }
                    QuestionKind::Text { .. } => {
                        lines.push("Text · Enter saves · Shift+Enter newline".to_owned());
                        lines.extend(
                            self.text
                                .get(&q.id)
                                .map(String::as_str)
                                .unwrap_or("")
                                .split('\n')
                                .map(|line| format!("│ {line}")),
                        );
                        lines.push(
                            if self.answers.contains_key(&q.id) {
                                "Saved"
                            } else {
                                "Not saved"
                            }
                            .into(),
                        );
                    }
                }
                lines.push("Tab/ShiftTab question · Delete clears · F6/ShiftF6 request".into());
            }
            Phase::ReviewAnswers => {
                lines.push("Review all answers — Enter sends once; Esc returns to editing".into());
                for q in &self.form.questions {
                    lines.push(match &q.header {
                        Some(header) => format!("{} [{header}]: {}", q.id, q.prompt),
                        None => format!("{}: {}", q.id, q.prompt),
                    });
                    detail_lines(q, &mut lines);
                    match self.answers.get(&q.id) {
                        Some(AnswerValue::Text { text }) => {
                            lines.extend(text.split('\n').map(str::to_owned))
                        }
                        Some(AnswerValue::Choices { option_ids, .. }) => {
                            if let QuestionKind::Choices { options, .. } = &q.input {
                                lines.push(
                                    options
                                        .iter()
                                        .filter(|o| option_ids.contains(&o.id))
                                        .map(|o| o.label.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                );
                            }
                            if let Some(note) = self.note(&q.id) {
                                lines.push("Note:".into());
                                lines.extend(note.split('\n').map(str::to_owned));
                            }
                        }
                        None => lines.push("Not answered (optional)".into()),
                    }
                }
            }
            Phase::ReviewRefusal => {
                lines.push(
                    "Refuse this entire request — Enter sends refusal once; Esc returns to editing"
                        .into(),
                );
                for q in &self.form.questions {
                    if q.detail.is_some() {
                        lines.push(format!("{}: {}", q.id, q.prompt));
                        detail_lines(q, &mut lines);
                    }
                }
            }
        }
        if self.phase == Phase::Edit {
            lines.extend(context);
        }
        if !notice.is_empty() {
            lines.push(format!("Status: {notice}"));
        }
        let clean = |line: &str| {
            line.replace('\t', "⇥")
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
        };
        let body: Vec<_> = lines
            .into_iter()
            .flat_map(|s| crate::paint::wrap_cols(&clean(&s), width.max(1)))
            .collect();
        let notice = clean(notice);
        let budget = if width == 0 {
            0
        } else {
            height.saturating_sub(3)
        };
        self.page_rows = budget;
        self.scroll_limit = body.len().saturating_sub(budget.max(1));
        self.scroll = self.scroll.min(self.scroll_limit);
        let mut out = vec![format!(
            "Form {}/{} · PgUp/PgDn scroll",
            self.scroll + 1,
            body.len()
        )];
        out.extend(body.into_iter().skip(self.scroll).take(budget));
        out.push(notice);
        let hint=match self.phase {
            Phase::Edit if self.note_focus=>"Esc leave note · F2 review",
            Phase::Edit=>"F2 review · F4 refuse · Esc back",
            Phase::ReviewAnswers=>"Enter send · Esc edit",
            Phase::ReviewRefusal=>"Enter refuse · Esc edit",
        };
        out.push(hint.into());
        out.into_iter()
            .take(height)
            .map(|s| crate::paint::truncate_cells(&s, width))
            .collect()
    }
}
fn detail_lines(q: &super::Question, lines: &mut Vec<String>) {
    let Some(detail) = &q.detail else { return };
    lines.push(format!("Owner evidence (read-only, {} lines):", detail.len()));
    for line in detail {
        let mut shown = String::with_capacity(line.len());
        let mut column = 0;
        for ch in line.chars() {
            if ch == '\t' {
                let stop = 8 - column % 8;
                shown.extend(std::iter::repeat_n(' ', stop));
                column += stop;
            } else {
                shown.push(ch);
                column += 1;
            }
        }
        lines.push(format!("┊ {shown}"));
    }
    lines.push("End of owner evidence".into());
}
