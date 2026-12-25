use super::*;
use super::super::editor::ReferenceKind;

fn token(value:&str)->bool { !value.is_empty()&&value.len()<=512&&!value.chars().any(|ch|ch.is_whitespace()||ch.is_control()) }

impl UiLoop {
    fn reference_choices(&self,kind:ReferenceKind)->Vec<slash::SlashItem> {
        if self.bound.is_some()||self.native.is_some(){return Vec::new();}
        match kind {
            ReferenceKind::Skill=>
                self.transcript.skill_catalog.entries.iter().map(|(name,_)|name).filter(|name|token(name)).map(|name|slash::SlashItem{
                    value:format!("/skill:{name}"),label:format!("${name}"),description:"Use the runtime's skill".into()}).collect(),
            ReferenceKind::Model=>
                self.transcript.models.iter().filter(|(provider,id)|token(provider)&&token(id)).map(|(provider,id)|slash::SlashItem{
                    value:format!("^{provider}/{id}"),label:format!("^{provider}/{id}"),description:"Run a child task on this model".into()}).collect(),
        }
    }
    pub(super) fn reference_suggestions(&self)->Option<SlashPalette> {
        let (_,kind,query)=self.input.reference_query()?;
        SlashPalette::reference_choices(&self.input.before_cursor(),&query,&self.reference_choices(kind))
    }
    pub(super) fn accept_reference_key(&mut self,key:KeyEvent)->bool {
        if !key.modifiers.is_empty(){return false;}
        let Some((_,kind,query))=self.input.reference_query() else{return false;};
        let Some(choice)=self.palette.as_ref().and_then(|palette|palette.reference_choice(&self.input.before_cursor())).cloned() else{return false;};
        let exact=format!("{}{query}",match kind {ReferenceKind::Skill=>'$',ReferenceKind::Model=>'^'});
        if !matches!(key.code,KeyCode::Tab|KeyCode::Enter)&&!(key.code==KeyCode::Char(' ')&&choice.label==exact){return false;}
        if self.input.insert_reference(kind,&format!("[{}]",choice.label),&choice.value) {
            self.palette=None;self.history.reset_browse();self.dirty=true;
        }
        true
    }
}

