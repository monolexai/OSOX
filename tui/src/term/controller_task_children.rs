use super::ui_extension_controller::AgentEntry;
use super::*;
const SCOPE:&str="task-children";

impl UiLoop {
    pub(super) fn refresh_task_clock_views(&mut self)->bool {
        if self.bound.is_some() {
            if let Some(view)=self.conversation.as_mut() {
                let changed=view.refresh_task_clocks();
                self.transcript.copy_task_workzone(view.transcript());
                return changed;
            }
            false
        } else {self.transcript.refresh_task_clocks()}
    }
    fn task_child_scene(&self)->&Transcript {
        self.conversation.as_ref().filter(|_|self.bound.is_some()).map(|view|view.transcript()).unwrap_or(&self.transcript)
    }
    fn select_task_child_value(&mut self,text:&str)->Option<crate::sidebar::SessionId> {
        let value=serde_json::from_str::<serde_json::Value>(text).ok()?;
        let key=crate::work::zone::ChildKey {task_id:value["task_id"].as_str()?.into(),
            attempt_id:value["attempt_id"].as_str().map(str::to_owned)};
        if self.bound.is_some() {
            let view=self.conversation.as_mut()?;
            if !view.select_task_child(&key) {return None;}
            view.transcript().selected_task_child_target().cloned()
        } else {
            if !self.transcript.select_task_child(&key) {return None;}
            self.transcript.selected_task_child_target().cloned()
        }
    }
    fn listed_agent(&self,text:&str)->Option<crate::sidebar::SessionId> {
        let value=serde_json::from_str::<serde_json::Value>(text).ok()?;
        let task=value["task_id"].as_str()?;
        self.agent_entries().into_iter().find_map(|entry| match entry {
            AgentEntry::Agent {row,..} if row.key.task_id==task=>row.target,
            _=>None,
        })
    }
    pub(super) fn task_children_command(&mut self,line:&str)->bool {
        if line.trim()!="/children" {return false;}
        if self.native.is_some()||self.preview_only() {return false;}
        let selected=self.task_child_scene().selected_task_child_key().cloned();
        let items=self.agent_entries().into_iter().filter_map(|entry| {
            let AgentEntry::Agent {row,depth,..}=entry else{return None;};
            let value=if row.target.is_some() {serde_json::json!({
                "task_id":row.key.task_id,"attempt_id":row.key.attempt_id,
            }).to_string()}else{String::new()};
            let (label,description)=if row.text.is_empty() {(format!("{}{}","  ".repeat(depth),row.label),row.status)}
                else {(row.text,if row.target.is_some(){"Enter opens the recorded child session".into()}
                    else{"No recorded child session target".into()})};
            Some(Item {label,value,description,..Default::default()})
        }).collect::<Vec<_>>();
        if items.is_empty(){self.transcript.show_status("No recorded child tasks");self.dirty=true;return true;}
        let mut overlay=Overlay::value_menu("Child tasks · runtime order",items).scoped_to(SCOPE);
        if let Some(key)=selected {
            let value=serde_json::json!({"task_id":key.task_id,"attempt_id":key.attempt_id}).to_string();
            overlay.select_value(&value);
        }
        self.overlay=Some(overlay);self.dirty=true;true
    }

    pub(super) fn task_children_key(&mut self,key:KeyEvent)->bool {
        let Some(overlay)=self.overlay.as_mut().filter(|overlay|overlay.in_scope(SCOPE)) else{return false;};
        match overlay.handle(key) {
            OverlayAction::Cancel=>self.overlay=None,
            OverlayAction::Confirm{value,..}=>{
                let target=self.select_task_child_value(&value).or_else(||self.listed_agent(&value));
                self.overlay=None;
                if let Some(target)=target {self.open_agent(&target);}
                else {self.transcript.show_status("Child task or source changed; reopen /children");}
            },
            _=>{
                let value=self.overlay.as_ref().map(|overlay|overlay.selected_value().to_owned());
                if let Some(value)=value {self.select_task_child_value(&value);}
            },
        }
        self.dirty=true;true
    }
}

