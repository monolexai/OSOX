use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use canonical_core::{controls::{Control, Input, Invocation, Role}, session_control::{Binding, Snapshot}};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(super) const PROFILE: &str = "monolex.settings-choice.v1";
const PREFIX: &str = "settings-v1.";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Selection { model: String, effort: Option<String>, speed: Option<String> }

fn decode(token: &str) -> Result<Selection, String> {
    let bytes=URL_SAFE_NO_PAD.decode(token.strip_prefix(PREFIX).ok_or("Invalid settings choice")?).map_err(|_|"Invalid settings encoding")?;
    let value:Selection=serde_json::from_slice(&bytes).map_err(|_|"Invalid settings tuple")?;
    for text in std::iter::once(&value.model).chain(value.effort.iter()).chain(value.speed.iter()) {
        if text.chars().any(char::is_control) { return Err("Invalid settings value".into()); }
    }
    Ok(value)
}

#[derive(Clone)]
pub(super) struct Form {
    binding: Binding,
    control: Control,
    descriptor: String,
    choices: Vec<(String,Selection)>,
    selected: [Option<Option<String>>;3],
}

#[derive(Serialize,Deserialize)]
pub(super) struct Action { binding: Binding, control: String, revision: String, descriptor: String, axis: usize, value: Option<String> }

pub(super) fn advertised(snapshot:&Snapshot,id:&str)->bool {
    snapshot.descriptor(id).is_some_and(|d|d.capability.native_profile.as_deref()==Some(PROFILE))
}

pub(super) fn model_title(snapshot:&Snapshot,model:&str)->Option<String> {
    snapshot.parts.catalog.value.as_ref().and_then(|catalog|catalog.controls.iter()
        .filter(|control|control.role==Role::Model&&!advertised(snapshot,&control.id))
        .find_map(|control|match &control.input {
            Input::Choice{options,..}=>options.iter().find(|option|option.value==model).map(|option|option.title.clone()),
            _=>None,
        }))
}

pub(super) fn model_label(snapshot:&Snapshot,model:&str)->String {
    model_title(snapshot,model).unwrap_or_else(||model.to_owned())
}

impl Form {
    pub(super) fn open(snapshot:&Snapshot,control:&Control,previous:Option<&Self>)->Result<Self,String> {
        let Input::Choice{options,current,..}=&control.input else{return Err("Settings require native choices".into())};
        let descriptor=snapshot.descriptor(&control.id).ok_or("Missing settings descriptor")?;
        let mut choices=Vec::new();
        for option in options {
            let Ok(tuple)=decode(&option.value) else{continue;};
            if option.disabled.is_none(){choices.push((option.value.clone(),tuple));}
        }
        let selected=previous.filter(|p|p.binding==snapshot.binding&&p.control.id==control.id).map(|p|p.selected.clone())
            .or_else(||current.as_ref().and_then(|c|choices.iter().find(|r|&r.0==c)).map(|r|[Some(Some(r.1.model.clone())),Some(r.1.effort.clone()),Some(r.1.speed.clone())]))
            .unwrap_or([None,None,None]);
        let mut form=Self{binding:snapshot.binding.clone(),control:control.clone(),descriptor:descriptor.capability.descriptor_revision.clone(),choices,selected};
        form.reconcile();Ok(form)
    }
    fn value(selection:&Selection,axis:usize)->Option<String>{match axis{0=>Some(selection.model.clone()),1=>selection.effort.clone(),_=>selection.speed.clone()}}
    pub(super) fn values(&self,axis:usize)->Vec<Option<String>> {
        if axis>2{return vec![];}
        self.choices.iter().filter(|(_,s)|(0..axis).all(|prior|self.selected[prior].as_ref()==Some(&Self::value(s,prior))))
            .map(|(_,s)|Self::value(s,axis)).collect::<BTreeSet<_>>().into_iter().collect()
    }
    fn reconcile(&mut self){
        for axis in 0..3{
            let values=self.values(axis);
            if self.selected[axis].as_ref().is_some_and(|v|!values.contains(v)){self.selected[axis]=None;}
            if values==[None]{self.selected[axis]=Some(None);}
        }
    }
    pub(super) fn current(&self,axis:usize)->String{
        match &self.selected[axis]{None=>"Choose…".into(),Some(None)=>"Not supported".into(),Some(Some(value))=>value.clone()}
    }
    fn action(&self,axis:usize,value:Option<String>)->Action {
        Action{binding:self.binding.clone(),control:self.control.id.clone(),revision:self.control.revision.clone(),descriptor:self.descriptor.clone(),axis,value}
    }
    pub(super) fn token(&self,axis:usize,value:Option<String>)->String{
        serde_json::to_string(&self.action(axis,value)).expect("settings action")
    }
    fn matches(&self,action:&Action,snapshot:&Snapshot)->Result<(),String>{
        let differs=|a:&Binding|a.reference.id!=self.binding.reference.id||a.provider!=self.binding.provider
            ||a.flavor!=self.binding.flavor||a.native_session_id!=self.binding.native_session_id;
        if differs(&action.binding)||differs(&snapshot.binding)||action.control!=self.control.id{return Err("Native settings changed; reopen the form".into());}
        Ok(())
    }
    pub(super) fn apply(&self,action:Action,snapshot:&Snapshot)->Result<Invocation,String>{
        self.matches(&action,snapshot)?;
        self.invocation().ok_or("Choose an available combination first".into())
    }
    pub(super) fn choose(&mut self,action:Action,snapshot:&Snapshot)->Result<(),String>{
        self.matches(&action,snapshot)?;
        if action.axis>2{return Err("Native settings choice unavailable".into());}
        self.selected[action.axis]=Some(action.value);self.reconcile();Ok(())
    }
    pub(super) fn invocation(&self)->Option<Invocation>{
        let mut rows=self.choices.iter().filter(|(_,s)|(0..3).all(|axis|self.selected[axis].as_ref()==Some(&Self::value(s,axis))));
        let row=rows.next()?;
        Some(self.control.invocation(row.0.clone()))
    }
    pub(super) fn id(&self)->&str{&self.control.id}
    pub(super) fn select_argument(&mut self, argument:&str)->bool {
        let Some((_,selection))=self.choices.iter().find(|(value,_)|value==argument) else{return false;};
        self.selected=[Some(Some(selection.model.clone())),Some(selection.effort.clone()),Some(selection.speed.clone())];
        true
    }
    pub(super) fn has_model_titles(&self,snapshot:&Snapshot)->bool {
        self.values(0).into_iter().flatten().all(|model|model_title(snapshot,&model).is_some())
    }
    pub(super) fn profile_choices(&self)->Vec<(Invocation,String,bool)> {
        let selected=self.invocation().map(|invocation|invocation.argument);
        let Input::Choice{options,..}=&self.control.input else{return vec![];};
        options.iter().filter(|option|self.choices.iter().any(|(value,_)|value==&option.value))
            .map(|option|(self.control.invocation(option.value.clone()),option.title.clone(),selected.as_ref()==Some(&option.value))).collect()
    }
    pub(super) fn choose_argument(&mut self,argument:&str,snapshot:&Snapshot)->Result<Invocation,String> {
        self.matches(&self.action(3,None),snapshot)?;
        if !self.select_argument(argument){return Err("Native settings choice unavailable".into());}
        self.invocation().ok_or_else(||"Choose an available combination first".into())
    }
    pub(super) fn label(&self)->String {
        let selected=self.invocation().map(|invocation|invocation.argument);
        match (&self.control.input,selected) {
            (Input::Choice{options,..},Some(value))=>options.iter().find(|option|option.value==value).map(|option|option.title.clone()),
            _=>None,
        }.unwrap_or_else(||"Choose model/options".into())
    }
}

