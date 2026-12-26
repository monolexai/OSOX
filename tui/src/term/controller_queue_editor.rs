use super::*;
use crate::paint::CompactionQueued;
use ox_protocol::ui::Intent;

const MENU:&str="restored-queue";
const EDIT:&str="restored-queue-edit";
pub(super) struct Editor {
    key:SessionKey,
    editing:Option<usize>,
}

fn menu(items:&[CompactionQueued])->Overlay {
    let mut rows=vec![Item{label:format!("Queue all {} messages",items.len()),value:"submit".into(),
        description:"Each message keeps its own boundary and scheduling mode".into(),..Default::default()},
        Item{label:"Queue the first message".into(),value:"submit-one".into(),..Default::default()}];
    for (index,item) in items.iter().enumerate() {
        rows.push(Item{label:format!("Edit #{} · {} · {} images",index+1,if item.follow_up {"follow-up"}else{"steering"},item.images.len()),
            description:item.text.chars().take(160).collect(),help:item.text.clone(),copy:item.text.clone(),
            value:format!("edit:{index}"),..Default::default()});
    }
    rows.push(Item{label:"Discard these restored drafts".into(),value:"discard".into(),..Default::default()});
    Overlay::value_menu("Restored queue · Esc keeps it · /queue-editor reopens",rows).scoped_to(MENU)
}

impl UiLoop {
    pub(super) fn open_restored_queue(&mut self,items:Vec<CompactionQueued>) {
        let key=self.draft_key();
        let rows=self.drafts.queued.entry(key.clone()).or_default();rows.extend(items);
        if rows.is_empty() {self.transcript.show_status("No queued messages to restore");self.dirty=true;return;}
        self.overlay=Some(menu(rows));
        self.queue_editor=Some(Editor{key,editing:None});
        self.dirty=true;
    }

    pub(super) fn queue_editor_command(&mut self,line:&str)->bool {
        if line.trim()!="/queue-editor"||self.bound.is_some()||self.native.is_some(){return false;}
        let key=self.draft_key();
        if self.drafts.queued.get(&key).is_some_and(|rows|!rows.is_empty()) {self.open_restored_queue(Vec::new());}
        else {
            match crate::commands::take_queue_drafts(&mut self.client,&mut self.transcript) {
                Ok(rows)=>self.open_restored_queue(rows),Err(error)=>self.transcript.show_error(&error),
            }
        }
        self.dirty=true;true
    }

    fn queue_editor_owner(&self)->bool {
        self.bound.is_none()&&self.native.is_none()
            &&self.queue_editor.as_ref().is_some_and(|editor|editor.key==self.draft_key())
    }

    fn submit_restored_queue(&mut self,one:bool) {
        if !self.queue_editor_owner(){self.transcript.show_error("The queue owner changed; reopen the original session before submitting");return;}
        let key=self.queue_editor.as_ref().unwrap().key.clone();
        let mut rows=std::collections::VecDeque::from(self.drafts.queued.remove(&key).unwrap_or_default());
        let mut sent=0;
        while let Some(item)=rows.pop_front() {
            let intent=Intent::SubmitQueued{message:item.text.clone(),images:item.images.clone(),follow_up:item.follow_up,
                session_generation:self.transcript.session_generation};
            match self.client.send_tracked(intent) {
                Ok(id)=>{self.transcript.track_submitted_draft(id,item);sent+=1;},
                Err(failure)=>{
                    let uncertain=failure.request_id.is_some();
                    if let Some(id)=failure.request_id {
                        self.transcript.track_submitted_draft(id,item);
                    } else {rows.push_front(item);}
                    self.transcript.show_error(&if uncertain {format!("Queue entry outcome is unknown after a write attempt: {}",failure.message)}else{failure.message});break;
                },
            }
            if one {break;}
        }
        if rows.is_empty(){self.overlay=None;self.queue_editor=None;}
        else {
            let rows:Vec<_>=rows.into();self.overlay=Some(menu(&rows));self.drafts.queued.insert(key,rows);
        }
        if sent>0 {self.transcript.show_status(&format!("Submitted {sent} separate queued messages; waiting for owner receipts"));}
        self.dirty=true;
    }

    pub(super) fn restored_queue_key(&mut self,key:KeyEvent)->bool {
        let Some(overlay)=self.overlay.as_mut() else{return false;};
        let editing=overlay.in_scope(EDIT);
        if !editing&&!overlay.in_scope(MENU){return false;}
        let action=overlay.handle(key);
        match action {
            OverlayAction::Cancel=>{
                if editing {
                    if let Some(editor)=self.queue_editor.as_mut(){editor.editing=None;
                        self.overlay=Some(menu(self.drafts.queued.get(&editor.key).map(Vec::as_slice).unwrap_or(&[])));}
                } else {self.overlay=None;self.transcript.show_status("Restored messages kept; /queue-editor reopens them");}
            },
            OverlayAction::Confirm{value,..}=>{
                if editing {
                    let editor=self.queue_editor.as_mut().unwrap();
                    if let Some(index)=editor.editing.take() {
                        if let Some(rows)=self.drafts.queued.get_mut(&editor.key) {
                            if let Some(item)=rows.get_mut(index){item.text=value;}
                            self.overlay=Some(menu(rows));
                        }
                    }
                } else {
                    match value.as_str() {
                        "submit"=>self.submit_restored_queue(false),
                        "submit-one"=>self.submit_restored_queue(true),
                        "discard"=>{let key=self.queue_editor.as_ref().unwrap().key.clone();self.drafts.queued.remove(&key);self.queue_editor=None;self.overlay=None;},
                        _=>{
                            let index=value.strip_prefix("edit:").and_then(|index|index.parse::<usize>().ok());
                            if let Some(index)=index {
                                let editor=self.queue_editor.as_mut().unwrap();
                                if let Some(item)=self.drafts.queued.get(&editor.key).and_then(|rows|rows.get(index)) {
                                    editor.editing=Some(index);
                                    let mut overlay=Overlay::input("Edit one queued message","",&item.text,
                                        "Enter saves exact text · Shift+Enter adds a line · existing images are retained").native_input().scoped_to(EDIT);
                                    if !item.images.is_empty(){overlay=overlay.allow_empty_input();}
                                    self.overlay=Some(overlay);
                                }
                            }
                        },
                    }
                }
            },
            _=>{},
        }
        self.dirty=true;true
    }
}

