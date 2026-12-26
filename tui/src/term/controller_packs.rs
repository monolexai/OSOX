use super::*;
use crate::data_packs::{self, Inventory};
use crate::selector::browser::{
    BrowserCategory, BrowserColumn, BrowserFilter, BrowserRow, BrowserView,
};
use std::sync::mpsc::{self, Receiver};

const SCOPE: &str = "presentation-packs";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Cards,
    Workzone,
    Composer,
}
impl Family {
    fn from_schema(schema:&str)->Option<Self> {
        if data_packs::is_card_schema(schema){Some(Self::Cards)}
        else {match schema {data_packs::WORKZONE_SCHEMA=>Some(Self::Workzone),data_packs::COMPOSER_SCHEMA|data_packs::COMPOSER_SCHEMA_V2=>Some(Self::Composer),_=>None}}
    }
    fn accepts(self,schema:&str)->bool {
        Self::from_schema(schema)==Some(self)
    }
    fn name(self) -> &'static str {
        match self {
            Self::Cards => "Card designs",
            Self::Workzone => "Workzone layouts",
            Self::Composer => "Composer packs",
        }
    }
}
#[derive(Clone, Copy)]
enum Screen {
    Home,
    Browse(Family),
    Detail(usize),
    Busy,
    Outcome(Family),
    Local(Family),
    LocalDetail(Family,usize),
}
enum ResultMessage {
    Inventory(Result<Inventory, String>),
    Installed(Family, Result<String, String>),
    Local(Family,Result<Vec<data_packs::Installed>, String>),
}
pub(super) struct Manager {
    parent: Option<Overlay>,
    screen: Screen,
    inventory: Option<Inventory>,
    local: Vec<data_packs::Installed>,
    pending: Option<Receiver<ResultMessage>>,
    notice: String,
}
fn row(value: &str, label: &str, description: &str) -> Item {
    Item {
        value: value.into(),
        label: label.into(),
        description: description.into(),
        ..Default::default()
    }
}
fn clean(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(2048)
        .collect()
}

fn home(notice: &str) -> Overlay {
    let items = vec![
        row(
            "cards",
            "Card designs",
            "Installed and saved · preview, compare and apply",
        ),
        row(
            "workzone",
            "Workzone layouts",
            "Built in, local and imported · preview and apply",
        ),
        row(
            "browse-cards",
            "Find card designs",
            "Browse published packs on OpenCLIs",
        ),
        row(
            "browse-workzone",
            "Find Workzone layouts",
            "Browse published packs on OpenCLIs",
        ),
        row(
            "installed-workzone",
            "Add installed Workzone pack",
            "Read OpenCLIs installed inventory · no network required",
        ),
        row("composer","Composer packs","Preview input appearance and key defaults"),
        row("browse-composer","Find Composer packs","Browse published packs on OpenCLIs"),
        row("installed-composer","Add installed Composer pack","Read installed inventory without network access"),
    ];
    let rows = items
        .iter()
        .map(|item| BrowserRow {
            id: item.value.clone(),
            action: item.value.clone(),
            label: item.label.clone(),
            description: item.description.clone(),
            category: if item.value.contains("composer") {"composer"}else if item.value.contains("cards") {"cards"}else{"workzone"}.into(),
            filters: vec![if item.value.starts_with("browse-") {"browse"}else{"installed"}.into()],
            enabled: true,
            ..Default::default()
        })
        .collect();
    Overlay::value_menu("Packs", items)
        .scoped_to(SCOPE)
        .with_browser(BrowserView {
            context: "Presentation packs".into(),
            categories: vec![
                BrowserCategory {
                    id: "cards".into(),
                    label: "Card designs".into(),
                },
                BrowserCategory {
                    id: "workzone".into(),
                    label: "Workzone".into(),
                },
                BrowserCategory{id:"composer".into(),label:"Composer".into()},
            ],
            filters: vec![
                BrowserFilter {
                    id: "installed".into(),
                    label: "Installed".into(),
                },
                BrowserFilter {
                    id: "browse".into(),
                    label: "Browse".into(),
                },
            ],
            rows,
            status: notice.into(),
            primary_label: "Open".into(),
            empty_message: "Choose a pack category".into(),
            ..Default::default()
        })
}

impl UiLoop {
    pub(super) fn open_packs(&mut self) {
        self.packs_manager = Some(Manager {
            parent: self.overlay.take(),
            screen: Screen::Home,
            inventory: None,
            local: Vec::new(),
            pending: None,
            notice:
                "Choose installed packs or browse OpenCLIs. Installing keeps your current design."
                    .into(),
        });
        self.render_packs();
    }
    fn render_packs(&mut self) {
        let Some(manager) = self.packs_manager.as_ref() else {
            return;
        };
        let notice = &manager.notice;
        self.overlay = Some(match manager.screen {
            Screen::Home => home(notice),
            Screen::Local(family) => {
                let mut items = manager
                    .local
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        row(
                            &format!("local:{i}"),
                            &p.identity.package,
                            &format!(
                                "{} · {} · Enter reviews import",
                                p.identity.version, p.identity.build
                            ),
                        )
                    })
                    .collect::<Vec<_>>();
                if items.is_empty() {
                    items.push(row("", &format!("No installed {} DATA to show",family.name()), notice));
                }
                items.push(row("local-refresh", "Refresh installed inventory", notice));
                Overlay::value_menu(&format!("Installed {}",family.name()), items).scoped_to(SCOPE)
            }
            Screen::LocalDetail(family,index) => {
                let Some(pack) = manager.local.get(index) else {
                    return;
                };
                Overlay::value_menu(
                    &format!("Import installed {}",family.name()),
                    vec![
                        row(
                            "",
                            &pack.identity.package,
                            &format!("{} · build {}", pack.identity.version, pack.identity.build),
                        ),
                        row(
                            "import",
                            "Add to this profile",
                            "Retains verified definition offline; keeps your selected layout",
                        ),
                        row("back", "Back", notice),
                    ],
                )
                .scoped_to(SCOPE)
            }
            Screen::Busy => Overlay::value_menu(
                "Packs · working",
                vec![
                    row("", "OpenCLIs is working", notice),
                    row(
                        "",
                        "Escape returns",
                        "An installation already submitted to OpenCLIs continues independently",
                    ),
                ],
            )
            .scoped_to(SCOPE),
            Screen::Browse(family) => {
                let mut items = Vec::new();
                let mut rows = Vec::new();
                if let Some(inventory) = &manager.inventory {
                    for (index, candidate) in inventory
                        .candidates
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| family.accepts(&c.descriptor.schema_version))
                    {
                        let installed = inventory
                            .installed
                            .iter()
                            .find(|p| p.identity.package == candidate.package);
                        let status = match installed {
                            Some(p)
                                if p.identity.version == candidate.version
                                    && p.identity.build == candidate.build =>
                            {
                                "Installed".into()
                            }
                            Some(p) => format!(
                                "Installed {} · published {}",
                                p.identity.version, candidate.version
                            ),
                            None => "Available".into(),
                        };
                        let action = format!("candidate:{index}");
                        items.push(row(
                            &action,
                            &candidate.package,
                            &format!("{} · {status}", candidate.version),
                        ));
                        rows.push(BrowserRow {
                            id: action.clone(),
                            action,
                            label: candidate.package.clone(),
                            description: candidate.description.clone(),
                            cells: vec![candidate.version.clone(), status],
                            enabled: true,
                            ..Default::default()
                        });
                    }
                }
                if items.is_empty() {
                    items.push(row("", "No verified packs to show", notice));
                }
                items.push(row(
                    "refresh",
                    "Refresh",
                    "Check published and installed package status again",
                ));
                rows.push(BrowserRow {
                    id: "refresh".into(),
                    action: "refresh".into(),
                    label: "Refresh".into(),
                    description: "Check OpenCLIs again".into(),
                    enabled: true,
                    ..Default::default()
                });
                Overlay::value_menu(family.name(), items)
                    .scoped_to(SCOPE)
                    .with_browser(BrowserView {
                        context: format!("OpenCLIs · {}", family.name()),
                        rows,
                        status: notice.clone(),
                        primary_label: "Details".into(),
                        columns: vec![
                            BrowserColumn {
                                id: "version".into(),
                                label: "Version".into(),
                                width: 12,
                                priority: 0,
                            },
                            BrowserColumn {
                                id: "status".into(),
                                label: "Status".into(),
                                width: 30,
                                priority: 1,
                            },
                        ],
                        empty_message: "No compatible published packs".into(),
                        ..Default::default()
                    })
            }
            Screen::Detail(index) => {
                let Some(candidate) = manager
                    .inventory
                    .as_ref()
                    .and_then(|i| i.candidates.get(index))
                else {
                    return;
                };
                let Some(family)=Family::from_schema(&candidate.descriptor.schema_version) else{return;};
                let mut items = vec![
                    row("", &candidate.package, &candidate.description),
                    row(
                        "",
                        "Version",
                        &format!("{} · build {}", candidate.version, candidate.build),
                    ),
                    row("", "Affects", family.name()),
                    row("", "Verified metadata", &candidate.metadata_sha256),
                    row(
                        "install",
                        "Install this exact release",
                        "Downloads the pack; keeps your current design",
                    ),
                    row(
                        "installed",
                        "Open installed choices",
                        "Preview and apply separately",
                    ),
                    row("back", "Back", notice),
                ];
                if let Some(prior) = manager.inventory.as_ref().and_then(|i| {
                    i.installed
                        .iter()
                        .find(|p| p.identity.package == candidate.package)
                }) {
                    items[4].description = format!(
                        "Replaces installed package {} / {}; active design stays unchanged",
                        prior.identity.version, prior.identity.build
                    );
                }
                Overlay::value_menu("Pack details", items).scoped_to(SCOPE)
            }
            Screen::Outcome(family) => Overlay::value_menu(
                "Pack installation",
                vec![
                    row("", "Result", notice),
                    row("installed", "Preview and choose", family.name()),
                    row(
                        "back",
                        "Back to Packs",
                        "Return to pack categories and installed choices",
                    ),
                ],
            )
            .scoped_to(SCOPE),
        });
        self.dirty = true;
    }
    fn browse_packs(&mut self, family: Family) {
        let Some(manager) = self.packs_manager.as_mut() else {
            return;
        };
        if manager.pending.is_some() {
            return;
        }
        manager.screen = Screen::Browse(family);
        manager.inventory = None;
        manager.notice = "Checking published packs on OpenCLIs…".into();
        let (sender, receiver) = mpsc::channel();
        let wake = self.loop_wake.clone();
        std::thread::spawn(move || {
            let result = data_packs::inventory();
            let _ = sender.send(ResultMessage::Inventory(result));
            if let Some(wake) = wake {
                wake();
            }
        });
        manager.pending = Some(receiver);
        self.render_packs();
    }
    pub(super) fn poll_packs(&mut self) {
        let message = match self
            .packs_manager
            .as_mut()
            .and_then(|m| m.pending.as_ref())
            .map(Receiver::try_recv)
        {
            Some(Ok(message)) => message,
            Some(Err(mpsc::TryRecvError::Disconnected)) => ResultMessage::Inventory(Err(
                "OpenCLIs worker ended; refresh installed status before retrying".into(),
            )),
            _ => return,
        };
        let Some(manager) = self.packs_manager.as_mut() else {
            return;
        };
        manager.pending = None;
        match message {
            ResultMessage::Local(family,result) => match result {
                Ok(rows) => {
                    manager.local = rows
                        .into_iter()
                        .filter(|p| family.accepts(&p.descriptor.schema_version))
                        .collect();
                    manager.notice =
                        "Choose an installed pack to import. Importing does not apply it.".into();
                }
                Err(error) => manager.notice = clean(&error),
            },
            ResultMessage::Inventory(result) => match result {
                Ok(inventory) => {
                    manager.notice = inventory.notice.clone();
                    manager.inventory = Some(inventory);
                }
                Err(error) => manager.notice = clean(&error),
            },
            ResultMessage::Installed(family, result) => {
                manager.notice = match result {
                    Ok(message) => message,
                    Err(error) => clean(&error),
                };
                manager.screen = Screen::Outcome(family);
                manager.inventory = None;
            }
        }
        if self.overlay.as_ref().is_some_and(|o| o.in_scope(SCOPE)) {
            self.render_packs();
        }
    }
    fn installed_packs(&mut self, family: Family) {
        match family {
            Family::Cards => self.open_card_design_picker(),
            Family::Composer=>self.open_composer_picker(),
            Family::Workzone => {
                let snapshot = crate::workzone_packs::capture();
                let mut overlay = workzone_controller::picker(&snapshot);
                if let Some(parent) = self.overlay.take() {
                    overlay.set_parent(parent);
                }
                self.workzone_picker = Some(snapshot);
                self.overlay = Some(overlay);
                self.dirty = true;
            }
        }
    }
    fn load_installed_packs(&mut self,family:Family) {
        let Some(manager) = self.packs_manager.as_mut() else {
            return;
        };
        if manager.pending.is_some() {
            return;
        }
        manager.local.clear();
        manager.screen = Screen::Local(family);
        manager.notice = format!("Reading installed {}…",family.name());
        let (sender, receiver) = mpsc::channel();
        let wake = self.loop_wake.clone();
        manager.pending = Some(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(ResultMessage::Local(family,data_packs::installed()));
            if let Some(wake) = wake {
                wake();
            }
        });
        self.render_packs();
    }
    fn import_installed_pack(&mut self,family:Family, index: usize) {
        let Some(manager) = self.packs_manager.as_mut() else {
            return;
        };
        if manager.pending.is_some() {
            return;
        }
        let Some(pack) = manager.local.get(index).cloned() else {
            return;
        };
        let snapshot = (family==Family::Workzone).then(crate::workzone_packs::capture);
        let composer = (family==Family::Composer).then(crate::composer_packs::capture);
        let (sender, receiver) = mpsc::channel();
        let wake = self.loop_wake.clone();
        manager.pending = Some(receiver);
        manager.screen = Screen::Busy;
        manager.notice = format!("Importing verified {} definition. Current selection stays unchanged.",family.name());
        std::thread::spawn(move || {
            let result = match (snapshot,composer) {
                (Some(snapshot),_)=>snapshot.import(&pack).map(|_|()),
                (_,Some(snapshot))=>snapshot.import(&pack).map(|_|()),
                _=>Err("Card designs are acquired by their preview owner".into()),
            }.map(|_| {
                format!(
                    "Added {} {} to this profile. Open installed choices to preview and apply.",
                    pack.identity.package, pack.identity.version
                )
            });
            let _ = sender.send(ResultMessage::Installed(family, result));
            if let Some(wake) = wake {
                wake();
            }
        });
        self.render_packs();
    }
    fn install_pack(&mut self, index: usize) {
        let Some(manager) = self.packs_manager.as_mut() else {
            return;
        };
        if manager.pending.is_some() {
            return;
        }
        let Some(candidate) = manager
            .inventory
            .as_ref()
            .and_then(|i| i.candidates.get(index))
            .cloned()
        else {
            return;
        };
        let Some(family)=Family::from_schema(&candidate.descriptor.schema_version) else{return;};
        let snapshot = (family == Family::Workzone).then(crate::workzone_packs::capture);
        let composer = (family == Family::Composer).then(crate::composer_packs::capture);
        let (sender, receiver) = mpsc::channel();
        let wake = self.loop_wake.clone();
        manager.pending = Some(receiver);
        manager.screen = Screen::Busy;
        manager.notice = format!(
            "Installing {} {}. Current design stays unchanged.",
            candidate.package, candidate.version
        );
        std::thread::spawn(move || {
            let result = data_packs::install(&candidate).and_then(|installed| {
                if let Some(snapshot) = snapshot {
                    snapshot.import(&installed)?;
                }
                if let Some(composer)=composer {composer.import(&installed)?;}
                Ok(format!(
                    "Installed {} {}. Open installed choices to preview and apply.",
                    candidate.package, candidate.version
                ))
            });
            let _ = sender.send(ResultMessage::Installed(family, result));
            if let Some(wake) = wake {
                wake();
            }
        });
        self.render_packs();
    }
    pub(super) fn packs_key(&mut self, key: KeyEvent) -> bool {
        if self
            .overlay
            .as_ref()
            .is_some_and(|o| o.in_scope(workzone_controller::PREVIEW_SCOPE))
        {
            if key.code == KeyCode::Esc {
                let mut overlay = self.overlay.take().unwrap();
                self.overlay = overlay.take_parent();
                self.dirty = true;
                return true;
            }
            let action = self.overlay.as_mut().unwrap().handle(key);
            if matches!(action, OverlayAction::Cancel) {
                let mut overlay = self.overlay.take().unwrap();
                self.overlay = overlay.take_parent();
            }
            self.dirty = true;
            return true;
        }
        if self
            .overlay
            .as_ref()
            .is_some_and(|o| o.in_scope(workzone_controller::SCOPE))
            && key.code == KeyCode::F(2)
        {
            if let (Some(snapshot), Some(current)) =
                (self.workzone_picker.as_ref(), self.overlay.as_ref())
            {
                let result = lib_presentation::workzone::PackRef::parse(&current.selected_value())
                    .map_err(|e| e.to_string())
                    .and_then(|r| workzone_controller::preview(snapshot, &r));
                match result {
                    Ok(mut preview) => {
                        preview.set_parent(self.overlay.take().unwrap());
                        self.overlay = Some(preview);
                    }
                    Err(e) => self.transcript.show_error(&e),
                }
            }
            self.dirty = true;
            return true;
        }
        if !self.overlay.as_ref().is_some_and(|o| o.in_scope(SCOPE)) {
            return false;
        }
        let action = self.overlay.as_mut().unwrap().handle(key);
        match action {
            OverlayAction::Cancel => self.packs_back(),
            OverlayAction::Confirm { value, .. } => self.packs_confirm(&value),
            _ => self.dirty = true,
        }
        true
    }
    fn packs_back(&mut self) {
        let Some(manager) = self.packs_manager.as_mut() else {
            return;
        };
        match manager.screen {
            Screen::LocalDetail(family,_) => {
                manager.screen = Screen::Local(family);
                self.render_packs();
            }
            Screen::Home | Screen::Busy => {
                let mut manager = self.packs_manager.take().unwrap();
                if let Some(parent) = manager.parent.as_mut().filter(|p| p.kind == Kind::Settings) {
                    let layout = crate::workzone_packs::capture();
                    parent.accept_setting_value(
                        "appearance-workzone-packs",
                        &format!("{} {}", layout.effective().name, layout.effective().version),
                    );
                    let scene = self.conversation.as_ref().map_or(
                        &self.transcript,
                        display_controller::Conversation::transcript,
                    );
                    parent.accept_setting_value(
                        "card-design",
                        &crate::card_designs::active_label(scene),
                    );
                    parent.accept_setting_value("appearance-composer-packs",&crate::composer_style::label());
                }
                self.overlay = manager.parent.take();
                if manager.pending.is_some() {
                    self.transcript.show_status("OpenCLIs work continues independently; inspect installed packs before retrying");
                }
            }
            Screen::Detail(_) => {
                let family = manager
                    .inventory
                    .as_ref()
                    .and_then(|i| {
                        if let Screen::Detail(n) = manager.screen {
                            i.candidates.get(n)
                        } else {
                            None
                        }
                    })
                    .and_then(|c|Family::from_schema(&c.descriptor.schema_version)).unwrap_or(Family::Cards);
                manager.screen = Screen::Browse(family);
                self.render_packs();
            }
            _ => {
                manager.screen = Screen::Home;
                self.render_packs();
            }
        }
        self.dirty = true;
    }
    fn packs_confirm(&mut self, value: &str) {
        let Some(manager) = self.packs_manager.as_ref() else {
            return;
        };
        let screen = manager.screen;
        match (screen, value) {
            (Screen::Home, "cards") => self.installed_packs(Family::Cards),
            (Screen::Home, "workzone") => self.installed_packs(Family::Workzone),
            (Screen::Home, "composer") => self.installed_packs(Family::Composer),
            (Screen::Home, "browse-cards") => self.browse_packs(Family::Cards),
            (Screen::Home, "browse-workzone") => self.browse_packs(Family::Workzone),
            (Screen::Home, "browse-composer")=>self.browse_packs(Family::Composer),
            (Screen::Home, "installed-workzone")=>self.load_installed_packs(Family::Workzone),
            (Screen::Home, "installed-composer")=>self.load_installed_packs(Family::Composer),
            (Screen::Local(family), "local-refresh")=>self.load_installed_packs(family),
            (Screen::Local(family), _) => {
                if let Some(i) = value
                    .strip_prefix("local:")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    self.packs_manager.as_mut().unwrap().screen = Screen::LocalDetail(family,i);
                    self.render_packs();
                }
            }
            (Screen::LocalDetail(family,i), "import") => self.import_installed_pack(family,i),
            (Screen::Browse(family), "refresh") => self.browse_packs(family),
            (Screen::Browse(_), _) => {
                if let Some(index) = value
                    .strip_prefix("candidate:")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    self.packs_manager.as_mut().unwrap().screen = Screen::Detail(index);
                    self.render_packs();
                }
            }
            (Screen::Detail(index), "install") => self.install_pack(index),
            (Screen::Detail(index), "installed") => {
                if let Some(candidate) = manager
                    .inventory
                    .as_ref()
                    .and_then(|i| i.candidates.get(index))
                {
                    if let Some(family)=Family::from_schema(&candidate.descriptor.schema_version) {self.installed_packs(family);}
                }
            }
            (Screen::Outcome(family), "installed") => self.installed_packs(family),
            (_, "back") => self.packs_back(),
            _ => {}
        }
    }
}

