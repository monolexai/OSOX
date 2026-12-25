use super::*;
use crate::terminal_source::{NewLocationKind, NewLocationsStatus, NewModels, NewModelsStatus, NewSessionOptions, NewSessionSelection};

const DIRECTORY: &str = "new-directory";
const START: &str = "new-start";
const INSTALL: &str = "new-install-runtimes";
const PATH: &str = "new-path:";
const MODEL_ID: &str = "new-model-id:";
pub(super) const LAUNCHER_SCOPE: &str = "new-runtime-browser";
pub(super) const LAUNCHER_START_SCOPE: &str = "new-runtime-start";
pub(super) const SCOPE: &str = "new-session-options";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page { Options, Locations, Prompt, Mode, Model, ModelId, Effort, Path }

pub(super) struct NewSession {
    launcher: Option<Overlay>,
    group:Option<String>,
    offer: String,
    label: String,
    options: Option<NewSessionOptions>,
    directory: Option<PathBuf>,
    prompt: Option<String>,
    mode: Option<String>,
    model: Option<String>,
    model_unlisted: bool,
    model_draft: String,
    sdk_model: Option<crate::terminal_source::NewSdkModelSelection>,
    reasoning: Option<String>,
    page: Page,
    notice: String,
    submitted: bool,
    refresh_pending: bool,
}

fn item(value: &str, label: impl Into<String>, description: impl Into<String>) -> crate::selector::Item {
    crate::selector::Item { value: value.into(), label: label.into(), description: description.into(), ..Default::default() }
}

fn location_key(path: &Path) -> String {
    crate::selector::browser_adapters::location_key(path)
}

fn effort_key(value: &str) -> String {
    format!("new-effort:{}", lib_presentation::revision(value.as_bytes()))
}

impl NewSession {
    fn chosen_model(&self) -> Option<&crate::terminal_source::NewModelChoice> {
        let catalog = self.options.as_ref()?.models.as_ref()?;
        if let Some(sdk) = &self.sdk_model {
            return (catalog.status == NewModelsStatus::Ready).then(|| catalog.choices.iter().find(|choice|
                choice.sdk_provider.as_deref() == Some(sdk.provider.as_str()) && choice.model == sdk.model)).flatten();
        }
        if self.model_unlisted { return None; }
        catalog.offered(self.model.as_deref()?).filter(|choice| choice.sdk_provider.is_none())
    }

    fn model_browser_value(&self) -> Option<String> {
        self.sdk_model.as_ref().map(|sdk|
            crate::terminal_source::NewModelChoice::sdk_selection_value(&sdk.provider, &sdk.model))
            .or_else(|| self.model.clone())
    }

    fn selection(&self) -> Result<NewSessionSelection, String> {
        let options = self.options.as_ref().ok_or("Read New options before Start")?;
        let sdk_model = self.sdk_model.clone().map(|mut sdk| { sdk.reasoning = self.reasoning.clone(); sdk });
        Ok(NewSessionSelection { token: options.token.clone(), prompt: self.prompt.clone(), mode: self.mode.clone(),
            model: self.model.clone(), reasoning: if sdk_model.is_some() { None } else { self.reasoning.clone() }, sdk_model })
    }

    fn overlay(&self, selected: Option<&str>, remote: Option<&str>) -> Overlay {
        let options = self.options.as_ref();
        let workspace = options.and_then(|o| o.workspace_label.as_deref()).filter(|label| !label.is_empty());
        let destination = match (remote, workspace) {
            (Some(host), Some(ws)) if host != ws && !host.ends_with(&format!(" / {ws}")) => Some(format!("{host} · {ws}")),
            _ => remote.or(workspace).map(str::to_owned),
        };
        let name = destination.as_deref()
            .filter(|label| *label != self.label && !self.label.ends_with(&format!(" · {label}")))
            .map_or_else(|| self.label.clone(), |ws| format!("{} · {ws}", self.label));
        if self.page == Page::ModelId {
            let hint = if self.notice.is_empty() {
                "Exact native ID, unlisted and unverified. No effort is assumed. Enter keeps it; Esc cancels."
            } else { &self.notice };
            return Overlay::input(&format!("New {name} / Native model ID"), MODEL_ID,
                &self.model_draft, hint)
                .native_input().scoped_to(SCOPE);
        }
        if self.page == Page::Path {
            return Overlay::input(&format!("New {name} / Directory"), PATH,
                self.directory.as_ref().and_then(|path| path.to_str()).unwrap_or(""),
                "Enter an existing absolute directory or ~/path. Enter uses it; Esc goes back.").native_input().scoped_to(SCOPE);
        }
        let mut rows = Vec::new();
        let suffix = match self.page {
            Page::Options => {
                rows.push(item(DIRECTORY, "Directory", self.directory.as_ref().map_or_else(
                    || if self.notice.is_empty() { "Reading…".into() } else { "Unavailable".into() },
                    |path| if path.as_os_str().is_empty() { "Workspace default".into() } else { path.display().to_string() })));
                if let Some(choices) = options.and_then(|options| options.prompts.as_ref()) {
                    let label = self.prompt.as_ref().and_then(|name| choices.choices.iter().find(|choice| &choice.name == name))
                        .map_or("None", |choice| choice.label.as_str());
                    rows.push(item("new-prompts", "Start prompt", label));
                }
                if let Some(choices) = options.and_then(|options| options.modes.as_ref()) {
                    let label = self.mode.as_ref().and_then(|name| choices.choices.iter().find(|choice| &choice.name == name))
                        .map_or("Default", |choice| choice.label.as_str());
                    rows.push(item("new-modes", "Launch mode", label));
                }
                let model_label = self.chosen_model().map(|model| model.title.clone())
                    .or_else(|| self.sdk_model.as_ref().map(|sdk| format!("{} · {} · Selection kept", sdk.provider, sdk.model)))
                    .or_else(|| self.model.as_ref().map(|model| format!("{model} · {}",
                        if self.model_unlisted { "Unlisted / unverified" } else { "Selection kept" })))
                    .unwrap_or_else(|| "Native default".into());
                rows.push(item("new-models", "Model", model_label));
                if options.and_then(|o|o.models.as_ref()).is_some_and(|models|models.native_model_input) {
                    rows.push(item("new-model-custom", "Use native model ID…", "Enter an unlisted ID for this runtime"));
                }
                if self.reasoning.is_some() || self.chosen_model().is_some_and(|model| !model.reasoning.is_empty()) {
                    let effort = self.reasoning.as_ref().map_or_else(|| "Native default".into(), |value|
                        self.chosen_model().and_then(|model| model.reasoning.iter().find(|choice| &choice.value == value))
                            .map_or_else(|| format!("{value} · Selection kept"), |choice| choice.title.clone()));
                    rows.push(item("new-efforts", "Effort", effort));
                }
                if let Some(models) = options.and_then(|options| options.models.as_ref()) {
                    match &models.status {
                        NewModelsStatus::Reading => rows.push(item("", "Reading models…", "Native default is available")),
                        NewModelsStatus::Unavailable(why) => rows.push(item("", "Models unavailable", why)),
                        NewModelsStatus::Ready => {}
                    }
                }
                rows.push(item(if options.is_some() { START } else { "" }, format!("Start {}", self.label),
                    if options.is_some() { "New session · Source stays open" } else { "Waiting for an available directory" }));
                if !self.notice.is_empty() { rows.push(item("new-reload", "Reload options", &self.notice)); }
                ""
            }
            Page::Locations => {
                rows.push(item("new-current", "Current directory", "Use the workspace's current default"));
                if let Some(options) = options {
                    for (kind, heading) in [
                        (NewLocationKind::Workspace, "Workspace"),
                        (NewLocationKind::Project, "Projects"),
                        (NewLocationKind::Open, "Open sessions"),
                        (NewLocationKind::Recent, "Recent locations"),
                    ] {
                        let matching: Vec<_> = options.locations.iter().filter(|loc| loc.kind == kind).collect();
                        if !matching.is_empty() {
                            rows.push(item("", heading, ""));
                            for location in matching {
                                rows.push(item(&location_key(&location.directory), &location.label, location.directory.display().to_string()));
                            }
                        }
                    }
                    match &options.locations_status {
                        NewLocationsStatus::Reading => rows.push(item("", "Reading locations…", "")),
                        NewLocationsStatus::Ready if options.locations.is_empty() => rows.push(item("", "No saved locations", "")),
                        NewLocationsStatus::Unavailable(why) => rows.push(item("new-reload", "Locations unavailable · Retry", why)),
                        _ => {}
                    }
                }
                rows.push(item("new-custom", "Choose another folder…", ""));
                " / Directory"
            }
            Page::Prompt | Page::Mode => {
                let choices = options.and_then(|options| if self.page == Page::Prompt { options.prompts.as_ref() } else { options.modes.as_ref() });
                if let Some(choices) = choices {
                    for (index, choice) in choices.choices.iter().enumerate() {
                        rows.push(item(format!("new-choice:{index}").as_str(),
                            &choice.label, choice.refused.as_ref().or(choice.detail.as_ref()).cloned().unwrap_or_default()));
                    }
                    rows.extend(choices.notes.iter().map(|note| item("", note, "")));
                }
                if self.page == Page::Prompt { " / Start prompt" } else { " / Launch mode" }
            }
            Page::Model => " / Model",
            Page::Effort => {
                rows.push(item("new-effort-default", "Native default", "Use this model's effort default"));
                if let Some(model) = self.chosen_model() {
                    rows.extend(model.reasoning.iter().map(|choice| {
                        let description = if choice.title.eq_ignore_ascii_case(&choice.value) { "" } else { choice.value.as_str() };
                        item(&effort_key(&choice.value), &choice.title, description)
                    }));
                }
                " / Effort"
            }
            Page::Path | Page::ModelId => unreachable!(),
        };
        let sep = crate::glyphs::pick(" │ ", " │ ", " | ");
        let kv = |k: &str, v: &str| format!("{k:<9}{sep}{v}");
        let mut detail = self.directory.as_ref()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| kv("Directory", &path.display().to_string()))
            .unwrap_or_else(||if self.options.is_some() { kv("Directory", "Workspace default") }
                else if self.notice.is_empty() { kv("Directory", "Reading…") } else { self.notice.clone() });
        if self.page == Page::Options {
            let mut lines = vec![detail];
            if let Some(m) = self.chosen_model() {
                lines.push(kv("Model", &m.model));
                if let Some(p) = m.provider.as_ref() {
                    lines.push(kv("Provider", p));
                }
            } else {
                lines.push(kv("Model", self.model.as_deref().unwrap_or("Runtime default")));
            }
            lines.push(kv("Effort", self.reasoning.as_deref().unwrap_or("Runtime default")));
            lines.push(kv("Workspace", destination.as_deref().unwrap_or("Current workspace")));
            lines.push(kv("Runtime", &self.label));
            detail = format!("{}\n\nStarts a separate session.\nHistory and draft stay with the source.", lines.join("\n"));
        }
        for row in &mut rows {
            if !row.value.is_empty() {
                row.help = options.and_then(|options| options.locations.iter().find(|location| location_key(&location.directory) == row.value))
                    .map_or_else(|| detail.clone(), |location| format!("Directory: {}", location.directory.display()));
            }
        }
        let title = format!("New {name}{suffix}");
        let mut overlay = Overlay::value_menu(&title, rows).path_descriptions().scoped_to(SCOPE);
        if self.page == Page::Locations {
            let status = options.map_or(&NewLocationsStatus::Reading, |options| &options.locations_status);
            overlay = overlay.with_browser(crate::selector::browser_adapters::locations(
                &name, self.directory.as_deref(), options.map_or(&[], |options| options.locations.as_slice()), status,
            ));
        }
        if self.page == Page::Model {
            let selected_model = self.model_browser_value();
            let catalog = options.and_then(|options| options.models.as_ref());
            let mut view = crate::selector::browser_adapters::new_models(&name, catalog, selected_model.as_deref());
            if options.is_none() {
                view.status = if self.notice.is_empty() { "Reading models…".into() } else { self.notice.clone() };
            }
            if catalog.is_none_or(|models| models.status != NewModelsStatus::Ready) {
                view.empty_message.clone_from(&view.status);
            }
            overlay = overlay.with_browser(view);
        }
        let initial = match self.page {
            Page::Options if options.is_some() => START.into(),
            Page::Locations => "new-current".into(),
            Page::Model => self.model_browser_value().as_deref().map(crate::selector::browser_adapters::new_model_key)
                .unwrap_or_else(|| "new-model-default".into()),
            Page::Effort => self.reasoning.as_deref().map(effort_key).unwrap_or_else(|| "new-effort-default".into()),
            _ => DIRECTORY.into(),
        };
        overlay.select_value(selected.unwrap_or(&initial));
        overlay
    }
}

impl UiLoop {
    fn new_launcher_choices(&self) -> Vec<crate::sidebar::model::Offered> {
        self.sidebar.as_ref().map(|panel| panel.launcher_choices()).unwrap_or_else(|| {
            self.terminals.offers().into_iter().map(|offer| crate::sidebar::model::Offered {
                bracket: self.terminals.offer_bracket(&offer.name), name: offer.name, label: offer.label,
            }).collect()
        })
    }

    fn new_launcher_view(&self) -> crate::selector::browser::BrowserView {
        use crate::selector::browser::{BrowserCategory, BrowserRow, BrowserView};
        let mut categories = Vec::new();
        let manage = self.terminals.runtime_manage();
        let workspace = self.workspace_source_label()
            .or_else(|| manage.as_ref().map(|list|list.machine.clone()).filter(|name|!name.is_empty()))
            .unwrap_or_else(||"Current workspace".into());
        let source = self.active_session().and_then(|id|self.sidebar.as_ref().map(|panel|panel.session_label(&id)))
            .filter(|title|!title.is_empty());
        let summary = source.as_ref().map_or_else(||format!("{workspace} · Review before start"),
            |title|format!("From {title} · Source stays open"));
        let mut rows: Vec<(Option<String>, BrowserRow)> = self.new_launcher_choices().into_iter()
            .filter(|offer| !self.terminals.offer_requires_choices(&offer.name)).map(|offer| {
            let host = self.sidebar.as_ref().and_then(|panel| panel.declared_new_host(&offer.name));
            let category = if offer.bracket.is_some() { String::new() } else { if host.is_some() { "Hosts" } else { "Other" }.into() };
            if !category.is_empty() && !categories.iter().any(|item: &BrowserCategory| item.id == category) {
                categories.push(BrowserCategory { id: category.clone(), label: category.clone() });
            }
            let unavailable = if host.is_some() { None } else { self.terminals.offer_unavailable(&offer.name) };
            let runtime = manage.as_ref().and_then(|list|list.rows.iter().find(|row|row.offers.contains(&offer.name)));
            let stepped = runtime.filter(|row|row.step && unavailable.is_some());
            let badge = self.sidebar.as_ref().and_then(|panel| panel.launcher_badge(&offer.name));
            let dest = host.unwrap_or(&workspace).to_owned();
            let provider = self.terminals.offer_provider(&offer.name);
            let terminal=provider.as_deref().is_some_and(crate::sidebar::model::is_terminal);
            let owner = runtime.map(|row| row.label.as_str()).or(host).or(provider.as_deref()).unwrap_or("Unknown").to_owned();
            let mut facts = vec![("Workspace".into(),dest.clone()),("Runtime".into(),owner.clone())];
            if let Some(runtime) = runtime { facts.push(("Setup".into(),runtime.state.clone())); }
            if terminal {
                facts.push(("Terminal".into(),"Opens a shell in this workspace. No conversation is transferred.".into()));
            } else {
                facts.push(("Conversation".into(),"New session. No messages are copied.".into()));
                facts.push(("Tools and approvals".into(),format!("Runtime settings · {owner}")));
            }
            if let Some(title) = source.as_ref() {
                facts.push(("Return".into(),format!("Your draft stays with {title}. Return from the sidebar.")));
            }
            if let Some(group)=self.new_harness_group.as_ref().and_then(|id|self.sidebar.as_ref()?.group(id)) {
                facts.push(("Group".into(),group.label.clone()));
            }
            let group = offer.bracket.map(|bracket| if unavailable.is_some() { String::new() } else { bracket });
            (group, BrowserRow { id: offer.name.clone(), action: offer.name, label: offer.label, facts,
                primary:"Options".into(),cells:vec![if terminal {"Terminal"} else {"New chat"}.into()],
                description:if terminal {format!("Open a shell · {dest}")}else{format!("New chat · {owner} · {dest}")},
                reason: unavailable.unwrap_or_default(), category, enabled: stepped.is_none(),
                step: stepped.map(|row| row.key.clone()), word: stepped.map(|row| row.state.to_lowercase()).unwrap_or_default(),
                badge, ..Default::default() })
        }).collect();
        rows.sort_by_key(|(_, row)| !row.enabled || !row.reason.is_empty());
        let distinct_groups = rows.iter().map(|(g, _)| g.as_deref()).collect::<std::collections::BTreeSet<_>>().len();
        let mut grouped: Vec<BrowserRow> = Vec::new();
        let mut last: Option<Option<String>> = None;
        for (group, row) in rows {
            if last.as_ref().is_none_or(|last| *last != group) && (distinct_groups > 1 || group.is_some()) {
                let heading = match group.as_deref() {
                    Some("shell") => "Terminal",
                    Some("ai") => "AI Runtimes",
                    Some("more") => "More Runtimes",
                    Some("") => "Setup required",
                    Some(other) => other,
                    None => "Other",
                };
                grouped.push(BrowserRow { id: format!("divider:{}", grouped.len()), label: heading.into(), divider: true, ..Default::default() });
            }
            last = Some(group);
            grouped.push(row);
        }
        let status = match self.terminals.offers_readiness() {
            crate::terminal_source::OfferReadiness::Ready => String::new(),
            crate::terminal_source::OfferReadiness::Loading => "Reading available runtimes…".into(),
            crate::terminal_source::OfferReadiness::Failed(why) => why,
        };
        let context=self.new_harness_group.as_ref().and_then(|id|self.sidebar.as_ref()?.group(id))
            .map(|group| format!("Chat in {}", group.label)).unwrap_or_default();
        let empty_message = if status.is_empty() { "No matching runtimes".into() } else { status.clone() };
        BrowserView { context, summary, categories, rows: grouped, status,
            columns:vec![crate::selector::browser::BrowserColumn{id:"state".into(),label:"Opens".into(),width:14,priority:0}],
            primary_label: "Continue".into(), secondary: manage.map(|_| ("Install…".into(), INSTALL.into())),
            empty_message, ..Default::default() }
    }

    pub(super) fn change_harness(&mut self){
        if !self.making_admitted(|ui| ui.change_harness()){return;}
        let selected=self.active_session();
        let group=selected.and_then(|selected|self.sidebar.as_ref().and_then(|panel|{
            let mut groups=panel.tree().groups.iter().filter(|g|!g.archived&&g.nodes.iter().any(|n|n.session==selected));
            let group=groups.next()?;groups.next().is_none().then(||group.id.clone())
        }));
        self.open_new_launcher();
        if self.overlay.as_ref().is_some_and(|o|o.in_scope(LAUNCHER_SCOPE)){
            self.new_harness_group=group;
            let view=self.new_launcher_view();self.overlay.as_mut().unwrap().replace_browser(view);
        }
    }

    pub(super) fn retain_create_group(&mut self,group:Option<String>){
        if self.creating {self.creating_group=group;}
        else if let Some(review)=self.create_review.as_mut(){review.group=group;}
        else if let Some(step)=self.offer_step.as_mut(){step.group=group;}
        else if let Some(state)=self.new_session.as_mut(){state.group=group;}
    }

    pub(super) fn place_new_harness_chat(&mut self,group:String,session:crate::sidebar::SessionId){
        match self.source.begin_place_created(group,session) {
            Ok(token)=>self.source_actions.push_back(Asked {token,marks:false,memo:None}),
            Err(error)=>self.transcript.show_warning(&format!("Chat created. Use Add to group on its sidebar row. {error}")),
        }
    }

    pub(super) fn place_new(&mut self) {
        let workspace = self.sidebar.as_ref().and_then(crate::sidebar::panel::SidebarPanel::cursor_workspace);
        self.terminals.place_new(workspace.as_deref());
    }

    pub(super) fn open_new_launcher(&mut self) {
        self.place_new();
        self.show_new_launcher();
    }

    pub(super) fn show_new_launcher(&mut self) {
        if self.creating || self.new_session.as_ref().is_some_and(|state| state.submitted) {
            self.transcript.show_status("A new session is already being created");
            return;
        }
        self.new_harness_group=None;
        self.terminals.read_offers();
        self.refresh_offers_with(true);
        let view = self.new_launcher_view();
        self.overlay = Some(Overlay::value_menu("New", Vec::new()).with_browser(view).scoped_to(LAUNCHER_SCOPE));
        self.cancel_closed_new_session();
        self.sides.focus(None);
        self.refocus_sidebar = true;
        self.dirty = true;
    }

    pub(super) fn choose_new_runtime(&mut self, value: &str) {
        if value == INSTALL {
            self.open_runtimes(None);
            return;
        }
        let again = value.to_owned();
        if !self.making_admitted(move |ui| ui.choose_new_runtime(&again)){return;}
        self.refresh_offers_with(true);
        let Some(offer) = self.new_launcher_choices().into_iter().find(|offer| offer.name == value) else {
            self.open_new_launcher();
            self.transcript.show_warning("The selected runtime is no longer offered");
            return;
        };
        let declared = self.sidebar.as_ref().and_then(|panel| panel.declared_new_host(value)).is_some();
        let previous = self.overlay.take();
        if !declared && self.terminals.offer_requires_choices(value) {
            if !self.begin_offer_step(value) {
                self.overlay = previous;
                self.transcript.show_warning("This configuration offer has no available choices");
            }
            if let Some(step)=self.offer_step.as_mut(){step.group=self.new_harness_group.take();}
            return;
        }
        if !declared && self.begin_new_session_options(value) {
            if let Some(state) = self.new_session.as_mut() { state.launcher = previous;state.group=self.new_harness_group.take(); }
            else if self.overlay.is_none() { self.overlay = previous; }
            return;
        }
        let mut overlay = Overlay::value_menu(&format!("New {}", offer.label), vec![crate::selector::Item {
            label: format!("Start {}", offer.label), value: offer.name,
            description: "Use this workspace's launch defaults".into(), ..Default::default()
        }]).scoped_to(LAUNCHER_START_SCOPE);
        if let Some(previous) = previous { overlay.set_parent(previous); }
        self.overlay = Some(overlay);
        self.refocus_sidebar = true;
        self.dirty = true;
    }

    pub(super) fn start_new_launcher_choice(&mut self, value: &str) {
        let again = value.to_owned();
        if !self.making_admitted(move |ui| ui.start_new_launcher_choice(&again)){return;}
        let group=self.new_harness_group.take();
        self.overlay = None;
        if let Some(host) = self.sidebar.as_ref().and_then(|panel| panel.declared_new_host(value)).map(str::to_owned) {
            if let Some(bin) = crate::live::declared_bin(&host) {
                self.pending_root_start = group.map(|group| PendingRootStart {
                    group: Some(group),
                    prompt: None,
                    model: None,
                    reasoning: None,
                });
                self.start_root(bin);
            }
            else { self.open_new_launcher(); self.transcript.show_warning("The selected host is no longer declared"); }
        } else if self.terminals.offers().iter().any(|offer| offer.name == value) {
            self.begin_create(value);
            self.retain_create_group(group);
        } else { self.open_new_launcher(); self.transcript.show_warning("The selected runtime is no longer available"); }
    }

    pub(super) fn begin_new_session_options(&mut self, offer: &str) -> bool {
        match self.terminals.begin_new_session_options(offer, None) {
            Ok(false) => false,
            Err(error) => { self.transcript.show_warning(&format!("New: {error}")); self.dirty = true; true }
            Ok(true) => {
                let label = self.terminals.offers().into_iter().find(|row| row.name == offer).map_or_else(|| offer.to_owned(), |row| row.label);
                self.new_session = Some(NewSession { launcher: None, group:None, offer: offer.into(), label, options: None, directory: None,
                    prompt: None, mode: None, model: None, model_unlisted: false, model_draft: String::new(), sdk_model: None, reasoning: None, page: Page::Options, notice: String::new(), submitted: false, refresh_pending: false });
                self.show_new_session(None);
                true
            }
        }
    }

    fn show_new_session(&mut self, selected: Option<&str>) {
        let remote = if self.workspace_local_roots() { None } else { self.workspace_source_label() };
        if let Some(state) = self.new_session.as_mut() {
            state.refresh_pending = false;
            self.overlay = Some(state.overlay(selected, remote.as_deref()));
            self.sides.focus(None);
            self.refocus_sidebar = true;
            self.dirty = true;
        }
    }

    fn refresh_new_session(&mut self, first: bool) {
        let remote = if self.workspace_local_roots() { None } else { self.workspace_source_label() };
        let (Some(state), Some(overlay)) = (&mut self.new_session, &mut self.overlay) else { return };
        let initial = first && state.page == Page::Options && overlay.selected_value() == DIRECTORY;
        state.refresh_pending = false;
        overlay.refresh_value_menu(state.overlay(None, remote.as_deref()), initial);
        self.dirty = true;
    }

    pub(super) fn poll_new_session_options(&mut self) {
        if self.overlay.as_ref().is_some_and(|overlay| overlay.in_scope(LAUNCHER_SCOPE)) {
            self.refresh_offers();
            let view = self.new_launcher_view();
            if let Some(overlay) = self.overlay.as_mut() {
                if overlay.browser_view() != Some(&view) {
                    overlay.replace_browser(view);
                    self.dirty = true;
                }
            }
        }
        if self.new_session.as_ref().is_none_or(|state| state.submitted) { return; }
        if self.overlay.as_ref().is_none_or(|overlay| !overlay.in_scope(SCOPE)) { self.cancel_closed_new_session(); return; }
        if self.new_session.as_ref().is_some_and(|state| state.refresh_pending && !matches!(state.page, Page::Path | Page::ModelId))
            && self.overlay.as_ref().is_some_and(|overlay| !overlay.detail_open()) {
            self.refresh_new_session(false);
        }
        let Some(result) = self.terminals.poll_new_session_options() else { return; };
        let state = self.new_session.as_mut().expect("new options active");
        let was_ready = state.options.is_some();
        match result.and_then(|mut options| {
            if options.models.as_ref().is_some_and(|models| models.validate().is_err()) {
                options.models = Some(NewModels { status: NewModelsStatus::Unavailable("Invalid model catalog".into()),
                    native_model_input: false, sdk_source_revision: None,
                    choices: vec![], complete: false, source: "Runtime".into() });
            }
            options.validate().map(|()| options)
        }) {
            Ok(options) => {
                if state.options.as_ref().is_none_or(|old| old.token != options.token) {
                    state.prompt = None;
                    if state.mode.as_ref().is_some_and(|name| options.modes.as_ref().is_none_or(|choices|
                        !choices.choices.iter().any(|choice| &choice.name == name))) { state.mode = None; }
                }
                state.directory = Some(options.directory.clone());
                state.options = Some(options);
                state.notice.clear();
            }
            Err(error) => { state.options = None; state.notice = error; }
        }
        let page = state.page;
        if matches!(page, Page::Path | Page::ModelId) || self.overlay.as_ref().is_some_and(Overlay::detail_open) {
            self.new_session.as_mut().expect("active options").refresh_pending=true;
        } else { self.refresh_new_session(!was_ready); }
    }

    fn read_new_directory(&mut self, directory: Option<PathBuf>) {
        let Some(state) = self.new_session.as_mut() else { return; };
        match self.terminals.begin_new_session_options(&state.offer, directory.as_deref()) {
            Ok(true) => {
                state.options = None;
                state.directory = directory;
                state.prompt = None;
                state.notice.clear();
                state.page = Page::Options;
            }
            Ok(false) => { state.options = None; state.notice = "This workspace no longer offers start options".into(); }
            Err(error) => { state.options = None; state.notice = error; state.page = Page::Options; }
        }
        self.show_new_session(None);
    }

    pub(super) fn new_session_back(&mut self) {
        let Some(state) = self.new_session.as_mut() else { return; };
        if state.submitted { return; }
        let selected = match state.page {
            Page::Options => {
                let launcher = state.launcher.take();
                self.new_harness_group=launcher.as_ref().and(state.group.clone());
                self.terminals.cancel_new_session_options();
                self.new_session = None;
                self.overlay = launcher;
                if self.overlay.is_some() { self.sides.focus(None); }
                else { self.focus_sidebar(); }
                self.dirty = true;
                return;
            }
            Page::Path => { state.page = Page::Locations; "new-custom" },
            Page::Prompt => { state.page = Page::Options; "new-prompts" },
            Page::Mode => { state.page = Page::Options; "new-modes" },
            Page::Model => { state.page = Page::Options; "new-models" },
            Page::ModelId => { state.page = Page::Model; "new-model-custom" },
            Page::Effort => { state.page = Page::Options; "new-efforts" },
            Page::Locations => { state.page = Page::Options; DIRECTORY },
        };
        self.show_new_session(Some(selected));
    }

    pub(super) fn new_session_confirm(&mut self, value: &str) {
        let Some(state) = self.new_session.as_mut() else { return; };
        if state.submitted { return; }
        if let Some(path) = value.strip_prefix(PATH).filter(|_| state.page == Page::Path) {
            self.read_new_directory(Some(PathBuf::from(path))); return;
        }
        if let Some(model) = value.strip_prefix(MODEL_ID).filter(|_| state.page == Page::ModelId) {
            state.model_draft = model.to_owned();
            match NewModels::validate_native_model_id(model) {
                Ok(()) => { state.model = Some(model.to_owned()); state.model_unlisted = true; state.sdk_model = None; state.reasoning = None;
                    state.page = Page::Options; state.notice.clear(); },
                Err(reason) => { state.notice = reason; },
            }
            self.show_new_session(None); return;
        }
        match value {
            DIRECTORY => state.page = Page::Locations,
            "new-custom" => state.page = Page::Path,
            "new-prompts" => state.page = Page::Prompt,
            "new-modes" => state.page = Page::Mode,
            "new-models" => state.page = Page::Model,
            "new-model-custom" if matches!(state.page, Page::Options | Page::Model) => {
                    state.model_draft = state.model.clone().unwrap_or_default();
                    state.notice.clear(); state.page = Page::ModelId;
                },
            "new-efforts" if state.reasoning.is_some() || state.chosen_model().is_some_and(|model| !model.reasoning.is_empty()) => state.page = Page::Effort,
            "new-model-default" if state.page == Page::Model => {
                state.model = None; state.model_unlisted = false; state.sdk_model = None; state.reasoning = None; state.page = Page::Options;
            }
            "new-effort-default" if state.page == Page::Effort => { state.reasoning = None; state.page = Page::Options; }
            "new-current" => { self.read_new_directory(None); return; }
            "new-reload" => { let directory = state.directory.clone(); self.read_new_directory(directory); return; }
            START => {
                if state.options.is_none() { return; }
                let selection = match state.selection() {
                    Ok(selection) => selection,
                    Err(reason) => { state.notice = reason; self.show_new_session(None); return; },
                };
                let offer = state.offer.clone();
                let label = state.label.clone();
                let directory = state.directory.clone();
                let group = state.group.clone();
                let again = value.to_owned();
                if !self.bind_admitted() || !self.making_admitted(move |ui| ui.new_session_confirm(&again)) { return; }
                if let Some(bin) = self.local_ox_root_bin(&offer) {
                    let prompt = match selection.prompt.as_deref() {
                        Some(name) => match self.terminals.read_new_session_prompt(&offer, name) {
                            Ok(prompt) => prompt,
                            Err(reason) => {
                                if let Some(state) = self.new_session.as_mut() {
                                    state.notice = reason;
                                    self.show_new_session(None);
                                }
                                return;
                            }
                        },
                        None => None,
                    };
                    let (model, reasoning) = match selection.sdk_model {
                        Some(sdk) => (Some(format!("{}/{}", sdk.provider, sdk.model)), sdk.reasoning),
                        None => (selection.model, selection.reasoning),
                    };
                    self.new_session = None;
                    self.overlay = None;
                    self.terminals.cancel_new_session_options();
                    self.pending_root_start = Some(PendingRootStart { group, prompt, model, reasoning });
                    self.begin_selection(SelectionTarget::New { bin, cwd: directory, launch: None });
                    if self.selection.is_none() {
                        self.pending_root_start = None;
                    }
                    return;
                }
                let (cols, rows) = self.native_size();
                match self.terminals.begin_new_session(&offer, &selection, cols, rows) {
                    Ok(()) => {
                        self.creating_group=self.new_session.as_ref().and_then(|s|s.group.clone());
                        self.new_session.as_mut().expect("active").submitted = true;
                        self.overlay = None;
                        self.creating = true;
                        self.making.push_back(Instant::now());
                        self.transcript.show_status(&format!("Starting {label}…"));
                        self.dirty = true;
                        return;
                    }
                    Err(error) => { let state = self.new_session.as_mut().expect("active"); state.options = None; state.notice = error; }
                }
            }
            _ if value.starts_with("new-location:") => {
                let directory = state.options.as_ref().and_then(|options| options.locations.iter().find(|row| location_key(&row.directory) == value))
                    .map(|row| row.directory.clone());
                if let Some(directory) = directory { self.read_new_directory(Some(directory)); }
                return;
            }
            _ if value.starts_with("new-model:") && state.page == Page::Model => {
                let model = state.options.as_ref().and_then(|options| options.models.as_ref())
                    .filter(|catalog| catalog.status == NewModelsStatus::Ready)
                    .and_then(|catalog| catalog.choices.iter().find(|choice|
                        crate::selector::browser_adapters::new_model_key(&choice.selection_value()) == value)
                        .map(|choice| (choice.clone(), catalog.sdk_source_revision.clone())));
                if let Some((model, revision)) = model {
                    if state.model_browser_value().as_deref() != Some(model.selection_value().as_str()) { state.reasoning = None; }
                    if let Some(provider) = model.sdk_provider {
                        let Some(source_revision) = revision else { return; };
                        state.sdk_model = Some(crate::terminal_source::NewSdkModelSelection {
                            provider, model: model.model, source_revision, reasoning: None });
                        state.model = None;
                    } else { state.model = Some(model.model); state.sdk_model = None; }
                    state.model_unlisted = false; state.page = Page::Options;
                }
            }
            _ if value.starts_with("new-effort:") && state.page == Page::Effort => {
                if let Some(reasoning) = state.chosen_model().and_then(|model| model.reasoning.iter()
                    .find(|choice| effort_key(&choice.value) == value)).map(|choice| choice.value.clone()) {
                    state.reasoning = Some(reasoning); state.page = Page::Options;
                }
            }
            _ if value.starts_with("new-choice:") => {
                let choices = state.options.as_ref().and_then(|options| if state.page == Page::Prompt { options.prompts.as_ref() } else { options.modes.as_ref() });
                let choice = value.trim_start_matches("new-choice:").parse::<usize>().ok()
                    .and_then(|index| choices?.choices.get(index));
                if let Some(choice) = choice {
                    if state.page == Page::Prompt { state.prompt = Some(choice.name.clone()); }
                    else { state.mode = Some(choice.name.clone()); }
                    state.page = Page::Options;
                }
            }
            _ => return,
        }
        self.show_new_session(None);
    }

    pub(super) fn finish_new_session_creation(&mut self, error: Option<&str>) {
        if self.new_session.as_ref().is_none_or(|state| !state.submitted) { return; }
        if let Some(error) = error {
            let state = self.new_session.as_mut().expect("submitted options");
            state.submitted = false;
            state.options = None;
            state.notice = error.into();
            self.show_new_session(Some("new-reload"));
        } else { self.new_session = None; }
    }

    pub(super) fn cancel_closed_new_session(&mut self) {
        if self.new_session.as_ref().is_some_and(|state| !state.submitted) {
            self.new_session = None;
            self.terminals.cancel_new_session_options();
        }
    }
}
