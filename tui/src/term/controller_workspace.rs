use super::*;
use crate::sidebar::sources::{self, View as Arranged};
use crate::workspace_source::{Bundle, Catalog, ChoiceKind, Identity, Provider, Request, Role, TagCatalog, TagEdit, TagRequest};
use std::collections::BTreeMap;

const OPEN: &str = "/workspace-sources";
const REFRESH: &str = "/workspace-sources-refresh";
const CHOOSE: &str = "/workspace-source ";
const FORGET: &str = "/workspace-source-forget ";
const VIEW: &str = "/workspace-sources-view ";
const MACHINE_MOVE: &str = "/workspace-machine-move ";
const TAG: &str = "/workspace-tag ";
const TAG_NEW: &str = "/workspace-tag-new ";
const TAG_RENAME: &str = "/workspace-tag-rename ";
const TAG_FOLD_OTHERS: &str = "/workspace-tag-fold-others ";
const SYNC_TAGS: &str = "/workspace-tags-sync";
const SYNC_PROJECTS: &str = "/workspace-projects-sync";
const WS_NEW: &str = "/workspace-ws-new";
const WS_NEW_INPUT: &str = "/workspace-ws-new ";
const LOCAL_DEVICE: &str = if cfg!(target_os = "macos") { "this Mac" } else { "this computer" };
const WS_RENAME: &str = "/workspace-ws-rename ";
const WS_CLOSE: &str = "/workspace-ws-close ";
const PORT_ASK: &str = "/workspace-port-ask ";
const PORT: &str = "/workspace-port ";
const MACHINES_READ_GAP: std::time::Duration = std::time::Duration::from_secs(10);
const LIST_READ: std::time::Duration = std::time::Duration::from_millis(250);

enum View { Bound(crate::sidebar::WindowView), Root(crate::live::LiveRoot) }

struct Opening {
    choice: String,
    label: String,
    machine: String,
    whole_machine: bool,
    from_list: bool,
    read: bool,
}
impl Opening {
    fn listed(&self, catalog: &Catalog) -> Option<String> {
        let read = || catalog.choices.iter().filter(|row| !row.cached && row.kind == ChoiceKind::Select);
        let on_machine = || read().filter(|row| row.machine.as_ref().is_some_and(|machine| machine.key == self.machine));
        read().find(|row| row.id == self.choice)
            .or_else(|| on_machine().find(|row| row.label == self.label))
            .or_else(|| on_machine().find(|row| row.role == Role::Main).filter(|_| self.whole_machine))
            .map(|row| row.id.clone())
    }
}

#[derive(Default)]
struct Kept {
    label: String,
    memos: BTreeMap<MemoKey, String>,
    tty: std::collections::BTreeSet<String>,
    management: management_controller::Handoff,
    panel: Option<crate::sidebar::panel::SidebarPanel>,
    visible: bool,
    view: Option<View>,
}
#[derive(Default)]
pub(super) struct State {
    pub(super) provider: Option<Box<dyn Provider>>,
    current: Option<Identity>,
    pub(super) pending: Option<Request>,
    expanding: Vec<Request>,
    opening: Option<Opening>,
    pub(super) picker: bool,
    next: u64,
    seen: Option<Catalog>,
    seen_sync: [Option<crate::workspace_source::SyncRow>; 2],
    cursor: Option<String>,
    kept: BTreeMap<String, Kept>,
    pub(super) list: bool,
    quiet_read: Option<std::time::Instant>,
    read_asked: bool,
    watched: (bool, bool),
    listed: Option<std::time::Instant>,
    pub(super) relist: bool,
    from_list: bool,
    landing: Option<Role>,
    port: Option<(String, String)>,
    by_project: bool,
    pub(super) view: Arranged,
    tag_status: String,
    held_choice: Option<(u64, String)>,
    held_opening: Option<Opening>,
    held_adoption: Option<(Request, Bundle)>,
}
impl State {
    pub(super) fn switching(&self) -> bool { self.pending.is_some() || self.opening.is_some() }
    pub(super) fn current_key(&self) -> Option<String> { self.current.as_ref().map(|identity| identity.key.clone()) }
    pub(super) fn cancel(&mut self) {
        if let Some(request) = self.pending.take() {
            if let Some(provider) = self.provider.as_mut() { provider.cancel(&request); }
        }
        self.opening = None;
        self.landing = None;
        self.port = None;
        self.picker = false;
        self.from_list = false;
    }
    pub(super) fn take(source: &mut dyn crate::terminal_source::TerminalSource) -> Self {
        let provider = source.take_workspace_sources();
        let current = provider.as_ref().map(|p| p.catalog()).map(|c| c.current);
        Self { provider, current, list: crate::settings::sidebar_machines(),
            view: Arranged::parse(&crate::settings::sidebar_machines_view()), ..Default::default() }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Painted {
    revision: u64,
    choice: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    then: Option<String>,
}
impl Painted {
    fn of(row: &crate::workspace_source::Choice, revision: u64) -> Self {
        match row.machine.as_ref().filter(|_| row.cached) {
            Some(machine) => Self { revision, choice: machine.key.clone(), then: Some(row.id.clone()) },
            None => Self { revision, choice: row.id.clone(), then: None },
        }
    }
}
fn choice_id(value: &str) -> Option<String> {
    if value == REFRESH { return Some("@refresh".into()); }
    if value == WS_NEW { return Some("@ws-new".into()); }
    if value == SYNC_TAGS { return Some("@sync-tags".into()); }
    if value == SYNC_PROJECTS { return Some("@sync-projects".into()); }
    if let Some(key) = value.strip_prefix(FORGET) { return Some(format!("@forget:{key}")); }
    if let Some(view) = value.strip_prefix(VIEW) { return Some(format!("@view:{view}")); }
    serde_json::from_str::<Painted>(value.strip_prefix(CHOOSE)?).ok().map(|row| row.choice)
}
fn named(value: &str) -> Option<(u64, String, Option<String>)> {
    let (revision, rest) = value.split_once(' ')?;
    let (id, name) = rest.split_once(' ').unwrap_or((rest, ""));
    let name = name.trim();
    Some((revision.parse().ok()?, id.to_owned(), (!name.is_empty()).then(|| name.to_owned())))
}

impl UiLoop {
    pub(super) fn workspace_local_roots(&self) -> bool {
        self.workspace_sources.current.as_ref().map_or(self.workspace_sources.provider.is_none(),|source|source.local_roots)
    }
    pub(super) fn workspace_draft_key(&self, session: SessionKey) -> SessionKey {
        match &self.workspace_sources.current {
            Some(source) => SessionKey::Workspace { context: source.key.clone(), session: Box::new(session) },
            None => session,
        }
    }
    pub(super) fn link_to(&self, session: &crate::sidebar::SessionId) -> Option<String> {
        self.workspace_sources.provider.as_ref()?.link(session, self.terminals.host_pane(session).as_deref())
    }
    pub(super) fn workspace_activity_identity(&self, value:String) -> String {
        self.workspace_sources.current.as_ref().map_or_else(||value.clone(),|context|format!("{}|{value}",context.key))
    }
    pub(super) fn cancel_workspace_selection(&mut self) {
        self.workspace_sources.cancel();
    }
    fn workspace_busy(&self) -> bool {
        self.transcript.streaming || self.selection.is_some() || self.pending_bind.is_some()
            || self.creating || self.resuming.is_some() || !self.making.is_empty()
            || !self.closing_effects.is_empty() || !self.source_actions.is_empty()
            || self.create_review.is_some() || self.create_chooser.is_some()
            || self.create_context_pending.is_some() || self.offer_step.is_some()
            || self.role_child.is_some() || self.management_action_pending()
            || self.frontend.pending.is_some() || self.frontend.prepared.is_some() || self.frontend.pairing.is_some()
            || self.saves.owes_a_reply()
            || !self.source.workspace_switch_ready() || !self.terminals.workspace_switch_ready()
            || self.bound.as_ref().is_some_and(|b| b.submitted.is_some())
    }
    fn workspace_catalog(&self) -> Result<Catalog, String> {
        Ok(self.workspace_sources.provider.as_ref().ok_or("Machine sources are not configured")?.catalog())
    }
    fn paint_workspace_picker(&mut self) {
        let catalog = match self.workspace_catalog() {
            Ok(catalog) => catalog,
            Err(reason) => { self.transcript.show_warning(&reason); self.dirty=true; return; }
        };
        let pending = self.source_pending();
        let mut items = vec![menu_row(&format!("Current: {}", catalog.current.label), "")];
        if !catalog.status.is_empty() { items.push(menu_row(&catalog.status, "")); }
        if pending { items.push(menu_row("Connecting… · Esc cancels", "")); }
        for row in &catalog.choices {
            if row.role == Role::Project { continue; }
            let value = if row.enabled && !pending {
                format!("{CHOOSE}{}", serde_json::to_string(&Painted::of(row, catalog.revision)).expect("bounded choice"))
            } else { String::new() };
            let label = match &row.machine {
                Some(host) if !row.label.starts_with(&format!("{} / ", host.label)) => format!("{} / {}", host.label, row.label),
                _ => row.label.clone(),
            };
            let help=format!("Current  {}\nSelected  {label}\n{}",catalog.current.label,row.detail);
            items.push(Item { label:format!("{}{label}", "  ".repeat(usize::from(row.depth))),help,
                value, description:row.detail.clone(), search:format!("{label} {}",row.detail), ..Default::default() });
        }
        if !pending {
            if self.workspace_sources.provider.as_ref().is_some_and(|provider| provider.supports_workspaces()) {
                items.push(Item {
                    label: "+ New workspace…".into(),
                    value: WS_NEW.into(),
                    description: format!("Create a Workspace on {LOCAL_DEVICE}"),
                    search: "new workspace create".into(),
                    ..Default::default()
                });
            }
            items.push(menu_row("Refresh machines", REFRESH));
            items.extend(self.sync_item(false));
            items.extend(self.sync_item(true));
            items.extend(self.arrange_items("Arrange by "));
            for (key, kept) in &self.workspace_sources.kept {
                let label = if kept.label.is_empty() { key.as_str() } else { kept.label.as_str() };
                items.push(Item { label:format!("Forget {label} view"), value:format!("{FORGET}{key}"),
                    search:format!("forget {label}"),
                    tone:crate::selector::ItemTone::Caution, ..Default::default() });
            }
        }
        let selected = self.workspace_sources.cursor.take();
        if self.workspace_sources.picker && self.overlay.as_ref().is_some_and(|o| o.title == "Machines") {
            if let Some(overlay) = self.overlay.as_mut() { overlay.replace_value_items(items, selected.as_deref(), choice_id); }
        } else {
            let mut overlay = Overlay::value_menu("Machines", Vec::new());
            overlay.replace_value_items(items, selected.as_deref(), choice_id);
            self.overlay = Some(overlay);
        }
        self.workspace_sources.picker = true;
        self.workspace_sources.seen = Some(catalog);
        self.workspace_sources.seen_sync = self.sync_rows();
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }
    fn arrange_items(&self, lead: &str) -> Vec<Item> {
        let projects = self.workspace_projects().is_some();
        let tags = self.workspace_tags().is_some();
        [(Arranged::Machine, true, "each machine and what is on it"), (Arranged::Project, projects, "work under the project its folder is in"),
            (Arranged::Tag, tags, "work under the tags of its workspace")].into_iter().filter(|(_, listed, _)| *listed)
            .map(|(view, _, what)| Item { label: format!("{lead}{}", if lead.is_empty() { view.title() } else { view.name() }), value: format!("{VIEW}{}", view.name()),
                description: if self.workspace_sources.view == view { format!("{what} · shown now") } else { what.into() },
                search: format!("arrange {}", view.name()), ..Default::default() }).collect()
    }
    fn arrange_menu(&mut self) {
        self.overlay = Some(Overlay::value_menu("Arrange the sidebar", self.arrange_items("")));
        self.workspace_sources.picker = false;
        self.menu_object = None;
        self.sides.focus(None);
    }
    pub(super) fn workspace_source_command(&mut self, command: &str) -> bool {
        if command == OPEN || command == REFRESH {
            if !self.source_pending() {
                let result = self.workspace_sources.provider.as_mut().ok_or_else(|| "Machine sources are not configured".to_owned())
                    .and_then(|provider| provider.refresh());
                if let Err(reason) = result { self.transcript.show_warning(&reason); }
            }
            self.paint_workspace_picker();
            return true;
        }
        if let Some(view) = command.strip_prefix(VIEW) {
            self.set_sources_view(Arranged::parse(view));
            if self.workspace_sources.picker { self.paint_workspace_picker(); } else { self.refocus_sidebar = true; }
            return true;
        }
        if let Some(rest) = command.strip_prefix(MACHINE_MOVE) {
            if let Some((dir, choice)) = rest.split_once(' ') {
                self.move_workspace_machine(choice, dir == "up");
            }
            self.refocus_sidebar = true;
            return true;
        }
        if command == SYNC_TAGS || command == SYNC_PROJECTS {
            let running = self.sync_rows()[usize::from(command == SYNC_PROJECTS)].as_ref().is_some_and(|row| row.running);
            if !running {
                let result = self.workspace_sources.provider.as_mut().ok_or_else(|| "Machine sources are not configured".to_owned())
                    .and_then(|provider| if command == SYNC_TAGS { provider.sync_tags() } else { provider.sync_projects() });
                if let Err(reason) = result { self.transcript.show_warning(&reason); }
            }
            self.workspace_sources.relist = true;
            if self.workspace_sources.picker {
                self.workspace_sources.cursor = choice_id(command);
                self.paint_workspace_picker();
            } else { self.refocus_sidebar = true; }
            self.dirty = true;
            return true;
        }
        if let Some(key) = command.strip_prefix(FORGET) { self.forget_kept_view(key); return true; }
        if self.workspace_manage_command(command) { return true; }
        if self.workspace_tag_command(command) { return true; }
        let Some(value) = command.strip_prefix(CHOOSE) else { return false; };
        let result = serde_json::from_str::<Painted>(value).map_err(|_| "Machine choice is invalid".to_owned())
            .and_then(|row| match row.then {
                Some(choice) => {
                    let label = self.workspace_catalog()?.choices.into_iter().find(|known| known.id == choice).map_or_else(String::new, |known| known.label);
                    self.open_last_known(Opening { choice, label, machine: row.choice, whole_machine: false, from_list: false, read: false })
                }
                None => self.choose_workspace_source(row.revision, &row.choice),
            });
        if let Err(reason) = result { self.transcript.show_warning(&reason); }
        self.paint_workspace_picker();
        true
    }
    fn open_port(&mut self, machine: &str, port: &str) {
        let Ok(number) = port.parse::<u16>() else {
            self.transcript.show_warning("A port is a number, such as 3000");
            return;
        };
        let again = (machine.to_owned(), port.to_owned());
        if !self.workspace_local_roots() {
            let back = self.workspace_catalog().and_then(|catalog| {
                let here = catalog.choices.iter().find(|choice| choice.role == Role::Main && choice.machine.is_none())
                    .map(|choice| choice.id.clone()).ok_or("This computer is not among the machines")?;
                self.choose_workspace_source(catalog.revision, &here)
            });
            match back {
                Ok(()) => self.workspace_sources.port = Some(again),
                Err(reason) => self.transcript.show_warning(&reason),
            }
            return;
        }
        if !self.bind_admitted() || !self.making_admitted(move |ui| ui.open_port(&again.0, &again.1)) { return; }
        let (cols, rows) = self.native_size();
        self.place_new();
        match self.terminals.begin_open_port(machine, number, cols, rows) {
            Ok(()) => {
                self.creating = true;
                self.making.push_back(std::time::Instant::now());
                self.transcript.show_status(&format!("Opening port {number} of {machine}…"));
            }
            Err(error) => self.transcript.show_warning(&error),
        }
    }
    fn workspace_manage_command(&mut self, command: &str) -> bool {
        if let Some(machine) = command.strip_prefix(PORT_ASK) {
            self.ask_tag_name(&format!("Open a port of {machine}"), &format!("{PORT}{machine} "), "3000",
                "It opens on this computer under the same number until its terminal is closed");
            self.dirty = true;
            return true;
        }
        if let Some((machine, port)) = command.strip_prefix(PORT).and_then(|rest| rest.rsplit_once(' ')) {
            self.open_port(machine, port);
            self.dirty = true;
            return true;
        }
        if command == WS_NEW {
            self.ask_tag_name("New workspace", WS_NEW_INPUT, "", &format!("Enter a name for the new Workspace on {LOCAL_DEVICE}"));
            self.dirty = true;
            return true;
        }
        if let Some(title) = command.strip_prefix(WS_NEW_INPUT) {
            let title = title.trim();
            if title.is_empty() {
                self.transcript.show_warning("Enter a Workspace name");
            } else {
                let result = self.workspace_sources.provider.as_mut()
                    .ok_or_else(|| "Machine sources are not configured".to_owned())
                    .and_then(|provider| provider.create_workspace(title, None, None));
                match result {
                    Ok(()) => self.transcript.show_status(&format!("Workspace {title} created")),
                    Err(reason) => self.transcript.show_warning(&reason),
                }
                self.workspace_sources.relist = true;
            }
            self.refocus_sidebar = true;
            self.dirty = true;
            return true;
        }
        if let Some(rest) = command.strip_prefix(WS_RENAME) {
            if let Some((choice, title)) = rest.split_once(' ') {
                let title = title.trim();
                if title.is_empty() {
                    self.transcript.show_warning("Enter a Workspace name");
                } else {
                    let result = self.workspace_sources.provider.as_mut()
                        .ok_or_else(|| "Machine sources are not configured".to_owned())
                        .and_then(|provider| provider.rename_workspace(choice, title));
                    match result {
                        Ok(()) => self.transcript.show_status(&format!("Workspace renamed to {title}")),
                        Err(reason) => self.transcript.show_warning(&reason),
                    }
                    self.workspace_sources.relist = true;
                }
                self.refocus_sidebar = true;
            } else {
                let current_label = self.workspace_catalog().ok()
                    .and_then(|catalog| catalog.choices.into_iter().find(|row| row.id == rest).map(|row| row.label))
                    .unwrap_or_default();
                self.ask_tag_name("Rename workspace", &format!("{WS_RENAME}{rest} "), &current_label, "Enter the Workspace's new name");
            }
            self.dirty = true;
            return true;
        }
        if let Some(choice) = command.strip_prefix(WS_CLOSE) {
            let result = self.workspace_sources.provider.as_mut()
                .ok_or_else(|| "Machine sources are not configured".to_owned())
                .and_then(|provider| provider.close_workspace(choice));
            match result {
                Ok(()) => self.transcript.show_status("Workspace closed"),
                Err(reason) => self.transcript.show_warning(&reason),
            }
            self.workspace_sources.relist = true;
            self.refocus_sidebar = true;
            self.dirty = true;
            return true;
        }
        false
    }
    fn workspace_tags(&self) -> Option<TagCatalog> {
        self.workspace_sources.provider.as_ref().and_then(|provider| provider.tags())
    }
    fn workspace_projects(&self) -> Option<TagCatalog> {
        self.workspace_sources.provider.as_ref().and_then(|provider| provider.projects())
    }
    fn workspace_tag_command(&mut self, command: &str) -> bool {
        if let Some(value) = command.strip_prefix(TAG) {
            match serde_json::from_str::<TagRequest>(value) {
                Ok(request) => self.workspace_tag_edit(request),
                Err(_) => self.transcript.show_warning("Workspace tag edit is invalid"),
            }
        } else if let Some(value) = command.strip_prefix(TAG_NEW) {
            match named(value) {
                Some((revision, choice, Some(label))) =>
                    self.workspace_tag_edit(TagRequest { revision, edit: TagEdit::Create { label, choice } }),
                Some((revision, choice, None)) => self.ask_tag_name("New tag", &format!("{TAG_NEW}{revision} {choice} "), "",
                    "a name for the new tag · Enter tags this workspace with it"),
                None => self.transcript.show_warning("Workspace tag edit is invalid"),
            }
        } else if let Some(value) = command.strip_prefix(TAG_RENAME) {
            match named(value) {
                Some((revision, tag, Some(label))) =>
                    self.workspace_tag_edit(TagRequest { revision, edit: TagEdit::Rename { tag, label } }),
                Some((revision, tag, None)) => {
                    let label = self.workspace_tags().and_then(|tags| tags.tags.into_iter().find(|known| known.id == tag))
                        .map(|known| known.label).unwrap_or_default();
                    self.ask_tag_name("Rename tag", &format!("{TAG_RENAME}{revision} {tag} "), &label, "the tag's new name");
                }
                None => self.transcript.show_warning("Workspace tag edit is invalid"),
            }
        } else if let Some(tag) = command.strip_prefix(TAG_FOLD_OTHERS) {
            if let Some(panel) = self.sidebar.as_mut() { panel.fold_other_tags(&mut self.sides, tag); }
            self.refocus_sidebar = true;
        } else {
            return false;
        }
        self.dirty = true;
        true
    }
    fn ask_tag_name(&mut self, title: &str, prefix: &str, text: &str, hint: &str) {
        self.overlay = Some(Overlay::input(title, prefix, text, hint));
        self.workspace_sources.picker = false;
        self.menu_object = None;
        self.sides.focus(None);
    }
    fn workspace_tag_edit(&mut self, request: TagRequest) {
        let result = self.workspace_sources.provider.as_mut()
            .ok_or_else(|| "Machine sources are not configured".to_owned()).and_then(|provider| provider.tag(request));
        match result {
            Ok(()) => self.transcript.show_status("Saving workspace tags…"),
            Err(reason) => self.transcript.show_warning(&reason),
        }
        self.workspace_sources.relist = true;
        self.refocus_sidebar = true;
    }
    fn workspace_menu(&mut self, choice: &str) {
        let tags = self.workspace_tags();
        let supports_ws = self.workspace_sources.provider.as_ref().is_some_and(|provider| provider.supports_workspaces());
        if tags.is_none() && !supports_ws {
            self.workspace_source_command(OPEN);
            return;
        }
        let catalog = self.workspace_catalog().ok();
        let row = catalog.as_ref().and_then(|catalog| catalog.choices.iter().find(|row| row.id == choice && row.kind == ChoiceKind::Select));
        let title = row.map(|row| row.label.clone())
            .or_else(|| tags.as_ref().and_then(|tags| tags.tags.iter().flat_map(|tag| &tag.members).find(|member| member.key == choice).map(|member| member.label.clone())))
            .unwrap_or_else(|| "Workspace".into());
        let mut items = Vec::new();
        if let (Some(row), Some(catalog)) = (row, catalog.as_ref()) {
            let shown = matches!(row.role, Role::Workspace(_)) && sources::on_screen(catalog).is_some_and(|current| current.machine == row.machine);
            if row.enabled && row.id != catalog.current.key && !shown && !self.source_pending() {
                let painted = serde_json::to_string(&Painted::of(row, catalog.revision)).expect("bounded choice");
                items.push(menu_row("Open", &format!("{CHOOSE}{painted}")));
            }
        }
        if supports_ws {
            items.push(menu_row("+ New workspace…", WS_NEW));
            if choice.starts_with("local:ws:") {
                items.push(menu_row("Rename workspace…", &format!("{WS_RENAME}{choice}")));
                items.push(Item {
                    label: "Close empty workspace".into(),
                    value: format!("{WS_CLOSE}{choice}"),
                    description: "Only closes if no tabs remain".into(),
                    search: "close workspace".into(),
                    tone: crate::selector::ItemTone::Caution,
                    ..Default::default()
                });
            }
        }
        items.extend(self.tag_items(choice));
        items.push(menu_row("Machines…", OPEN));
        self.overlay = Some(Overlay::value_menu(&title, items));
        self.workspace_sources.picker = false;
        self.menu_object = None;
        self.sides.focus(None);
    }
    fn tag_items(&self, choice: &str) -> Vec<Item> {
        let mut items = Vec::new();
        let Some(tags) = self.workspace_tags() else { return items; };
        let taggable = tags.taggable.iter().any(|id| id == choice);
        let mut order: Vec<_> = tags.tags.iter().collect();
        order.sort_by(|a, b| (a.label.to_lowercase(), &a.id).cmp(&(b.label.to_lowercase(), &b.id)));
        let edit = |edit| format!("{TAG}{}", serde_json::to_string(&TagRequest { revision: tags.revision, edit }).expect("bounded edit"));
        for tag in order {
            let toggle = edit(TagEdit::Toggle { tag: tag.id.clone(), choice: choice.to_owned() });
            if tag.members.iter().any(|known| known.key == choice) {
                items.push(Item { label: format!("Remove from {}", tag.label), value: toggle,
                    description: "the workspace stays where it is".into(), search: format!("tag {}", tag.label), ..Default::default() });
            } else if taggable {
                items.push(Item { label: format!("Add to {}", tag.label), value: toggle,
                    description: format!("{} in it now", tag.members.len()), search: format!("tag {}", tag.label), ..Default::default() });
            }
        }
        if taggable { items.push(menu_row("New tag…", &format!("{TAG_NEW}{} {choice}", tags.revision))); }
        items
    }
    fn sync_rows(&self) -> [Option<crate::workspace_source::SyncRow>; 2] {
        let row = |projects| self.workspace_sources.provider.as_ref().and_then(|provider| provider.sync_row(projects));
        [row(false), row(true)]
    }
    fn sync_item(&self, projects: bool) -> Option<Item> {
        let row = self.sync_rows()[usize::from(projects)].clone()?;
        let name = if projects { "projects" } else { "tags" };
        let command = if projects { SYNC_PROJECTS } else { SYNC_TAGS };
        Some(if row.running {
            Item { label: format!("Syncing {name}… {}", row.words), help: row.words, value: command.to_owned(), search: format!("sync {name}"), ..Default::default() }
        } else {
            let value = if row.pressable { command } else { "" };
            Item { label: format!("Sync {name}"), value: value.to_owned(), help: row.words.clone(), description: row.words, search: format!("sync {name}"), ..Default::default() }
        })
    }
    fn tag_menu(&mut self, id: &str) {
        let fold_others = menu_row("Fold others", &format!("{TAG_FOLD_OTHERS}{id}"));
        let by_project = self.workspace_sources.view == Arranged::Project;
        let sync = self.sync_item(by_project);
        let (title, mut items) = if matches!(id, sources::UNTAGGED | sources::IDLE) {
            (if id == sources::IDLE { "Nothing open" } else if by_project { "No project" } else { "Untagged" }.to_owned(),
                vec![fold_others, menu_row("Machines…", OPEN)])
        } else if sources::is_project_heading(id) {
            let label = self.workspace_projects()
                .and_then(|projects| projects.tags.into_iter().find(|project| project.id == id).map(|project| project.label))
                .unwrap_or_else(|| "Project".to_owned());
            (label, vec![fold_others, menu_row("Machines…", OPEN)])
        } else {
            let tags = match self.workspace_tags() {
                Some(tags) => tags,
                None => { self.workspace_source_command(OPEN); return; }
            };
            let Some(tag) = tags.tags.iter().find(|tag| tag.id == id) else {
                self.transcript.show_warning("That tag is no longer listed");
                return;
            };
            let archive = serde_json::to_string(&TagRequest { revision: tags.revision, edit: TagEdit::Archive { tag: id.to_owned() } })
                .expect("bounded edit");
            (tag.label.clone(), vec![menu_row("Rename…", &format!("{TAG_RENAME}{} {id}", tags.revision)), fold_others,
                Item { label: "Archive tag".into(), value: format!("{TAG}{archive}"), description: "the tag goes; its workspaces stay".into(),
                    search: "archive tag".into(), tone: crate::selector::ItemTone::Caution, ..Default::default() },
                menu_row("Machines…", OPEN)])
        };
        if let Some(sync) = sync { items.insert(items.len() - 1, sync); }
        self.overlay = Some(Overlay::value_menu(&title, items));
        self.workspace_sources.picker = false;
        self.menu_object = None;
        self.sides.focus(None);
    }
    fn move_workspace_machine(&mut self, choice: &str, up: bool) {
        let result = self.workspace_sources.provider.as_mut()
            .ok_or_else(|| "Machine sources are not configured".to_owned())
            .and_then(|provider| provider.move_machine(choice, up));
        if let Err(reason) = result { self.transcript.show_warning(&reason); }
        self.workspace_sources.relist = true;
        self.dirty = true;
    }
    fn machine_menu(&mut self, choice: &str) {
        let Ok(catalog) = self.workspace_catalog() else { self.workspace_source_command(OPEN); return; };
        let Some(row) = catalog.choices.iter().find(|row| row.id == choice && row.kind == ChoiceKind::Expand) else {
            self.workspace_source_command(OPEN);
            return;
        };
        let offline = row.presence == Some(crate::workspace_source::Presence::Offline) || (row.presence.is_none() && !row.enabled);
        let peers: Vec<&str> = catalog.choices.iter()
            .filter(|candidate| candidate.depth == 0 && candidate.kind == ChoiceKind::Expand)
            .filter(|candidate| (candidate.presence == Some(crate::workspace_source::Presence::Offline) || (candidate.presence.is_none() && !candidate.enabled)) == offline)
            .map(|candidate| candidate.id.as_str())
            .collect();
        let idx = peers.iter().position(|id| *id == choice);
        let mut items = Vec::new();
        if idx.is_some_and(|at| at > 0) {
            items.push(Item { label: "Move up".into(), value: format!("{MACHINE_MOVE}up {choice}"),
                description: "⇧↑".into(), search: "move up order".into(), ..Default::default() });
        }
        if idx.is_some_and(|at| at + 1 < peers.len()) {
            items.push(Item { label: "Move down".into(), value: format!("{MACHINE_MOVE}down {choice}"),
                description: "⇧↓".into(), search: "move down order".into(), ..Default::default() });
        }
        if !offline {
            items.push(Item { label: "Open a port…".into(), value: format!("{PORT_ASK}{}", row.label),
                description: "on this computer, under the same number".into(), search: "open port tunnel".into(), ..Default::default() });
        }
        if let Some(host) = sources::main_host(&catalog, choice) { items.extend(self.tag_items(&host.id)); }
        items.push(menu_row("Machines…", OPEN));
        self.overlay = Some(Overlay::value_menu(&row.label, items));
        self.workspace_sources.picker = false;
        self.menu_object = None;
        self.sides.focus(None);
    }
    fn forget_kept_view(&mut self, key: &str) {
        let Some(kept) = self.workspace_sources.kept.get(key) else {
            self.transcript.show_warning("That view is no longer kept");
            self.paint_workspace_picker();
            return;
        };
        let label = if kept.label.is_empty() { key.to_owned() } else { kept.label.clone() };
        if kept.management.uncertain() {
            self.transcript.show_warning(&format!("{label} holds an action whose outcome is unknown; open it to settle that first"));
            self.paint_workspace_picker();
            return;
        }
        self.workspace_sources.kept.remove(key);
        self.transcript.show_status(&format!("{label} view forgotten"));
        self.paint_workspace_picker();
    }
    fn choose_workspace_source(&mut self, revision: u64, choice: &str) -> Result<(), String> {
        let catalog = self.workspace_catalog()?;
        let row = catalog.choice(choice)?;
        let expand = row.kind == ChoiceKind::Expand;
        if expand {
            if self.workspace_sources.expanding.iter().any(|read| read.choice == choice) { return Err("This machine's profiles are still being read".to_owned()); }
        } else if self.workspace_sources.pending.is_some() || self.workspace_busy() {
            self.workspace_sources.held_choice = Some((revision, choice.to_owned()));
            self.transcript.show_status("Machine change held · it happens when the pending work finishes");
            self.dirty = true;
            return Ok(());
        }
        let next = self.workspace_sources.next.checked_add(1).ok_or("Workspace selection capacity reached")?;
        let request = Request { token:next, revision, choice:choice.to_owned() };
        self.workspace_sources.provider.as_mut().ok_or("Machine sources are not configured")?.choose(request.clone())?;
        self.workspace_sources.next = next;
        if expand {
            self.workspace_sources.expanding.push(request);
        } else {
            self.workspace_sources.pending = Some(request);
            self.workspace_sources.opening = None;
            self.workspace_sources.landing = Some(row.role.clone());
        }
        self.workspace_sources.cursor = Some(choice.to_owned());
        self.workspace_sources.relist = true;
        Ok(())
    }
    fn open_last_known(&mut self, opening: Opening) -> Result<(), String> {
        if self.workspace_sources.pending.is_some() || self.workspace_busy() {
            self.workspace_sources.held_opening = Some(opening);
            return Ok(());
        }
        self.workspace_sources.opening = Some(opening);
        self.advance_opening();
        self.workspace_sources.relist = true;
        Ok(())
    }
    fn advance_opening(&mut self) {
        let Some(mut opening) = self.workspace_sources.opening.take() else { return; };
        let catalog = match self.workspace_catalog() {
            Ok(catalog) => catalog,
            Err(reason) => { self.transcript.show_warning(&reason); return; }
        };
        if let Some(row) = opening.listed(&catalog) {
            if row != catalog.current.key {
                match self.choose_workspace_source(catalog.revision, &row) {
                    Ok(()) => self.workspace_sources.from_list = opening.from_list,
                    Err(reason) => self.transcript.show_warning(&reason),
                }
            }
            return;
        }
        if !self.workspace_sources.expanding.iter().any(|request| request.choice == opening.machine) {
            if opening.read {
                self.transcript.show_warning("That workspace is not on its machine now");
                return;
            }
            if let Err(reason) = self.choose_workspace_source(catalog.revision, &opening.machine) {
                self.transcript.show_warning(&reason);
                return;
            }
        }
        opening.read = true;
        self.workspace_sources.opening = Some(opening);
    }
    pub(super) fn sidebar_source_request(&mut self, request: crate::sidebar::panel::Request) {
        use crate::sidebar::panel::Request as Asked;
        match request {
            Asked::Source { revision, choice } => match self.choose_workspace_source(revision, &choice) {
                Ok(()) => if self.workspace_sources.pending.as_ref().is_some_and(|pending| pending.choice == choice) {
                    self.workspace_sources.from_list = true;
                },
                Err(reason) => self.transcript.show_warning(&reason),
            },
            Asked::OpenLastKnown { choice, label, machine, whole_machine } =>
                if let Err(reason) = self.open_last_known(Opening { choice, label, machine, whole_machine, from_list: true, read: false }) {
                    self.transcript.show_warning(&reason);
                },
            Asked::Machines => {
                self.workspace_source_command(OPEN);
                self.refocus_sidebar = true;
            }
            Asked::CancelSource => self.cancel_pending_source(),
            Asked::SourcesView => {
                let tags = self.workspace_tags().is_some();
                let projects = self.workspace_projects().is_some();
                self.set_sources_view(self.workspace_sources.view.next(tags, projects));
            }
            Asked::Arrange => { self.arrange_menu(); self.refocus_sidebar = true; }
            Asked::WorkspaceMenu { choice } => { self.workspace_menu(&choice); self.refocus_sidebar = true; }
            Asked::TagMenu { tag } => { self.tag_menu(&tag); self.refocus_sidebar = true; }
            Asked::MachineMenu { choice } => { self.machine_menu(&choice); self.refocus_sidebar = true; }
            Asked::MoveMachine { choice, up } => { self.move_workspace_machine(&choice, up); }
            _ => {}
        }
        self.workspace_sources.relist = true;
        self.dirty = true;
    }
    pub(super) fn set_sources_view(&mut self, view: Arranged) {
        if let Err(reason) = crate::settings::set_sidebar_machines_view(view.name()) { self.transcript.show_warning(&reason); }
        self.workspace_sources.view = view;
        self.workspace_sources.relist = true;
        self.transcript.show_status(&format!("{} · v changes the arrangement", view.title()));
        self.dirty = true;
    }
    fn land_on_source(&mut self) {
        match self.workspace_sources.landing.take() {
            Some(Role::Workspace(workspace)) => if let Some(panel) = self.sidebar.as_mut() { panel.cursor_to_workspace(&mut self.sides, &workspace); },
            Some(Role::Project) => self.show_new_launcher(),
            _ => {}
        }
        if let Some((machine, port)) = self.workspace_sources.port.take().filter(|_| self.workspace_local_roots()) {
            self.held_makes.push_back(Box::new(move |ui| ui.open_port(&machine, &port)));
        }
    }
    pub(super) fn cancel_pending_source(&mut self) {
        if !self.source_pending() { return; }
        self.cancel_workspace_selection();
        self.workspace_sources.relist = true;
        self.transcript.show_status("Switch cancelled · the workspace on screen stays");
        self.dirty = true;
    }
    pub(super) fn source_pending(&self) -> bool { self.workspace_sources.pending.is_some() || self.workspace_sources.opening.is_some() }
    pub(super) fn workspace_source_label(&self) -> Option<String> {
        self.workspace_sources.current.as_ref().map(|current| current.label.clone())
    }
    pub(super) fn leader_source(&mut self) {
        if self.workspace_sources.provider.is_none() {
            self.transcript.show_status("Machine sources are not configured");
            return;
        }
        if self.sidebar_out_of_sight() { self.toggle_fold(); }
        self.workspace_sources.relist = true;
        self.list_workspace_sources();
        let (sides, transcript) = (&mut self.sides, &mut self.transcript);
        if self.sidebar.as_mut().is_some_and(|panel| !panel.is_folded() && panel.cursor_to_source(sides, transcript)) {
            self.focus_sidebar();
        } else {
            self.workspace_source_command(OPEN);
        }
    }
    fn list_workspace_sources(&mut self) {
        let shown = self.sidebar.as_ref().is_some_and(|panel| !panel.is_folded()) && self.outer_focus != Some(false);
        let on = shown && self.sidebar.as_ref().is_some_and(|panel| self.sides.focused() == Some(panel.slice()));
        let state = &mut self.workspace_sources;
        if (shown && !state.watched.0) || (on && !state.watched.1) { state.read_asked = true; }
        state.watched = (shown, on);
        let asked = state.list && state.pending.is_none() && std::mem::take(&mut state.read_asked);
        if state.list && state.pending.is_none() && state.quiet_read.is_none_or(|at| asked && at.elapsed() >= MACHINES_READ_GAP) {
            if let Some(provider) = state.provider.as_mut() {
                state.quiet_read = Some(std::time::Instant::now());
                let _ = provider.refresh_quiet();
            }
        }
        if !state.relist && state.listed.is_some_and(|at| at.elapsed() < LIST_READ) { return; }
        state.relist = false;
        state.listed = Some(std::time::Instant::now());
        let catalog = if state.list { self.workspace_catalog().ok() } else { None };
        let (tags, words) = match self.workspace_tags() {
            _ if catalog.is_none() => (None, String::new()),
            Some(tags) => { let words = tags.status.clone(); (Some(tags), words) }
            None => (None, String::new()),
        };
        if words != self.workspace_sources.tag_status {
            if !words.is_empty() { self.transcript.show_warning(&words); }
            self.workspace_sources.tag_status = words;
        }
        let by_project = catalog.is_some() && self.workspace_sources.view == Arranged::Project;
        if by_project && !self.workspace_sources.by_project {
            if let Some(provider) = self.workspace_sources.provider.as_mut() { provider.read_projects(); }
        }
        self.workspace_sources.by_project = by_project;
        let projects = if catalog.is_some() { self.workspace_projects() } else { None };
        let pending =self.workspace_sources.pending.as_ref().map(|r| r.choice.clone())
            .or_else(|| self.workspace_sources.opening.as_ref().map(|opening| opening.choice.clone()));
        let view = self.workspace_sources.view;
        if let Some(panel) = self.sidebar.as_mut() {
            panel.set_machines_view(&mut self.sides, view);
            panel.set_tags(&mut self.sides, tags);
            panel.set_projects(&mut self.sides, projects);
            panel.set_sources(&mut self.sides, catalog, pending);
        }
    }
    pub(super) fn poll_workspace_sources(&mut self) {
        if !self.workspace_busy() {
            if let Some((request, bundle)) = self.workspace_sources.held_adoption.take() {
                if let Err((reason, bundle)) = self.adopt_workspace_source(&request, bundle) {
                    if let Some(provider) = self.workspace_sources.provider.as_mut() {
                        provider.discarded(&request, bundle);
                        provider.cancel(&request);
                    }
                    self.transcript.show_warning(&reason);
                }
                self.dirty = true;
            } else if self.workspace_sources.pending.is_none() {
                if let Some((revision, choice)) = self.workspace_sources.held_choice.take() {
                    if let Err(reason) = self.choose_workspace_source(revision, &choice) { self.transcript.show_warning(&reason); }
                    self.dirty = true;
                } else if let Some(opening) = self.workspace_sources.held_opening.take() {
                    if let Err(reason) = self.open_last_known(opening) { self.transcript.show_warning(&reason); }
                    self.dirty = true;
                }
            }
        }
        for _ in 0..8 {
            let Some(completion) = self.workspace_sources.provider.as_mut().and_then(|p| p.poll()) else { break; };
            if let Some(at) = self.workspace_sources.expanding.iter().position(|read| read == &completion.request) {
                self.workspace_sources.expanding.remove(at);
                let read = completion.result.is_ok();
                match completion.result {
                    Ok(None) => {},
                    Ok(Some(bundle)) => if let Some(provider)=self.workspace_sources.provider.as_mut() { provider.discarded(&completion.request,bundle); },
                    Err(reason) => self.transcript.show_warning(&reason),
                }
                if !read && self.workspace_sources.opening.as_ref().is_some_and(|opening| opening.machine == completion.request.choice) {
                    self.workspace_sources.opening = None;
                }
                self.advance_opening();
                if self.workspace_sources.picker { self.paint_workspace_picker(); }
                self.workspace_sources.relist = true;
                self.dirty = true;
                continue;
            }
            if self.workspace_sources.pending.as_ref() != Some(&completion.request) {
                if let Ok(Some(bundle))=completion.result {
                    if let Some(provider)=self.workspace_sources.provider.as_mut() { provider.discarded(&completion.request,bundle); }
                }
                continue;
            }
            self.workspace_sources.pending = None;
            self.workspace_sources.relist = true;
            let picker = self.workspace_sources.picker;
            match completion.result {
                Ok(Some(bundle)) => {
                    if let Err((reason,bundle)) = self.adopt_workspace_source(&completion.request, bundle) {
                        if let Some(provider)=self.workspace_sources.provider.as_mut() {
                            provider.discarded(&completion.request,bundle);
                            provider.cancel(&completion.request);
                        }
                        self.transcript.show_warning(&reason);
                        if picker { self.paint_workspace_picker(); }
                    }
                },
                Ok(None) => {
                    if let Ok(catalog) = self.workspace_catalog() {
                        self.workspace_sources.current = Some(catalog.current);
                    }
                    if picker {
                        self.workspace_sources.picker = false;
                        self.workspace_sources.seen = None;
                        self.overlay = None;
                        self.menu_object = None;
                    }
                    self.read_sidebar();
                    self.land_on_source();
                },
                Err(reason) => {
                    if let Some(provider)=self.workspace_sources.provider.as_mut() { provider.cancel(&completion.request); }
                    self.transcript.show_warning(&reason);
                    if picker { self.paint_workspace_picker(); }
                },
            }
            self.workspace_sources.from_list = false;
            self.dirty = true;
        }
        if self.workspace_sources.picker {
            if let Ok(catalog) = self.workspace_catalog() {
                if self.workspace_sources.seen.as_ref() != Some(&catalog) || self.workspace_sources.seen_sync != self.sync_rows() {
                    self.paint_workspace_picker();
                }
            }
        }
        self.list_workspace_sources();
    }
    fn adopt_workspace_source(&mut self, request:&Request, mut next:Bundle) -> Result<(),(String,Bundle)> {
        if self.workspace_busy() {
            self.workspace_sources.held_adoption = Some((request.clone(), next));
            return Ok(());
        }
        let admission=(|| {
            let previous = self.workspace_sources.current.clone().ok_or("Current workspace identity is unavailable")?;
            self.drafts.save(self.draft_key(), &self.input);
            Ok(previous)
        })();
        let previous=match admission {Ok(previous)=>previous,Err(reason)=>return Err((reason,next))};
        let view=self.bound.as_ref().map(|bound|View::Bound(crate::sidebar::WindowView {bound:bound.session.clone(),
            mode:if self.native.is_some(){crate::sidebar::ViewMode::Tty}else{crate::sidebar::ViewMode::Chat}}))
            .or_else(||(!self.client.is_unattached()).then(||self.own_socket()).flatten().map(|socket|View::Root(crate::live::LiveRoot {
                socket,session_id:self.profile.session.id.clone(),cwd:self.profile.session.cwd.clone(),
                session_file:match &self.profile.history {ox_protocol::ui::History::JournalFile{path}=>path.clone(),_=>String::new()},
                host:self.profile.host.name.clone(),generation:self.profile.host.generation.clone(),attached:false,legacy:false,activity:None,
                shown:None,controller_pid:None })));
        if !self.retire_root() || !self.unbind() { return Err(("The current view cannot leave its pending owner".into(),next)); }
        self.retire_parked_roots();
        self.cancel_prepared_bind();
        self.input.clear();
        self.release_held("Workspace changed");
        let covering=self.covers(Menu::Sidebar);
        self.close_cover();
        let mut panel=self.sidebar.take();
        let folds=panel.as_ref().map(crate::sidebar::panel::SidebarPanel::machine_folds);
        let visible=panel.as_ref().is_some_and(|panel|!panel.is_folded());
        if let Some(panel)=panel.as_mut() { panel.fold(&mut self.sides); }
        let kept = Kept { label:previous.label.clone(), memos:std::mem::take(&mut self.memo_drafts), tty:std::mem::take(&mut self.explicit_tty),
            management:self.take_management_handoff(false),panel,visible,view };
        self.workspace_sources.kept.insert(previous.key.clone(),kept);
        if let Some(watch)=self.watch.take() { watch.close(&mut self.sides); }
        if let Some(wake)=self.loop_wake.as_ref() {
            next.sidebar.set_wake(wake.clone()); next.terminals.set_wake(wake.clone());
        }
        let identity=next.identity.clone();
        let old=Bundle { identity:previous,
            sidebar:std::mem::replace(&mut self.source,next.sidebar),
            terminals:std::mem::replace(&mut self.terminals,next.terminals) };
        self.workspace_sources.current=Some(identity.clone());
        self.opening_runtimes=None;
        crate::theme::set_runtime_facts(self.terminals.runtime_display());
        if let Some(provider)=self.workspace_sources.provider.as_mut() { provider.adopted(request,old); }
        let mut restore=None;
        let mut panel_visible=true;
        if let Some(kept)=self.workspace_sources.kept.remove(&identity.key) {
            self.memo_drafts=kept.memos; self.explicit_tty=kept.tty; self.restore_management_handoff(kept.management);
            self.sidebar=kept.panel; panel_visible=kept.visible; restore=kept.view;
        }
        self.workspace_sources.picker=false;
        self.workspace_sources.seen=None;
        self.overlay=None; self.menu_object=None; self.acting_on=None;
        self.sidebar_press=None; self.divider_drag=None;
        self.history_shown=None; self.restore_view=None;
        self.initial_view_asked=false; self.initial_view_loaded=false; self.initial_view_cancelled=false;
        self.view_said=false; self.said_view=None;
        self.recent=Default::default();
        self.unheld=Default::default();
        self.questions=Default::default();
        self.notifier=Default::default(); self.notified_reads=0;
        self.activity.invalidate();
        self.transcript.set_activity_status(None,self.activity.nerd);
        let rows=self.frame_rows();
        if let Some(panel)=self.sidebar.as_mut() {
            panel.resume_context(&mut self.sides,rows,self.watch.is_some(),panel_visible);
            self.folded=panel.is_folded();
        }
        self.auto_open_sidebar();
        if restore.is_none() { self.open_sidebar_for_entry(); }
        if covering && self.narrow() { self.cover_sidebar(); }
        if let Some(panel)=self.sidebar.as_mut() { panel.allow_local_roots(&mut self.sides,identity.local_roots); }
        if let (Some(panel),Some(folds))=(self.sidebar.as_mut(),folds) { panel.set_machine_folds(folds); }
        self.workspace_sources.relist=true;
        self.list_workspace_sources();
        if std::mem::take(&mut self.workspace_sources.from_list) {
            let sides=&mut self.sides;let transcript=&mut self.transcript;
            if self.sidebar.as_mut().is_some_and(|panel|!panel.is_folded()&&(panel.cursor_to_source(sides,transcript)||panel.is_arranged())) { self.focus_sidebar(); }
        }
        #[cfg(feature = "work-model")]
        self.work_model_follow_workspace();
        self.read_sidebar();
        match restore {
            Some(View::Bound(view))=>{self.restore_view=Some(view);self.initial_view_loaded=true;},
            Some(View::Root(root))=>self.begin_selection(SelectionTarget::Attach{path:root.socket}),
            None=>{},
        }
        let draft=self.draft_key(); self.drafts.restore(&draft,&mut self.input);
        self.frontend.adopted(); self.refresh_palette();
        self.transcript.show_status(&format!("Viewing {}",identity.label));
        self.land_on_source();
        self.prev_frame.clear(); self.dirty=true;
        Ok(())
    }
}

