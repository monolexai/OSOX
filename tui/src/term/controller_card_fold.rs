use super::*;
const SCOPE:&str="card-fold";
pub(super) struct Picker {key:SessionKey}

impl UiLoop {
    fn fold_scene(&self)->&Transcript {
        if self.bound.is_some(){self.conversation.as_ref().map(|conversation|conversation.transcript()).unwrap_or(&self.transcript)}
        else {&self.transcript}
    }

    pub(super) fn card_fold_command(&mut self,line:&str)->bool {
        if line.trim()!="/fold" {return false;}
        if self.native.is_some()||self.preview_only(){return false;}
        let choices=self.fold_scene().fold_choices();
        if choices.is_empty(){self.transcript.show_status("No retained cards to fold");self.dirty=true;return true;}
        let items=choices.into_iter().rev().take(256).map(|(id,label,expanded)|Item {
            label:format!("{} {label}",if expanded {"Collapse"}else{"Expand"}),value:id,
            description:"Changes only this card; Esc keeps its current state".into(),..Default::default()
        }).collect();
        self.card_fold=Some(Picker{key:self.draft_key()});
        self.overlay=Some(Overlay::value_menu("Card disclosure · newest first",items).scoped_to(SCOPE));
        self.dirty=true;true
    }

    pub(super) fn card_fold_key(&mut self,key:KeyEvent)->bool {
        let Some(overlay)=self.overlay.as_mut().filter(|overlay|overlay.in_scope(SCOPE)) else{return false;};
        let action=overlay.handle(key);
        match action {
            OverlayAction::Cancel=>{self.overlay=None;self.card_fold=None;},
            OverlayAction::Confirm{value,..}=>{
                let current=self.card_fold.as_ref().is_some_and(|picker|picker.key==self.draft_key());
                let changed=if !current {false}else if self.bound.is_some() {
                    self.conversation.as_mut().is_some_and(|conversation|conversation.toggle_card_fold(&value))
                }else{self.transcript.toggle_card_fold(&value)};
                if !changed {self.transcript.show_status("Card or session changed; reopen /fold");}
                self.overlay=None;self.card_fold=None;
            },
            _=>{},
        }
        self.dirty=true;true
    }
}

