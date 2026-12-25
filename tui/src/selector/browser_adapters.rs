use super::browser::{BrowserCategory, BrowserColumn, BrowserFilter, BrowserRow, BrowserView};
use crate::terminal_source::{NewLocation, NewLocationKind, NewLocationsStatus, NewModels, NewModelsStatus};
use std::collections::BTreeSet;
use std::path::Path;

pub(crate) fn controls(summary: String, items: &[super::Item]) -> BrowserView {
    let rows=items.iter().map(|item| {
        let (label,verb,scope)=match item.value.as_str() {
            "/model" => ("Models","Open","This chat"),
            "/pick-message-model" => ("Model","Choose","Next message"),
            "/prompt-targets" => ("Message queue","Inspect","This chat"),
            "/thinking" => ("Thinking level","Open","This chat"),
            "/change-harness" => ("Change harness","Options","New chat"),
            "/login" => ("Connections","Open","Sign in"),
            "/settings" => ("Settings","Open",""),
            "/tasks" => ("Work and tasks","Open","Activity"),
            "/workspace-sources" => ("Machines","Open","Workspace"),
            "/sidebar sessions" => ("Sessions","Open","History"),
            "/sidebar questions" => ("Questions","Open","History"),
            "/hotkeys" => ("Keyboard shortcuts","Open","Keys"),
            "/help" => ("Help","Open","Commands"),
            "/changelog" => ("What's new","Open","Changes"),
            "/quit" => ("Quit","Quit",""),
            _ => (item.label.as_str(),"Open",item.status.as_str()),
        };
        let mut facts=Vec::new();
        if item.value.starts_with('/') && !item.value.contains(char::is_whitespace)
            && !matches!(item.value.as_str(),"/pick-message-model"|"/prompt-targets"|"/prompt-current") {
            facts.push(("Command".into(),item.value.clone()));
        }
        if !item.help.is_empty() { facts.push(("Effect".into(),item.help.clone())); }
        let description=if !item.description.is_empty(){item.description.clone()}else{match item.value.as_str(){
            "/model"=>"Choose for this chat or save a default",
            "/pick-message-model"=>"Applies on send · Keep your draft",
            "/change-harness"=>"Open a separate chat · Keep the original",
            "/login"=>"Review connections and sign-in methods",
            "/workspace-sources"=>"View the selected machine and its workspaces",
            _=>scope,
        }.into()};
        BrowserRow {
            id:item.value.clone(), action:item.value.clone(), label:label.into(),
            primary:verb.into(), description, facts, cells:vec![scope.into()],
            search:format!("{} {} {}", item.label, item.search, if item.value.starts_with('/') {&item.value} else {""}),
            enabled:!item.value.is_empty(), ..Default::default()
        }
    }).collect();
    BrowserView { summary, rows, primary_label:"Open".into(),
        columns:vec![BrowserColumn{id:"state".into(),label:"Scope".into(),width:18,priority:0}],
        empty_message:"No matching controls".into(),..Default::default() }
}

pub(crate) fn location_key(path: &Path) -> String {
    format!("new-location:{}", lib_presentation::revision(path.as_os_str().as_encoded_bytes()))
}

pub(crate) fn new_model_key(model: &str) -> String {
    format!("new-model:{}", lib_presentation::revision(model.as_bytes()))
}

pub(crate) fn new_models(label: &str, catalog: Option<&NewModels>, selected: Option<&str>) -> BrowserView {
    let mut categories = vec![BrowserCategory { id: "native-default".into(), label: "Default".into() }];
    let mut rows = vec![BrowserRow {
        id: "new-model-default".into(), action: "new-model-default".into(),
        label: "Native default".into(), description: "Use this runtime's model default".into(),
        category: "native-default".into(), enabled: true, current: selected.is_none(),
        ..Default::default()
    }];
    if catalog.is_some_and(|models|models.native_model_input) {
        categories.push(BrowserCategory { id: "native-model-id".into(), label: "Native ID".into() });
        rows.push(BrowserRow {
            id: "new-model-custom".into(), action: "new-model-custom".into(),
            label: "Use native model ID…".into(),
            description: "Enter an exact ID. The selected runtime resolves it on start.".into(), primary: "Type ID".into(),
            category: "native-model-id".into(), enabled: true,
            search: "custom unlisted exact native model ID".into(), ..Default::default()
        });
    }
    if let Some(catalog) = catalog.filter(|catalog| catalog.status == NewModelsStatus::Ready) {
        for choice in &catalog.choices {
            let category = choice.provider.clone().unwrap_or_else(|| "Other".into());
            if !categories.iter().any(|item| item.id == category) {
                categories.push(BrowserCategory { id: category.clone(), label: category.clone() });
            }
            rows.push(BrowserRow {
                id: new_model_key(&choice.selection_value()), action: new_model_key(&choice.selection_value()),
                label: choice.title.clone(), description: choice.description.clone().unwrap_or_default(),
                search: format!("{} {} {} {}", choice.title, choice.model, category,
                    choice.description.as_deref().unwrap_or_default()),
                facts: vec![("Start".into(), format!("New {label} · Select before starting")),
                    ("List source".into(), catalog.source.clone()),
                    ("Effort".into(), if choice.reasoning.is_empty() { "Runtime default".into() }
                        else { choice.reasoning.iter().map(|level|level.title.as_str()).collect::<Vec<_>>().join(" / ") })],
                cells: vec![category.clone(), choice.model.clone()], category,
                enabled: true, current: selected == Some(choice.selection_value().as_str()), ..Default::default()
            });
        }
    }
    let status = match catalog {
        Some(catalog) => match &catalog.status {
            NewModelsStatus::Reading => "Reading models… · Native default is available".into(),
            NewModelsStatus::Unavailable(why) => format!("Models unavailable: {why} · Native default is available"),
            NewModelsStatus::Ready => format!("{}{} models · {}",
                catalog.choices.len(), if catalog.complete { "" } else { " known" }, catalog.source),
        },
        None => "Model discovery unavailable · Native default is available".into(),
    };
    let selected = rows.iter().find(|row| row.current).map(|row|row.label.as_str()).or(selected).unwrap_or("Native default");
    BrowserView {
        summary: format!("Start with {selected}"),
        context: "Before Start".into(), categories, rows, status,
        columns: vec![
            BrowserColumn { id: "provider".into(), label: "Provider".into(), width: 18, priority: 0 },
            BrowserColumn { id: "model".into(), label: "Native model".into(), width: 30, priority: 1 },
        ],
        primary_label: "Choose for start".into(), empty_message: "No matching models".into(),
        ..Default::default()
    }
}

pub(crate) fn locations(
    label: &str,
    prepared_directory: Option<&Path>,
    locations: &[NewLocation],
    status: &NewLocationsStatus,
) -> BrowserView {
    let prepared = prepared_directory.filter(|path| !path.as_os_str().is_empty());
    let mut rows = vec![BrowserRow {
        id: "new-current".into(), action: "new-current".into(),
        label: "Current directory".into(),
        description: prepared.map_or_else(
            || "Use the workspace's current default".into(),
            |path| path.display().to_string(),
        ),
        category: "current".into(),
        cells: vec![prepared.map_or_else(String::new, |path| path.display().to_string()), "Workspace default".into()],
        enabled: true, ..Default::default()
    }];
    let mut projects_count = 0usize;
    let mut open_count = 0usize;
    let mut recent_count = 0usize;
    for location in locations {
        let (category, default_source) = match location.kind {
            NewLocationKind::Workspace => ("current", "Workspace"),
            NewLocationKind::Project => { projects_count += 1; ("projects", "Project") }
            NewLocationKind::Open => { open_count += 1; ("open", "Open session") }
            NewLocationKind::Recent => { recent_count += 1; ("recent", "Recent") }
        };
        let source = location.detail.clone().unwrap_or_else(|| default_source.into());
        let display = location.directory.display().to_string();
        rows.push(BrowserRow {
            id: location_key(&location.directory), action: location_key(&location.directory),
            label: location.label.clone(), description: display.clone(),
            category: category.into(), cells: vec![display, source],
            current: prepared == Some(location.directory.as_path()),
            enabled: true, ..Default::default()
        });
    }
    if let NewLocationsStatus::Unavailable(why) = status {
        rows.push(BrowserRow {
            id: "new-reload".into(), action: "new-reload".into(),
            label: "Retry locations".into(), description: why.clone(),
            category: "recent".into(), cells: vec![String::new(), "Unavailable".into()],
            enabled: true, ..Default::default()
        });
    }
    rows.push(BrowserRow {
        id: "new-custom".into(), action: "new-custom".into(),
        label: "Choose another folder…".into(), description: "Enter an existing absolute directory".into(),
        category: "current".into(), cells: vec![String::new(), "Choose folder".into()],
        enabled: true, ..Default::default()
    });
    let mut categories = vec![BrowserCategory { id: "current".into(), label: "Current".into() }];
    if projects_count > 0 { categories.push(BrowserCategory { id: "projects".into(), label: "Projects".into() }); }
    if open_count > 0 { categories.push(BrowserCategory { id: "open".into(), label: "Open".into() }); }
    if recent_count > 0 || !matches!(status, NewLocationsStatus::Ready) {
        categories.push(BrowserCategory { id: "recent".into(), label: "Recent".into() });
    }
    let summary = || {
        let mut parts = Vec::new();
        if projects_count > 0 { parts.push(format!("{projects_count} projects")); }
        if open_count > 0 { parts.push(format!("{open_count} open")); }
        if recent_count > 0 { parts.push(format!("{recent_count} recent")); }
        if parts.is_empty() { "No saved locations".into() } else { parts.join(" · ") }
    };
    let availability = match status {
        NewLocationsStatus::Reading => "Reading locations…".into(),
        NewLocationsStatus::Ready => summary(),
        NewLocationsStatus::Unavailable(why) if locations.is_empty() => format!("Locations unavailable: {why}"),
        NewLocationsStatus::Unavailable(why) => format!("{} · partial: {why}", summary()),
    };
    BrowserView {
        context: prepared.map_or_else(|| format!("New {label}"),
            |path| format!("New {label} · Directory: {}", path.display())),
        categories,
        columns: vec![
            BrowserColumn { id: "path".into(), label: "Directory".into(), width: 40, priority: 0 },
            BrowserColumn { id: "source".into(), label: "Source".into(), width: 18, priority: 1 },
        ],
        rows, status: format!("{availability} · Choose a location, then review options before Start"),
        primary_label: "Use location".into(), empty_message: "No matching locations".into(),
        ..Default::default()
    }
}

pub(crate) const ANOTHER_COMPANY: &str = "another-company";

pub(super) const MODEL_KEYS: &str = "Ctrl+T sends a separate request and may incur a charge. No tool is executed.\nCtrl+F changes the Ctrl+P cycle. Without stars all models participate.\nCtrl+S saves the default for new chats and keeps this chat unchanged.";

pub(super) fn starred() -> BrowserFilter {
    BrowserFilter { id: "starred".into(), label: "Starred".into() }
}

pub(crate) fn models(
    current: &str,
    models: &[(String, String)],
    default: Option<&(String, String)>,
    kept: &[String],
) -> BrowserView {
    let mut categories = Vec::new();
    let mut seen_providers = BTreeSet::new();
    let mut seen_models = BTreeSet::new();
    let current_matches = models.iter().filter(|(_, id)| id == current).collect::<BTreeSet<_>>().len();
    let mut rows = Vec::new();
    for (provider, id) in models {
        let action = format!("{provider}/{id}");
        if !seen_models.insert(action.clone()) { continue; }
        if seen_providers.insert(provider.clone()) {
            categories.push(BrowserCategory { id: provider.clone(), label: provider.clone() });
        }
        let is_current = action == current || (id == current && current_matches == 1);
        let is_default = default.is_some_and(|pair| pair.0 == *provider && pair.1 == *id);
        let mut filters = Vec::new();
        let mut states = Vec::new();
        if is_current { filters.push("current".into()); states.push("Current"); }
        if is_default { filters.push("default".into()); states.push("Default"); }
        if kept.contains(&action) { filters.push("starred".into()); }
        let state = states.join(" · ");
        let mut search = crate::slash::model_selector_search_text(provider, id, None);
        if is_default { search.push_str(" default"); }
        rows.push(BrowserRow {
            id: format!("model:{}", lib_presentation::revision(action.as_bytes())),
            search,
            action, label: id.clone(), description: if state.is_empty() { provider.clone() }
                else { format!("{provider} · {state}") },
            category: provider.clone(), filters, cells: vec![provider.clone(), state],
            enabled: true, current: is_current, ..Default::default()
        });
    }
    let mut filters: Vec<BrowserFilter> = [("current", "Current"), ("default", "Default")].into_iter()
        .filter(|(id, _)| rows.iter().any(|row| row.filters.iter().any(|value| value == id)))
        .map(|(id, label)| BrowserFilter { id: id.into(), label: label.into() }).collect();
    if !kept.is_empty() { filters.push(starred()); }
    rows.sort_by_key(|row| !row.filters.iter().any(|filter| filter == "starred"));
    rows.push(BrowserRow {
        id: ANOTHER_COMPANY.into(), action: ANOTHER_COMPANY.into(), label: "Another company…".into(),
        primary: "Find provider".into(), description: "Search by company or model name. Your draft stays here.".into(), enabled: true, always: true, ..Default::default()
    });
    let summary = if current.is_empty() { "No active model".into() } else { format!("Now {current}") };
    let next = default.map(|(p,id)|format!("Default {p}/{id}")).unwrap_or_default();
    BrowserView {
        context: "This chat".into(), summary, next, categories, filters,
        columns: vec![
            BrowserColumn { id: "provider".into(), label: "Provider".into(), width: 20, priority: 1 },
            BrowserColumn { id: "status".into(), label: "Status".into(), width: 26, priority: 0 },
        ],
        rows, primary_label: "Use now".into(), empty_message: "No matching models. /login adds a company".into(),
        ..Default::default()
    }
}

