use crate::paint::{cells, truncate_cells, wrap_cols};
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const SEARCH_PROMPT: &str = "> ";

pub(crate) fn input_tail(value: &str, width: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    if cells(value) < width { return value.into(); }
    if width < 3 { return String::new(); }
    let mut used = 0;
    let mut tail = Vec::new();
    for part in value.graphemes(true).rev() {
        let next = cells(part);
        if used + next > width - 2 { break; }
        used += next; tail.push(part);
    }
    format!("…{}", tail.into_iter().rev().collect::<String>())
}
fn help_lines(text: &str, width: usize) -> Vec<String> {
    text.lines().flat_map(|line| wrap_cols(line, width.max(1))).collect()
}
pub(crate) mod presentation;
pub mod browser;
pub mod browser_adapters;
mod runtime_plugins;
mod runtime_setup;
mod runtimes;
mod sign_in;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ItemTone {
    #[default]
    Normal,
    Caution,
    Destructive,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Item {
    pub value: String,
    pub label: String,
    pub description: String,
    pub choices: Vec<String>,
    pub help: String,
    pub copy: String,
    pub parent: String,
    pub modified: u64,
    pub prefix: String,
    pub messages: u32,
    pub search: String,
    pub last: String,
    pub model: String,
    pub status: String,
    pub tree_role: Option<String>,
    pub tone: ItemTone,
    pub root: Option<crate::entry::RootRow>,
}

impl Item {
    fn next_choice(&self) -> Option<&str> {
        if self.value == "theme" { return Some("preview themes"); }
        if self.value == "composer-background" && !self.choices.contains(&self.description) { return Some("inspect"); }
        let pos = self.choices.iter().position(|v|v==&self.description).unwrap_or(0);
        self.choices.get(pos+1).or_else(||self.choices.first()).map(String::as_str)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResumeSort {
    Threaded,
    Recent,
    Relevance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thinking,
    Model,
    Tree,
    Resume,
    Fork { share_cache: bool },
    Trust,
    Settings,
    RuntimePlugins,
    Runtimes,
    RuntimeSetup,
    Scoped,
    Skills,
    Confirm,
    Search,
    Login,
    Logout,
    Key,
    Jev,
    Host,
    Browse,
    StopRoot,
    Help,
    Menu,
    Input,
}

#[derive(Debug)]
pub struct Overlay {
    browser: Option<browser::Browser>,
    parent: Option<Box<Overlay>>,
    detail: Option<crate::ui::detail::Detail>,
    pub title: String,
    pub kind: Kind,
    items: Vec<Item>,
    source: Vec<Item>,
    search_positions: Vec<crate::paint::SearchPosition>,
    filter: String,
    index: usize,
    pointer_anchor: Option<usize>,
    current: String,
    tree_filter: String,
    folded: HashSet<String>,
    show_ts: bool,
    named_only: bool,
    resume_sort: ResumeSort,
    show_path: bool,
    confirm_delete: bool,
    resume_status: Option<String>,
    resume_current: Vec<Item>,
    resume_all: Vec<Item>,
    resume_all_scope: bool,
    native_resume: bool,
    rename_path: Option<String>,
    saved_filter: String,
    pub cancel_status: Option<String>,
    pub(crate) family_request: Option<u64>,
    starred: Vec<String>,
    model_status: Option<String>,
    trust_cwd: String,
    trust_saved: String,
    trust_session: String,
    thinking_models: Vec<(String, String)>,
    thinking_defaults: Option<serde_json::Map<String, serde_json::Value>>,
    thinking_step: u8,
    thinking_key: String,
    settings_home: Option<(Vec<Item>, String)>,
    runtime_plugins: Option<crate::terminal_source::RuntimePluginCatalog>,
    runtime_plugin_detail: Option<String>,
    runtime_plugin_wanted: Option<String>,
    runtime_plugin_direct: bool,
    runtime_plugin_edit: Option<runtime_plugins::Edit>,
    runtimes: Option<crate::terminal_source::RuntimeManageList>,
    runtime_detail: Option<String>,
    runtime_entry: Option<String>,
    runtime_review: Option<(String, String)>,
    runtime_scroll: usize,
    runtime_text: std::cell::Cell<(usize, usize)>,
    runtime_epoch: u64,
    runtime_wrap: std::cell::RefCell<((u64, usize), Vec<String>)>,
    runtime_setup: Option<runtime_setup::State>,
    input_prefix: String,
    input_allow_empty: bool,
    input_native: bool,
    menu_values: bool,
    editorial_menu: bool,
    path_descriptions: bool,
    headings: (&'static str, &'static str),
    interaction_scope: Option<&'static str>,
    theme_picker: bool,
    rank_edit:Option<crate::theme::RankEdit>,
    navigation_detail:Option<String>,
    pending_setting:Option<(String,String)>,
    native_rows: Option<(Vec<String>, usize)>,
    input_hint: String,
    companies: Vec<crate::login::LoginRow>,
    sign_in_field: Option<sign_in::Field>,
}

#[derive(Debug, Default)]
pub struct OverlayView {
    pub browser_hits: Vec<browser::BrowserHit>,
    pub lines: Vec<String>,
    pub search_row: Option<usize>,
    pub search_col: Option<u16>,
    pub border_rows: Vec<usize>,
    pub items: Vec<(usize, usize)>,
    pub(crate) header_rows: Vec<usize>,
    pub(crate) col_width: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OverlayAction {
    ShowRuntimePlugins,
    RefreshRuntimePlugins,
    RuntimePlugin(crate::terminal_source::RuntimePluginRequest),
    Runtimes(crate::terminal_source::RuntimeManageRequest),
    RuntimeAct { runtime: String, act: crate::terminal_source::RuntimeManageAct },
    BrowserStep(String),
    StarModel(String),
    TryModel(String),
    RuntimeSetup(crate::runtime_setup::RuntimeSetupRequest),
    RuntimeSetupSubmitSecret,
    Label { entry_id: String, label: String },
    Redraw,
    Confirm { value: String, persist: bool },
    Reveal { value: String },
    Apply { id: String, value: String },
    Copy { text: Option<String> },
    Delete { path: String },
    Cancel,
}

impl Overlay {
    pub(crate) fn scoped_to(mut self, scope: &'static str) -> Self { self.interaction_scope=Some(scope); self }
    pub(crate) fn in_scope(&self, scope: &str) -> bool { self.interaction_scope==Some(scope) }
    pub(crate) fn filter_text(&self) -> &str { &self.filter }
    pub(crate) fn refresh_scoped_rows(&mut self, scope: &str, items: Vec<Item>) {
        if !self.in_scope(scope) { return; }
        let selected = self.selected_value();
        self.source = items.clone();
        self.items = items;
        self.index = self.index.min(self.filtered().len().saturating_sub(1));
        self.select_value(&selected);
        let next = self.filtered().iter().skip(self.index).position(|item| !item.value.is_empty());
        self.index += next.unwrap_or(0);
    }
    pub(crate) fn detail_open(&self) -> bool { self.detail.is_some() }

    pub(crate) fn child_reader(title: &str) -> Self {
        let mut overlay = Self::value_menu(title, Vec::new());
        overlay.detail = Some(crate::ui::detail::Detail::reader(
            format!("{title} · Read-only"), "Reading conversation…",
        ));
        overlay
    }

    pub(crate) fn child_reader_text(&mut self, text: String) {
        if let Some(detail) = self.detail.as_mut() {
            detail.replace_text(text);
        }
    }
    pub(crate) fn set_parent(&mut self, parent: Overlay) { self.parent=Some(Box::new(parent)); }
    pub(crate) fn take_parent(&mut self) -> Option<Overlay> { self.parent.take().map(|parent|*parent) }
    pub(crate) fn is_theme_picker(&self) -> bool { self.theme_picker }
    pub(crate) fn theme_picker() -> Self {
        let current = crate::theme::selection_setting("theme").unwrap_or_default();
        let mut picker = Self::new("Theme preview",Kind::Menu,crate::theme::picker_items(),&current);
        picker.theme_picker = true;
        picker
    }

    pub(crate) fn native_comparison(title: &str, rows: Vec<String>) -> Self {
        let mut overlay = Self::value_menu(title, Vec::new());
        overlay.native_rows = Some((rows, 0));
        overlay
    }

    pub(crate) fn editorial_menu(title: &str, items: Vec<Item>) -> Self {
        let mut overlay=Self::menu(title,items);overlay.editorial_menu=true;overlay
    }

    pub(crate) fn editorial(title: &str, source: String) -> Self {
        let mut overlay = Self::detail_history(source.into(), Vec::new());
        overlay.title = title.to_owned();
        if let Some(detail) = overlay.detail.as_mut() {
            detail.heading = format!("{title} · Ctrl+X copy · Esc close");
            detail.markdown = true;
        }
        overlay
    }

    pub(crate) fn appearance_inspect() -> Self {
        Self::appearance_detail("Inspect appearance",crate::theme::inspect())
    }

    pub(crate) fn appearance_detail(title:&str,source:String)->Self {
        let mut overlay = Self::detail_history(source.into(),Vec::new());
        overlay.title = title.into();
        if let Some(detail) = overlay.detail.as_mut() { detail.heading = format!("{title} · Ctrl+X copy · Esc close"); }
        overlay
    }

    pub(crate) fn navigation(items:Vec<Item>,detail:String)->Self {
        let mut overlay=Self::value_menu("New order",items);overlay.navigation_detail=Some(detail);overlay
    }
    pub(crate) fn refresh_navigation(&mut self,items:Vec<Item>,detail:String) {
        if self.navigation_detail.is_none() {return;}
        let selected=self.selected_value();self.source=items.clone();self.items=items;self.navigation_detail=Some(detail);
        self.index=self.index.min(self.filtered().len().saturating_sub(1));self.select_value(&selected);
    }
    pub(crate) fn navigation_source(&self)->Option<&str> {self.navigation_detail.as_deref()}
    pub(crate) fn selected_rank(&self)->String {
        self.filtered().get(self.index).and_then(|item|item.description.strip_prefix("rank ")).and_then(|text|text.split_whitespace().next()).unwrap_or("").into()
    }
    pub(crate) fn rank_editor(key:&str,value:&str)->Result<Self,String> {
        let mut overlay=Self::input(&format!("New rank · {key}"),"",value,"Enter save · blank restores source default · Esc returns");
        overlay.input_allow_empty=true;overlay.rank_edit=Some(crate::theme::RankEdit::new(key)?);Ok(overlay)
    }
    pub(crate) fn save_rank(&self,value:&str)->Result<(),String> {self.rank_edit.as_ref().ok_or("No rank edit is active")?.save(value)}
    pub(crate) fn detail_copy_result(&mut self, result: Result<crate::clipboard::CopyOutcome, String>) -> bool {
        let Some(detail) = self.detail.as_mut() else { return false; };
        detail.status = match result {
            Ok(crate::clipboard::CopyOutcome::Native) => "Copied source".into(),
            Ok(crate::clipboard::CopyOutcome::TerminalSent) => crate::clipboard::TERMINAL_SENT.into(),
            Err(error) => format!("Copy failed: {error}"),
        };
        true
    }

    pub(crate) fn is_detail(&self) -> bool { self.detail.is_some() }

    pub(crate) fn detail_history(source: std::sync::Arc<str>, history: Vec<std::sync::Arc<str>>) -> Self {
        let mut overlay = Self::new("Response source", Kind::Search, Vec::new(), "");
        overlay.detail = Some(crate::ui::detail::Detail::with_history(source, history));
        overlay
    }
    #[must_use]
    #[allow(dead_code)]
    pub fn thinking(current: &str, levels: &[String]) -> Self {
        Self::thinking_with_default(current, levels, None)
    }

    #[must_use]
    pub fn thinking_with_default(current: &str, levels: &[String], default: Option<&str>) -> Self {
        let items: Vec<Item> = levels
            .iter()
            .map(|level| {
                let mut description = thinking_desc(level).to_string();
                if default == Some(level.as_str()) && !description.is_empty() {
                    description.push_str(" · default");
                }
                Item {
                    value: level.clone(),
                    label: level.clone(),
                    description,
                    ..Default::default()
                }
            })
            .collect();
        Self::new("Thinking Level", Kind::Thinking, items, current)
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn model(current: &str, models: &[(String, String)]) -> Self {
        Self::model_with_default(current, models, None)
    }

    #[must_use]
    pub fn model_with_default(
        current: &str,
        models: &[(String, String)],
        default: Option<&(String, String)>,
    ) -> Self {
        let items: Vec<Item> = models
            .iter()
            .map(|(provider, id)| {
                let is_default = default.is_some_and(|(d_provider, d_id)| d_provider == provider && d_id == id);
                Item {
                    value: format!("{provider}/{id}"),
                    label: id.clone(),
                    description: if is_default {
                        format!("{provider} · default")
                    } else {
                        provider.clone()
                    },
                    ..Default::default()
                }
            })
            .collect();
        let mut overlay = Self::new("Model", Kind::Model, items, current);
        overlay.starred = crate::settings::enabled_models().unwrap_or_default();
        let view = browser_adapters::models(current, models, default, &overlay.starred);
        overlay.with_browser(view)
    }

    pub(crate) fn star(&mut self, model: &str) -> Result<bool, String> {
        let mut starred = crate::settings::enabled_models().unwrap_or_default();
        let added = !starred.iter().any(|known| known == model);
        if added { starred.push(model.to_owned()); } else { starred.retain(|known| known != model); }
        crate::settings::set_enabled_models((!starred.is_empty()).then_some(starred.as_slice()))?;
        self.starred = starred;
        if let Some(mut view) = self.browser_view().cloned() {
            for row in view.rows.iter_mut().filter(|row| row.action == model) {
                row.filters.retain(|filter| filter != "starred");
                if added { row.filters.push("starred".into()); }
            }
            view.filters.retain(|filter| filter.id != "starred");
            if !self.starred.is_empty() { view.filters.push(browser_adapters::starred()); }
            self.replace_browser(view);
        }
        Ok(added)
    }

    #[must_use]
    pub fn with_filter(mut self, filter: &str) -> Self {
        if let Some(browser) = &mut self.browser { browser.set_query(filter); }
        self.filter = filter.to_string();
        self.index = 0;
        if self.kind == Kind::Resume && self.rename_path.is_none() {
            self.rebuild_visible();
        }
        self
    }

    pub(crate) fn replace_value_items(&mut self, items: Vec<Item>, selected: Option<&str>, id: impl Fn(&str) -> Option<String>) {
        let selected = selected.map(str::to_owned).or_else(|| id(&self.selected_value()));
        self.source = items.clone();
        self.items = items;
        let shown = self.filtered();
        self.index = selected.and_then(|key| shown.iter().position(|row| id(&row.value).as_ref() == Some(&key)))
            .or_else(|| shown.iter().position(|row| !row.value.is_empty())).unwrap_or(0);
    }

    pub(crate) fn refresh_value_menu(&mut self, mut next: Self, initial: bool) {
        if let Some(browser) = next.browser.take() {
            self.title = next.title;
            self.replace_browser(browser.view);
        } else {
            if !initial || !self.filter.is_empty() {
                let selected = self.selected_value();
                next.filter = std::mem::take(&mut self.filter);
                next.index = 0;
                next.select_value(&selected);
            }
            *self = next;
        }
    }


    pub(crate) fn model_status(&mut self, status: &str) {
        if let Some(browser) = &mut self.browser {
            browser.view.status = status.to_owned();
        }
        self.model_status = Some(status.to_owned());
    }

    pub(crate) fn model_trial(&mut self, target: &str, result: &str) {
        if let Some(browser) = &mut self.browser {
            if let Some(row)=browser.view.rows.iter_mut().find(|row|row.action==target) {
                row.facts.retain(|(name,_)|name!="Trial");
                row.facts.insert(0,("Trial".into(),result.to_owned()));
            }
            if self.detail.is_some() && browser.selected_action()==Some(target) {
                self.detail=Some(browser.inspect(&self.title));
            }
        }
        self.model_status(result);
    }

    pub(crate) fn model_scope(&mut self, transcript: &crate::paint::Transcript) {
        if self.kind != Kind::Model { return; }
        let Some(browser) = &mut self.browser else {return};
        let view = &mut browser.view;
        let now = transcript.current_model();
        let running = transcript.streaming;
        view.context = if running {"After reply"} else {"This chat"}.into();
        view.primary_label = if running {"Queue"} else {"Use now"}.into();
        view.summary = if now.is_empty() { "No active model".into() }
            else if running {format!("Running {now}")} else {format!("Now {now}")};
        view.next = if !transcript.queued_models.is_empty() {
            format!("After reply {}",transcript.queued_models.join(" → "))
        } else {
            transcript.saved_defaults["defaultProvider"].as_str().zip(transcript.saved_defaults["defaultModel"].as_str())
                .map(|(p,id)|format!("Default {p}/{id}")).unwrap_or_default()
        };
        if self.current != now {
            self.current=now;
            for row in view.rows.iter_mut().filter(|r|r.id.starts_with("model:")) {
                row.current = row.action == self.current;
                row.filters.retain(|key|key!="current");
                if row.current { row.filters.push("current".into()); }
                if let Some(status) = row.cells.get_mut(1) {
                    *status = if row.current {"Current".into()} else {String::new()};
                }
            }
        }
    }

    pub(crate) fn replace_models(&mut self, current: &str, models: &[(String, String)], default: Option<&(String, String)>) {
        self.current = current.into();
        self.items = models.iter().map(|(provider, id)| Item {
            value: format!("{provider}/{id}"), label: id.clone(),
            description: if default.is_some_and(|pair| pair.0 == *provider && pair.1 == *id) { format!("{provider} · default") } else { provider.clone() },
            ..Default::default()
        }).collect();
        let mut view=browser_adapters::models(current, models, default, &self.starred);
        if let Some(old)=self.browser_view() {
            for row in &old.rows {
                if let Some(trial)=row.facts.iter().find(|(name,_)|name=="Trial") {
                    if let Some(target)=view.rows.iter_mut().find(|candidate|candidate.action==row.action) {
                        target.facts.push(trial.clone());
                    }
                }
            }
        }
        self.replace_browser(view);
    }

    pub(crate) fn apply_model_facts(&mut self, catalog: &serde_json::Value, context: Option<u64>) {
        use browser::{BrowserColumn,BrowserRow,BrowserCategory};
        let Some(mut view)=self.browser_view().cloned() else {return;};
        let Some(models)=catalog["models"].as_array() else {return;};
        view.columns.extend([
            BrowserColumn{id:"window".into(),label:"Context".into(),width:16,priority:1},
            BrowserColumn{id:"price".into(),label:"$/1M in/out".into(),width:22,priority:2},
            BrowserColumn{id:"speed".into(),label:"Measured speed".into(),width:24,priority:3},
        ]);
        for row in &mut view.rows {
            let Some(model)=models.iter().find(|model|format!("{}/{}",
                model["provider"].as_str().unwrap_or(""),model["id"].as_str().unwrap_or(""))==row.action) else {continue;};
            if let Some(name)=model["name"].as_str().filter(|name|!name.is_empty()) {
                let alone=models.iter().filter(|other|other["provider"]==model["provider"]&&other["name"]==model["name"]).count()<2;
                if alone {row.label=name.into();} else {row.search.push_str(&format!(" {name}"));}
            }
            if let Some(company)=model["company"].as_str().filter(|name|!name.is_empty()) {
                row.description=row.description.replacen(&row.category,company,1);
                row.search.push_str(&format!(" {company}"));
                if let Some(cell)=row.cells.first_mut() {*cell=company.into();}
                if let Some(listed)=view.categories.iter_mut().find(|listed|listed.id==row.category) {listed.label=company.into();}
            }
            let levels=model["thinkingLevels"].as_array().map(|levels|levels.iter().filter_map(|v|v.as_str()).collect::<Vec<_>>().join("/")).unwrap_or_default();
            let window=model["contextWindow"].as_u64().filter(|window|*window>0);
            let over_context=window.zip(context).filter(|(window,used)|used>window);
            let window_text=window.map(|window|if window<1000 {window.to_string()} else {format!("{}k",window/1000)}).unwrap_or_else(||"?".into());
            let price=match model["price"]["state"].as_str() {
                Some("priced")=>model.pointer("/price/perMillion/input").and_then(|v|v.as_f64())
                    .zip(model.pointer("/price/perMillion/output").and_then(|v|v.as_f64()))
                    .map(|(input,output)|if input+output==0.0 {"free".into()}else{format!("{input:.2}/{output:.2}")}).unwrap_or_else(||"unknown".into()),
                Some("included")=>"included".into(),Some("varies")=>"varies".into(),
                Some("here")=>"on this computer".into(),Some("own")=>"own server".into(),_=>"unknown".into(),
            };
            let lanes:Vec<_>=model["speedLanes"].as_array().into_iter().flatten()
                .filter(|lane|lane["source"]=="measured").collect();
            let measured=if model["speed"]["source"]=="measured" {Some(&model["speed"])}
                else if lanes.len()==1 {Some(lanes[0])}else{None};
            let speed=if let Some(measured)=measured {
                let value=measured["outputTokensPerSecond"].as_f64().filter(|rate|rate.is_finite()&&*rate>=0.0)
                    .map(|rate|match measured["ttftMs"].as_f64().filter(|ttft|ttft.is_finite()&&*ttft>=0.0) {
                        Some(ttft)=>format!("{rate:.1} tok/s · {:.1}s",ttft/1000.0),None=>format!("{rate:.1} tok/s"),
                    }).unwrap_or_default();
                match measured["tier"].as_str().filter(|tier|tier.len()<=64&&!tier.chars().any(char::is_control)) {
                    Some(tier) if !value.is_empty()=>format!("{tier} · {value}"),_=>value,
                }
            }else if lanes.len()>1 {format!("{} measured tiers",lanes.len())}else{String::new()};
            let thinking=if matches!(levels.as_str(),""|"default") {String::new()}else{format!("thinking {levels}")};
            let cost=if price=="unknown" {String::new()}else if price.contains('/') {format!("${price} per 1M")}else{price.clone()};
            let sees=if model["input"].as_array().is_some_and(|kinds|kinds.iter().any(|kind|kind=="image")) {"images"}else{""};
            let tools=if model["tools"]==false {"no tools"}else{""};
            let source = catalog["catalogRefresh"]["providers"].as_array().into_iter().flatten()
                .find(|outcome|outcome["provider"].as_str()==Some(row.category.as_str()))
                .and_then(|o|o["status"].as_str()).unwrap_or("");
            let basis=model["windowSource"].as_str().unwrap_or("Catalog");
            let context = match (window, context) {
                (Some(size),Some(used)) if size>=used => format!("{size} tokens · {basis} · Last input {used} · {} left before output at that size",size-used),
                (Some(size),Some(used)) => format!("{size} tokens · {basis} · Last input {used} exceeds this window"),
                (Some(size),_) => format!("{size} tokens · {basis}"),
                _ => "Unknown".into(),
            };
            row.facts.extend([
                ("Context".into(),context),
                ("Price".into(),if price.contains('/') {format!("${price} per 1M input/output tokens")} else {price.clone()}),
                ("Tools".into(),match model["tools"].as_bool() {Some(true)=>"Listed",Some(false)=>"Not supported",None=>"Unknown"}.into()),
                ("Images".into(),if !sees.is_empty(){"Listed"}else{"Not listed"}.into()),
                ("Effort options".into(),if levels.is_empty(){"Not listed".into()}else{levels.clone()}),
            ]);
            if model["catalogUnverified"] == true || model["catalogStatus"] == "refresh-required" || model["publicCatalog"] == true {
                let basis = if model["publicCatalog"]==true {"Public catalog"} else {"Unverified list"};
                row.facts.insert(0,("Catalog".into(),format!("{basis} · Access unknown")));
                if let Some(state)=row.cells.get_mut(1) {
                    if state.is_empty() { *state = "Unverified".into(); }
                }
            }
            if let Some(basis)=model.pointer("/price/source").and_then(|v|v.as_str()) {
                row.facts.push(("Price source".into(),basis.into()));
            }
            if !source.is_empty() {
                row.facts.push(("Catalog refresh".into(),if source=="failed" {"Failed · Using the last list".into()}else{source.into()}));
            }
            if !speed.is_empty() { row.facts.push(("Measured speed".into(),speed.clone())); }
            row.description=[row.description.as_str(),thinking.as_str(),window_text.as_str(),cost.as_str(),sees,tools].into_iter()
                .filter(|part|!part.is_empty()).collect::<Vec<_>>().join(" · ");
            if let Some((_,used))=over_context {
                row.label.push_str(&format!(" context>{}k",used.div_ceil(1000)));
                row.description.push_str(" · over context: compact the session with its previous model before switching; this choice remains selectable");
                if !row.filters.iter().any(|filter|filter=="over-context") {row.filters.push("over-context".into());}
            }
            if let Some(measured)=measured {
                if let Some(samples)=measured["samples"].as_f64().filter(|count|count.is_finite()&&*count>0.0){
                    if let Some(observations)=measured["observations"].as_u64().filter(|count|*count as f64>samples) {
                        row.description.push_str(&format!(" · {samples:.0} weighted samples / {observations} requests"));
                    }else{row.description.push_str(&format!(" · {samples:.0} measured samples"));}
                }
            }
            for lane in lanes.iter().take(8) {
                let Some(tier)=lane["tier"].as_str().filter(|tier|tier.len()<=64&&!tier.chars().any(char::is_control)) else {continue;};
                if let Some(rate)=lane["outputTokensPerSecond"].as_f64().filter(|rate|rate.is_finite()&&*rate>=0.0) {
                    row.description.push_str(&format!(" · measured {tier}: {rate:.1} tok/s"));
                    if let Some(ttft)=lane["ttftMs"].as_f64().filter(|ttft|ttft.is_finite()&&*ttft>=0.0){row.description.push_str(&format!(" / {:.1}s",ttft/1000.0));}
                }
            }
            if lanes.len()>8 {row.description.push_str(&format!(" · +{} measured tiers",lanes.len()-8));}
            for evaluation in model["evaluations"].as_array().into_iter().flatten() {
                let label = |field: &str| {
                    evaluation[field].as_str().filter(|text| !text.trim().is_empty() && !text.chars().any(char::is_control))
                };
                if let (Some(benchmark), Some(score), Some(unit), Some(source)) =
                    (label("benchmark"), evaluation["score"].as_f64(), label("unit"), label("source"))
                {
                    row.description.push_str(&format!(" · {benchmark}: {score} {unit} ({source})"));
                }
            }
            row.search.push_str(&format!(" {} {levels} {sees} {}",row.label,if price=="free" {"free"}else{""}));
            row.cells.extend([window_text,price,speed]);
            if let Some(roles)=catalog["modelRoleFacts"].as_array() {
                for fact in roles {
                    let Some(role)=fact["role"].as_str().filter(|role|matches!(*role,"task"|"compact"|"plan")) else {continue;};
                    let Some(configured)=fact["configured"].as_bool() else {continue;};
                    if fact["model"].as_str()!=Some(row.action.as_str()) {continue;}
                    row.description.push_str(&format!("{}@{role} {}",crate::glyphs::separator(),if configured {"configured"}else{"auto"}));
                    row.search.push_str(&format!(" @{role}"));
                    if let Some(thinking)=fact["thinking"].as_str().filter(|level|matches!(*level,
                        "off"|"minimal"|"low"|"medium"|"high"|"xhigh"|"max"|"ultra"|"auto")) {
                        row.description.push_str(&format!(" {} {thinking}",crate::glyphs::pick("●","●","*")));
                    }
                }
            } else if let Some(roles)=catalog["modelRoles"].as_object() {
                for (role,target) in roles {
                    if matches!(role.as_str(),"task"|"compact"|"plan")&&target.as_str()==Some(row.action.as_str()) {
                        row.description.push_str(&format!("{}@{role} configured",crate::glyphs::separator()));
                        row.search.push_str(&format!(" @{role}"));
                    }
                }
            }
            if model["default"]==true && !row.filters.iter().any(|filter|filter=="default") {row.filters.push("default".into());}
        }
        let recent:Vec<_>=catalog["recentModels"].as_array().into_iter().flatten().filter_map(|v|v.as_str()).collect();
        view.rows.sort_by_key(|row| (row.always, !row.filters.iter().any(|filter|filter=="starred"),
            recent.iter().position(|key|*key==row.action).unwrap_or(usize::MAX),
            !row.filters.iter().any(|filter|filter=="default")));
        if let Some(warnings)=catalog["catalogWarningFacts"].as_array() {
            for warning in warnings {
                let Some(provider)=warning["provider"].as_str() else {continue;};
                if !view.categories.iter().any(|category|category.id==provider) {
                    view.categories.push(BrowserCategory{id:provider.into(),label:provider.into()});
                }
                view.rows.push(BrowserRow{id:format!("unavailable:{provider}"),action:String::new(),
                    label:format!("{provider} unavailable"),category:provider.into(),enabled:false,
                    description:format!("{} · {}",warning["reason"].as_str().unwrap_or("catalog unavailable"),
                        warning["fix"].as_str().unwrap_or("")),search:provider.into(),..Default::default()});
            }
        }
        self.replace_browser(view);
    }

    pub(crate) fn native_input_text(&self) -> Option<&str> {
        (self.kind==Kind::Input && self.input_native).then_some(self.filter.as_str())
    }

    pub fn push_filter(&mut self, text: &str) {
        if let Some(browser) = &mut self.browser { browser.paste(text); return; }
        if self.kind == Kind::RuntimeSetup { self.runtime_setup_paste(text); return; }
        if self.kind == Kind::Runtimes { return; }
        if self.kind == Kind::Key { self.paste_key(text); return; }
        if self.kind == Kind::Input {
            if self.input_native {self.filter.push_str(text);return;}
            self.filter.extend(text.chars().map(|ch| if matches!(ch, '\n' | '\r') { ' ' } else { ch }));
            return;
        }
        self.filter.push_str(text);
        self.index = 0;
        if self.kind == Kind::Resume && self.rename_path.is_none() {
            self.rebuild_visible();
        }
    }

    #[must_use]
    pub fn tree(items: Vec<Item>, current: &str, filter_mode: &str) -> Self {
        let mut overlay = Self::new("Session Tree", Kind::Tree, items, current);
        overlay.tree_filter = if filter_mode.is_empty() {
            "default".into()
        } else {
            filter_mode.to_string()
        };
        overlay.rebuild_visible();
        overlay
    }

    #[must_use]
    pub fn resume(current: Vec<Item>, all: Vec<Item>) -> Self {
        let mut overlay = Self::new(
            "Resume Session (Current Folder)",
            Kind::Resume,
            current.clone(),
            "",
        );
        overlay.resume_current = current;
        overlay.resume_all = all;
        overlay.show_path = false;
        overlay.rebuild_visible();
        overlay
    }


    pub fn native_resume(current: Vec<Item>, all: Vec<Item>) -> Self {
        let mut overlay = Self::new("Resume Session (Current Folder)", Kind::Resume, current.clone(), "");
        overlay.native_resume = true;
        overlay.resume_current = current;
        overlay.resume_all = all;
        overlay.show_path = false;
        overlay.rebuild_visible();
        overlay
    }

    #[must_use]
    pub fn browse(items: Vec<Item>, title: impl Into<String>) -> Self {
        Self::new(&title.into(), Kind::Browse, items, "")
    }

    #[must_use]
    pub fn help(title: &str, items: Vec<Item>) -> Self {
        let first = items
            .iter()
            .position(|item| item.value.starts_with('/'))
            .unwrap_or(0);
        let mut overlay = Self::new(title, Kind::Help, items, "");
        overlay.index = first;
        overlay
    }

    #[must_use]
    pub fn menu(title: &str, items: Vec<Item>) -> Self {
        let mut overlay = Self::help(title, items);
        overlay.kind = Kind::Menu;
        overlay
    }

    #[must_use]
    pub fn value_menu(title: &str, items: Vec<Item>) -> Self {
        let first = items.iter().position(|item| !item.value.is_empty()).unwrap_or(0);
        let mut overlay = Self::menu(title, items);
        overlay.menu_values = true;
        overlay.index = first;
        overlay
    }

    pub(crate) fn path_descriptions(mut self) -> Self { self.path_descriptions = true; self }

    pub(crate) fn headed(mut self, headings: (&'static str, &'static str)) -> Self { self.headings = headings; self }

    #[must_use]
    pub fn input(title: &str, prefix: &str, text: &str, hint: &str) -> Self {
        let mut overlay = Self::new(title, Kind::Input, Vec::new(), "");
        overlay.filter = text.to_owned();
        overlay.input_prefix = prefix.to_owned();
        overlay.input_hint = hint.to_owned();
        overlay
    }

    #[must_use]
    pub fn allow_empty_input(mut self) -> Self {
        self.input_allow_empty = true;
        self
    }

    #[must_use]
    pub fn native_input(mut self) -> Self { self.input_native = true; self }

    #[must_use]
    pub fn stop_root(name: &str, socket: &str) -> Self {
        let mut overlay = Self::yes_no_status(
            "Stop this root",
            &format!("Stop {name} — its session ends"),
            socket,
            "Root left running",
        );
        overlay.kind = Kind::StopRoot;
        overlay
    }

    #[must_use]
    pub fn hosts(hosts: &[(String, String)]) -> Self {
        let items: Vec<Item> = hosts
            .iter()
            .map(|(name, bin)| Item {
                value: name.clone(),
                label: name.clone(),
                description: bin.clone(),
                ..Default::default()
            })
            .collect();
        Self::new("New session · host", Kind::Host, items, "")
    }

    #[must_use]
    pub(crate) fn search(transcript: &crate::paint::Transcript) -> Self {
        let mut search = Self::new("Find transcript", Kind::Search, Vec::new(), "");
        search.refresh_search(transcript);
        search
    }

    pub(crate) fn refresh_search(&mut self, transcript: &crate::paint::Transcript) {
        (self.items, self.search_positions) = transcript.search_rows().into_iter().enumerate()
            .map(|(index, (label, position))| {
                (Item { value: index.to_string(), label, ..Default::default() }, position)
            }).unzip();
        self.index = self.index.min(self.filtered().len().saturating_sub(1));
    }

    pub(crate) fn reveal_search(&self, transcript: &crate::paint::Transcript, value: &str) -> Option<usize> {
        let index = value.parse::<usize>().ok()?;
        transcript.resolve_search(self.search_positions.get(index)?, &self.items.get(index)?.label)
    }

    #[must_use]
    pub fn yes_no(title: &str, message: &str, yes: &str) -> Self {
        Self::yes_no_status(title, message, yes, "Import cancelled")
    }

    #[must_use]
    pub fn yes_no_status(title: &str, message: &str, yes: &str, cancel_status: &str) -> Self {
        let items = vec![
            Item {
                value: yes.to_string(),
                label: "Yes".into(),
                description: message.to_string(),
                ..Default::default()
            },
            Item {
                value: String::new(),
                label: "No".into(),
                description: "Cancel".into(),
                ..Default::default()
            },
        ];
        let mut overlay = Self::new(title, Kind::Confirm, items, yes);
        overlay.cancel_status = Some(cancel_status.into());
        overlay
    }

    #[must_use]
    pub fn fork(items: Vec<Item>, current: &str, share_cache: bool) -> Self {
        let title = if share_cache { "Fork from Message · Shared Cache" } else { "Fork from Message · Separate Cache" };
        Self::new(title, Kind::Fork { share_cache }, items, current)
    }

    #[must_use]
    pub fn trust(items: Vec<Item>, cwd: &Path) -> Self {
        let cwd_norm = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let current = match crate::trust::saved_decision(cwd) {
            Some((path, true)) if path == cwd_norm => "trust",
            Some((_, true)) => "trust-parent",
            Some((path, false)) if path == cwd_norm => "untrust",
            _ => "",
        };
        let mut overlay = Self::new("Project trust", Kind::Trust, items, current);
        overlay.trust_cwd = cwd_norm.display().to_string();
        overlay.trust_saved = crate::trust::format_saved_decision(cwd);
        overlay.trust_session = if crate::trust::is_project_trusted(cwd) {
            "trusted".into()
        } else {
            "untrusted".into()
        };
        overlay
    }

    pub fn trust_native(items: Vec<Item>, cwd: &str, trusted: bool, accepted_inputs: &str) -> Self {
        let mut overlay=Self::new("Project trust",Kind::Trust,items,"");
        overlay.trust_cwd=cwd.to_owned();
        overlay.trust_saved=if trusted {"trusted (host policy)"}else{"untrusted (host policy)"}.into();
        overlay.trust_session=accepted_inputs.to_owned();
        overlay
    }

    #[must_use]
    #[allow(dead_code)]
    pub fn settings(items: Vec<Item>) -> Self {
        Self::settings_with_models(items, &[])
    }

    pub(crate) fn jev(items: Vec<Item>) -> Self {
        Self::new("Judges", Kind::Jev, items, "")
    }

    pub(crate) fn judge_models(items: Vec<Item>) -> Self {
        Self::new("Pick the model", Kind::Jev, items, "")
    }

    #[must_use]
    pub fn settings_with_models(items: Vec<Item>, models: &[(String, String)]) -> Self {
        let mut overlay = Self::new("Settings", Kind::Settings, items, "");
        overlay.thinking_models = models.to_vec();
        overlay
    }

    pub fn accept_model_defaults(&mut self, defaults: &serde_json::Value) {
        self.thinking_defaults = defaults.as_object().map(|defaults|
            defaults.get("modelThinkingLevels").and_then(serde_json::Value::as_object).cloned().unwrap_or_default());
        let count = self.model_thinking_levels().len();
        self.accept_setting_value("model-thinking", &if count == 0 {"none".into()} else {format!("{count} configured")});
    }

    fn model_thinking_levels(&self) -> serde_json::Map<String, serde_json::Value> {
        self.thinking_defaults.clone().unwrap_or_else(crate::settings::model_thinking_levels)
    }

    #[must_use]
    pub fn scoped(items: Vec<Item>) -> Self {
        Self::new("Model Configuration", Kind::Scoped, items, "")
    }

    #[must_use]
    pub fn skills(items: Vec<Item>) -> Self {
        Self::new("Skills", Kind::Skills, items, "")
    }

    fn new(title: &str, kind: Kind, items: Vec<Item>, current: &str) -> Self {
        let index = items
            .iter()
            .position(|item| item.value == current || item.label == current)
            .unwrap_or(0);
        Self {
            browser: None,
            parent:None,
            detail: None,
            title: title.into(),
            kind,
            source: items.clone(),
            items,
            search_positions: Vec::new(),
            filter: String::new(),
            index,
            pointer_anchor: None,
            current: current.to_string(),
            tree_filter: "default".into(),
            folded: HashSet::new(),
            show_ts: false,
            named_only: false,
            resume_sort: ResumeSort::Threaded,
            show_path: true,
            confirm_delete: false,
            resume_status: None,
            resume_current: Vec::new(),
            resume_all: Vec::new(),
            resume_all_scope: false,
            rename_path: None,
            saved_filter: String::new(),
            cancel_status: None,
            family_request: None,
            starred: Vec::new(),
            model_status: None,
            trust_cwd: String::new(),
            trust_saved: String::new(),
            trust_session: String::new(),
            thinking_models: Vec::new(),
            thinking_defaults: None,
            thinking_step: 0,
            thinking_key: String::new(),
            settings_home: None,
            runtime_setup: None,
            runtime_plugins: None,
            runtime_plugin_detail: None,
            runtime_plugin_wanted: None,
            runtime_plugin_direct: false,
            runtime_plugin_edit: None,
            runtimes: None,
            runtime_detail: None,
            runtime_entry: None,
            runtime_review: None,
            runtime_scroll: 0,
            runtime_text: std::cell::Cell::new((0, 0)),
            runtime_epoch: 0,
            runtime_wrap: std::cell::RefCell::new(((0, 0), Vec::new())),
            native_resume: false,
            input_prefix: String::new(),
            input_allow_empty: false,
            input_native: false,
            menu_values: false,
            path_descriptions: false,
            headings: ("Option", "Value"),
            interaction_scope: None,
            theme_picker: false,
            rank_edit:None,navigation_detail:None,pending_setting:None,
            native_rows: None,
            input_hint: String::new(),
            companies: Vec::new(),
            sign_in_field: None,
            editorial_menu: false,
        }
    }

    #[must_use]
    pub fn filtered(&self) -> Vec<&Item> {
        if let Some(browser) = &self.browser {
            return browser.visible().into_iter().filter_map(|row| self.items.iter().find(|item| item.value == row.action)).collect();
        }
        if self.kind == Kind::Search {
            return self.search_items();
        }
        if self.filter.is_empty() {
            return self.items.iter().collect();
        }
        if self.kind == Kind::Settings && self.thinking_step < 2 {
            let q = self.filter.to_lowercase();
            let mut rows: Vec<_> = self.items.iter().filter(|item| {
                let name = format!("{} {}", item.label, item.value).to_lowercase();
                q.split_whitespace().all(|term| name.contains(term))
            }).collect();
            rows.sort_by_key(|item| !(item.label.eq_ignore_ascii_case(&q) || item.value.eq_ignore_ascii_case(&q)));
            return rows;
        }
        if self.kind == Kind::Model {
            return self.filtered_models();
        }
        if self.kind == Kind::Thinking {
            return self.filtered_thinking();
        }
        if self.kind == Kind::Resume {
            return self.filtered_resume();
        }
        let q = self.filter.to_ascii_lowercase();
        self.items
            .iter()
            .filter(|item| {
                item.label.to_ascii_lowercase().contains(&q)
                    || item.description.to_ascii_lowercase().contains(&q)
                    || item.value.to_ascii_lowercase().contains(&q)
                    || item.search == self.filter
            })
            .collect()
    }

    fn search_items(&self) -> Vec<&Item> {
        let q = self.filter.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        self.items
            .iter()
            .filter(|item| item.label.to_ascii_lowercase().contains(&q))
            .collect()
    }

    fn filtered_models(&self) -> Vec<&Item> {
        let mut scored: Vec<(i32, &Item)> = self.items
            .iter()
            .filter_map(|item| {
                crate::slash::fuzzy_query_score(&self.filter, &model_overlay_search_text(item))
                    .map(|score| (score, item))
            })
            .collect();
        scored.sort_by(|(a_score, a_item), (b_score, b_item)| {
            a_score
                .cmp(b_score)
                .then_with(|| a_item.value.cmp(&b_item.value))
        });
        let mut out: Vec<&Item> = scored.into_iter().map(|(_, item)| item).collect();
        if is_default_model_search(&self.filter) {
            let defaults: Vec<&Item> = self.items
                .iter()
                .filter(|item| item.description.contains(" · default"))
                .collect();
            let mut prepended = Vec::new();
            for item in defaults {
                if !prepended.iter().any(|existing: &&Item| existing.value == item.value) {
                    prepended.push(item);
                }
            }
            for item in out {
                if !prepended.iter().any(|existing| existing.value == item.value) {
                    prepended.push(item);
                }
            }
            out = prepended;
        }
        out
    }

    fn filtered_thinking(&self) -> Vec<&Item> {
        let mut scored: Vec<(i32, &Item)> = self
            .items
            .iter()
            .filter_map(|item| {
                let hay = format!("{} {}", item.label, item.description);
                crate::slash::fuzzy_query_score(&self.filter, &hay).map(|score| (score, item))
            })
            .collect();
        scored.sort_by(|(a_score, a_item), (b_score, b_item)| {
            a_score
                .cmp(b_score)
                .then_with(|| a_item.value.cmp(&b_item.value))
        });
        scored.into_iter().map(|(_, item)| item).collect()
    }

    fn filtered_resume(&self) -> Vec<&Item> {
        let parsed = parse_resume_query(&self.filter);
        if parsed.error {
            return Vec::new();
        }
        if parsed.tokens.is_empty() && parsed.regex.is_none() {
            return self.items.iter().collect();
        }
        if self.resume_sort == ResumeSort::Recent {
            return self
                .items
                .iter()
                .filter(|item| match_resume_item(item, &parsed).is_some())
                .collect();
        }
        let mut scored: Vec<(i32, &Item)> = self
            .items
            .iter()
            .filter_map(|item| match_resume_item(item, &parsed).map(|score| (score, item)))
            .collect();
        scored.sort_by(|(a_score, a_item), (b_score, b_item)| {
            a_score
                .cmp(b_score)
                .then_with(|| b_item.modified.cmp(&a_item.modified))
                .then_with(|| a_item.value.cmp(&b_item.value))
        });
        scored.into_iter().map(|(_, item)| item).collect()
    }

    #[must_use]
    pub fn view(&self, width: usize, height: usize) -> OverlayView {
        if let Some(detail) = &self.detail { return detail.view(width, height); }
        if let Some((rows, offset)) = &self.native_rows {
            let capacity = height.saturating_sub(3);
            let start = (*offset).min(rows.len().saturating_sub(capacity.max(1)));
            let mut lines = vec![truncate_cells(&self.title, width)];
            lines.extend(rows.iter().skip(start).take(capacity).map(|line| truncate_cells(line, width)));
            lines.push(truncate_cells("↑↓ scroll · ←→ choose design · Enter previews · F1 mapping · Esc returns", width));
            return OverlayView { lines, ..OverlayView::default() };
        }
        if let Some(browser) = &self.browser { return browser.render(self, width, height, false); }
        if self.kind == Kind::RuntimeSetup { return self.runtime_setup_view(width.max(1), height); }
        if self.kind == Kind::RuntimePlugins { return self.runtime_plugins_view(width.max(1), height); }
        if self.kind == Kind::Runtimes { return self.runtimes_view(width.max(1), height); }
        if self.kind == Kind::Key { return self.key_view(width.max(1), height); }
        let width = width.max(1);
        let picker = matches!(self.kind, Kind::Menu | Kind::Help);
        let compact = picker && height < 12;
        let mut lines = Vec::new();
        let mut search_row = None;
        let mut search_col = None;
        let mut border_rows = Vec::new();
        let mut items = Vec::new();
        let mut header_rows = Vec::new();
        let mut col_width = 0;
        if !compact {
            push_border(&mut lines, &mut border_rows, width);
            lines.push(String::new());
        }
        if self.kind == Kind::Input {
            let shown = if self.input_native {
                self.filter.replace('\n', " ↵ ").replace('\t', " ⇥ ")
            } else { self.filter.clone() };
            let shown = if self.input_native { input_tail(&shown, width.saturating_sub(cells(SEARCH_PROMPT))) } else { shown };
            if height <= 5 {
                lines.clear();
                border_rows.clear();
                if height >= 3 { lines.push(self.title.clone()); }
                search_row = Some(lines.len());
                search_col = Some(u16::try_from((cells(SEARCH_PROMPT) + cells(&shown)).min(width.saturating_sub(1))).unwrap_or(u16::MAX));
                lines.push(format!("{SEARCH_PROMPT}{shown}"));
                if height >= 4 {
                    lines.push(if self.input_native { "F1 details · Enter applies · Esc cancels".into() }
                        else if self.input_hint.is_empty() { "Enter saves · Esc cancels".into() } else { self.input_hint.clone() });
                }
                return OverlayView { lines, search_row, search_col, border_rows, items, ..Default::default() };
            }
            lines.push(self.title.clone());
            lines.push(String::new());
            search_row = Some(lines.len());
            search_col = Some(u16::try_from((cells(SEARCH_PROMPT) + cells(&shown)).min(width.saturating_sub(1))).unwrap_or(u16::MAX));
            lines.push(format!("{SEARCH_PROMPT}{shown}"));
            lines.push(String::new());
            if self.input_native {
                lines.extend(help_lines(&self.input_hint, width).into_iter().take(4));
                lines.push("F1 complete details · Enter applies · Esc cancels".into());
            } else { lines.push(if self.input_hint.is_empty() { "Enter to save · Esc to cancel".into() } else { self.input_hint.clone() }); }
            push_border(&mut lines, &mut border_rows, width);
            return OverlayView {
                browser_hits: Vec::new(),
                lines,
                search_row,
                search_col,
                border_rows,
                items,
                header_rows,
                col_width,
            };
        }
        if self.rename_path.is_some() {
            lines.push("Rename Session".into());
            lines.push(String::new());
            search_row = Some(lines.len());
            search_col = Some(u16::try_from(cells(SEARCH_PROMPT) + cells(&self.filter)).unwrap_or(u16::MAX));
            lines.push(format!("{SEARCH_PROMPT}{}", self.filter));
            lines.push(String::new());
            lines.push("Enter to save · Esc to cancel".into());
            push_border(&mut lines, &mut border_rows, width);
            return OverlayView {
                browser_hits: Vec::new(),
                lines,
                search_row,
                search_col,
                border_rows,
                items,
                header_rows,
                col_width,
            };
        }
        if self.kind == Kind::Trust {
            lines.push("Project trust".into());
            lines.push(self.trust_cwd.clone());
            lines.push(String::new());
            lines.push(format!("Saved decision: {}", self.trust_saved));
            lines.push(format!("Current session: {}", self.trust_session));
            lines.push(String::new());
            self.push_list_items(&mut lines, &mut items, &mut header_rows, &mut col_width, width, height);
            lines.push(String::new());
            lines.push(self.footer_hint());
            push_border(&mut lines, &mut border_rows, width);
            return OverlayView {
                browser_hits: Vec::new(),
                lines,
                search_row,
                search_col,
                border_rows,
                items,
                header_rows,
                col_width,
            };
        }
        if self.kind == Kind::Search {
            let matches = self.filtered();
            let status = if self.filter.trim().is_empty() {
                String::new()
            } else if matches.is_empty() {
                "No matches".into()
            } else {
                format!("{}/{}", self.index + 1, matches.len())
            };
            let title = if status.is_empty() {
                "Find transcript".into()
            } else {
                format!("Find transcript  {status}")
            };
            lines.push(title);
            search_row = Some(lines.len());
            search_col = Some(
                u16::try_from(cells(SEARCH_PROMPT) + cells(&self.filter)).unwrap_or(u16::MAX),
            );
            lines.push(format!("{SEARCH_PROMPT}{}", self.filter));
            push_border(&mut lines, &mut border_rows, width);
            return OverlayView {
                browser_hits: Vec::new(),
                lines,
                search_row,
                search_col,
                border_rows,
                items,
                header_rows,
                col_width,
            };
        }
        let narrow_settings = self.kind == Kind::Settings && width < 38;
        if self.kind == Kind::Resume {
            lines.push(self.resume_header_line(width));
            let (hint1, hint2) = self.resume_hints();
            lines.push(hint1);
            if !hint2.is_empty() {
                lines.push(hint2);
            }
            lines.push(String::new());
        } else {
            if narrow_settings {
                lines.push(match self.thinking_step {
                    1 => "Effort per model".into(),
                    2 => truncate_cells(&self.thinking_key, width),
                    _ => self.title.clone(),
                });
            } else if compact {
                if height >= 3 { lines.push(truncate_cells(&self.title, width)); }
            } else {
                lines.push(self.title.clone());
                lines.push(String::new());
            }
            if self.kind == Kind::Thinking {
                lines.push(crate::hotkeys::thinking_cycle_hint());
                lines.push(String::new());
            }
            if self.kind == Kind::Model {
                if let Some(status) = &self.model_status {
                    lines.push(status.clone());
                    lines.push(String::new());
                }
                lines.push(
                    "This list uses your configured providers. Connect another one with /login."
                        .into(),
                );
                lines.push(String::new());
            }
        }
        if self.has_search_input() && (!compact || height >= 4) {
            let query = if self.kind == Kind::Settings {
                input_tail(&self.filter, width.saturating_sub(cells(SEARCH_PROMPT)))
            } else { self.filter.clone() };
            search_row = Some(lines.len());
            search_col = Some(u16::try_from(cells(SEARCH_PROMPT) + cells(&query)).unwrap_or(u16::MAX));
            lines.push(format!("{SEARCH_PROMPT}{query}"));
            if !narrow_settings && !compact { lines.push(String::new()); }
        }
        if self.kind == Kind::Settings && self.thinking_step > 0 {
            if self.thinking_step == 2 {
                let label = if narrow_settings { "Saved" } else { "Saved effort" };
                lines.push(truncate_cells(&format!("{label}  {}", self.current), width));
            }
            self.push_settings_items(&mut lines, &mut items, &mut header_rows, &mut col_width, width, height);
            lines.push(String::new());
            let action = match (self.thinking_step, self.selected_value().as_str(), narrow_settings) {
                (1, _, true) => "Enter pick  F1  Esc",
                (1, _, false) => "Enter choose effort · F1 details · Esc back",
                (_, "__clear__", true) => "Enter clear  F1  Esc",
                (_, "__clear__", false) => "Enter remove override · F1 details · Esc back",
                (_, _, true) => "Enter save  F1  Esc",
                _ => "Enter save for model · F1 details · Esc back",
            };
            lines.push(action.into());
            push_border(&mut lines, &mut border_rows, width);
            return OverlayView {
                browser_hits: Vec::new(),
                lines,
                search_row,
                search_col,
                border_rows,
                items,
                header_rows,
                col_width,
            };
        }
        if matches!(self.kind, Kind::Settings | Kind::Scoped | Kind::Skills | Kind::Jev) {
            self.push_settings_items(&mut lines, &mut items, &mut header_rows, &mut col_width, width, height);
        } else {
            self.push_list_items(&mut lines, &mut items, &mut header_rows, &mut col_width, width, height);
        }
        if self.menu_values || matches!(self.kind,Kind::Fork{..}) {
            if let Some(item) = self.filtered().get(self.index).filter(|item| !item.help.is_empty()) {
                let room = height.saturating_sub(lines.len() + 4).min(6);
                if room > 0 {
                    lines.push(String::new());
                    lines.extend(help_lines(&item.help, width.saturating_sub(2)).into_iter().take(room).map(|line| format!("  {line}")));
                }
            }
        }
        if picker {
            if lines.len() + 2 < height { lines.push(String::new()); }
            if lines.len() < height { lines.push(self.command_hint(width)); }
        } else if self.kind != Kind::Resume {
            lines.push(String::new());
            lines.push(if narrow_settings { "Enter  F1  Esc".into() } else { self.footer_hint() });
        }
        if !picker || lines.len() < height { push_border(&mut lines, &mut border_rows, width); }
        OverlayView {
            browser_hits: Vec::new(),
            lines,
            search_row,
            search_col,
            border_rows,
            items,
            header_rows,
            col_width,
        }
    }

    fn has_search_input(&self) -> bool {
        self.in_scope(crate::browse::SESSION_PICKER) || self.kind == Kind::Settings && self.thinking_step < 2 || matches!(
            self.kind,
            Kind::Thinking
                | Kind::Model
                | Kind::Resume
                | Kind::Scoped
                | Kind::Skills
                | Kind::Help
                | Kind::Menu
        )
    }

    fn max_list_rows(&self, height: usize) -> usize {
        match self.kind {
            Kind::RuntimeSetup | Kind::Runtimes | Kind::RuntimePlugins => height,
            Kind::Model | Kind::Resume | Kind::Search | Kind::Settings | Kind::Skills => 10,
            Kind::Scoped => 8,
            Kind::Tree | Kind::Fork { .. } | Kind::Browse | Kind::Help | Kind::Menu => (height / 2).max(5),
            _ => usize::MAX,
        }
    }

    fn command_available(&self, item: &Item) -> bool {
        item.value.starts_with('/') || (self.menu_values && !item.value.is_empty())
    }

    fn command_hint(&self, width: usize) -> String {
        let items = self.filtered();
        let item = items.get(self.index);
        let choose = item.is_some_and(|item| self.command_available(item)) || self.theme_picker;
        let details = self.menu_values && item.is_some_and(|item| !item.help.trim().is_empty());
        let full = if self.theme_picker || self.navigation_detail.is_some() || self.editorial_menu {
            self.footer_hint()
        } else {
            let mut words = Vec::new();
            if choose {
                words.push(if self.kind == Kind::Help { "Enter insert" } else if self.menu_values { "Enter apply" } else { "Enter run" });
            }
            if details { words.push("F1 details"); }
            words.push("Esc close");
            words.join(" · ")
        };
        if cells(&full) <= width { return full; }
        let short = match (choose, details) {
            (true, true) => "Enter F1 Esc",
            (true, false) => "Enter Esc",
            (false, true) => "F1 Esc",
            (false, false) => "Esc",
        };
        if cells(short) <= width { short.into() } else { truncate_cells("Esc", width) }
    }

    fn footer_hint(&self) -> String {
        if self.theme_picker { format!("{} · ↑/↓ preview · Enter save · Esc cancel",crate::theme::preview_status()) }
        else if self.navigation_detail.is_some() {"Enter edit rank · Ctrl+I inspect · Esc return".into()}
        else if matches!(self.kind, Kind::Confirm | Kind::StopRoot) {
            "Enter to select · Esc to cancel".into()
        } else if self.kind == Kind::Browse {
            if self.in_scope(crate::browse::SESSION_PICKER) {
                "Type to search · Enter open · Ctrl+X copy ID · Esc cancel".into()
            } else if self.selected_status() == "attached" {
                "Enter blocked · 1 live · 2 tree · 3 all · q quit".into()
            } else if matches!(self.selected_status(), "history" | "child") {
                "Enter resume · 1 live · 2 tree · 3 all · q quit".into()
            } else {
                "Enter attach · x stop · 1 live · 2 tree · 3 all · q quit".into()
            }
        } else if self.editorial_menu {
            crate::editorial::read_hint().into()
        } else if self.kind == Kind::Resume && self.native_resume {
            "Enter open · Ctrl+R rename · Ctrl+D archive · Esc close".into()
        } else if self.kind == Kind::Resume {
            "tab scope · Enter · Ctrl+N named · Ctrl+S sort · Ctrl+P path · Ctrl+R rename · Ctrl+D delete".into()
        } else if self.kind == Kind::Tree {
            format!(
                "Enter · Ctrl+S summarize branch · filter {} · Ctrl+O cycle · fold Alt+Left/Right",
                self.tree_filter
            )
        } else if matches!(self.kind, Kind::Thinking | Kind::Model) {
            "Enter to select · Ctrl+S to set as default · Esc to cancel".into()
        } else if matches!(self.kind,Kind::Fork{..}) {
            "Enter fork · F1 details · Ctrl+X copy · Esc back".into()
        } else if self.kind == Kind::Scoped {
            "Enter toggle · Ctrl+S save · Esc cancel".into()
        } else if self.kind == Kind::Skills {
            "Enter toggle · Ctrl+S save · F1 details · Esc back".into()
        } else if self.kind == Kind::Settings {
            if self.filter.is_empty() {"Type to find · Enter change · F1 details · Esc back".into()}
            else {"Enter change · F1 details · Esc clear".into()}
        } else {
            "Enter to select · Esc to cancel".into()
        }
    }

    fn empty_message(&self) -> String {
        match self.kind {
            Kind::Model | Kind::Scoped => "  No matching models".into(),
            Kind::Skills => "  No matching skills".into(),
            Kind::Resume => self.resume_empty_message(),
            Kind::Browse => "  No sessions".into(),
            Kind::RuntimePlugins => "  No package changes offered".into(),
            Kind::RuntimeSetup => "  No native setup actions offered".into(),
            _ => "  (no matches)".into(),
        }
    }

    fn resume_empty_message(&self) -> String {
        if self.named_only {
            if self.resume_all_scope {
                "  No named sessions found. Press ctrl+n to show all.".into()
            } else {
                "  No named sessions in current folder. Press ctrl+n to show all, or Tab to view all.".into()
            }
        } else if self.resume_all_scope {
            "  No sessions found".into()
        } else {
            "  This folder has no sessions. Tab shows sessions across folders.".into()
        }
    }

    fn resume_header_line(&self, width: usize) -> String {
        let scope = if self.resume_all_scope {
            "○ Current Folder | ◉ All"
        } else {
            "◉ Current Folder | ○ All"
        };
        let name = if self.named_only {
            "Name: Named"
        } else {
            "Name: All"
        };
        let sort = match self.resume_sort {
            ResumeSort::Threaded => "Sort: Threaded",
            ResumeSort::Recent => "Sort: Recent",
            ResumeSort::Relevance => "Sort: Fuzzy",
        };
        let right = format!("{scope}  {name}  {sort}");
        let title = self.title.as_str();
        let title_w = cells(title);
        let right_w = cells(&right);
        if title_w + 1 + right_w <= width {
            let gap = width.saturating_sub(title_w + right_w);
            format!("{title}{}{right}", " ".repeat(gap))
        } else if right_w <= width {
            right
        } else {
            title.to_string()
        }
    }

    fn resume_hints(&self) -> (String, String) {
        if self.native_resume {
            if self.confirm_delete {
                return ("Archive session? enter confirm · escape cancel".into(),
                    "History and effects remain available for audit".into());
            }
            if let Some(status) = &self.resume_status { return (status.clone(), String::new()); }
            return ("tab scope · re:<pattern> regex · \"phrase\" exact".into(),
                "enter open · ctrl+s sort · ctrl+n named · ctrl+r rename · ctrl+d archive".into());
        }
        if self.confirm_delete {
            return (
                "Delete session? enter confirm · escape cancel".into(),
                String::new(),
            );
        }
        if let Some(status) = &self.resume_status {
            return (status.clone(), String::new());
        }
        let path_state = if self.show_path { "(on)" } else { "(off)" };
        (
            "tab scope · re:<pattern> regex · \"phrase\" exact".into(),
            format!(
                "ctrl+s sort · ctrl+n named · ctrl+d delete · ctrl+p path {path_state} · ctrl+r rename"
            ),
        )
    }

    fn table_headings(&self) -> Option<(&'static str, &'static str)> {
        match self.kind {
            Kind::Settings if self.thinking_step == 1 => Some(("Model", "Effort")),
            Kind::Settings if self.thinking_step == 0 => Some(("Setting", "Value")),
            Kind::Scoped => Some(("Model", "Cycle")),
            Kind::Skills => Some(("Skill", "State")),
            Kind::Runtimes if self.runtime_detail.is_none() => Some(("Runtime", "State")),
            Kind::RuntimePlugins if self.runtime_plugin_detail.is_none() => Some(("Plugin", "Status")),
            Kind::Help => Some(("Command / Key", "Description")),
            Kind::Menu if self.menu_values => Some(self.headings),
            Kind::Thinking => Some(("Effort", "Description")),
            _ => None,
        }
    }

    fn push_list_items(
        &self,
        out: &mut Vec<String>,
        items: &mut Vec<(usize, usize)>,
        header_rows: &mut Vec<usize>,
        col_width: &mut usize,
        width: usize,
        height: usize,
    ) {
        let picker = matches!(self.kind, Kind::Help | Kind::Menu);
        let fitted = picker || matches!(self.kind, Kind::RuntimeSetup | Kind::Runtimes | Kind::RuntimePlugins);
        let mut room = if picker { height.saturating_sub(out.len() + 1) } else { height };
        if fitted && room == 0 {
            return;
        }
        let filtered = self.filtered();
        if filtered.is_empty() {
            out.push(if fitted {
                truncate_cells(&self.empty_message(), width)
            } else {
                self.empty_message()
            });
            return;
        }
        let has_sec = has_sections(&filtered, self.kind);
        let rail_w = if has_sec { 2 } else { 0 };
        let use_table = !matches!(
            self.kind,
            Kind::Resume | Kind::Trust | Kind::Confirm | Kind::StopRoot | Kind::Model
        ) && !(self.kind == Kind::Browse && filtered.iter().any(|item| item.root.is_some()));
        let col_w = if use_table {
            table_column_width(&filtered, self.kind, width, rail_w)
        } else {
            0
        };
        *col_width = col_w;
        if col_w > 0 && width >= 44 && (!fitted || room >= 3) && (fitted || height >= 10) {
            if let Some((left_h, right_h)) = self.table_headings() {
                header_rows.push(out.len());
                out.push(presentation::table_header(left_h, right_h, col_w, rail_w, width, false));
                room = room.saturating_sub(1);
            }
        }
        let max = if picker { self.max_list_rows(height).min(room) } else { self.max_list_rows(height) };
        let max = if fitted && filtered.len() > max && max > 1 && max == room {
            max - 1
        } else {
            max
        };
        let (start, end) = self.pointer_anchor
            .map(|anchor| visible_range(anchor, filtered.len(), max))
            .filter(|(start, end)| (*start..*end).contains(&self.index))
            .unwrap_or_else(|| visible_range(self.index, filtered.len(), max));
        let gap = presentation::table_gap(width);
        let gap_w = cells(gap);
        for i in start..end {
            items.push((out.len(), i));
            let item = filtered[i];
            if is_section_at(&filtered, i, self.kind) {
                out.push(presentation::section_heading(&item.label, width, false));
            } else if col_w > 0 {
                let mark = presentation::marker(i == self.index, self.informational(item));
                let under = has_sec && under_section(&filtered, i, self.kind);
                let rail_str = presentation::rail(under, under && is_last_in_section(&filtered, i, self.kind));
                let left = presentation::pad_cell(&item.label, col_w);
                let used_left = cells(mark) + cells(rail_str) + col_w;
                let right_w = width.saturating_sub(used_left + gap_w);
                let desc_raw = if self.kind == Kind::Browse
                    && !self.in_scope(crate::browse::SESSION_PICKER)
                    && matches!(item.status.as_str(), "attached" | "history" | "child")
                {
                    item.status.as_str()
                } else {
                    item.description.as_str()
                };
                if right_w == 0 {
                    out.push(truncate_cells(&format!("{mark}{rail_str}{left}"), width));
                } else if desc_raw.is_empty() {
                    out.push(truncate_cells(&format!("{mark}{rail_str}{left}{gap}"), width));
                } else {
                    let right = if self.path_descriptions && (desc_raw.starts_with('/') || desc_raw.starts_with("~/")) {
                        input_tail(desc_raw, right_w)
                    } else {
                        presentation::fit_cell(desc_raw, right_w)
                    };
                    out.push(truncate_cells(&format!("{mark}{rail_str}{left}{gap}{right}"), width));
                }
            } else {
                out.push(self.item_line(item, i == self.index, width));
            }
        }
        if (start > 0 || end < filtered.len())
            && (!fitted || end - start < room)
        {
            let position = format!("  ({}/{})", self.index + 1, filtered.len());
            out.push(if fitted {
                truncate_cells(&position, width)
            } else {
                position
            });
        }
    }

    fn push_settings_items(
        &self,
        out: &mut Vec<String>,
        items: &mut Vec<(usize, usize)>,
        header_rows: &mut Vec<usize>,
        col_width: &mut usize,
        width: usize,
        height: usize,
    ) {
        let filtered = self.filtered();
        if filtered.is_empty() {
            out.push(self.empty_message());
            return;
        }
        let max_label = filtered
            .iter()
            .map(|item| cells(&item.label))
            .max()
            .unwrap_or(0)
            .min(36)
            .min(width.saturating_sub(6) * 3 / 5);
        let narrow = self.kind == Kind::Settings && width < 38;
        if !narrow {
            *col_width = max_label;
            if width >= 44 && height >= 10 {
                if let Some((left_h, right_h)) = self.table_headings() {
                    header_rows.push(out.len());
                    out.push(presentation::table_header(left_h, right_h, max_label, 0, width, false));
                }
            }
        }
        let below = if !narrow { 9 } else { 6 - usize::from(self.thinking_step) };
        let max = self.max_list_rows(height).min(height.saturating_sub(out.len()+below).max(1));
        let (start, end) = visible_range(self.index, filtered.len(), max);
        let gap = presentation::table_gap(width);
        let gap_w = cells(gap);
        for i in start..end {
            let item = filtered[i];
            items.push((out.len(), i));
            let mark = presentation::marker(i == self.index, false);
            let label = if item.value == "model-thinking" && cells(&item.label) > max_label {
                "Effort per model"
            } else { &item.label };
            if narrow {
                let row = if self.thinking_step == 1 && cells(label) + 2 > width {
                    label.split_once('/').map(|(provider,model)| format!("{}/{model}",truncate_cells(provider,3)))
                } else { None };
                out.push(truncate_cells(&format!("{mark}{}", row.as_deref().unwrap_or(label)), width));
                continue;
            }
            let left = presentation::pad_cell(label, max_label);
            let right_w = width.saturating_sub(2 + max_label + gap_w);
            let value = presentation::fit_cell(&item.description, right_w);
            let line = format!("{mark}{left}{gap}{value}");
            out.push(truncate_cells(&line, width));
        }
        if start > 0 || end < filtered.len() {
            out.push(format!("  ({}/{})", self.index + 1, filtered.len()));
        }
        if let Some(item) = filtered.get(self.index) {
            if narrow {
                if self.thinking_step == 1 { out.push(truncate_cells(&format!("Saved  {}", item.description),width)); }
                if self.thinking_step == 0 {
                    out.push(truncate_cells(&format!("Now  {}",item.description),width));
                    if let Some(next)=item.next_choice() { out.push(truncate_cells(&format!("Enter  {next}"),width)); }
                }
                return;
            }
            if self.kind==Kind::Settings {
                if let Some(next)=item.next_choice() {
                    out.push(truncate_cells(&format!("  Now {}  →  Enter {next}",item.description),width));
                }
            }
            let room=height.saturating_sub(out.len()+5);
            if !item.help.is_empty() && room>0 {
                let width=width.saturating_sub(2);
                out.extend(help_lines(&item.help,width).into_iter().take(room.min(3)).map(|line|format!("  {line}")));
            }
        }
    }

    fn item_line(&self, item: &Item, selected: bool, width: usize) -> String {
        let mark = presentation::marker(selected, self.informational(item));
        let prefix = if self.kind == Kind::Resume
            && self.filter.is_empty()
            && self.resume_sort == ResumeSort::Threaded
        {
            item.prefix.as_str()
        } else {
            ""
        };
        let mut line = if self.kind == Kind::Trust {
            let check = if self.is_current(item) { " ✓" } else { "" };
            format!("{mark}{}{check}", item.label)
        } else if self.kind == Kind::Model {
            let provider = item.description.split(" · ").next().unwrap_or("");
            let default = if item.description.contains(" · default") {
                " · default"
            } else {
                ""
            };
            let check = if self.is_current(item) { " ✓" } else { "" };
            format!("{mark}{} [{provider}]{default}{check}", item.label)
        } else if self.kind == Kind::Resume {
            resume_row(item, mark, prefix, width, self.resume_all_scope, self.show_path)
        } else if self.kind == Kind::Browse {
            if self.in_scope(crate::browse::SESSION_PICKER) {
                return format!("{mark}{}  {}", item.label, item.description);
            }
            if let Some(root) = item.root.as_ref() {
                return root.cells(mark, width);
            }
            if self.kind == Kind::Browse
                && matches!(item.status.as_str(), "attached" | "history" | "child")
            {
                format!("{mark}{}  {}", item.label, item.status)
            } else {
                format!("{mark}{}", item.label)
            }
        } else if matches!(self.kind, Kind::Help | Kind::Menu) && item.description.is_empty() {
            format!("{mark}{}", item.label)
        } else {
            let description = if self.path_descriptions && (item.description.starts_with('/') || item.description.starts_with("~/")) {
                input_tail(&item.description, width.saturating_sub(cells(mark) + cells(prefix) + cells(&item.label) + 2))
            } else { item.description.clone() };
            format!(
                "{mark}{prefix}{label}  {desc}",
                label = item.label,
                desc = description
            )
        };
        if self.kind != Kind::Resume {
            line = truncate_cells(&line, width);
        }
        line
    }

    fn is_current(&self, item: &Item) -> bool {
        if self.current.is_empty() {
            return false;
        }
        item.label == self.current
            || item.value == self.current
            || item.value.ends_with(&format!("/{}", self.current))
    }

    fn handle_search(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Enter if shift => self.search_navigate(-1),
            KeyCode::Enter => self.search_navigate(1),
            KeyCode::Char('g') if ctrl && shift => self.search_navigate(-1),
            KeyCode::Char('g') if ctrl => self.search_navigate(1),
            KeyCode::Esc => OverlayAction::Cancel,
            KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
            KeyCode::Backspace => {
                self.filter.pop();
                self.index = 0;
                self.search_reveal()
            }
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.filter.push(ch);
                self.index = 0;
                self.search_reveal()
            }
            _ => OverlayAction::Redraw,
        }
    }

    fn search_navigate(&mut self, dir: i32) -> OverlayAction {
        let len = self.filtered().len();
        if len == 0 {
            return OverlayAction::Redraw;
        }
        if dir > 0 {
            self.index = (self.index + 1) % len;
        } else {
            self.index = if self.index == 0 { len - 1 } else { self.index - 1 };
        }
        self.search_reveal()
    }

    fn search_reveal(&self) -> OverlayAction {
        match self.filtered().get(self.index) {
            Some(item) => OverlayAction::Reveal {
                value: item.value.clone(),
            },
            None => OverlayAction::Redraw,
        }
    }

    pub fn handle(&mut self, key: KeyEvent) -> OverlayAction {
        if key.code != KeyCode::Enter { self.pointer_anchor = None; }
        if let Some((rows, offset)) = self.native_rows.as_mut() {
            match key.code {
                KeyCode::Esc => return OverlayAction::Cancel,
                KeyCode::Up => *offset = offset.saturating_sub(1),
                KeyCode::Down => *offset = offset.saturating_add(1).min(rows.len().saturating_sub(1)),
                KeyCode::PageUp => *offset = offset.saturating_sub(10),
                KeyCode::PageDown => *offset = offset.saturating_add(10).min(rows.len().saturating_sub(1)),
                KeyCode::Home => *offset = 0,
                _ => {},
            }
            return OverlayAction::Redraw;
        }
        let settings=matches!(self.kind, Kind::Settings | Kind::Skills | Kind::Scoped);
        if self.detail.is_some() && (self.browser.is_some() || settings) {
            if key.code == KeyCode::F(1) {
                self.detail = None;
                return OverlayAction::Redraw;
            }
            if self.kind == Kind::Model && key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('t' | 's' | 'f')) {
                self.detail = None;
            } else if let Some(detail) = &mut self.detail {
                let action = detail.handle(key);
                if matches!(action, OverlayAction::Cancel) {
                    self.detail = None;
                    return OverlayAction::Redraw;
                }
                return action;
            }
        }
        if self.detail.is_some() && (self.menu_values || self.input_native || matches!(self.kind,Kind::Fork{..})) && key.code == KeyCode::Esc {
            self.detail = None;
            return OverlayAction::Redraw;
        }
        if let Some(detail) = &mut self.detail { return detail.handle(key); }
        if let Some(browser) = &mut self.browser {
            if browser.inspecting(key) {
                self.detail = Some(browser.inspect(&self.title));
                return OverlayAction::Redraw;
            }
            return browser.handle(key, self.kind);
        }
        if settings && key.code == KeyCode::F(1) {
            if let Some(item)=self.filtered().get(self.index) {
                let mut lines=vec![item.label.clone()];
                if self.thinking_step == 2 {
                    lines.push(format!("Model  {}\nSaved effort  {}", self.thinking_key, self.current));
                    lines.push(if item.value == "__clear__" { "Enter removes the override. The runtime chooses the inherited effort.".into() }
                        else { format!("Enter saves {} for this model.\n{}", item.value, item.description) });
                } else if self.thinking_step == 1 && item.value != "__none__" {
                    lines.push(format!("Saved effort  {}\nEnter opens the choices for this model.", item.description));
                } else if !item.description.is_empty() { lines.push(format!("Current  {}",item.description)); }
                if let Some(next)=item.next_choice() { lines.push(format!("On return · Enter  {next}")); }
                if self.kind==Kind::Skills {
                    lines.push("Ctrl+A all on · Ctrl+X all off · Ctrl+S save · Esc back".into());
                }
                if !item.help.is_empty() { lines.push(format!("\n{}",item.help)); }
                self.detail=Some(crate::ui::detail::Detail::reader(format!("{} · Details",self.title),&lines.join("\n")));
            }
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::F(1) && (self.menu_values || self.input_native || matches!(self.kind,Kind::Fork{..})) {
            let text = if self.input_native { self.input_hint.clone() }
                else { self.filtered().get(self.index).map(|item| if self.kind == Kind::RuntimeSetup {
                    format!("{}\n{}\n{}", item.label, item.description, item.help)
                } else { item.help.clone() }).unwrap_or_default() };
            if !text.is_empty() {
                self.detail = Some(crate::ui::detail::Detail::reader(format!("{} · Details",self.title), &text));
            }
            return OverlayAction::Redraw;
        }
        if self.rank_edit.is_some() && key.code==KeyCode::Enter {return OverlayAction::Apply {id:"appearance-rank-save".into(),value:self.filter.clone()};}
        if self.navigation_detail.is_some() && key.code==KeyCode::Char('i') && key.modifiers.contains(KeyModifiers::CONTROL) {return OverlayAction::Apply {id:"appearance-new-inspect".into(),value:String::new()};}
        if self.theme_picker {
            return match key.code {
                KeyCode::Up | KeyCode::Down => {
                    self.move_sel(if key.code==KeyCode::Up {-1} else {1});
                    OverlayAction::Apply {id:"appearance-preview".into(),value:self.selected_value()}
                }
                KeyCode::Enter => OverlayAction::Apply {id:"appearance-save".into(),value:String::new()},
                KeyCode::Esc => OverlayAction::Cancel,
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => OverlayAction::Cancel,
                _ => OverlayAction::Redraw,
            };
        }
        if self.kind == Kind::RuntimeSetup { return self.handle_runtime_setup(key); }
        if self.kind == Kind::RuntimePlugins { return self.handle_runtime_plugins(key); }
        if self.kind == Kind::Runtimes { return self.handle_runtimes(key); }
        if self.kind == Kind::Key { return self.handle_key_entry(key); }
        if self.rename_path.is_some() {
            return self.handle_rename(key);
        }
        if self.kind == Kind::Input {
            return self.handle_input(key);
        }
        if self.kind == Kind::Resume && self.confirm_delete {
            return self.handle_resume_delete_confirm(key);
        }
        if self.kind == Kind::Browse {
            return self.handle_browse(key);
        }
        if self.kind == Kind::Settings {
            return self.handle_settings(key);
        }
        if self.kind == Kind::Search {
            return self.handle_search(key);
        }
        if matches!(self.kind, Kind::Scoped | Kind::Skills) {
            return self.handle_scoped(key);
        }
        if self.kind == Kind::Resume {
            if let Some(action) = self.handle_resume(key) {
                return action;
            }
        }
        if self.kind == Kind::Tree {
            if let Some(action) = self.handle_tree(key) {
                return action;
            }
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let resume_p = self.kind == Kind::Resume && ctrl && key.code == KeyCode::Char('p');
        if !resume_p && (key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p'))) {
            self.move_sel(-1);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Down {
            self.move_sel(1);
            return OverlayAction::Redraw;
        }
        if matches!(self.kind, Kind::Menu | Kind::Help) && matches!(key.code, KeyCode::Home | KeyCode::End) {
            let rows = self.filtered().len();
            self.index = if key.code == KeyCode::Home { 0 } else { rows.saturating_sub(1) };
            return OverlayAction::Redraw;
        }
        match key.code {
            KeyCode::Enter if matches!(self.kind, Kind::Help | Kind::Menu) => self.confirm_command(),
            KeyCode::Enter => {
                self.confirm(false)
            }
            KeyCode::Char('s') if ctrl && !matches!(self.kind, Kind::Resume | Kind::Help | Kind::Menu) => {
                self.confirm(true)
            }
            KeyCode::Esc => OverlayAction::Cancel,
            KeyCode::Char('x') if ctrl && matches!(self.kind, Kind::Tree | Kind::Fork { .. }) => {
                OverlayAction::Copy {
                    text: self.selected_copy(),
                }
            }
            KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
            KeyCode::Backspace => {
                self.filter.pop();
                self.index = 0;
                if self.kind == Kind::Resume && self.rename_path.is_none() {
                    self.rebuild_visible();
                }
                OverlayAction::Redraw
            }
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.filter.push(ch);
                self.index = 0;
                if self.kind == Kind::Resume && self.rename_path.is_none() {
                    self.rebuild_visible();
                }
                OverlayAction::Redraw
            }
            _ => OverlayAction::Redraw,
        }
    }

    fn start_resume_delete(&mut self) -> OverlayAction {
        let path = self.selected_value();
        if path.is_empty() {
            return OverlayAction::Redraw;
        }
        self.resume_status = None;
        self.confirm_delete = true;
        OverlayAction::Redraw
    }

    pub fn apply_resume_delete(&mut self, path: &str) {
        let native = self.native_resume;
        let key = if native { path.to_owned() } else { canon_resume_path(path) };
        let keep = |item: &Item| if native { item.value != key } else { canon_resume_path(&item.value) != key };
        self.resume_current.retain(keep);
        self.resume_all.retain(keep);
        self.source.retain(keep);
        self.confirm_delete = false;
        self.rebuild_visible();
    }

    pub fn apply_native_resume_name(&mut self, id: &str, name: &str) {
        for rows in [&mut self.resume_current, &mut self.resume_all, &mut self.source] {
            for row in rows.iter_mut().filter(|row| row.value == id) {
                row.label = name.into();
                row.help = name.into();
            }
        }
        self.rebuild_visible();
    }

    pub fn set_resume_status(&mut self, message: &str) {
        self.resume_status = Some(message.to_string());
    }

    fn handle_resume_delete_confirm(&mut self, key: KeyEvent) -> OverlayAction {
        match key.code {
            KeyCode::Enter => {
                let path = self.selected_value();
                self.confirm_delete = false;
                OverlayAction::Delete { path }
            }
            KeyCode::Esc => {
                self.confirm_delete = false;
                OverlayAction::Redraw
            }
            _ => OverlayAction::Redraw,
        }
    }

    fn move_page(&mut self, dir: i32) {
        let len = self.filtered().len();
        if len == 0 {
            self.index = 0;
            return;
        }
        let step = 10;
        if dir < 0 {
            self.index = self.index.saturating_sub(step);
        } else {
            self.index = (self.index + step).min(len.saturating_sub(1));
        }
    }

    fn enter_rename(&mut self) {
        let path = self.selected_value();
        if path.is_empty() {
            return;
        }
        let name = self
            .filtered()
            .get(self.index)
            .map(|item| item.help.clone())
            .unwrap_or_default();
        self.saved_filter = self.filter.clone();
        self.filter = name;
        self.rename_path = Some(path);
    }

    fn exit_rename(&mut self) {
        self.rename_path = None;
        self.filter = std::mem::take(&mut self.saved_filter);
        self.rebuild_visible();
    }

    fn handle_rename(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Enter => {
                let name = self.filter.trim().to_string();
                if name.is_empty() {
                    return OverlayAction::Redraw;
                }
                let path = self.rename_path.take().unwrap_or_default();
                self.filter = std::mem::take(&mut self.saved_filter);
                self.rebuild_visible();
                OverlayAction::Apply {
                    id: "resume-rename".into(),
                    value: format!("{path}\t{name}"),
                }
            }
            KeyCode::Esc => {
                self.exit_rename();
                OverlayAction::Redraw
            }
            KeyCode::Backspace => {
                self.filter.pop();
                OverlayAction::Redraw
            }
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.filter.push(ch);
                OverlayAction::Redraw
            }
            _ => OverlayAction::Redraw,
        }
    }

    fn handle_input(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Enter if self.input_native && key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.filter.push('\n'); OverlayAction::Redraw
            },
            KeyCode::Enter => {
                let text = if self.input_native { self.filter.as_str() } else { self.filter.trim() };
                if text.trim().is_empty() && !self.input_allow_empty {
                    return OverlayAction::Redraw;
                }
                OverlayAction::Confirm {
                    value: format!("{}{text}", self.input_prefix),
                    persist: false,
                }
            }
            KeyCode::Esc => OverlayAction::Cancel,
            KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
            KeyCode::Char('u') if ctrl => {
                self.filter.clear();
                OverlayAction::Redraw
            }
            KeyCode::Backspace => {
                self.filter.pop();
                OverlayAction::Redraw
            }
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.filter.push(ch);
                OverlayAction::Redraw
            }
            _ => OverlayAction::Redraw,
        }
    }

    fn handle_resume(&mut self, key: KeyEvent) -> Option<OverlayAction> {
        if self.native_resume && key.modifiers.contains(KeyModifiers::CONTROL)
            && key.code == KeyCode::Char('p')
        {
            return Some(OverlayAction::Redraw);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Tab => {
                self.toggle_resume_scope();
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('n') if ctrl => {
                self.rebuild_keeping_selection(|overlay| overlay.named_only = !overlay.named_only);
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('s') if ctrl => {
                self.rebuild_keeping_selection(|overlay| {
                    overlay.resume_sort = match overlay.resume_sort {
                        ResumeSort::Threaded => ResumeSort::Recent,
                        ResumeSort::Recent => ResumeSort::Relevance,
                        ResumeSort::Relevance => ResumeSort::Threaded,
                    };
                });
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('p') if ctrl => {
                self.rebuild_keeping_selection(|overlay| overlay.show_path = !overlay.show_path);
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('r') if ctrl => {
                self.enter_rename();
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('d') if ctrl => Some(self.start_resume_delete()),
            KeyCode::Backspace if ctrl => {
                if self.filter.is_empty() {
                    Some(self.start_resume_delete())
                } else {
                    pop_filter_word(&mut self.filter);
                    self.index = 0;
                    self.rebuild_visible();
                    Some(OverlayAction::Redraw)
                }
            }
            KeyCode::PageUp => {
                self.move_page(-1);
                Some(OverlayAction::Redraw)
            }
            KeyCode::PageDown => {
                self.move_page(1);
                Some(OverlayAction::Redraw)
            }
            _ => None,
        }
    }

    fn handle_tree(&mut self, key: KeyEvent) -> Option<OverlayAction> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Char('d') if ctrl => {
                self.set_tree_filter("default");
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('t') if ctrl => {
                self.set_tree_filter("no-tools");
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('u') if ctrl => {
                self.set_tree_filter("user-only");
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('l') if ctrl => {
                self.set_tree_filter("labeled-only");
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('a') if ctrl => {
                self.set_tree_filter("all");
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('o') if ctrl && shift => {
                self.cycle_tree_filter(true);
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('o') if ctrl => {
                self.cycle_tree_filter(false);
                Some(OverlayAction::Redraw)
            }
            KeyCode::Left if alt || ctrl => {
                if let Some(id) = self.filtered().get(self.index).map(|item| item.value.clone()) {
                    self.folded.insert(id);
                    self.rebuild_visible();
                }
                Some(OverlayAction::Redraw)
            }
            KeyCode::Right if alt || ctrl => {
                if let Some(id) = self.filtered().get(self.index).map(|item| item.value.clone()) {
                    self.folded.remove(&id);
                    self.rebuild_visible();
                }
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('L') if shift => {
                if let Some(item) = self.filtered().get(self.index) {
                    if !self.filter.is_empty() {
                        return Some(OverlayAction::Label { entry_id:item.value.clone(), label:self.filter.clone() });
                    }
                }
                Some(OverlayAction::Redraw)
            }
            KeyCode::Char('T') if shift => {
                self.show_ts = !self.show_ts;
                self.rebuild_visible();
                Some(OverlayAction::Redraw)
            }
            _ => None,
        }
    }

    fn set_tree_filter(&mut self, mode: &str) {
        self.tree_filter = mode.to_string();
        self.rebuild_visible();
    }

    pub fn apply_tree_label(&mut self, entry_id: &str, label: &str) {
        if let Some(row) = self.source.iter_mut().find(|row| row.value == entry_id) {
            row.label = label.into();
            row.help = label.into();
        }
        self.rebuild_visible();
    }

    fn cycle_tree_filter(&mut self, reverse: bool) {
        const MODES: [&str; 5] = ["default", "no-tools", "user-only", "labeled-only", "all"];
        let idx = MODES
            .iter()
            .position(|mode| *mode == self.tree_filter)
            .unwrap_or(0);
        let next = if reverse {
            (idx + MODES.len() - 1) % MODES.len()
        } else {
            (idx + 1) % MODES.len()
        };
        self.tree_filter = MODES[next].to_string();
        self.rebuild_visible();
    }

    fn toggle_resume_scope(&mut self) {
        self.resume_all_scope = !self.resume_all_scope;
        if self.resume_all_scope {
            self.title = "Resume Session (All)".into();
            self.source = self.resume_all.clone();
        } else {
            self.title = "Resume Session (Current Folder)".into();
            self.source = self.resume_current.clone();
        }
        self.index = 0;
        self.rebuild_visible();
    }

    fn rebuild_keeping_selection(&mut self, change: impl FnOnce(&mut Self)) {
        let selected = self.filtered().get(self.index).map(|item| item.value.clone());
        change(self);
        self.rebuild_visible();
        if let Some(at) = selected.and_then(|value| self.filtered().iter().position(|item| item.value == value)) {
            self.index = at;
        }
    }

    fn rebuild_visible(&mut self) {
        let mut items = self.source.clone();
        if self.kind == Kind::Resume {
            if self.named_only {
                items.retain(|item| !item.help.is_empty());
            }
            if !self.show_path {
                for item in &mut items {
                    item.description.clear();
                }
            }
            if self.resume_sort == ResumeSort::Threaded && self.filter.trim().is_empty() {
                items = flatten_resume_tree(items, self.native_resume);
            } else {
                for item in &mut items {
                    item.prefix.clear();
                }
                if self.resume_sort == ResumeSort::Recent {
                    items.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.value.cmp(&b.value)));
                }
            }
        }
        if self.kind == Kind::Tree {
            items.retain(|item| tree_mode_keeps(&self.tree_filter, item));
            if !self.folded.is_empty() {
                items = fold_tree(items, &self.folded);
            }
            if self.show_ts {
                for item in &mut items {
                    if !item.copy.is_empty() && !item.label.contains(&item.copy) {
                        item.description = item.copy.clone();
                    }
                }
            }
        }
        self.items = items;
        let len = self.filtered().len();
        if self.index >= len {
            self.index = len.saturating_sub(1);
        }
    }

    pub(crate) fn selected_value(&self) -> String {
        if let Some(browser) = &self.browser { return browser.selected_action().unwrap_or_default().to_owned(); }
        self.filtered()
            .get(self.index)
            .map(|item| item.value.clone())
            .unwrap_or_default()
    }

    pub(crate) fn select_value(&mut self, value: &str) {
        if let Some(browser) = &mut self.browser { browser.select_action(value); return; }
        if let Some(index) = self.filtered().iter().position(|item| item.value == value) {
            self.index = index;
        }
    }

    pub(crate) fn highlight(&mut self, index: usize) -> bool {
        if let Some(browser) = &mut self.browser { return browser.highlight(index); }
        if self.detail.is_some() || index >= self.filtered().len() || index == self.index {
            return false;
        }
        if matches!(self.kind, Kind::Help | Kind::Menu) {
            self.pointer_anchor.get_or_insert(self.index);
        }
        self.index = index;
        true
    }

    pub(crate) fn insert_item(&mut self, at: usize, item: Item) {
        let highlighted = self.filtered().get(self.index).map(|row| (row.label.clone(), row.value.clone()));
        self.source.insert(at.min(self.source.len()), item.clone());
        self.items.insert(at.min(self.items.len()), item);
        if let Some((label, value)) = highlighted {
            if let Some(index) = self.filtered().iter().position(|row| row.label == label && row.value == value) {
                self.index = index;
            }
        }
    }

    fn selected_status(&self) -> &str {
        self.filtered()
            .get(self.index)
            .map(|item| item.status.as_str())
            .unwrap_or("")
    }


    fn handle_browse(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.in_scope(crate::browse::SESSION_PICKER) {
            return match key.code {
                KeyCode::Up | KeyCode::Char('p') if ctrl || key.code == KeyCode::Up => {
                    self.move_sel(-1);
                    OverlayAction::Redraw
                }
                KeyCode::Down | KeyCode::Char('n') if ctrl || key.code == KeyCode::Down => {
                    self.move_sel(1);
                    OverlayAction::Redraw
                }
                KeyCode::Enter => self.confirm(false),
                KeyCode::Esc => OverlayAction::Cancel,
                KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
                KeyCode::Char('x') if ctrl => OverlayAction::Copy { text: self.selected_copy() },
                KeyCode::Char('u') if ctrl => {
                    self.filter.clear();
                    self.index = 0;
                    OverlayAction::Redraw
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.index = 0;
                    OverlayAction::Redraw
                }
                KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                    self.push_filter(&ch.to_string());
                    OverlayAction::Redraw
                }
                _ => OverlayAction::Redraw,
            };
        }
        match crate::entry::root_key(key) {
            Some(crate::entry::RootKey::Up) => {
                self.move_sel(-1);
                return OverlayAction::Redraw;
            }
            Some(crate::entry::RootKey::Down) => {
                self.move_sel(1);
                return OverlayAction::Redraw;
            }
            Some(crate::entry::RootKey::Take) => {
                return if self.selected_status() == "attached" {
                    OverlayAction::Redraw
                } else {
                    self.confirm(false)
                };
            }
            Some(crate::entry::RootKey::Stop) => {
                return if matches!(self.selected_status(), "attached" | "child" | "history")
                    || self.selected_value().is_empty()
                {
                    OverlayAction::Redraw
                } else {
                    OverlayAction::Delete {
                        path: self.selected_value(),
                    }
                };
            }
            Some(
                crate::entry::RootKey::Watch
                | crate::entry::RootKey::New
                | crate::entry::RootKey::Menu
                | crate::entry::RootKey::Fold,
            )
            | None => {}
        }
        match key.code {
            KeyCode::Char('1') if !ctrl => OverlayAction::Apply {
                id: "view".into(),
                value: "live".into(),
            },
            KeyCode::Char('2') if !ctrl => OverlayAction::Apply {
                id: "view".into(),
                value: "tree".into(),
            },
            KeyCode::Char('3') if !ctrl => OverlayAction::Apply {
                id: "view".into(),
                value: "all".into(),
            },
            KeyCode::Char('q') if !ctrl => OverlayAction::Cancel,
            KeyCode::Esc => OverlayAction::Cancel,
            KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
            _ => OverlayAction::Redraw,
        }
    }

    fn handle_settings(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('u') && self.thinking_step < 2 {
            let selected = self.selected_value();
            self.filter.clear();
            self.select_value(&selected);
            return OverlayAction::Redraw;
        }
        if self.thinking_step > 0 {
            match key.code {
                KeyCode::Esc => return self.thinking_back(),
                KeyCode::Char('c') if ctrl => return self.thinking_back(),
                KeyCode::Enter => return self.thinking_confirm(),
                KeyCode::Backspace if self.thinking_step == 1 => {
                    self.filter.pop();
                    self.index = 0;
                    return OverlayAction::Redraw;
                }
                KeyCode::Char(ch)
                    if self.thinking_step == 1
                        && !ctrl
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.filter.push(ch);
                    self.index = 0;
                    return OverlayAction::Redraw;
                }
                _ => {}
            }
        }
        if key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p')) {
            self.move_sel(-1);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Down || (ctrl && key.code == KeyCode::Char('n')) {
            self.move_sel(1);
            return OverlayAction::Redraw;
        }
        match key.code {
            KeyCode::Enter => self.cycle_setting(),
            KeyCode::Char(' ') if self.filter.is_empty() => self.cycle_setting(),
            KeyCode::Esc if !self.filter.is_empty() => {
                let selected=self.selected_value();
                self.filter.clear();
                self.select_value(&selected);
                OverlayAction::Redraw
            }
            KeyCode::Backspace if self.thinking_step == 0 => {
                self.filter.pop();
                self.index=0;
                OverlayAction::Redraw
            }
            KeyCode::Char(ch) if self.thinking_step==0 && !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !ch.is_control() => {
                self.filter.push(ch);
                self.index=0;
                OverlayAction::Redraw
            }
            KeyCode::Esc => OverlayAction::Cancel,
            KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
            _ => OverlayAction::Redraw,
        }
    }

    fn open_thinking_models(&mut self) -> OverlayAction {
        if self.thinking_step == 0 {
            self.settings_home = Some((std::mem::take(&mut self.items), std::mem::take(&mut self.filter)));
        } else {
            self.filter = std::mem::take(&mut self.saved_filter);
        }
        self.thinking_step = 1;
        self.current.clear();
        self.title = "Per-Model Thinking Level".into();
        let levels = self.model_thinking_levels();
        self.items = if self.thinking_models.is_empty() {
            vec![Item {
                value: "__none__".into(),
                label: "No models available".into(),
                description: "Use /login or set a provider API key to see models.".into(),
                ..Default::default()
            }]
        } else {
            self.thinking_models
                .iter()
                .map(|(provider, id)| {
                    let key = format!("{provider}/{id}");
                    let override_level = levels
                        .get(&key)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("Inherited")
                        .to_string();
                    Item {
                        label: key.clone(),
                        value: key,
                        description: override_level,
                        ..Default::default()
                    }
                })
                .collect()
        };
        self.index = 0;
        let selected = std::mem::take(&mut self.thinking_key);
        self.select_value(&selected);
        OverlayAction::Redraw
    }

    fn open_thinking_levels(&mut self, key: &str) -> OverlayAction {
        self.thinking_step = 2;
        self.thinking_key = key.to_string();
        self.saved_filter = std::mem::take(&mut self.filter);
        self.title = format!("Effort · {key}");
        let current = self.model_thinking_levels()
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let mut items: Vec<Item> = [
            "off", "minimal", "low", "medium", "high", "xhigh", "max",
        ]
        .into_iter()
        .map(|level| Item {
            value: level.into(),
            label: level.into(),
            description: thinking_desc(level).into(),
            ..Default::default()
        })
        .collect();
        if current.is_some() {
            items.push(Item {
                value: "__clear__".into(),
                label: "Use inherited effort".into(),
                description: "Remove this override".into(),
                ..Default::default()
            });
        }
        self.index = current
            .as_deref()
            .and_then(|level| items.iter().position(|item| item.value == level))
            .unwrap_or(0);
        self.current = current.unwrap_or_else(|| "Inherited".into());
        self.items = items;
        OverlayAction::Redraw
    }

    fn thinking_confirm(&mut self) -> OverlayAction {
        let value = self.selected_value();
        if self.thinking_step == 1 {
            if value.is_empty() || value == "__none__" {
                return OverlayAction::Redraw;
            }
            return self.open_thinking_levels(&value);
        }
        if value.is_empty() { return OverlayAction::Redraw; }
        let payload = serde_json::json!({
            "modelKey": self.thinking_key,
            "level": if value == "__clear__" { None } else { Some(value) },
        }).to_string();
        self.restore_settings_home();
        OverlayAction::Apply { id: "model-thinking".into(), value: payload }
    }

    fn thinking_back(&mut self) -> OverlayAction {
        if self.thinking_step == 2 {
            return self.open_thinking_models();
        }
        self.restore_settings_home()
    }

    fn restore_settings_home(&mut self) -> OverlayAction {
        self.thinking_step = 0;
        self.thinking_key.clear();
        self.current.clear();
        self.saved_filter.clear();
        self.title = "Settings".into();
        if let Some((items, query)) = self.settings_home.take() {
            self.items = items;
            self.filter = query;
        }
        let count = self.model_thinking_levels().len();
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|item| item.value == "model-thinking")
        {
            item.description = if count == 0 { "none".into() } else { format!("{count} configured") };
        }
        self.index = 0;
        self.select_value("model-thinking");
        OverlayAction::Redraw
    }

    fn handle_scoped(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let scoped = self.kind == Kind::Scoped;
        if key.code == KeyCode::Up && alt && scoped {
            self.reorder_scoped(-1);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Down && alt && scoped {
            self.reorder_scoped(1);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Up {
            self.move_sel(-1);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Down {
            self.move_sel(1);
            return OverlayAction::Redraw;
        }
        match key.code {
            KeyCode::Enter => self.toggle_scoped(),
            KeyCode::Char('s') if ctrl && scoped => self.persist_scoped(),
            KeyCode::Char('s') if ctrl => self.persist_skills(),
            KeyCode::Char('a') if ctrl => {
                self.set_scoped_filtered("on");
                OverlayAction::Redraw
            }
            KeyCode::Char('x') if ctrl => {
                self.set_scoped_filtered("off");
                OverlayAction::Redraw
            }
            KeyCode::Char('p') if ctrl && scoped => {
                self.toggle_scoped_provider();
                OverlayAction::Redraw
            }
            KeyCode::Esc => OverlayAction::Cancel,
            KeyCode::Char('c') if ctrl => OverlayAction::Cancel,
            KeyCode::Backspace => {
                self.filter.pop();
                self.index = 0;
                OverlayAction::Redraw
            }
            KeyCode::Char(ch) if !ctrl && !alt => {
                self.filter.push(ch);
                self.index = 0;
                OverlayAction::Redraw
            }
            _ => OverlayAction::Redraw,
        }
    }

    fn set_scoped_filtered(&mut self, value: &str) {
        let targets: Vec<String> = if self.filter.is_empty() {
            self.items.iter().map(|item| item.value.clone()).collect()
        } else {
            self.filtered().iter().map(|item| item.value.clone()).collect()
        };
        for item in &mut self.items {
            if targets.iter().any(|value_id| value_id == &item.value) {
                item.description = value.into();
            }
        }
    }

    fn selected_item_value(&self) -> Option<String> {
        self.filtered().get(self.index).map(|item| item.value.clone())
    }

    fn reorder_scoped(&mut self, delta: i32) {
        let Some(value) = self.selected_item_value() else {
            return;
        };
        let Some(from) = self.items.iter().position(|item| item.value == value) else {
            return;
        };
        let len = self.items.len();
        if len < 2 {
            return;
        }
        let to = (i32::try_from(from).unwrap_or(0) + delta).rem_euclid(i32::try_from(len).unwrap_or(1));
        let to = usize::try_from(to).unwrap_or(0);
        self.items.swap(from, to);
        self.index = self
            .filtered()
            .iter()
            .position(|item| item.value == self.items[to].value)
            .unwrap_or(to);
    }

    fn toggle_scoped_provider(&mut self) {
        let Some(value) = self.selected_item_value() else {
            return;
        };
        let Some(current) = self.items.iter().find(|item| item.value == value) else {
            return;
        };
        let provider = current.help.clone();
        if provider.is_empty() {
            return;
        }
        let any_off = self
            .items
            .iter()
            .any(|item| item.help == provider && item.description != "on");
        let next = if any_off { "on" } else { "off" };
        for item in &mut self.items {
            if item.help == provider {
                item.description = next.into();
            }
        }
    }

    fn toggle_scoped(&mut self) -> OverlayAction {
        let Some(value) = self.selected_item_value() else {
            return OverlayAction::Cancel;
        };
        let Some(item) = self.items.iter_mut().find(|item| item.value == value) else {
            return OverlayAction::Cancel;
        };
        item.description = if item.description == "on" {
            "off".into()
        } else {
            "on".into()
        };
        OverlayAction::Redraw
    }

    fn persist_scoped(&self) -> OverlayAction {
        let enabled: Vec<String> = self
            .items
            .iter()
            .filter(|item| item.description == "on")
            .map(|item| item.value.clone())
            .collect();
        let value = if enabled.len() == self.items.len() {
            "*".into()
        } else {
            enabled.join(",")
        };
        OverlayAction::Apply {
            id: "scoped-persist".into(),
            value,
        }
    }

    fn persist_skills(&self) -> OverlayAction {
        let off = |item: &&Item| item.description != "on";
        let selection = ox_resources::skills::Selection {
            all_off: self.items.iter().filter(off).any(|item| item.value == "*"),
            disabled: self
                .items
                .iter()
                .filter(off)
                .filter(|item| item.value != "*" && !item.value.starts_with("stack:"))
                .map(|item| item.value.clone())
                .collect(),
            stacks: self
                .items
                .iter()
                .filter(|item| item.description == "on")
                .filter_map(|item| item.value.strip_prefix("stack:"))
                .map(str::to_owned)
                .collect(),
        };
        OverlayAction::Apply {
            id: "skills-persist".into(),
            value: serde_json::to_string(&selection).unwrap_or_default(),
        }
    }

    pub fn accept_setting_value(&mut self, id: &str, value: &str) {
        self.setting_applied(id);
        for item in self.source.iter_mut().chain(self.items.iter_mut()) {
            if item.value == id {
                item.description = value.to_owned();
            }
        }
    }

    fn cycle_setting(&mut self) -> OverlayAction {
        let selected=self.selected_value();
        let Some(item) = self.items.iter().find(|item|item.value==selected) else {
            return OverlayAction::Redraw;
        };
        if item.value == "model-thinking" {
            return self.open_thinking_models();
        }
        if item.value == "runtime-plugins" { return OverlayAction::ShowRuntimePlugins; }
        if item.value == "theme" { return OverlayAction::Apply {id:"appearance-picker".into(),value:String::new()}; }
        if matches!(item.value.as_str(),"card-design"|"presentation-packs"|"skills") { return OverlayAction::Apply {id:item.value.clone(),value:String::new()}; }
        if item.value=="composer-background" && !item.choices.contains(&item.description) {
            return OverlayAction::Apply {id:"appearance-inspect".into(),value:String::new()};
        }
        if matches!(item.value.as_str(),"appearance-inspect"|"appearance-reload"|"appearance-colors"|"appearance-runtime-colors"|"appearance-navigation"|"appearance-workzone-packs") { return OverlayAction::Apply {id:item.value.clone(),value:String::new()}; }
        if item.value == "jev-connection" {
            return OverlayAction::Apply { id: item.value.clone(), value: String::new() };
        }
        if item.choices.is_empty() {
            return OverlayAction::Redraw;
        }
        let id = item.value.clone();
        let current = item.description.clone();
        let next = item.next_choice().unwrap_or_default().to_owned();
        self.pending_setting=Some((id.clone(),current));
        if let Some(item) = self.items.iter_mut().find(|item|item.value==id) {
            item.description.clone_from(&next);
        }
        OverlayAction::Apply { id, value: next }
    }

    pub(crate) fn setting_applied(&mut self,id:&str) {
        if self.pending_setting.as_ref().is_some_and(|(pending,_)|pending==id) {self.pending_setting=None;}
    }
    pub(crate) fn setting_failed(&mut self,id:&str) {
        if self.pending_setting.as_ref().is_some_and(|(pending,_)|pending==id) {
            let (_,value)=self.pending_setting.take().unwrap();self.accept_setting_value(id,&value);
        }
    }

    fn move_sel(&mut self, delta: i32) {
        let shown = self.filtered();
        if shown.is_empty() {
            self.index = 0;
            return;
        }
        let step = |from: usize| {
            let cur = i32::try_from(from).unwrap_or(0) + delta;
            usize::try_from(cur.rem_euclid(i32::try_from(shown.len()).unwrap_or(1))).unwrap_or(0)
        };
        let next = step(self.index);
        self.index = if is_section_at(&shown, next, self.kind) { step(next) } else { next };
    }

    fn selected_copy(&self) -> Option<String> {
        let text = self.filtered().get(self.index)?.copy.trim();
        if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        }
    }

    fn confirm(&self, persist: bool) -> OverlayAction {
        match self.filtered().get(self.index) {
            Some(item) => OverlayAction::Confirm {
                value: item.value.clone(),
                persist,
            },
            None => OverlayAction::Cancel,
        }
    }

    fn informational(&self, item: &Item) -> bool {
        matches!(self.kind, Kind::Menu | Kind::Help) && !self.theme_picker && !self.command_available(item)
    }

    fn confirm_command(&self) -> OverlayAction {
        match self.filtered().get(self.index) {
            Some(item) if self.command_available(item) => OverlayAction::Confirm {
                value: item.value.clone(),
                persist: false,
            },
            _ => OverlayAction::Redraw,
        }
    }
}

fn is_heading_candidate(kind: Kind, item: &Item) -> bool {
    matches!(kind, Kind::Menu | Kind::Help)
        && item.value.is_empty()
        && item.description.is_empty()
        && !item.label.is_empty()
        && !item.label.ends_with('.')
        && !item.label.ends_with('…')
        && !item.label.contains(':')
        && cells(&item.label) <= 40
}

pub(super) fn is_section_at(filtered: &[&Item], index: usize, kind: Kind) -> bool {
    filtered.get(index).is_some_and(|item| is_heading_candidate(kind, item))
        && filtered.get(index + 1).is_some_and(|next| !is_heading_candidate(kind, next))
}

pub(super) fn has_sections(filtered: &[&Item], kind: Kind) -> bool {
    (0..filtered.len()).any(|index| is_section_at(filtered, index, kind))
}

pub(super) fn under_section(filtered: &[&Item], index: usize, kind: Kind) -> bool {
    (0..index).rev().any(|prev| is_section_at(filtered, prev, kind))
}

pub(super) fn is_last_in_section(filtered: &[&Item], index: usize, kind: Kind) -> bool {
    index + 1 >= filtered.len() || is_section_at(filtered, index + 1, kind)
}

fn table_column_width(filtered: &[&Item], kind: Kind, width: usize, rail_w: usize) -> usize {
    let mut max_label = 0usize;
    let mut has_right = false;
    for (idx, item) in filtered.iter().enumerate() {
        if is_section_at(filtered, idx, kind) {
            continue;
        }
        let right = !item.description.is_empty()
            || (kind == Kind::Browse
                && matches!(item.status.as_str(), "attached" | "history" | "child"));
        if right {
            has_right = true;
            max_label = max_label.max(cells(&item.label));
        }
    }
    if !has_right || max_label == 0 {
        return 0;
    }
    let gap_w = cells(presentation::table_gap(width));
    let cap = width
        .saturating_sub(2 + rail_w + gap_w + 8)
        .min(36)
        .min((width * 45 / 100).max(12));
    if cap < 8 {
        return 0;
    }
    max_label.clamp(8.min(cap), cap)
}

fn push_border(lines: &mut Vec<String>, border_rows: &mut Vec<usize>, width: usize) {
    border_rows.push(lines.len());
    lines.push(crate::glyphs::pick("─", "─", "-").repeat(width.max(1)));
}

fn visible_range(index: usize, len: usize, max: usize) -> (usize, usize) {
    if max == usize::MAX || len <= max {
        return (0, len);
    }
    let start = index.saturating_sub(max / 2).min(len.saturating_sub(max));
    (start, start + max)
}

fn tree_mode_keeps(mode: &str, item: &Item) -> bool {
    if let Some(role) = item.tree_role.as_deref() {
        return match mode {
            "user-only" => role == "user",
            "no-tools" | "default" => role != "toolResult",
            "labeled-only" => !item.help.is_empty(),
            _ => true,
        };
    }
    let label = item.label.to_ascii_lowercase();
    match mode {
        "user-only" => label.contains("user"),
        "no-tools" | "default" => !label.contains("tool"),
        "labeled-only" => !item.help.is_empty(),
        "all" => true,
        _ => true,
    }
}

fn fold_tree(items: Vec<Item>, folded: &HashSet<String>) -> Vec<Item> {
    let mut out = Vec::new();
    let mut skip_deeper_than: Option<usize> = None;
    for item in items {
        let depth = item.label.chars().take_while(|ch| *ch == ' ').count() / 2;
        if let Some(min) = skip_deeper_than {
            if depth > min {
                continue;
            }
            skip_deeper_than = None;
        }
        if folded.contains(&item.value) {
            skip_deeper_than = Some(depth);
        }
        out.push(item);
    }
    out
}

fn thinking_desc(level: &str) -> &'static str {
    match level {
        "off" => "No reasoning",
        "minimal" => "Minimal reasoning effort",
        "low" => "Light reasoning effort",
        "medium" => "Moderate reasoning effort",
        "high" => "High reasoning effort",
        "xhigh" => "Extra-high reasoning effort",
        "max" => "Maximum reasoning",
        _ => "",
    }
}

struct ResumeQuery {
    tokens: Vec<(bool, String)>,
    regex: Option<regex::Regex>,
    error: bool,
}

fn parse_resume_query(query: &str) -> ResumeQuery {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return ResumeQuery {
            tokens: Vec::new(),
            regex: None,
            error: false,
        };
    }
    if let Some(pattern) = trimmed.strip_prefix("re:") {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            return ResumeQuery {
                tokens: Vec::new(),
                regex: None,
                error: true,
            };
        }
        return match regex::RegexBuilder::new(pattern).case_insensitive(true).build() {
            Ok(regex) => ResumeQuery {
                tokens: Vec::new(),
                regex: Some(regex),
                error: false,
            },
            Err(_) => ResumeQuery {
                tokens: Vec::new(),
                regex: None,
                error: true,
            },
        };
    }
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let mut in_quote = false;
    let mut unclosed = false;
    let flush = |buf: &mut String, tokens: &mut Vec<(bool, String)>, phrase: bool| {
        let value = buf.trim().to_string();
        buf.clear();
        if !value.is_empty() {
            tokens.push((phrase, value));
        }
    };
    for ch in trimmed.chars() {
        if ch == '"' {
            if in_quote {
                flush(&mut buf, &mut tokens, true);
                in_quote = false;
            } else {
                flush(&mut buf, &mut tokens, false);
                in_quote = true;
            }
            continue;
        }
        if !in_quote && ch.is_whitespace() {
            flush(&mut buf, &mut tokens, false);
            continue;
        }
        buf.push(ch);
    }
    if in_quote {
        unclosed = true;
    }
    if unclosed {
        return ResumeQuery {
            tokens: trimmed
                .split_whitespace()
                .filter(|token| !token.is_empty())
                .map(|token| (false, token.to_string()))
                .collect(),
            regex: None,
            error: false,
        };
    }
    flush(&mut buf, &mut tokens, in_quote);
    ResumeQuery {
        tokens,
        regex: None,
        error: false,
    }
}

fn resume_search_text(item: &Item) -> String {
    format!(
        "{} {} {} {} {}",
        item.label, item.help, item.search, item.value, item.copy
    )
}

fn resume_row(
    item: &Item,
    mark: &str,
    prefix: &str,
    width: usize,
    show_cwd: bool,
    show_path: bool,
) -> String {
    let display = item
        .label
        .chars()
        .map(|ch| {
            if ch <= '\u{1f}' || ch == '\u{7f}' {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim()
        .to_string();
    let display = if display.is_empty() {
        "(no messages)".to_string()
    } else {
        display
    };
    let mut right = format!("{} {}", item.messages, format_session_date(item.modified));
    if show_cwd && !item.copy.is_empty() {
        right = format!("{} {right}", shorten_home_path(&item.copy));
    }
    if show_path && !item.value.is_empty() {
        right = format!("{} {right}", shorten_home_path(&item.value));
    }
    let left_head = format!("{mark}{prefix}");
    let right_w = cells(&right).saturating_add(2);
    let avail = width
        .saturating_sub(cells(&left_head))
        .saturating_sub(right_w)
        .max(10);
    let truncated = truncate_cells(&display, avail);
    let left = format!("{left_head}{truncated}");
    let spacing = width
        .saturating_sub(cells(&left))
        .saturating_sub(cells(&right))
        .max(1);
    let mut line = format!("{left}{}{right}", " ".repeat(spacing));
    if cells(&line) > width {
        line = truncate_cells(&line, width);
    }
    line
}

fn format_session_date(modified_ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(0))
        .unwrap_or(0);
    let diff = now.saturating_sub(modified_ms);
    let mins = diff / 60_000;
    let hours = diff / 3_600_000;
    let days = diff / 86_400_000;
    if mins < 1 {
        "now".into()
    } else if mins < 60 {
        format!("{mins}m")
    } else if hours < 24 {
        format!("{hours}h")
    } else if days < 7 {
        format!("{days}d")
    } else if days < 30 {
        format!("{}w", days / 7)
    } else if days < 365 {
        format!("{}mo", days / 30)
    } else {
        format!("{}y", days / 365)
    }
}

fn shorten_home_path(path: &str) -> String {
    if let Some(home) = crate::home::directory() {
        let home = home.to_string_lossy();
        if !home.is_empty() && (path == home.as_ref() || path.starts_with(&format!("{home}/"))) {
            return format!("~{}", &path[home.len()..]);
        }
    }
    path.to_string()
}

fn match_resume_item(item: &Item, parsed: &ResumeQuery) -> Option<i32> {
    let text = resume_search_text(item);
    if let Some(regex) = &parsed.regex {
        return regex.find(&text).map(|m| (m.start() as i32) / 10);
    }
    if parsed.tokens.is_empty() {
        return Some(0);
    }
    let mut total = 0;
    let mut normalized: Option<String> = None;
    for (phrase, value) in &parsed.tokens {
        if *phrase {
            let hay = normalized.get_or_insert_with(|| {
                text.to_ascii_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            let needle = value
                .to_ascii_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if needle.is_empty() {
                continue;
            }
            let idx = hay.find(&needle)?;
            total += i32::try_from(idx).unwrap_or(i32::MAX) / 10;
            continue;
        }
        total += crate::slash::fuzzy_score(&value.to_ascii_lowercase(), &text)?;
    }
    Some(total)
}

fn model_overlay_search_text(item: &Item) -> String {
    let (provider, id) = item
        .value
        .split_once('/')
        .unwrap_or((item.description.split(" · ").next().unwrap_or(""), item.label.as_str()));
    let mut text = crate::slash::model_selector_search_text(provider, id, None);
    if item.description.contains(" · default") {
        text.push_str(" default");
    }
    text
}

fn flatten_resume_tree(items: Vec<Item>, native: bool) -> Vec<Item> {
    if items.len() < 2 {
        return items;
    }
    let key = |value: &str| if native { value.to_owned() } else { canon_resume_path(value) };
    let keys: Vec<String> = items.iter().map(|item| key(&item.value)).collect();
    let mut by_key = HashMap::new();
    for (index, key) in keys.iter().enumerate() {
        by_key.insert(key.clone(), index);
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); items.len()];
    let mut is_child = vec![false; items.len()];
    for (index, item) in items.iter().enumerate() {
        if item.parent.is_empty() {
            continue;
        }
        if let Some(&parent) = by_key.get(&key(&item.parent)) {
            if parent != index {
                children[parent].push(index);
                is_child[index] = true;
            }
        }
    }
    let mut latest: Vec<u64> = items.iter().map(|item| item.modified).collect();
    fn update_latest(index: usize, children: &[Vec<usize>], latest: &mut [u64]) -> u64 {
        let mut value = latest[index];
        for &child in &children[index] {
            value = value.max(update_latest(child, children, latest));
        }
        latest[index] = value;
        value
    }
    let mut roots: Vec<usize> = (0..items.len()).filter(|index| !is_child[*index]).collect();
    for &root in &roots {
        update_latest(root, &children, &mut latest);
    }
    let sort_ids = |ids: &mut [usize], latest: &[u64]| {
        ids.sort_by(|a, b| latest[*b].cmp(&latest[*a]).then_with(|| a.cmp(b)));
    };
    for kids in &mut children {
        sort_ids(kids, &latest);
    }
    sort_ids(&mut roots, &latest);
    let mut out = Vec::new();
    fn walk(
        index: usize,
        depth: usize,
        ancestor_continues: &[bool],
        is_last: bool,
        items: &[Item],
        children: &[Vec<usize>],
        out: &mut Vec<Item>,
    ) {
        let mut item = items[index].clone();
        item.prefix = resume_tree_prefix(depth, ancestor_continues, is_last);
        out.push(item);
        let kids = &children[index];
        for (k, &child) in kids.iter().enumerate() {
            let child_last = k + 1 == kids.len();
            let continues = if depth > 0 { !is_last } else { false };
            let mut next = ancestor_continues.to_vec();
            next.push(continues);
            walk(child, depth + 1, &next, child_last, items, children, out);
        }
    }
    for (k, &root) in roots.iter().enumerate() {
        walk(
            root,
            0,
            &[],
            k + 1 == roots.len(),
            &items,
            &children,
            &mut out,
        );
    }
    out
}

fn resume_tree_prefix(depth: usize, ancestor_continues: &[bool], is_last: bool) -> String {
    if depth == 0 {
        return String::new();
    }
    let mut prefix = String::new();
    for continues in ancestor_continues {
        prefix.push_str(if *continues { "│  " } else { "   " });
    }
    prefix.push_str(if is_last { "╰─ " } else { "├─ " });
    prefix
}

fn canon_resume_path(path: &str) -> String {
    let path = Path::new(path);
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn pop_filter_word(filter: &mut String) {
    while filter.ends_with(char::is_whitespace) {
        filter.pop();
    }
    while filter
        .chars()
        .last()
        .is_some_and(|ch| !ch.is_whitespace())
    {
        filter.pop();
    }
}

fn is_default_model_search(query: &str) -> bool {
    let normalized = query.trim().to_ascii_lowercase();
    !normalized.is_empty() && "default".starts_with(&normalized)
}

