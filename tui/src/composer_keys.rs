use lib_terminal_io::event::{KeyCode,KeyEvent,KeyModifiers};
pub(crate) use lib_presentation::composer::Action;
use ox_protocol::ui::{Capability,HostProfile};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) struct Definition {
    pub action:Action,
    pub defaults:&'static [&'static str],
    pub description:&'static str,
    pub capability:Option<Capability>,
}
const fn d(action:Action,defaults:&'static [&'static str],description:&'static str,capability:Option<Capability>)->Definition {
    Definition{action,defaults,description,capability}
}
pub(crate) const DEFINITIONS:&[Definition]=&[
    d(Action::Submit,&["enter"],"Send message",None),
    d(Action::Newline,&["shift+enter","ctrl+j"],"New line",None),
    d(Action::CursorLeft,&["left","ctrl+b"],"Move cursor left",None),
    d(Action::CursorRight,&["right","ctrl+f"],"Move cursor right",None),
    d(Action::HistoryPrevious,&["up"],"Previous visual line / history",None),
    d(Action::HistoryNext,&["down"],"Next visual line / history",None),
    d(Action::WordLeft,&["alt+left","ctrl+left","alt+b"],"Move one word left",None),
    d(Action::WordRight,&["alt+right","ctrl+right","alt+f"],"Move one word right",None),
    d(Action::LineStart,&["home","ctrl+home","ctrl+a"],"Start of line",None),
    d(Action::LineEnd,&["end","ctrl+end","ctrl+e"],"End of line",None),
    d(Action::DeleteWordLeft,&["ctrl+w","alt+backspace"],"Delete word backwards",None),
    d(Action::DeleteWordRight,&["alt+d","alt+delete"],"Delete word forwards",None),
    d(Action::KillToStart,&["ctrl+u"],"Delete to start of line",None),
    d(Action::KillToEnd,&["ctrl+k"],"Delete to end of line",None),
    d(Action::Yank,&["ctrl+y"],"Paste the most-recently-deleted text",None),
    d(Action::YankRotate,&["alt+y"],"Replace the last paste with an earlier cut",None),
    d(Action::Undo,&["ctrl+-","ctrl+_"],"Undo",None),
    d(Action::Redo,&["alt+u"],"Redo",None),
    d(Action::ScrollPageUp,&["pageup","ctrl+pageup"],"Scroll one page up",None),
    d(Action::ScrollPageDown,&["pagedown","ctrl+pagedown"],"Scroll one page down",None),
    d(Action::PreviousPrompt,&["ctrl+up"],"Previous user prompt",None),
    d(Action::NextPrompt,&["ctrl+down"],"Next user prompt",None),
    d(Action::JumpForward,&["ctrl+]"],"Jump forward to character",None),
    d(Action::JumpBackward,&["ctrl+alt+]"],"Jump backward to character",None),
    d(Action::CycleModel,&["ctrl+p","f7"],"Cycle models",Some(Capability::Model)),
    d(Action::PreviousModel,&["ctrl+shift+p"],"Cycle models backwards",Some(Capability::Model)),
    d(Action::OpenModelSelector,&["ctrl+l"],"Open model selector",Some(Capability::Model)),
    d(Action::CycleThinking,&["shift+tab","f6"],"Cycle thinking level",Some(Capability::Thinking)),
    d(Action::ExpandTools,&["ctrl+o"],"Toggle tool output expansion",None),
    d(Action::ToggleTools,&["alt+t"],"Show or hide tool activity",None),
    d(Action::ToggleThinking,&["ctrl+t"],"Toggle thinking block visibility",None),
    d(Action::ExternalEditor,&["ctrl+g"],"Edit message in external editor",None),
    d(Action::CopyResponse,&["ctrl+x"],"Copy last assistant message",None),
    d(Action::QueueFollowUp,&["alt+enter","f8"],"Queue follow-up message",Some(Capability::FollowUp)),
    d(Action::RestoreQueued,&["alt+up","f9"],"Restore queued messages",Some(Capability::Queue)),
    d(Action::InspectResponse,&["f4"],"Open latest response source",None),
];

type Combo=(KeyCode,KeyModifiers);
fn combo(key:KeyEvent)->Combo {
    let modifiers=key.modifiers&(KeyModifiers::CONTROL|KeyModifiers::ALT|KeyModifiers::SHIFT);
    match key.code {
        KeyCode::BackTab=>(KeyCode::Tab,KeyModifiers::SHIFT),
        KeyCode::Char(c) if modifiers.intersects(KeyModifiers::CONTROL|KeyModifiers::ALT)=>(KeyCode::Char(c.to_ascii_lowercase()),modifiers),
        code=>(code,modifiers),
    }
}
fn parse(text:&str)->Option<KeyEvent> {
    let parsed=crate::keymap::parse(text)?;
    let [(code,mut modifiers)]=parsed.as_slice() else{return None;};
    if matches!(code,KeyCode::Char(_))&&text.split('+').any(|part|part.eq_ignore_ascii_case("shift")) {
        modifiers|=KeyModifiers::SHIFT;
    }
    Some(KeyEvent::new(*code,modifiers))
}
fn fixed(key:KeyEvent)->bool {
    let (code,mods)=combo(key);
    matches!(code,KeyCode::Esc|KeyCode::F(2))
        ||code==KeyCode::Tab&&mods.is_empty()
        ||matches!(code,KeyCode::Char('c'|'d'|'z'|'v'))&&mods.contains(KeyModifiers::CONTROL)
        ||matches!(code,KeyCode::Char(_))&&!mods.intersects(KeyModifiers::CONTROL|KeyModifiers::ALT)
}
fn name(action:Action)->String {serde_json::to_value(action).expect("action enum").as_str().expect("action name").into()}
pub(crate) fn setting_action(key:&str)->Option<Action> {
    if key=="follow_up" {return Some(Action::QueueFollowUp);}
    DEFINITIONS.iter().find(|definition|name(definition.action)==key).map(|definition|definition.action)
}
pub(crate) fn primary(action:Action)->String {
    let resolved=Resolved::configured(&crate::settings::leader());
    resolved.keys(action).first().map_or_else(||"Unbound".into(),|key|(*key).to_owned())
}
pub(crate) fn expand_hint()->String {
    let key=primary(Action::ExpandTools);
    if key=="Unbound" {"expansion shortcut disabled".into()}else{format!("{key} to expand")}
}
pub(crate) fn display_action(action:Action)->String {
    Resolved::configured(&crate::settings::leader()).display_action(action)
}
pub(crate) fn offered(definition:&Definition,profile:&HostProfile)->bool {
    if definition.action==Action::QueueFollowUp {return profile.has(Capability::Steer)||profile.has(Capability::FollowUp);}
    definition.capability.is_none_or(|capability|profile.has(capability))
}

#[derive(Clone,Debug,Default)]
pub(crate) struct Resolved {
    bindings:Vec<(Combo,Action,String,bool)>,
    disabled:Vec<Combo>,
    pub diagnostics:Vec<String>,
}
pub(crate) enum Route { Pass(KeyEvent), Action(Action,KeyEvent), Disabled }
impl Resolved {
    pub fn configured(leader:&crate::term::leader::Leader)->Self {
        let keys=crate::settings::keys();
        let pack=crate::composer_style::current();
        let mut user=serde_json::Map::new();
        let mut diagnostics=Vec::new();
        if let Some(table)=keys.as_ref().and_then(Value::as_object) {
            for (source,nested) in [(Some(table),false),(table.get("composer").and_then(Value::as_object),true)] {
                let Some(source)=source else {continue;};
                for (key,value) in source {
                    if let Some(action)=setting_action(key) {
                        let canonical=name(action);
                        if *key!=canonical&&source.contains_key(&canonical) {
                            diagnostics.push(format!("keys.{key} duplicates {canonical}; using {canonical}"));
                            continue;
                        }
                        user.insert(canonical,value.clone());
                    } else if nested {
                        user.insert(key.clone(),value.clone());
                    }
                }
            }
            if table.get("composer").is_some_and(|value|!value.is_object()) {
                diagnostics.push("keys.composer must be an object".into());
            }
        }
        let mut resolved=Self::resolve(Some(&Value::Object(user)),pack.as_ref().map(|pack|&pack.keys),|key|leader.prefix_matches(key));
        resolved.diagnostics.extend(diagnostics);
        resolved
    }
    pub fn resolve(user:Option<&Value>,pack:Option<&BTreeMap<Action,Vec<String>>>,reserved:impl Fn(KeyEvent)->bool)->Self {
        let mut result=Self::default();
        let user=match user {
            Some(value) if !value.is_object()=>{result.diagnostics.push("keys.composer must be an object".into());None},
            value=>value.and_then(Value::as_object),
        };
        if let Some(user)=user {
            for key in user.keys() {
                if !DEFINITIONS.iter().any(|definition|name(definition.action)==*key) {
                    result.diagnostics.push(format!("Unknown composer action: {key}"));
                }
            }
        }
        let mut choices=Vec::new();
        for definition in DEFINITIONS {
            let action=definition.action;
            let supplied=user.and_then(|user|user.get(&name(action)));
            let pack=pack.and_then(|pack|pack.get(&action));
            let (mut priority,chosen)=if let Some(value)=supplied {(0,match value {
                Value::String(key)=>Some(vec![key.clone()]),
                Value::Array(keys)=>keys.iter().map(|key|key.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>(),
                _=>None,
            })} else if let Some(keys)=pack {(1,Some(keys.clone()))}
            else {(2,Some(definition.defaults.iter().map(|key|(*key).into()).collect()))};
            let valid=chosen.as_ref().is_some_and(|keys|keys.iter().all(|key|
                parse(key).is_some_and(|key|!fixed(key)&&!reserved(key))));
            let keys=if valid {chosen.unwrap()} else {
                if priority<2 {result.diagnostics.push(format!("Invalid or reserved composer keys for {}",name(action)));}
                priority=2;definition.defaults.iter().map(|key|(*key).into()).collect()
            };
            if priority<2 {
                result.disabled.extend(definition.defaults.iter().filter_map(|key|parse(key)).map(combo));
            }
            choices.push((priority,action,keys));
        }
        choices.sort_by_key(|(priority,_,_)|*priority);
        for (priority,action,keys) in choices {
            for text in keys {
                let Some(key)=parse(&text) else{continue;};
                if fixed(key)||reserved(key){continue;}
                let combo=combo(key);
                if let Some((_,owner,_,_))=result.bindings.iter().find(|(candidate,_,_,_)|*candidate==combo) {
                    if *owner!=action&&priority<2 {result.diagnostics.push(format!("Composer key {text} already belongs to {}",name(*owner)));}
                    continue;
                }
                result.bindings.push((combo,action,text,priority<2));
            }
        }
        result
    }
    pub fn route(&self,key:KeyEvent)->Route {
        let identity=combo(key);
        if let Some((_,action,text,rebound))=self.bindings.iter().find(|(candidate,_,_,_)|*candidate==identity) {
            let definition=DEFINITIONS.iter().find(|definition|definition.action==*action).expect("admitted action");
            let canonical=match action {
                Action::CycleModel|Action::CycleThinking|Action::QueueFollowUp|Action::RestoreQueued=>definition.defaults[0],
                _ if !rebound=>text.as_str(),
                Action::LineStart=>"ctrl+a",Action::LineEnd=>"ctrl+e",_=>definition.defaults[0],
            };
            let mut canonical=parse(canonical).expect("canonical key");
            canonical.kind=key.kind;canonical.state=key.state;
            Route::Action(*action,canonical)
        } else if self.disabled.contains(&identity) {Route::Disabled} else {Route::Pass(key)}
    }
    pub fn keys(&self,action:Action)->Vec<&str> {
        self.bindings.iter().filter(|(_,candidate,_,_)|*candidate==action).map(|(_,_,text,_)|text.as_str()).collect()
    }
    pub fn display_action(&self,action:Action)->String {
        let keys=self.keys(action);
        if keys.is_empty(){"Unbound".into()}else{crate::hotkeys::display_raw(&keys)}
    }
    pub fn display(&self,keys:&[&str])->String {
        let definition=DEFINITIONS.iter().find(|definition|!keys.is_empty()&&keys.iter().all(|key|
            parse(key).is_some_and(|key|definition.defaults.iter().any(|default|parse(default).is_some_and(|default|combo(default)==combo(key))))));
        if let Some(definition)=definition {
            let keys=self.keys(definition.action);
            if keys.is_empty(){"Unbound".into()}else{crate::hotkeys::display_raw(&keys)}
        } else {crate::hotkeys::display_raw(keys)}
    }
}

