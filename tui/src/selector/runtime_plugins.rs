use super::*;
use crate::terminal_source::{RuntimePluginCatalog, RuntimePluginRequest};

#[derive(Debug)]
pub(super) struct Edit {
    request: RuntimePluginRequest,
    input: crate::terminal_source::RuntimePluginInput,
    label: String,
    value: String,
}

impl Overlay {
    pub(crate) fn offer_runtime_plugins(&mut self) {
        if self.kind != Kind::Settings || self.items.iter().any(|item| item.value == "runtime-plugins") { return; }
        let item = Item { value: "runtime-plugins".into(), label: "AI runtime plugins".into(),
            description: "Manage…".into(), help: "Inspect, install, update or roll back this product's AI adapters".into(),
            ..Item::default() };
        self.items.insert(0, item.clone());
        self.source.insert(0, item);
    }

    pub(crate) fn runtime_plugins(catalog: RuntimePluginCatalog) -> Self {
        let mut overlay = Self::new("AI runtime plugins", Kind::RuntimePlugins, Vec::new(), "");
        overlay.accept_runtime_plugins(catalog);
        overlay
    }

    pub(crate) fn accept_runtime_plugins(&mut self, catalog: RuntimePluginCatalog) -> bool {
        if self.kind != Kind::RuntimePlugins || self.runtime_plugins.as_ref() == Some(&catalog) { return false; }
        let selected = self.items.get(self.index).map(|item| item.value.clone());
        self.runtime_plugins = Some(catalog);
        self.rebuild_runtime_plugins();
        if let Some(index) = selected.and_then(|selected| self.items.iter().position(|item| item.value == selected)) {
            self.index = index;
        }
        true
    }

    pub(crate) fn show_runtime_plugin(&mut self, key: &str) {
        if self.kind != Kind::RuntimePlugins { return; }
        self.runtime_plugin_wanted = Some(key.to_owned());
        self.runtime_plugin_direct = true;
        self.rebuild_runtime_plugins();
    }

    pub(crate) fn runtime_plugin_notice(&mut self, notice: &str) {
        if let Some(catalog) = &mut self.runtime_plugins { catalog.notice = notice.to_owned(); }
    }

    fn settle_wanted_plugin(&mut self) {
        let (Some(wanted), Some(catalog)) = (self.runtime_plugin_wanted.as_ref(), self.runtime_plugins.as_mut()) else { return; };
        if catalog.plugins.iter().any(|plugin| &plugin.key == wanted) {
            self.runtime_plugin_detail = self.runtime_plugin_wanted.take();
            self.index = 0;
        } else if !catalog.busy {
            catalog.notice = format!("{wanted} has no adapter package in this list");
            self.runtime_plugin_wanted = None;
        }
    }

    fn rebuild_runtime_plugins(&mut self) {
        self.settle_wanted_plugin();
        let Some(catalog) = &self.runtime_plugins else { return; };
        let plugin = self.runtime_plugin_detail.as_ref().and_then(|key| catalog.plugins.iter().find(|plugin| &plugin.key == key));
        self.items = if let Some(plugin) = plugin {
            plugin.actions.iter().map(|action| Item { value: action.key.clone(),
                label: action.label.clone(), description: if catalog.busy { "Busy".into() } else { String::new() },
                help: action.help.clone(), ..Item::default() }).collect()
        } else {
            self.runtime_plugin_detail = None;
            catalog.plugins.iter().map(|plugin| Item { value: plugin.key.clone(), label: plugin.label.clone(),
                description: format!("{}{}", plugin.version.as_ref().map_or(String::new(), |version| format!("{version} · ")), plugin.state),
                help: plugin.help.clone(), ..Item::default() }).collect()
        };
        self.source = self.items.clone();
        self.index = self.index.min(self.items.len().saturating_sub(1));
    }

    pub(super) fn handle_runtime_plugins(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.runtime_plugin_edit.is_some() { return self.handle_runtime_plugin_edit(key); }
        if key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c')) {
            if self.runtime_plugin_direct { return OverlayAction::Cancel; }
            if let Some(plugin) = self.runtime_plugin_detail.take() {
                self.rebuild_runtime_plugins();
                self.index = self.items.iter().position(|item| item.value == plugin).unwrap_or(0);
                return OverlayAction::Redraw;
            }
            return OverlayAction::Cancel;
        }
        if key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p')) { self.move_sel(-1); return OverlayAction::Redraw; }
        if key.code == KeyCode::Down { self.move_sel(1); return OverlayAction::Redraw; }
        let Some(catalog) = self.runtime_plugins.as_ref() else { return OverlayAction::Redraw; };
        if key.code == KeyCode::Char('r') && !ctrl {
            return if catalog.busy { OverlayAction::Redraw } else { OverlayAction::RefreshRuntimePlugins };
        }
        if key.code != KeyCode::Enter { return OverlayAction::Redraw; }
        let Some(item) = self.items.get(self.index) else { return OverlayAction::Redraw; };
        if let Some(plugin) = &self.runtime_plugin_detail {
            let request=RuntimePluginRequest {
                plugin: plugin.clone(), action: item.value.clone(), revision: catalog.revision,
                value: None,
            };
            if let Some(action)=catalog.plugins.iter().find(|value|&value.key==plugin)
                .and_then(|value|value.actions.iter().find(|action|action.key==item.value)) {
                if let Some(input)=&action.input {
                    if input.value.chars().any(char::is_control)
                        || input.choices.iter().any(|value|value.chars().any(char::is_control)) {
                        self.runtime_plugin_notice("This setting has an invalid input definition");
                        return OverlayAction::Redraw;
                    }
                    self.runtime_plugin_edit=Some(Edit { request,input:input.clone(),label:action.label.clone(),value:input.value.clone() });
                    return OverlayAction::Redraw;
                }
            }
            return OverlayAction::RuntimePlugin(request);
        }
        self.runtime_plugin_detail = Some(item.value.clone());
        self.index = 0;
        self.rebuild_runtime_plugins();
        OverlayAction::Redraw
    }

    fn handle_runtime_plugin_edit(&mut self,key:KeyEvent)->OverlayAction {
        let ctrl=key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code==KeyCode::Esc || (ctrl&&key.code==KeyCode::Char('c')) {
            self.runtime_plugin_edit=None;
            return OverlayAction::Redraw;
        }
        let Some(edit)=self.runtime_plugin_edit.as_mut() else { return OverlayAction::Redraw; };
        if key.code==KeyCode::Enter {
            let mut request=edit.request.clone();request.value=Some(edit.value.clone());
            self.runtime_plugin_edit=None;
            return OverlayAction::RuntimePlugin(request);
        }
        if !edit.input.choices.is_empty() {
            let index=edit.input.choices.iter().position(|choice|choice==&edit.value).unwrap_or(0);
            let index=match key.code {
                KeyCode::Up|KeyCode::Left=>(index+edit.input.choices.len()-1)%edit.input.choices.len(),
                KeyCode::Down|KeyCode::Right=>(index+1)%edit.input.choices.len(),
                _=>return OverlayAction::Redraw,
            };
            edit.value=edit.input.choices[index].clone();
        } else {
            match key.code {
                KeyCode::Backspace=>{edit.value.pop();},
                KeyCode::Char('u') if ctrl=>edit.value.clear(),
                KeyCode::Char(ch) if !ctrl&&!key.modifiers.contains(KeyModifiers::ALT)&&!ch.is_control()=>{
                    if edit.value.len()+ch.len_utf8()<=edit.input.max_bytes { edit.value.push(ch); }
                }
                _=>{}
            }
        }
        OverlayAction::Redraw
    }

    pub(super) fn runtime_plugins_view(&self, width: usize, height: usize) -> OverlayView {
        let mut view = OverlayView::default();
        push_border(&mut view.lines, &mut view.border_rows, width);
        let Some(catalog) = &self.runtime_plugins else { return view; };
        if let Some(edit)=&self.runtime_plugin_edit {
            view.lines.push(truncate_cells(&edit.label,width));
            view.lines.push(truncate_cells(&edit.input.hint,width));
            view.lines.push(String::new());
            view.lines.push(truncate_cells(&format!("› {}",edit.value),width));
            view.search_row=Some(view.lines.len()-1);
            view.search_col=Some(cells(&format!("› {}",edit.value)).min(width.saturating_sub(1)) as u16);
            view.lines.push(String::new());
            view.lines.push(truncate_cells(if catalog.busy {
                "Settings changed. Esc to reopen; your text is kept here."
            } else if edit.input.choices.is_empty() { "Enter save · Ctrl+U clear · Esc cancel" }
            else { "↑ ↓ choose · Enter save · Esc cancel" },width));
            push_border(&mut view.lines,&mut view.border_rows,width);
            return view;
        }
        let plugin = self.runtime_plugin_detail.as_ref().and_then(|key| catalog.plugins.iter().find(|plugin| &plugin.key == key));
        let mut head = vec![truncate_cells(plugin.map_or("AI runtime plugins", |plugin| plugin.label.as_str()), width)];
        if let Some(plugin) = plugin {
            let installed = plugin.version.as_deref().unwrap_or("—");
            head.extend(crate::paint::wrap_words(&format!("Adapter {installed} · {}", plugin.state), width));
            head.extend(crate::paint::wrap_words(&plugin.help, width));
        } else {
            head.extend(crate::paint::wrap_words(&catalog.scope, width));
        }
        if catalog.notice.is_empty() { head.push(String::new()); }
        else { head.extend(crate::paint::wrap_words(&catalog.notice, width)); }
        let kept = head.len().min(height.saturating_sub(6).max(1));
        view.lines.extend(head.into_iter().take(kept));
        view.lines.push(String::new());
        let room = height.saturating_sub(5 + kept);
        if room > 0 { self.push_list_items(&mut view.lines, &mut view.items, &mut view.header_rows, &mut view.col_width, width, room); }
        view.lines.push(String::new());
        view.lines.push(truncate_cells(if plugin.is_some() { "Enter select · r refresh · Esc back" } else { "Enter details · r refresh · Esc close" }, width));
        push_border(&mut view.lines, &mut view.border_rows, width);
        view
    }
}

