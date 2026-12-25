use super::*;
use ox_protocol::ui::{Intent,PlanAction};
use serde_json::Value;

const REVIEW:&str="plan-review";
const NOTES:&str="plan-notes";
const APPROVE:&str="plan-approve";

#[derive(Default)]
pub(super) struct Review {
    data:Value,
    notes:String,
    pending:Option<(PlanAction,Instant)>,
    generation:u64,
    connection:String,
}

fn menu(data:&Value)->Overlay {
    let content=data["document"]["content"].as_str().unwrap_or("No proposed document.");
    let mut items=vec![Item{label:"Refresh plan".into(),value:"status".into(),help:content.into(),copy:content.into(),..Default::default()}];
    if data["enabled"]==true {
        if data["document"]["id"].is_string() {
            items.insert(0,Item{label:"Refine plan".into(),value:"refine".into(),help:content.into(),copy:content.into(),..Default::default()});
            items.push(Item{label:"Approve and execute…".into(),value:"approve".into(),help:content.into(),copy:content.into(),..Default::default()});
        }
        items.push(Item{label:"Cancel planning".into(),value:"cancel".into(),..Default::default()});
    } else {
        items.push(Item{label:"Enter plan mode".into(),value:"enter".into(),..Default::default()});
    }
    Overlay::value_menu("Plan review · F2 reads the document",items).scoped_to(REVIEW)
}

impl UiLoop {
    pub(super) fn plan_command(&mut self,line:&str)->bool {
        if self.bound.is_some()||self.preview_only(){return false;}
        let words:Vec<_>=line.split_whitespace().collect();
        if words.first()!=Some(&"/plan") {return false;}
        if !matches!(words.as_slice(),["/plan"]|["/plan","review"]|["/plan","status"]) {
            self.transcript.show_warning("Use /plan to review the current document and choose an action");
        } else {
            if self.plan_review.is_none(){self.plan_review=Some(Review::default());}
            self.send_plan_action(PlanAction::Status);
        }
        self.dirty=true;true
    }

    fn send_plan_action(&mut self,action:PlanAction) {
        if self.bound.is_some()||self.preview_only() {return;}
        let Some(review)=self.plan_review.as_mut() else{return;};
        if review.pending.is_some(){self.transcript.show_warning("Plan request is still pending; no duplicate was sent");return;}
        let status=action==PlanAction::Status;
        if !status&&!review.data["expected"].is_object() {
            self.transcript.show_warning("Session changed; refresh the plan before acting");return;
        }
        if action==PlanAction::Refine&&(review.notes.trim().is_empty()||review.notes.len()>64*1024) {
            self.transcript.show_warning("Review notes must contain 1–65536 bytes");return;
        }
        let intent=Intent::PlanReview{action,
            notes:(action==PlanAction::Refine).then(||review.notes.clone()),
            document_id:(!status).then(||review.data["document"]["id"].as_str().map(str::to_owned)).flatten(),
            expected:(!status).then(||review.data["expected"].clone())};
        review.generation=self.transcript.session_generation;
        review.connection=self.client.auth_owner_epoch().to_owned();
        match self.client.send_tracked(intent) {
            Ok(id)=>{self.transcript.plan_response_id=Some(id);review.pending=Some((action,Instant::now()));},
            Err(error)=>{
                if error.request_id.is_some(){review.pending=Some((action,Instant::now()));self.transcript.plan_response_id=error.request_id;}
                self.transcript.show_error(&error.message);
            },
        }
        self.dirty=true;
    }

    pub(super) fn poll_plan_review(&mut self) {
        let Some(review)=self.plan_review.as_mut() else{return;};
        if review.generation!=self.transcript.session_generation||review.connection!=self.client.auth_owner_epoch() {
            review.data=Value::Null;review.pending=None;
            self.transcript.plan_response_id=None;self.transcript.plan_response=None;
            if self.overlay.as_ref().is_some_and(|overlay|[REVIEW,NOTES,APPROVE].iter().any(|scope|overlay.in_scope(scope))){self.overlay=None;}
            return;
        }
        if let Some(response)=self.transcript.plan_response.take() {
            let action=review.pending.take().map(|pending|pending.0);
            if response["success"]!=true {
                self.transcript.show_error(response["error"].as_str().unwrap_or("Plan review failed; refresh before retrying"));
                review.data=Value::Null;
            } else {
                review.data=response["data"].clone();
                if matches!(action,Some(PlanAction::Approve|PlanAction::Refine)) {
                    self.overlay=None;
                    self.transcript.show_status("Plan request saved · execution belongs to the runtime");
                    if action==Some(PlanAction::Refine){review.notes.clear();}
                } else {self.overlay=Some(menu(&review.data));}
            }
            self.dirty=true;
        }
        if review.pending.is_some_and(|(_,started)|started.elapsed()>Duration::from_secs(30)) {
            review.pending=None;review.data=Value::Null;self.transcript.plan_response_id=None;
            self.transcript.show_warning("Plan reply timed out; outcome is unknown. /plan refreshes state without repeating the action");
            self.dirty=true;
        }
    }

    pub(super) fn plan_review_key(&mut self,key:KeyEvent)->bool {
        let Some(overlay)=self.overlay.as_mut() else{return false;};
        let notes=overlay.in_scope(NOTES);let approve=overlay.in_scope(APPROVE);
        if !notes&&!approve&&!overlay.in_scope(REVIEW){return false;}
        let action=overlay.handle(key);
        if notes {if let Some(review)=self.plan_review.as_mut(){review.notes=overlay.native_input_text().unwrap_or("").to_owned();}}
        match action {
            OverlayAction::Cancel=>{self.overlay=None;},
            OverlayAction::Confirm{value,..}=>{
                if notes {
                    if let Some(review)=self.plan_review.as_mut(){review.notes=value;}
                    self.send_plan_action(PlanAction::Refine);
                } else if approve {
                    if value=="approve" {self.send_plan_action(PlanAction::Approve);}
                    else if let Some(review)=&self.plan_review {self.overlay=Some(menu(&review.data));}
                } else {
                    match value.as_str() {
                        "refine"=>{let notes=self.plan_review.as_ref().map(|review|review.notes.as_str()).unwrap_or("");
                            self.overlay=Some(Overlay::input("Refine plan","",notes,"Enter submits exact notes · Shift+Enter adds a line · Esc closes").native_input().scoped_to(NOTES));},
                        "approve"=>{self.overlay=Some(Overlay::value_menu("Execute this reviewed plan?",vec![
                            Item{label:"Return to review".into(),value:"back".into(),..Default::default()},
                            Item{label:"Approve and execute".into(),value:"approve".into(),..Default::default()},
                        ]).scoped_to(APPROVE));},
                        "enter"=>self.send_plan_action(PlanAction::Enter),
                        "cancel"=>self.send_plan_action(PlanAction::Cancel),
                        _=>self.send_plan_action(PlanAction::Status),
                    }
                }
            },
            _=>{},
        }
        self.dirty=true;true
    }
}

