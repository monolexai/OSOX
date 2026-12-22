use super::*;
use ox_protocol::ui::Intent;
use serde_json::Value;
use std::collections::BTreeSet;

const SCOPE:&str="turn-selection";

#[derive(Clone,PartialEq,Eq)]
enum Turn {Native(String),Record(canonical_core::record::CanonicalRecordIdV1)}
#[derive(Clone)]
struct Choice {turn:Turn,label:String,line:usize,origins:BTreeSet<String>}
struct Fence {expected:Value,frontier:Value}
struct Selected {key:SessionKey,choice:Choice,file:Option<std::path::PathBuf>,fence:Option<Fence>,scene:u64}
struct Picker {key:SessionKey,choices:Vec<Choice>}
enum Action {Inspect,Rewind}
struct Pending {id:String,kind:Action,at:Instant,key:SessionKey,turn:Turn}
#[derive(Default)]
pub(super) struct State {selected:Option<Selected>,picker:Option<Picker>,pending:Option<Pending>}

impl State {
    pub(super) fn busy(&self)->bool {self.pending.is_some()||self.picker.is_some()}
    pub(super) fn root_preview(&self)->bool {self.selected.as_ref().is_some_and(|selected|matches!(selected.choice.turn,Turn::Native(_)))}
}

impl UiLoop {
    fn turn_chat_available(&self)->bool {
        self.native.is_none()&&self.management.is_none()
            &&!self.role_child.as_ref().is_some_and(|panel|!panel.dismissed)
            &&!self.bound_interaction_open()&&self.frontend.pairing.is_none()
            &&!self.create_context_waiting()&&self.offer_step.is_none()
            &&self.create_chooser.is_none()&&self.create_review.is_none()
    }

    pub(super) fn turn_mouse(&mut self,mouse:lib_terminal_io::event::MouseEvent)->bool {
        use lib_terminal_io::event::{MouseEventKind,MouseButton,KeyModifiers};
        if self.overlay.is_some()||!self.turn_chat_available()||self.preview_only()
            ||mouse.kind!=MouseEventKind::Down(MouseButton::Left)||mouse.modifiers!=KeyModifiers::ALT {return false;}
        let Some(geometry)=self.content_geometry.as_ref() else{return false;};
        let row=usize::from(mouse.row);let width=if geometry.width>0 {geometry.width}else{self.view.main_width()};
        if mouse.column<self.view.left_col()||usize::from(mouse.column-self.view.left_col())>=width
            ||row<geometry.top||row>=geometry.top+geometry.visible {return false;}
        let choice=if let Some(conversation)=self.conversation.as_ref().filter(|_|self.bound.is_some()) {
            let block=if let Some(lines)=&geometry.line_sources {
                lines.get(row-geometry.top).copied().flatten().and_then(|line|conversation.block_at_line(line))
            }else{geometry.source_row(row).and_then(|source|conversation.block_at(source,width))};
            block.and_then(|block|self.turn_choices().into_iter().find(|choice|choice.origins.contains(block)))
        }else{
            let line=if let Some(lines)=&geometry.line_sources {lines.get(row-geometry.top).copied().flatten()}
                else{geometry.source_row(row).map(|source|self.transcript.line_at_row(source,width))};
            line.and_then(|line|self.transcript.native_user_at(line)).and_then(|id|
                self.turn_choices().into_iter().find(|choice|matches!(&choice.turn,Turn::Native(native) if native==id)))
        };
        self.spent=Some(MouseButton::Left);
        if let Some(choice)=choice {self.choose_turn(choice);}else{self.transcript.show_status("This row has no loaded source-identified human turn");self.dirty=true;}
        true
    }

    fn turn_choices(&self)->Vec<Choice> {
        if !self.turn_chat_available() {return Vec::new();}
        if self.bound.is_none() {
            return self.transcript.native_user_turns().into_iter().enumerate().map(|(index,(id,line,label))|
                Choice {origins:BTreeSet::from([format!("__native_user:{id}")]),turn:Turn::Native(id),line,
                    label:format!("Turn {} · {label}",index+1)}).collect();
        }
        let (Some(window),Some(conversation))=(self.display.as_ref().and_then(|display|display.accepted_window()),self.conversation.as_ref()) else {return Vec::new();};
        let humans:Vec<_>=window.blocks.iter().enumerate().filter_map(|(at,block)|match &block.block {
            canonical_core::live_view::display_block::DisplayBlockKindV1::Turn {turn} if turn.human_user&&crate::display::is_conversation_turn(turn)=>Some(at),_=>None,
        }).collect();
        humans.iter().enumerate().filter_map(|(index,&start)| {
            let block=&window.blocks[start];let end=humans.get(index+1).copied().unwrap_or(window.blocks.len());
            let scene=conversation.transcript();let line=scene.origin_line(block.id.as_str())?;
            let label=scene.lines()[line..].iter().map(|line|crate::paint::ansi_strip(line).trim().to_owned())
                .find(|line|!line.is_empty()).unwrap_or_default();
            Some(Choice {turn:Turn::Record(block.evidence.record_id.clone()),line,
                label:format!("Loaded turn {} · {}",index+1,crate::paint::truncate_cells(&label,96)),
                origins:window.blocks[start..end].iter().map(|block|block.id.as_str().to_owned()).collect()})
        }).collect()
    }

    pub(super) fn clear_turn_selection(&mut self) {
        self.turn_selection.selected=None;
        self.transcript.set_turn_outline(BTreeSet::new());
        if let Some(conversation)=self.conversation.as_mut(){conversation.set_turn_outline(BTreeSet::new());}
        self.dirty=true;
    }

    fn choose_turn(&mut self,choice:Choice) {
        if self.turn_selection.pending.is_some(){self.transcript.show_status("Turn request is pending; no duplicate was sent");return;}
        self.clear_turn_selection();
        let width=self.content_geometry.as_ref().map(|geometry|geometry.width).filter(|width|*width>0).unwrap_or(self.view.main_width());
        let capacity=self.content_geometry.as_ref().map_or(usize::from(self.view.rows).saturating_sub(4),|geometry|geometry.capacity);
        let scene=if self.bound.is_some(){self.conversation.as_ref().map(|conversation|conversation.transcript()).unwrap_or(&self.transcript)}else{&self.transcript};
        self.scroll=scene.row_total(width).saturating_sub(capacity).saturating_sub(scene.rows_before(choice.line,width));
        let selected=Selected {key:self.draft_key(),choice,file:None,fence:None,
            scene:self.conversation.as_ref().map_or(0,|conversation|conversation.stamp())};
        let native=matches!(selected.choice.turn,Turn::Native(_));
        let origins=selected.choice.origins.clone();
        self.turn_selection.selected=Some(selected);
        if let Some(conversation)=self.conversation.as_mut().filter(|_|self.bound.is_some()){conversation.set_turn_outline(origins);}
        else {self.transcript.set_turn_outline(origins);}
        self.overlay=None;self.sides.focus(None);self.select.clear();self.prev_frame.clear();
        if native {self.inspect_selected_turn();}
        self.transcript.show_status("Turn selected · /copy · /rewind · /turn clear");self.dirty=true;
    }

    fn inspect_selected_turn(&mut self) {
        let Some(selected)=self.turn_selection.selected.as_ref() else{return;};
        if !matches!(selected.choice.turn,Turn::Native(_))||self.bound.is_some(){return;}
        let (key,turn)=(selected.key.clone(),selected.choice.turn.clone());
        match self.client.send_tracked(Intent::GetState) {
            Ok(id)=>{self.transcript.turn_response_id=Some(id.clone());self.turn_selection.pending=Some(Pending {id,kind:Action::Inspect,at:Instant::now(),key,turn});},
            Err(error)=>{
                if let Some(id)=error.request_id {self.transcript.turn_response_id=Some(id.clone());self.turn_selection.pending=Some(Pending {id,kind:Action::Inspect,at:Instant::now(),key,turn});}
                self.transcript.show_status("Selected turn state is unconfirmed; no rewind is enabled");
            },
        }
    }

    fn copy_selected_turn(&mut self) {
        let Some(selected)=self.turn_selection.selected.as_ref() else{return;};
        if selected.key!=self.draft_key(){self.clear_turn_selection();return;}
        match &selected.choice.turn {
            Turn::Record(record)=>{
                let object=MenuObject::Turn {key:self.tty_key(),row:self.bound_row(),record:record.clone()};
                self.save_verb("copy-md","",Some(&object));
            },
            Turn::Native(id)=>{
                let (id,file)=(id.clone(),selected.file.clone());
                if let Some(file)=file {self.copy_native_selected_turn(&id,&file);}
                else {self.transcript.show_status("Turn identity is still being checked; no copy was requested");}
            },
        }
    }

    fn rewind_selected_turn(&mut self) {
        if self.turn_selection.pending.is_some(){self.transcript.show_status("Turn request is still pending; no duplicate was sent");return;}
        let Some(selected)=self.turn_selection.selected.as_ref() else{return;};
        if selected.key!=self.draft_key(){self.clear_turn_selection();return;}
        if self.bound.is_some(){
            self.transcript.show_status("This source does not offer exact selected-turn rewind; use its native controls");return;
        }
        let (Turn::Native(entry_id),Some(fence))=(&selected.choice.turn,&selected.fence) else {
            self.transcript.show_status("Select the turn again after active work settles before rewinding");return;
        };
        let intent=Intent::RewindExact {entry_id:entry_id.clone(),expected:fence.expected.clone(),frontier:fence.frontier.clone()};
        let (key,turn)=(selected.key.clone(),selected.choice.turn.clone());
        match self.client.send_tracked(intent) {
            Ok(id)=>{self.transcript.turn_response_id=Some(id.clone());self.turn_selection.pending=Some(Pending {id,kind:Action::Rewind,at:Instant::now(),key,turn});},
            Err(error)=>{
                if let Some(id)=error.request_id {self.transcript.turn_response_id=Some(id.clone());self.turn_selection.pending=Some(Pending {id,kind:Action::Rewind,at:Instant::now(),key,turn});}
                if let Some(selected)=self.turn_selection.selected.as_mut(){selected.fence=None;}
                self.transcript.show_status("Rewind dispatch is unconfirmed; inspect current history before a new request");
            },
        }
    }

    pub(super) fn turn_command(&mut self,line:&str)->bool {
        let words:Vec<_>=line.split_whitespace().collect();
        if self.turn_selection.selected.is_some()&&words.as_slice()==["/copy"] {self.copy_selected_turn();return true;}
        if self.turn_selection.selected.is_some()&&words.as_slice()==["/rewind"] {self.rewind_selected_turn();return true;}
        if words.first()!=Some(&"/turn"){return false;}
        if self.native.is_some()||self.preview_only(){self.transcript.show_status("Turn selection requires canonical Chat");return true;}
        match words.as_slice() {
            ["/turn","clear"]=>{self.clear_turn_selection();self.scroll=0;},
            ["/turn","copy"]=>self.copy_selected_turn(),
            ["/turn","rewind"]=>self.rewind_selected_turn(),
            ["/turn",number]=>{
                let choice=number.parse::<usize>().ok().and_then(|index|index.checked_sub(1)).and_then(|index|self.turn_choices().get(index).cloned());
                if let Some(choice)=choice{self.choose_turn(choice);}else{self.transcript.show_status("Choose a loaded human turn by its number");}
            },
            ["/turn"]=>{
                let choices=self.turn_choices();
                if choices.is_empty(){self.transcript.show_status("No source-identified human turns are loaded");return true;}
                let items=choices.iter().enumerate().rev().map(|(index,choice)|Item {label:choice.label.clone(),value:index.to_string(),
                    description:"Select this turn · copy includes its recorded tool results".into(),..Default::default()}).collect();
                self.turn_selection.picker=Some(Picker {key:self.draft_key(),choices});
                self.overlay=Some(Overlay::value_menu("Select a loaded turn · newest first",items).scoped_to(SCOPE));self.sides.focus(None);
            },
            _=>self.transcript.show_status("Use /turn [number|clear|copy|rewind]"),
        }
        self.dirty=true;true
    }

    pub(super) fn turn_key(&mut self,key:KeyEvent)->bool {
        let Some(overlay)=self.overlay.as_mut().filter(|overlay|overlay.in_scope(SCOPE)) else{return false;};
        match overlay.handle(key) {
            OverlayAction::Cancel=>{self.turn_selection.picker=None;self.overlay=None;},
            OverlayAction::Confirm {value,..}=>{
                let picker=self.turn_selection.picker.take();self.overlay=None;
                let wanted=picker.filter(|picker|picker.key==self.draft_key())
                    .and_then(|picker|value.parse::<usize>().ok().and_then(|index|picker.choices.get(index).cloned()));
                if let Some(old)=wanted {
                    if let Some(current)=self.turn_choices().into_iter().find(|choice|choice.turn==old.turn){self.choose_turn(current);}
                    else {self.transcript.show_status("Turn changed; reopen /turn");}
                }
            },_=>{},
        }
        self.dirty=true;true
    }

    pub(super) fn poll_turn_selection(&mut self) {
        let current_key=self.draft_key();
        let current=self.turn_selection.selected.as_ref().is_none_or(|selected|selected.key==current_key);
        if !current {
            let uncertain=self.turn_selection.pending.as_ref().is_some_and(|pending|matches!(pending.kind,Action::Rewind));
            self.clear_turn_selection();self.turn_selection.pending=None;
            self.transcript.turn_response_id=None;self.transcript.turn_response=None;
            if uncertain {self.transcript.show_status("Previous rewind outcome is unconfirmed; inspect its original session");}
            return;
        }
        if let Some(selected)=self.turn_selection.selected.as_ref() {
            let exists=match &selected.choice.turn {
                Turn::Native(id)=>self.bound.is_none()&&self.transcript.has_native_user(id),
                Turn::Record(record)=>self.display.as_ref().and_then(|display|display.accepted_window())
                    .is_some_and(|window|window.blocks.iter().any(|block|block.evidence.record_id==*record)),
            };
            if !exists {self.clear_turn_selection();}
        }
        let refresh=self.turn_selection.selected.as_ref().filter(|_|self.bound.is_some()).and_then(|selected|
            self.conversation.as_ref().filter(|conversation|conversation.stamp()!=selected.scene).map(|_|selected.choice.turn.clone()));
        if let Some(turn)=refresh {
            if let Some(choice)=self.turn_choices().into_iter().find(|choice|choice.turn==turn) {
                if let Some(conversation)=self.conversation.as_mut(){conversation.set_turn_outline(choice.origins.clone());}
                if let Some(selected)=self.turn_selection.selected.as_mut(){selected.choice=choice;selected.scene=self.conversation.as_ref().map_or(0,|conversation|conversation.stamp());}
                self.dirty=true;
            }else{self.clear_turn_selection();}
        }else if let Some(selected)=self.turn_selection.selected.as_ref().filter(|_|self.bound.is_none()) {
            if self.transcript.set_turn_outline(selected.choice.origins.clone()){self.dirty=true;}
        }
        if let Some(response)=self.transcript.turn_response.take() {
            if let Some(pending)=self.turn_selection.pending.take().filter(|pending|pending.key==current_key&&response["id"].as_str()==Some(pending.id.as_str())) {
                let same=self.turn_selection.selected.as_ref().is_some_and(|selected|selected.choice.turn==pending.turn);
                if !same&&matches!(pending.kind,Action::Inspect) {return;}
                if response["success"]!=true {
                    if let Some(selected)=self.turn_selection.selected.as_mut(){selected.fence=None;}
                    self.transcript.show_status(response["error"].as_str().unwrap_or("Turn request refused; inspect current history"));
                }else{match pending.kind {
                    Action::Inspect=>{
                        let data=&response["data"];
                        if data["sessionId"]!=self.transcript.session_id {self.clear_turn_selection();return;}
                        if let Some(selected)=self.turn_selection.selected.as_mut() {
                            selected.file=data["sessionFile"].as_str().map(std::path::PathBuf::from);
                            if data["hasInFlightWork"]!=true&&data["canonicalFrontier"].is_object() {
                                selected.fence=Some(Fence {expected:serde_json::json!({"instanceId":data["runtimeIdentity"]["instanceId"],
                                    "sessionId":data["sessionId"],"sessionGeneration":data["sessionGeneration"]}),frontier:data["canonicalFrontier"].clone()});
                            }
                        }
                        self.transcript.apply_response(&response);
                    },
                    Action::Rewind=>{
                        self.clear_turn_selection();
                        if let Some(generation)=response["data"]["sessionGeneration"].as_u64() {
                            self.transcript.session_generation=generation;self.transcript.navigation_refresh=Some((generation,String::new()));
                        }
                        self.transcript.show_status("Rewound selected turn · captured native write/edit files restored");
                    },
                }}
                self.dirty=true;
            }
        }
        if self.turn_selection.pending.as_ref().is_some_and(|pending|pending.at.elapsed()>Duration::from_secs(30)) {
            let rewind=self.turn_selection.pending.take().is_some_and(|pending|matches!(pending.kind,Action::Rewind));
            self.transcript.turn_response_id=None;
            if let Some(selected)=self.turn_selection.selected.as_mut(){selected.fence=None;}
            if rewind&&self.bound.is_none() {
                self.clear_turn_selection();
                self.transcript.navigation_refresh=Some((self.transcript.session_generation,String::new()));
            }
            self.transcript.show_status("Turn reply timed out; outcome is unknown. No action was repeated");self.dirty=true;
        }
    }
}
