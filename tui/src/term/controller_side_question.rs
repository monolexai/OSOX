use super::*;
use ox_protocol::ui::Intent;
const SCOPE:&str="side-question";

pub(super) struct Question {
    question:String,
    answer:Option<String>,
    error:Option<String>,
}
impl Question {
    fn overlay(&self)->Overlay {
        let body=self.answer.as_deref().or(self.error.as_deref()).unwrap_or("Answering…");
        let content=if self.question.is_empty() {body.to_owned()} else {format!("{}\n\n{body}",self.question)};
        Overlay::appearance_detail("Side question · Esc hides · /btw reopens",content).scoped_to(SCOPE)
    }
}

impl UiLoop {
    pub(super) fn side_question_command(&mut self,line:&str)->bool {
        if self.bound.is_some()||self.preview_only(){return false;}
        let line=line.trim();
        let Some(rest)=line.strip_prefix("/btw").filter(|rest|rest.is_empty()||rest.starts_with(char::is_whitespace)) else{return false;};
        let question=rest.trim();
        if let Some(current)=self.side_question.as_ref().filter(|_|question.is_empty()) {
            self.overlay=Some(current.overlay());
        } else {
            let mut current=Question{question:question.into(),answer:None,error:None};
            self.transcript.side_response = None;
            match self.client.send_tracked(Intent::SideQuestion{question:question.into()}) {
                Ok(id)=>self.transcript.side_response_id=Some(id),
                Err(error)=>{
                    self.transcript.side_response_id=error.request_id;
                    current.error=Some(error.message);
                },
            }
            self.overlay=Some(current.overlay());self.side_question=Some(current);
        }
        self.dirty=true;true
    }

    pub(super) fn poll_side_question(&mut self) {
        let Some(current)=self.side_question.as_mut() else{return;};
        let Some(response) = self.transcript.side_response.take() else { return };
        if response["success"] == true {
            if let Some(question)=response["data"]["question"].as_str() {current.question=question.into();}
            current.answer = match response["data"]["state"].as_str() {
                Some("empty") => Some("Use /btw <question> to ask outside the conversation".into()),
                Some("unavailable") => Some(match response["data"]["lastAttempt"].as_str() {
                    Some("completed") => "The previous side request completed. Its answer was held by the earlier runtime.",
                    Some("failed") => "The earlier runtime recorded a failed side request.",
                    _ => "The earlier runtime recorded this side request. Its final outcome is unknown.",
                }.into()),
                _ => response["data"]["answer"].as_str().map(str::to_owned),
            };
            current.error = current.answer.is_none().then(|| "The runtime returned no answer".into());
        } else {
            current.error = Some(response["error"].as_str().unwrap_or("Side question failed").into());
        }
        if self.overlay.as_ref().is_some_and(|overlay| overlay.in_scope(SCOPE)) { self.overlay = Some(current.overlay()); }
        self.dirty = true;
    }
}

