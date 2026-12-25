use super::*;
use crate::composer_packs::Snapshot;

const SCOPE:&str="composer-packs";
const PREVIEW:&str="composer-pack-preview";

fn picker(snapshot:&Snapshot)->Overlay {
    let mut items=Vec::new();
    for problem in snapshot.diagnostics() {items.push(Item{label:problem.clone(),..Default::default()});}
    for choice in snapshot.choices() {
        items.push(Item{label:format!("{}{}",choice.label,if snapshot.requested().unwrap_or(snapshot.effective_key())==choice.key {" · selected"}else{""}),
            description:choice.source.clone(),help:"F2 previews. Enter saves the captured definition. Esc keeps the current composer.".into(),
            value:choice.key.clone(),copy:choice.key.clone(),..Default::default()});
    }
    let mut overlay=Overlay::value_menu("Composer packs",items).scoped_to(SCOPE);
    overlay.select_value(snapshot.requested().unwrap_or(snapshot.effective_key()));overlay
}
fn preview(snapshot:&Snapshot,key:&str,width:usize)->Overlay {
    let selected=snapshot.preview(key);
    let rows=crate::composer_style::preview(selected.effective().cloned(),|| {
        let sample="Review a careful change\n한글 and emoji 🙂 remain editable";
        let material=crate::work::Input{separator:None,draft:sample,cursor:sample.chars().count(),placeholder:None,
            palette:None,footer:crate::work::zone::Footer { rows:vec!["Preview only · Esc returns".into()], ..Default::default() },
            context_gauge:None,overlay:None,bordered:true,runtime_row:false,raw:false,marks:&[],note:None};
        let width=width.clamp(12,100);
        let frame=crate::work::Work::default().view(&material,width,20);
        let mark=crate::term::compose::mark_color(sample,"");
        frame.rows.iter().enumerate().map(|(index,row)| {
            if frame.composer_rows.contains(&index) {
                crate::term::compose::composer_cells(&crate::term::compose::mark_row(row.text(),mark),width)
            } else if frame.footer_rows.contains(&index) {
                crate::term::compose::footer_cells(row.text())
            } else {row.text().to_owned()}
        }).collect()
    });
    Overlay::native_comparison("Composer preview",rows).scoped_to(PREVIEW)
}

impl UiLoop {
    pub(super) fn refresh_composer_keys(&mut self) {
        self.composer_keys=crate::composer_keys::Resolved::configured(&self.leader);
        self.transcript.refresh_tool_cards();
        crate::hotkeys::refresh_header(&mut self.transcript,self.client.profile());
        if let Some(conversation)=self.conversation.as_mut() {conversation.refresh_composer_keys();}
        self.prev_frame.clear();self.dirty=true;
    }

    pub(super) fn open_composer_picker(&mut self) {
        let snapshot=crate::composer_packs::capture();
        let mut overlay=picker(&snapshot);
        if let Some(parent)=self.overlay.take(){overlay.set_parent(parent);}
        self.composer_picker=Some(snapshot);self.overlay=Some(overlay);self.dirty=true;
    }
    pub(super) fn composer_pack_key(&mut self,key:KeyEvent)->bool {
        let Some(current)=self.overlay.as_ref() else{return false;};
        if current.in_scope(PREVIEW) {
            if key.code!=KeyCode::Esc {return false;}
            self.overlay=self.overlay.take().and_then(|mut overlay|overlay.take_parent());self.dirty=true;return true;
        }
        if !current.in_scope(SCOPE)||current.detail_open(){return false;}
        if key.code==KeyCode::Esc {
            self.overlay=self.overlay.take().and_then(|mut overlay|overlay.take_parent());
            self.composer_picker=None;self.dirty=true;return true;
        }
        if key.code==KeyCode::F(2) {
            let selected=current.selected_value().to_owned();
            let result=self.composer_picker.as_ref().ok_or_else(||"Reopen Composer packs".to_owned())
                .map(|snapshot|preview(snapshot,&selected,self.view.main_width()));
            match result {
                Ok(mut overlay)=>{if let Some(parent)=self.overlay.take(){overlay.set_parent(parent);}self.overlay=Some(overlay);},
                Err(error)=>self.transcript.show_error(&error),
            }
            self.dirty=true;return true;
        }
        if key.code!=KeyCode::Enter{return false;}
        let action=self.overlay.as_mut().expect("captured overlay").handle(key);
        if let OverlayAction::Confirm{value,..}=action {
            let result=self.composer_picker.as_ref().ok_or_else(||"Reopen Composer packs".to_owned()).and_then(|snapshot|snapshot.save(&value));
            match result {
                Ok(snapshot)=>{
                    crate::composer_style::set(snapshot.effective().cloned());
                    self.refresh_composer_keys();
                    let label=snapshot.choices().iter().find(|choice|choice.key==snapshot.effective_key()).map(|choice|choice.label.as_str()).unwrap_or("Classic");
                    let mut parent=self.overlay.take().and_then(|mut overlay|overlay.take_parent());
                    if let Some(parent)=parent.as_mut(){parent.accept_setting_value("appearance-composer-packs",label);}
                    self.overlay=parent;self.composer_picker=None;
                    self.transcript.show_status(&format!("Composer saved: {label}"));
                    self.input.preferred_visual_col=None;self.prev_frame.clear();
                },
                Err(error)=>self.transcript.show_error(&error),
            }
        }
        self.dirty=true;true
    }
}

