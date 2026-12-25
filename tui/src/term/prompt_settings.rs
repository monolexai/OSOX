use super::*;
use crate::prompt_selection::{Selection, Setting};
use crate::selector::browser::{BrowserCategory, BrowserColumn, BrowserFilter, BrowserRow, BrowserView};

const PICK: &str = "\u{1e}prompt-setting:";
const MODEL: &str = "\u{1e}prompt-tuple-model:";
const TEXT_PICK: &str = "\u{1e}prompt-setting-text:";
const DEFAULT_TOO: &str = "Also becomes the runtime's default for new sessions";

fn sets_default(snapshot:&Snapshot,control_id:&str)->bool{
    snapshot.descriptor(control_id).is_some_and(|descriptor|descriptor.capability.effects.iter()
        .any(|effect|matches!(effect.scope,canonical::Scope::ProviderDefault)))
}

impl UiLoop {
    pub(in crate::term) fn prompt_model_unknown(&self) -> bool {
        let Some(snapshot)=self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref()) else {return false;};
        if let Some(model) = snapshot.parts.current_settings.as_ref().map(|settings| &settings.model) {
            if model.value.is_some() { return !model.ready(); }
        }
        if !snapshot.parts.catalog.ready() { return false; }
        let Some(control)=snapshot.parts.catalog.value.as_ref().and_then(|catalog|catalog.role(Role::Model)) else {return false;};
        if native_settings::advertised(snapshot,&control.id) {
            return !native_settings::Form::open(snapshot,control,None).ok().is_some_and(|f|f.invocation().is_some());
        }
        match &control.input {
            Input::Choice{current,..}=>current.is_none(),
            Input::Text{initial,..}=>initial.is_empty(),
            _=>true,
        }
    }

    pub(in crate::term) fn pending_selection_label(&self) -> Option<String> {
        if self.native.is_some() { return None; }
        let observed = self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref());
        if let Some(selection)=self.drafts.selection.as_ref() {
            if !observed.is_some_and(|s|selection.settings.iter().all(|setting|selection.observed(s,setting))) {
                return Some(format!("Next: {} · on send", selection.label()));
            }
        }
        let snapshot=observed?;
        if let Some(label) = observed_settings_label(snapshot) {
            return Some(format!("{label} · {} choose", self.composer_keys.display(&["ctrl+l"])));
        }
        if !snapshot.parts.catalog.ready() { return None; }
        let control=snapshot.parts.catalog.value.as_ref()?.role(Role::Model)?;
        let model=if native_settings::advertised(snapshot,&control.id) {
            native_settings::Form::open(snapshot,control,None).ok().filter(|f|f.invocation().is_some()).map(|f|f.label())
        }else{match &control.input {
            Input::Choice{current,options,..}=>current.as_ref().map(|value|options.iter().find(|o|&o.value==value).map(|o|o.title.clone()).unwrap_or_else(||value.clone())),
            Input::Text{initial,..} if !initial.is_empty()=>Some(initial.clone()),_=>None,
        }};
        if model.as_ref().is_some_and(|model|self.bound_status().and_then(|s|s.model).is_some_and(|shown|shown.contains(model))) {return None;}
        Some(format!("Model: {} · {} choose",model.unwrap_or_else(||"unknown".into()),self.composer_keys.display(&["ctrl+l"])))
    }

    fn read_prompt_controls(&mut self,role:Role,refresh:bool){
        if refresh {
            let state=&mut self.bound.as_mut().unwrap().commands.native;
            state.wanted_role=Some(role);
            if state.supported==Some(false){state.supported=None;}
            self.await_native_controls();
        }else{
            self.transcript.show_status("Model settings are unavailable; reopen the picker to refresh, or use Session controls / TTY");
            self.dirty=true;
        }
    }

    pub(super) fn open_prompt_role(&mut self, role: Role, refresh:bool) -> bool {
        if !matches!(role,Role::Model|Role::Reasoning) || self.native.is_some()
            || !self.bound.as_ref().is_some_and(|b|!b.stored&&b.chat.supports_prompt_selection()) { return false; }
        let Some(snapshot)=self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref()).cloned() else {
            self.read_prompt_controls(role,refresh);
            return true;
        };
        let Some(catalog)=snapshot.parts.catalog.value.as_ref() else{
            self.read_prompt_controls(role,refresh);return true;
        };
        if let Some(control)=catalog.controls.iter().find(|c|native_settings::advertised(&snapshot,&c.id)) {
            let state=&mut self.bound.as_mut().unwrap().commands.native;
            match native_settings::Form::open(&snapshot,control,None) {
                Ok(mut form)=>{
                    if let Some(argument)=self.drafts.selection.as_ref().filter(|s|s.matches_target(&snapshot.binding))
                        .and_then(|s|s.settings.iter().find(|s|s.control_id==control.id)).map(|s|s.argument.as_str()) {
                        form.select_argument(argument);
                    }
                    state.settings=Some(form);state.staging_settings=true;
                    state.modal=Some((control.id.clone(),control.revision.clone()));state.origin=None;
                    if role==Role::Model {self.prompt_tuple_models();}else{self.show_native_settings();}
                },
                Err(reason)=>{super::show_control_error(&mut self.transcript,&reason);self.dirty=true;},
            }
            return true;
        }
        if role==Role::Model && catalog.role(role).is_some_and(|c|matches!(&c.input,Input::Choice{options,..} if options.is_empty())) {
            if let Some(line)=self.bound.as_ref().and_then(|b|b.chat.model_picker()) { return self.native_terminal_command(&line,false); }
        }
        let Some(control)=catalog.role(role) else {
            if role==Role::Model {
                if let Some(line)=self.bound.as_ref().and_then(|b|b.chat.model_picker()) { return self.native_terminal_command(&line,false); }
            }
            self.transcript.show_status("This runtime does not offer that setting");self.dirty=true;return true;
        };
        {
            let state=&mut self.bound.as_mut().unwrap().commands.native;
            state.staging_settings=true;state.modal=Some((control.id.clone(),control.revision.clone()));state.origin=None;
        }
        match &control.input {
            Input::Choice {options,current,..}=>{
                let selected=self.drafts.selection.as_ref().filter(|s|s.matches_target(&snapshot.binding))
                    .and_then(|s|s.settings.iter().find(|s|s.control_id==control.id));
                let category=format!("{} / {}",snapshot.binding.provider,snapshot.binding.flavor);
                let rows=options.iter().map(|option|{
                    let action=format!("{PICK}{}",serde_json::to_string(&(snapshot.binding.clone(),control.invocation(option.value.clone()),option.title.clone())).unwrap());
                    let pending=selected.is_some_and(|s|s.argument==option.value);
                    let native=current.as_deref()==Some(option.value.as_str());
                    let disabled=option.disabled.as_ref();
                    let status=disabled.cloned().or_else(||control.disabled.as_ref().map(|why|format!("On send: {why}")))
                        .unwrap_or_else(||if native {"Current"}else if pending{"Next"}else{"Available"}.into());
                    BrowserRow {id:format!("{}:{}",control.id,option.value),action,label:option.title.clone(),
                        description:option.description.clone(),search:format!("{} {} {}",option.value,option.title,option.description),
                        facts:vec![("Value".into(),option.value.clone())],
                        primary:if native && selected.is_some() {"Use current".into()}else{String::new()},
                        category:category.clone(),filters:if disabled.is_none(){vec!["available".into()]}else{vec![]},
                        cells:vec![status],enabled:true,current:pending||selected.is_none()&&native,..Default::default()}
                }).collect::<Vec<_>>();
                self.show_prompt_browser(if role==Role::Model{"Model for next message"}else{"Effort for next message"},category,rows,
                    sets_default(&snapshot,&control.id));
            },
            Input::Text {hint,initial,allow_empty:false}=>{
                let prefix=format!("{TEXT_PICK}{}{SEPARATOR}",serde_json::to_string(&(snapshot.binding.clone(),control.invocation(""))).unwrap());
                let hint=if sets_default(&snapshot,&control.id){format!("{hint} · {DEFAULT_TOO}")}else{hint.clone()};
                self.overlay=Some(Overlay::input("Model for next message",&prefix,initial,&format!("{hint} · Enter selects · Esc cancels")).native_input().scoped_to("prompt-settings"));
                self.palette=None;self.dirty=true;
            },
            _=>{self.transcript.show_status("This runtime has no supported next-send model selector");self.dirty=true;},
        }
        true
    }

    pub(super) fn cycle_prompt_model(&mut self,reverse:bool)->bool{
        if !self.open_prompt_role(Role::Model,true){return false;}
        let action=self.overlay.as_ref().and_then(|o|o.browser_view()).and_then(|view|{
            let rows=view.rows.iter().filter(|row|row.enabled&&row.action!=CLEAR_PROMPT_SELECTION).collect::<Vec<_>>();
            if rows.is_empty(){return None;}
            let current=rows.iter().position(|row|row.current);
            let next=match current {Some(index) if reverse=>(index+rows.len()-1)%rows.len(),Some(index)=>(index+1)%rows.len(),None=>0};
            Some(rows[next].action.clone())
        });
        if let Some(action)=action{self.prompt_selection_token(&action);}
        true
    }

    fn show_prompt_browser(&mut self,title:&str,category:String,mut rows:Vec<BrowserRow>,default:bool){
        let current=rows.iter().find(|r|r.current).map(|r|r.action.clone());
        let snapshot=self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref());
        let staged=self.drafts.selection.as_ref().filter(|choice|snapshot.is_some_and(|s|
            choice.matches_target(&s.binding) && !choice.settings.iter().all(|setting|choice.observed(s,setting))));
        let observed=snapshot.and_then(observed_settings_label).unwrap_or_else(|| {
            rows.iter().find(|row|row.cells.first().is_some_and(|state|state=="Current")
                || (staged.is_none() && row.current)).map_or_else(||"Current setting unknown".into(), |row|format!("Now {}", row.label))
        });
        let next=staged.map(|choice|format!("On send {}",choice.label())).unwrap_or_default();
        let queued=self.bound.as_ref().map(|bound|bound.prompt_targets()).unwrap_or_default();
        for row in &mut rows {
            if row.current && staged.is_some() {
                if row.cells.is_empty() {row.cells.push("Next".into());}
                if row.primary.is_empty() {row.primary="Keep".into();}
            }
            row.facts.push(("Runtime".into(),category.clone()));
            row.facts.push(("When".into(),if default {format!("On send · {DEFAULT_TOO}")}else{"On send in this chat. Your draft stays here.".into()}));
            if !queued.is_empty() {row.facts.push(("Already submitted".into(),queued.join(" · ")));}
        }
        rows.push(BrowserRow{id:"current-settings".into(),action:CLEAR_PROMPT_SELECTION.into(),label:"Use current settings".into(),
            description:"Remove the staged choice and keep the draft".into(),category:category.clone(),enabled:true,
            primary:if staged.is_some() {"Clear next"}else{"Keep current"}.into(),..Default::default()});
        let items=rows.iter().map(|r|Item{value:r.action.clone(),label:r.label.clone(),description:r.description.clone(),search:r.search.clone(),..Default::default()}).collect();
        let status=if default{"On send · Also changes the new-chat default"}
            else if !queued.is_empty() {"Waiting messages keep their choices · F1 details"}
            else if staged.is_some(){"Use current settings to clear · Draft kept"}
            else{"Applies on send · Draft kept"};
        let owner=self.active_session().map(|session|self.runtime_label(&session)).unwrap_or_else(||category.clone());
        let view=BrowserView{context:owner,summary:observed,next,categories:vec![BrowserCategory{id:category.clone(),label:category}],
            columns:vec![BrowserColumn{id:"status".into(),label:"State".into(),width:24,priority:0}],
            filters:vec![BrowserFilter{id:"available".into(),label:"Available".into()}],rows,
            status:status.into(),primary_label:"Stage".into(),
            empty_message:"No matching models".into(),..Default::default()};
        let mut overlay=Overlay::value_menu(title,items).with_browser(view).scoped_to("prompt-settings");
        if let Some(current)=current{overlay.select_value(&current);}
        self.overlay=Some(overlay);self.palette=None;self.dirty=true;
    }

    fn prompt_tuple_models(&mut self){
        let Some(state)=self.bound.as_ref().map(|b|&b.commands.native) else{return;};
        let Some(form)=state.settings.as_ref() else{return;};
        let category=state.canonical.as_ref().map(|s|format!("{} / {}",s.binding.provider,s.binding.flavor)).unwrap_or_default();
        let default=state.canonical.as_ref().zip(state.modal.as_ref()).is_some_and(|(snapshot,(id,_))|sets_default(snapshot,id));
        if state.canonical.as_ref().is_some_and(|snapshot|!form.has_model_titles(snapshot)) {
            let binding=state.canonical.as_ref().unwrap().binding.clone();
            let rows=form.profile_choices().into_iter().map(|(invocation,label,current)|BrowserRow {
                id:invocation.argument.clone(),
                action:format!("{PICK}{}",serde_json::to_string(&(binding.clone(),invocation,label.clone())).unwrap()),
                search:label.clone(),label,category:category.clone(),filters:vec!["available".into()],
                current,enabled:true,..Default::default()
            }).collect();
            self.show_prompt_browser("Model/options for next message",category,rows,default);
            return;
        }
        let rows=form.values(0).into_iter().flatten().map(|model|{
            let label=state.canonical.as_ref().map(|snapshot|native_settings::model_label(snapshot,&model)).unwrap_or_else(||model.clone());
            BrowserRow{
                id:model.clone(),action:format!("{MODEL}{}",form.token(0,Some(model.clone()))),
                search:format!("{label} {model}"),label,category:category.clone(),filters:vec!["available".into()],
                current:form.current(0)==model,enabled:true,..Default::default()
            }
        }).collect();
        self.show_prompt_browser("Model for next message",category,rows,default);
    }

    pub(super) fn stage_prompt_tuple(&mut self,invocation:Invocation){
        let label=self.bound.as_ref().and_then(|b|b.commands.native.settings.as_ref()).map(|f|f.label()).unwrap_or_default();
        let result=self.stage_prompt_setting(invocation,label);
        self.finish_staging(result);
    }

    fn stage_prompt_setting(&mut self,invocation:Invocation,label:String)->Result<(),String>{
        let state=&self.bound.as_ref().ok_or("The Chat changed")?.commands.native;
        let snapshot=state.canonical.as_ref().ok_or("The native observation is unavailable")?;
        let mut catalog=snapshot.parts.catalog.value.clone().ok_or("The model catalog is unavailable")?;
        if let Some(control)=catalog.controls.iter_mut().find(|c|c.id==invocation.control_id){control.disabled=None;}
        let control=catalog.validate_invocation(&invocation)?;
        let mut setting=Setting::from_control(snapshot,control,invocation.argument,label);
        if state.staging_settings && setting.native_profile.as_deref()==Some(native_settings::PROFILE) {
            if let Some(form)=state.settings.as_ref(){setting.model=Some(form.current(0));}
        }
        let mut selection=self.drafts.selection.clone().filter(|s|s.matches_target(&snapshot.binding))
            .unwrap_or_else(||Selection{binding:snapshot.binding.clone(),settings:vec![]});
        if setting.role==Role::Reasoning && !selection.settings.iter().any(|s|s.role==Role::Model) {
            let model=catalog.role(Role::Model).ok_or("Choose a model before choosing its effort")?;
            let current=match &model.input{Input::Choice{current,..}=>current.clone(),Input::Text{initial,..} if !initial.is_empty()=>Some(initial.clone()),_=>None}
                .ok_or("The current model is unknown; choose a model first")?;
            let label=match &model.input{Input::Choice{options,..}=>options.iter().find(|o|o.value==current).map(|o|o.title.clone()),_=>None}.unwrap_or_else(||current.clone());
            selection.settings.push(Setting::from_control(snapshot,model,current,label));
        }
        if setting.role==Role::Model {
            selection.settings.retain(|s|s.role!=Role::Reasoning);
            let key=format!("{}\u{1f}{}",setting.control_id,setting.model.as_deref().unwrap_or(&setting.argument));
            if let Some(saved)=self.drafts.preferences.get(&key).filter(|s|s.matches_target(&snapshot.binding)) {
                selection.settings=saved.settings.iter().filter(|s|s.role==Role::Reasoning).cloned().collect();
            }
        }
        selection.settings.retain(|s|s.control_id!=setting.control_id);
        selection.settings.push(setting);
        selection.settings.sort_by_key(|s|usize::from(s.role!=Role::Model));
        let revision=self.drafts.selection_revision.checked_add(1).ok_or("Model preference sequence exhausted; reopen this viewer")?;
        self.drafts.selection=Some(selection);
        self.drafts.selection_revision=revision;
        if let Some(selection)=self.drafts.selection.clone(){self.drafts.remember_selection(selection);}
        Ok(())
    }

    fn finish_staging(&mut self,result:Result<(),String>){
        match result{
            Ok(())=>{
                self.overlay=None;self.palette=None;
                if let Some(bound)=self.bound.as_mut(){bound.commands.native.modal=None;bound.commands.native.staging_settings=false;bound.commands.native.native_control_discovery_cancelled();}
                self.transcript.show_status("Selected for the next message");
            },
            Err(reason)=>super::show_control_error(&mut self.transcript,&reason),
        }
        self.dirty=true;
    }

    pub(super) fn prompt_selection_token(&mut self,token:&str)->bool{
        if token==CLEAR_PROMPT_SELECTION {self.drafts.selection=None;self.drafts.selection_revision=self.drafts.selection_revision.saturating_add(1);self.finish_staging(Ok(()));self.transcript.show_status("Using current runtime settings");return true;}
        if let Some(payload)=token.strip_prefix(PICK){
            let result=serde_json::from_str::<(canonical::Binding,Invocation,String)>(payload).map_err(|_|"Invalid model choice".into())
                .and_then(|(binding,invocation,label)|{
                    if self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref()).is_none_or(|s|s.binding.reference.id!=binding.reference.id
                        ||s.binding.provider!=binding.provider||s.binding.flavor!=binding.flavor||s.binding.native_session_id!=binding.native_session_id){return Err("The Chat changed; reopen the model picker".into());}
                    let label={
                        let state=&mut self.bound.as_mut().ok_or("The Chat changed")?.commands.native;
                        let snapshot=state.canonical.as_ref().ok_or("Native observation unavailable")?;
                        if state.settings.as_ref().is_some_and(|form|form.id()==invocation.control_id.as_str()) {
                            let form=state.settings.as_mut().ok_or("The model picker closed")?;
                            form.choose_argument(&invocation.argument,snapshot)?;
                            form.label()
                        }else{label}
                    };
                    self.stage_prompt_setting(invocation,label)
                });
            self.finish_staging(result);return true;
        }
        if let Some(payload)=token.strip_prefix(TEXT_PICK){
            let result=payload.split_once(SEPARATOR).ok_or_else(||"Invalid model choice".to_owned()).and_then(|(encoded,value)|{
                let(binding,mut invocation)=serde_json::from_str::<(canonical::Binding,Invocation)>(encoded).map_err(|_|"Invalid model choice")?;
                if self.bound.as_ref().and_then(|b|b.commands.native.canonical.as_ref()).is_none_or(|s|s.binding.reference.id!=binding.reference.id
                    ||s.binding.provider!=binding.provider||s.binding.flavor!=binding.flavor||s.binding.native_session_id!=binding.native_session_id){return Err("The Chat changed; reopen the model picker".into());}
                invocation.argument=value.trim().into();self.stage_prompt_setting(invocation,value.trim().into())
            });self.finish_staging(result);return true;
        }
        if let Some(payload)=token.strip_prefix(MODEL){
            let result=serde_json::from_str::<native_settings::Action>(payload).map_err(|_|"Invalid model choice".to_owned()).and_then(|action|{
                let state=&mut self.bound.as_mut().ok_or("The Chat changed")?.commands.native;
                let snapshot=state.canonical.as_ref().ok_or("Native observation unavailable")?;
                let form=state.settings.as_mut().ok_or("The model picker closed")?;
                form.choose(action,snapshot)?;
                let key=format!("{}\u{1f}{}",form.id(),form.current(0));
                if let Some(saved)=self.drafts.preferences.get(&key).filter(|s|s.matches_target(&snapshot.binding)) {
                    if let Some(setting)=saved.settings.iter().find(|s|s.control_id==form.id()){form.select_argument(&setting.argument);}
                }
                Ok(())
            });
            match result{
                Ok(())=>{
                    let invocation=self.bound.as_ref().and_then(|b|b.commands.native.settings.as_ref()).and_then(|f|f.invocation());
                    if let Some(invocation)=invocation{self.stage_prompt_tuple(invocation);}else{self.show_native_settings();}
                },
                Err(reason)=>{super::show_control_error(&mut self.transcript,&reason);self.dirty=true;},
            }
            return true;
        }
        false
    }
}

fn observed_settings_label(snapshot: &Snapshot) -> Option<String> {
    let settings = snapshot.parts.current_settings.as_ref()?;
    let model = settings.model.value.as_ref();
    let reasoning = settings.reasoning.value.as_ref();
    let mut parts = Vec::new();
    if let Some(model) = model {
        let label = model.id.as_ref().and_then(|id| {
            let control = snapshot.parts.catalog.value.as_ref()?.role(Role::Model)?;
            let Input::Choice { options, .. } = &control.input else { return None; };
            options.iter().find(|option| option.value == *id).map(|option| option.title.as_str())
        }).unwrap_or(&model.label);
        parts.push(if settings.model.ready() { format!("Model: {label}") }
            else { format!("Last observed model: {label}") });
    }
    if let Some(reasoning) = reasoning {
        let label = reasoning.label.as_deref().unwrap_or(&reasoning.value);
        parts.push(if settings.reasoning.ready() { format!("Effort: {label}") }
            else { format!("Last observed effort: {label}") });
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}
