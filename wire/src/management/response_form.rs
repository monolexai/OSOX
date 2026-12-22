use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const FORM_SCHEMA: &str = "ox.response_form.v1";
pub const RESPONSE_SCHEMA: &str = "ox.response.v1";
pub const NO_DEADLINE_MS: u64 = u64::MAX;
pub const NO_LIMIT: usize = u32::MAX as usize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseForm {
    pub schema: String,
    pub request_id: String,
    pub expires_at_ms: u64,
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Vec<String>>,
    pub prompt: String,
    pub required: bool,
    pub input: QuestionKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuestionKind {
    Choices {
        options: Vec<ResponseOption>,
        multiple: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<NoteInput>,
    },
    Text {
        secret: bool,
        #[serde(default = "no_limit")]
        max_chars: usize,
    },
}

fn no_limit() -> usize { NO_LIMIT }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteInput {
    #[serde(default = "no_limit")]
    pub max_chars: usize,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub schema: String,
    pub request_id: String,
    pub response_id: String,
    pub decision: Decision,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Decision {
    Answers { answers: Vec<Answer> },
    Refuse,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub question_id: String,
    pub value: AnswerValue,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnswerValue {
    Choices {
        option_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    Text { text: String },
}

fn answer_text(text: &str) -> bool {
    !text.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
}

impl ResponseForm {
    pub fn deadline_ms(&self) -> Option<u64> {
        (self.expires_at_ms != NO_DEADLINE_MS).then_some(self.expires_at_ms)
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.questions.is_empty() {
            return Err("response question count out of bounds");
        }
        for question in &self.questions {
            let text_input = |secret: bool| {
                if secret {
                    return Err("secret replies unsupported by management text transport");
                }
                Ok(())
            };
            match &question.input {
                QuestionKind::Choices { options, note, .. } => {
                    if options.is_empty() {
                        return Err("response option count out of bounds");
                    }
                    if let Some(note) = note { text_input(note.secret)?; }
                }
                QuestionKind::Text { secret, .. } => text_input(*secret)?,
            }
        }
        Ok(())
    }

    pub fn validate_response(&self, response: &Response, now_ms: u64) -> Result<(), &'static str> {
        response.encode()?;
        if self.deadline_ms().is_some_and(|deadline| now_ms >= deadline) {
            return Err("response request expired");
        }
        if response.request_id != self.request_id {
            return Err("foreign response request or invalid response identity");
        }
        let Decision::Answers { answers } = &response.decision else { return Ok(()); };
        let mut answered = BTreeSet::new();
        for answer in answers {
            answered.insert(&answer.question_id);
            let question = self.questions.iter().find(|q| q.id == answer.question_id)
                .ok_or("unknown question answer")?;
            match (&question.input, &answer.value) {
                (QuestionKind::Choices { multiple, note: note_input, .. }, AnswerValue::Choices { option_ids, note }) => {
                    if (!multiple && option_ids.len() > 1)
                        || (question.required && option_ids.is_empty()) {
                        return Err("invalid selected option count");
                    }
                    if let Some(note) = note {
                        note_input.as_ref().ok_or("question accepts no note")?;
                        if option_ids.is_empty() || !answer_text(note) || note.trim().is_empty() {
                            return Err("invalid answer note");
                        }
                    }
                }
                (QuestionKind::Text { .. }, AnswerValue::Text { text }) => {
                    if !answer_text(text) || (question.required && text.trim().is_empty()) {
                        return Err("invalid answer text");
                    }
                }
                _ => return Err("answer type does not match question"),
            }
        }
        if self.questions.iter().any(|q| q.required && !answered.contains(&q.id)) {
            return Err("required question unanswered");
        }
        Ok(())
    }
}

impl Response {
    pub fn decode(text: &str) -> Result<Self, &'static str> {
        let value: Self = serde_json::from_str(text).map_err(|_| "invalid structured response")?;
        Ok(value)
    }

    pub fn encode(&self) -> Result<String, &'static str> {
        let text = serde_json::to_string(self).map_err(|_| "response serialization failed")?;
        Ok(text)
    }
}

