use lib_presentation::composer::{Pack,MAX_BYTES};
use lib_presentation_store::{JsonStore,Observation};
use serde::{Deserialize,Serialize};
use std::{path::PathBuf,sync::Arc};
use crate::workzone_packs::{ProfileBinding,read_document};

const SELECTION:&str="monolex.composer-selection.v1";
const IMPORTS:&str="monolex.composer-imports.v1";
const CLASSIC:&str="builtin-classic";

#[derive(Clone,Debug,Serialize,Deserialize)]
struct Imported {
    package:String,version:String,build:String,manifest_sha256:String,
    definition_sha256:String,definition:String,
}
impl Imported {
    fn key(&self)->String {format!("{}@{}+{}:{}:{}",self.package,self.version,self.build,self.manifest_sha256,self.definition_sha256)}
    fn pack(&self)->Result<Pack,String> {
        Pack::decode(self.definition.as_bytes()).map_err(|error|error.to_string())
    }
}
#[derive(Serialize,Deserialize)]
struct Imports {schema:String,packs:Vec<Imported>}
#[derive(Serialize,Deserialize)]
struct Selection {schema:String,selected:String}

#[derive(Clone,Debug)]
pub(crate) struct Choice {
    pub key:String,pub label:String,pub source:String,pub pack:Option<Arc<Pack>>,
}
#[derive(Clone,Debug)]
pub(crate) struct Snapshot {
    logical:PathBuf,binding:Option<ProfileBinding>,store:JsonStore,observed:Option<Observation>,
    requested:Option<String>,effective_key:String,choices:Vec<Choice>,diagnostics:Vec<String>,
}
impl Snapshot {
    pub fn effective(&self)->Option<&Arc<Pack>> {self.choices.iter().find(|choice|choice.key==self.effective_key).and_then(|choice|choice.pack.as_ref())}
    pub fn choices(&self)->&[Choice] {&self.choices}
    pub fn requested(&self)->Option<&str> {self.requested.as_deref()}
    pub fn effective_key(&self)->&str {&self.effective_key}
    pub fn diagnostics(&self)->&[String] {&self.diagnostics}
    pub fn preview(&self,key:&str)->Self {
        let mut preview=self.clone();preview.effective_key=key.into();preview
    }
    pub fn save(&self,key:&str)->Result<Self,String> {
        let observed=self.observed.as_ref().ok_or("Repair and reload the composer selection before saving")?;
        let proposed=serde_json::to_value(Selection{schema:SELECTION.into(),selected:key.into()}).map_err(|error|error.to_string())?;
        self.store.commit_atomic(observed,&proposed,&[""]).map_err(|error|error.to_string())?;
        Ok(capture_at(self.logical.clone()))
    }
    pub fn import(&self,installed:&crate::data_packs::Installed)->Result<Self,String> {
        let bytes=crate::data_packs::acquire(installed,MAX_BYTES)?;
        Pack::decode(&bytes).map_err(|error|error.to_string())?;
        self.import_record(Imported {
            package:installed.identity.package.clone(),version:installed.identity.version.clone(),build:installed.identity.build.clone(),
            manifest_sha256:installed.identity.manifest_sha256.clone(),definition_sha256:lib_presentation::revision(&bytes),
            definition:String::from_utf8(bytes).map_err(|_|"Composer definition is not UTF-8")?,
        })
    }
    fn import_record(&self,record:Imported)->Result<Self,String> {
        let binding=self.binding.as_ref().ok_or("Composer profile was not captured")?;
        let store=JsonStore::new(binding.physical_parent.join("composer-imports.json"));
        let observed=read_document(store.path(),lib_presentation::MAX_DOCUMENT_BYTES)?;
        let mut imports=observed.document.as_ref().map(decode_imports).transpose()?
            .unwrap_or(Imports{schema:IMPORTS.into(),packs:Vec::new()});
        if imports.packs.iter().any(|prior|prior.key()==record.key()) {return Ok(capture_at(self.logical.clone()));}
        imports.packs.push(record);
        let proposed=serde_json::to_value(imports).map_err(|error|error.to_string())?;
        store.commit_atomic(&observed,&proposed,&[""]).map_err(|error|error.to_string())?;
        Ok(capture_at(self.logical.clone()))
    }
}

pub(crate) fn capture()->Snapshot {capture_at(crate::settings::settings_path())}
fn capture_at(logical:PathBuf)->Snapshot {
    let mut snapshot=Snapshot{logical:logical.clone(),binding:None,store:JsonStore::new(PathBuf::new()),observed:None,
        requested:None,effective_key:CLASSIC.into(),choices:vec![Choice{key:CLASSIC.into(),label:"Classic".into(),source:"Built-in".into(),pack:None}],diagnostics:Vec::new()};
    let binding=match ProfileBinding::capture(&logical) {Ok(binding)=>binding,Err(error)=>{snapshot.diagnostics.push(error);return snapshot;}};
    snapshot.store=JsonStore::new(binding.physical_parent.join("composer-selection.json"));
    let imports=read_document(&binding.physical_parent.join("composer-imports.json"),lib_presentation::MAX_DOCUMENT_BYTES)
        .and_then(|observed|observed.document.as_ref().map(decode_imports).transpose());
    match imports {
        Ok(Some(imports))=>for record in imports.packs {
            let Ok(pack)=record.pack() else {continue;};
            snapshot.choices.push(Choice{key:record.key(),label:format!("{} {}",pack.name,pack.version),
                source:format!("{} · {}",record.package,record.build),pack:Some(Arc::new(pack))});
        },
        Ok(None)=>{},Err(error)=>snapshot.diagnostics.push(error),
    }
    snapshot.binding=Some(binding);
    match read_document(snapshot.store.path(),4096) {
        Ok(observed)=>{
            if let Some(value)=&observed.document {
                snapshot.requested=value["selected"].as_str().map(str::to_owned);
            }
            snapshot.observed=Some(observed);
        },
        Err(error)=>{snapshot.diagnostics.push(error);return snapshot;},
    }
    if let Some(requested)=&snapshot.requested {
        if snapshot.choices.iter().any(|choice|&choice.key==requested) {snapshot.effective_key=requested.clone();}
        else {snapshot.diagnostics.push("Requested composer pack is unavailable; Classic fallback is available and the original selection is retained".into());}
    }
    snapshot
}
fn decode_imports(value:&serde_json::Value)->Result<Imports,String> {
    serde_json::from_value(value.clone()).map_err(|error|error.to_string())
}

