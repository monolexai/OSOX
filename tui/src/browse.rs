use crate::entry::RootRow;
use crate::live::{shutdown, survey, LiveRoot};
use crate::rpc::RuntimeClient;
use crate::selector::{Item, Overlay, OverlayAction};
use crate::sessions::live_item_with_occupancy;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

enum View {
    Live,
    Tree,
    All,
}

pub(crate) enum Choice {
    Attach(PathBuf),
    Resume(String),
    Quit,
}

pub(crate) const SESSION_PICKER: &str = "ox-session";

pub fn run_control(
    runtime: Option<&Path>,
    source: Box<dyn crate::sidebar::SidebarSource>,
    terminals: Box<dyn crate::terminal_source::TerminalSource>,
    control: Option<Box<dyn crate::frontend_control::FrontendControl>>,
) -> Result<i32, String> {
    match pick(None, None)? {
        Choice::Quit => Ok(0),
        Choice::Attach(socket) => {
            let client = RuntimeClient::connect(&socket)?;
            crate::term::run_connected_control(runtime, client, source, terminals, control)
        }
        Choice::Resume(session) => crate::term::run_interactive_control(
            runtime,
            &["--session".into(), session],
            source,
            terminals,
            control,
        ),
    }
}

pub(crate) fn run_session(
    runtime: Option<&Path>,
    id: Option<&str>,
    source: Box<dyn crate::sidebar::SidebarSource>,
) -> Result<i32, String> {
    let items = session_items();
    let selected = id.and_then(|id| {
        let mut matches = items.iter().filter(|item| item.copy == id);
        let item = matches.next()?;
        matches.next().is_none().then(|| item_choice(&item.value, &item.status))
    });
    let mut choice = match selected {
        Some(choice) => choice,
        None => pick(Some(session_overlay(items, id.unwrap_or_default())), None)?,
    };
    loop {
        match choice {
            Choice::Quit => return Ok(0),
            Choice::Resume(session) => {
                return crate::term::run_session(runtime, &["--session".into(), session], source);
            }
            Choice::Attach(socket) => match RuntimeClient::connect_session_view(&socket) {
                Ok(client) => return crate::term::run_session_client(runtime, client, source),
                Err(error) => choice = pick(Some(session_picker("")), Some(&error))?,
            },
        }
    }
}

pub(crate) fn session_picker(filter: &str) -> Overlay {
    session_overlay(session_items(), filter)
}

fn session_overlay(items: Vec<Item>, filter: &str) -> Overlay {
    Overlay::browse(items, "ox session").scoped_to(SESSION_PICKER).with_filter(filter)
}

fn session_items() -> Vec<Item> {
    let roots: Vec<_> = survey().map(|listing| listing.roots).unwrap_or_default()
        .into_iter().filter(|root| root.generation != "v1").collect();
    catalog(&roots).into_iter().filter_map(|mut item| {
        let live = roots.iter().find(|root| root.socket.to_string_lossy() == item.value);
        let id = match live {
            Some(root) => root.session_id.clone(),
            None if item.status == "child" => child_id(&item.value),
            None => crate::sessions::session_header_id(Path::new(&item.value))?,
        };
        let status = if live.is_some() { "Live" } else { "History" };
        let cwd = &item.copy;
        item.description = if cwd.is_empty() {
            format!("{status} · {id}")
        } else {
            format!("{status} · {cwd} · {id}")
        };
        item.copy = id;
        Some(item)
    }).collect()
}

pub(crate) fn session_choice(overlay: &Overlay, value: &str) -> Choice {
    item_choice(value, &overlay_status(overlay, value))
}

fn item_choice(value: &str, status: &str) -> Choice {
    match status {
        "child" => Choice::Resume(child_id(value)),
        "history" => Choice::Resume(value.to_owned()),
        _ => Choice::Attach(PathBuf::from(value)),
    }
}

fn pick(session: Option<Overlay>, notice: Option<&str>) -> Result<Choice, String> {
    if !io::stdin().is_terminal() {
        return Err("list needs a terminal".into());
    }
    let mut frame = crate::term::EntryFrame::open(&[
        notice.unwrap_or("no session · a root, a journal or an agent"),
    ])?;
    let mut view = View::Live;
    let mut overlay = match session {
        Some(overlay) => overlay,
        None => Overlay::browse(browse_items(&view, "")?, view_title(&view)),
    };
    let mut stopping: Option<(PathBuf, Overlay)> = None;
    loop {
        frame.draw(stopping.as_ref().map_or(&overlay, |(_, confirm)| confirm))?;
        let key = match frame.key()? {
            crate::term::Press::Key(key) => key,
            crate::term::Press::Redraw | crate::term::Press::Tick => continue,
            crate::term::Press::Gone => return Ok(Choice::Quit),
        };
        if let Some((socket, confirm)) = stopping.as_mut() {
            match confirm.handle(key) {
                OverlayAction::Confirm { value, .. } if !value.is_empty() => {
                    shutdown(socket)?;
                    stopping = None;
                    overlay = Overlay::browse(browse_items(&view, "")?, view_title(&view));
                }
                OverlayAction::Confirm { .. } | OverlayAction::Cancel => stopping = None,
                _ => {}
            }
            continue;
        }
        match overlay.handle(key) {
            OverlayAction::Confirm { value, .. } => {
                return Ok(session_choice(&overlay, &value));
            }
            OverlayAction::Copy { text: Some(text) } => {
                frame.copy_picker_text(&text);
            }
            OverlayAction::Delete { path } => {
                let name = row_name(&overlay, &path);
                stopping = Some((PathBuf::from(&path), Overlay::stop_root(&name, &path)));
            }
            OverlayAction::Apply { id, value } if id == "view" => {
                let focus = overlay.selected_value();
                view = match value.as_str() {
                    "all" => View::All,
                    "tree" => View::Tree,
                    _ => View::Live,
                };
                overlay = Overlay::browse(browse_items(&view, &focus)?, view_title(&view));
                overlay.select_value(&focus);
            }
            OverlayAction::Cancel => return Ok(Choice::Quit),
            _ => {}
        }
    }
}

fn row_name(overlay: &Overlay, value: &str) -> String {
    overlay
        .filtered()
        .into_iter()
        .find(|item| item.value == value)
        .map(|item| match item.root.as_ref() {
            Some(root) => root.name.clone(),
            None => item.label.clone(),
        })
        .unwrap_or_else(|| value.to_owned())
}

fn view_title(view: &View) -> String {
    match view {
        View::Live => "ox list   live".into(),
        View::Tree => "ox list   tree".into(),
        View::All => "ox list   all".into(),
    }
}

fn browse_items(view: &View, focus: &str) -> Result<Vec<Item>, String> {
    let living = survey()?.roots;
    match view {
        View::Live => Ok(living.iter().map(living_item).collect()),
        View::Tree => Ok(tree_items(&living, &catalog(&living), focus)),
        View::All => Ok(catalog(&living)),
    }
}

fn living_item(root: &LiveRoot) -> Item {
    let mut item = live_item_with_occupancy(
        &root.socket,
        &root.session_file,
        &root.cwd,
        &root.session_id,
        root.attached,
    );
    item.root = Some(RootRow::of(root).with_preview(&item));
    item
}

fn join_all(living: &[LiveRoot]) -> Vec<Item> {
    let mut rows: Vec<(u64, String, Item)> = crate::sessions::all_resume_files()
        .into_iter()
        .map(|(path, modified, _)| {
            let value = path.to_string_lossy().into_owned();
            let item = match living.iter().find(|root| root.session_file == value) {
                Some(root) => living_item(root),
                None => crate::sessions::history_item(&value),
            };
            let file_ms = modified
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            (if item.modified > 0 { item.modified } else { file_ms }, value, item)
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut items: Vec<Item> = rows.into_iter().map(|(_, _, item)| item).collect();
    for root in living {
        if !items.iter().any(|item| {
            item.value == root.socket.to_string_lossy() || item.value == root.session_file
        }) {
            items.insert(0, living_item(root));
        }
    }
    items
}

fn catalog(living: &[LiveRoot]) -> Vec<Item> {
    let mut items = join_all(living);
    let parents: Vec<String> = items
        .iter()
        .map(|item| journal_file(item, living))
        .collect();
    for parent in parents {
        for child in discover_agent_children(Path::new(&parent)) {
            let value = child.to_string_lossy().into_owned();
            if items.iter().any(|item| item.value == value) {
                continue;
            }
            let mut item = crate::sessions::history_item(&value);
            if item.parent.is_empty() {
                item.parent = parent.clone();
            }
            item.status = "child".into();
            items.push(item);
        }
    }
    items
}

fn journal_file(item: &Item, living: &[LiveRoot]) -> String {
    living
        .iter()
        .find(|root| root.socket.to_string_lossy() == item.value)
        .map(|root| root.session_file.clone())
        .unwrap_or_else(|| item.value.clone())
}

fn discover_agent_children(parent_file: &Path) -> Vec<PathBuf> {
    let dir = parent_file.with_extension("agents");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|ext| ext.to_str()) == Some("jsonl")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("child_"))
        })
        .collect();
    paths.sort();
    paths
}

fn tree_items(living: &[LiveRoot], catalog: &[Item], focus: &str) -> Vec<Item> {
    let Some(root) = resolve_tree_root(living, catalog, focus) else {
        return Vec::new();
    };
    let root_file = journal_file(&root, living);
    let mut out = vec![root];
    let mut seen = std::collections::BTreeSet::new();
    branch(catalog, &root_file, "  ", &mut seen, &mut out);
    out
}

fn branch(
    catalog: &[Item],
    parent_file: &str,
    indent: &str,
    seen: &mut std::collections::BTreeSet<String>,
    out: &mut Vec<Item>,
) {
    let mut kids: Vec<&Item> = catalog
        .iter()
        .filter(|item| item.status == "child" && same_file(&item.parent, parent_file))
        .filter(|item| seen.insert(item.value.clone()))
        .collect();
    kids.sort_by(|a, b| a.label.cmp(&b.label).then(a.value.cmp(&b.value)));
    let last = kids.len().saturating_sub(1);
    for (index, kid) in kids.into_iter().enumerate() {
        let (mark, next) = if index == last { ("╰ ", "  ") } else { ("├ ", "│ ") };
        let mut item = kid.clone();
        item.label = format!("{indent}{mark}{}", kid.label);
        out.push(item);
        branch(catalog, &kid.value, &format!("{indent}{next}"), seen, out);
    }
}

fn same_file(a: &str, b: &str) -> bool {
    Path::new(a)
        .file_name()
        .is_some_and(|name| Some(name) == Path::new(b).file_name())
}

fn child_id(value: &str) -> String {
    Path::new(value)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.strip_prefix("child_"))
        .unwrap_or(value)
        .to_owned()
}

fn resolve_tree_root(living: &[LiveRoot], catalog: &[Item], focus: &str) -> Option<Item> {
    let selected = catalog
        .iter()
        .find(|item| item.value == focus)
        .cloned()
        .or_else(|| {
            living
                .iter()
                .find(|root| root.socket.to_string_lossy() == focus)
                .map(living_item)
        })
        .or_else(|| living.first().map(living_item))
        .or_else(|| {
            catalog
                .iter()
                .find(|item| item.parent.is_empty() && item.status != "child")
                .cloned()
        })?;
    if selected.status != "child" {
        return Some(selected);
    }
    let holder = Path::new(&selected.value)
        .parent()
        .map(|agents| agents.with_extension("jsonl").to_string_lossy().into_owned())
        .unwrap_or_default();
    catalog
        .iter()
        .find(|item| item.value == holder || journal_file(item, living) == holder)
        .cloned()
        .or_else(|| {
            living
                .iter()
                .find(|root| root.session_file == holder)
                .map(living_item)
        })
        .or(Some(selected))
}

fn overlay_status(overlay: &Overlay, value: &str) -> String {
    overlay
        .filtered()
        .into_iter()
        .find(|item| item.value == value)
        .map(|item| item.status.clone())
        .unwrap_or_default()
}

