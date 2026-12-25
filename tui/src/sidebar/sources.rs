use super::model::{self, Arrangement, Bundle, Part, Place, Seat, Session, SessionId, Tree};
use crate::workspace_source::{Catalog, Choice, ChoiceKind, Here, Presence, Role, TagCatalog};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum View { #[default] Machine, Tag, Project }

impl View {
    pub(crate) fn parse(value: &str) -> Self {
        match value { "tag" => View::Tag, "project" => View::Project, _ => View::Machine }
    }
    pub(crate) fn name(self) -> &'static str {
        match self { View::Machine => "machine", View::Tag => "tag", View::Project => "project" }
    }
    pub(crate) fn title(self) -> &'static str {
        match self { View::Machine => "Machines", View::Tag => "Tags", View::Project => "Projects" }
    }
    pub(crate) fn next(self, tags: bool, projects: bool) -> Self {
        match self {
            View::Machine if projects => View::Project,
            View::Machine | View::Project if tags => View::Tag,
            _ => View::Machine,
        }
    }
}

pub(crate) fn is_project_heading(id: &str) -> bool { id.starts_with("project:") }

pub(crate) const UNTAGGED: &str = "@untagged";
pub(crate) const IDLE: &str = "@idle";
const HOSTS_OPEN: &str = "hosts-opened";

pub(crate) fn tag_fold(id: &str) -> String { format!("tag:{id}") }
pub(crate) fn tag_opened(id: &str) -> String { format!("opened:{id}") }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListRow {
    Place { id: String, label: String, depth: u8, machine: bool, open: bool, current: bool, pending: bool, offline: bool },
    Hosts { count: usize, open: bool },
    More(usize),
}

impl ListRow {
    fn id(&self) -> Option<&str> {
        match self { ListRow::Place { id, .. } => Some(id), ListRow::Hosts { .. } | ListRow::More(_) => None }
    }
    fn is_current(&self) -> bool { matches!(self, ListRow::Place { current: true, .. }) }
}

fn machines(catalog: &Catalog) -> impl Iterator<Item = &Choice> {
    catalog.choices.iter().filter(|choice| choice.depth == 0)
}

fn machine_of<'a>(catalog: &'a Catalog, choice: &'a Choice) -> Option<&'a Choice> {
    if choice.depth == 0 { return Some(choice); }
    match &choice.machine {
        Some(machine) => machines(catalog).find(|row| row.id == machine.key),
        None => machines(catalog).find(|row| row.kind == ChoiceKind::Select),
    }
}

fn offline(machine: &Choice) -> bool {
    machine.kind == ChoiceKind::Expand && match machine.presence {
        Some(presence) => presence == Presence::Offline,
        None => !machine.enabled,
    }
}

fn hosts<'a>(catalog: &'a Catalog, machine: &'a str) -> impl Iterator<Item = &'a Choice> {
    catalog.choices.iter().filter(move |choice| matches!(choice.role, Role::Host | Role::Main) && choice.kind == ChoiceKind::Select
        && machine_of(catalog, choice).is_some_and(|row| row.id == machine))
}

pub(crate) fn main_host<'a>(catalog: &'a Catalog, machine: &'a str) -> Option<&'a Choice> {
    hosts(catalog, machine).find(|choice| choice.role == Role::Main)
}

pub(crate) fn on_screen(catalog: &Catalog) -> Option<&Choice> {
    catalog.choices.iter().find(|choice| choice.id == catalog.current.key)
}

fn host_row(catalog: &Catalog, choice: &Choice, pending: Option<&str>) -> ListRow {
    let current = choice.id == catalog.current.key;
    ListRow::Place { id: choice.id.clone(), label: choice.label.clone(), depth: 1, machine: false, open: current, current,
        pending: pending == Some(choice.id.as_str()), offline: machine_of(catalog, choice).is_none_or(offline) }
}

fn by_machine(catalog: &Catalog, folded: &BTreeSet<String>, pending: Option<&str>, height: usize) -> Vec<ListRow> {
    let current = on_screen(catalog);
    let here = current.and_then(|choice| machine_of(catalog, choice)).map(|row| row.id.as_str());
    let main = current.is_some_and(|choice| choice.role == Role::Main);
    let going = pending.and_then(|id| catalog.choices.iter().find(|choice| choice.id == id))
        .filter(|choice| choice.role != Role::Host || choice.depth == 0)
        .and_then(|choice| machine_of(catalog, choice)).map(|row| row.id.as_str());
    let hosts_open = folded.contains(HOSTS_OPEN);
    let mut rows = Vec::new();
    if here.is_none() {
        rows.push(ListRow::Place { id: catalog.current.key.clone(), label: catalog.current.label.clone(), depth: 0,
            machine: false, open: true, current: true, pending: false, offline: false });
    }
    for machine in machines(catalog) {
        let shown = here == Some(machine.id.as_str());
        rows.push(ListRow::Place { id: machine.id.clone(), label: machine.label.clone(), depth: 0,
            machine: machine.kind == ChoiceKind::Expand, open: shown, current: shown && main, pending: going == Some(machine.id.as_str()),
            offline: offline(machine) });
        if !shown { continue; }
        if let Some(choice) = current.filter(|_| !main) { rows.push(host_row(catalog, choice, pending)); }
        let others: Vec<&Choice> = hosts(catalog, &machine.id)
            .filter(|choice| choice.role == Role::Host && choice.id != catalog.current.key).collect();
        if others.is_empty() { continue; }
        rows.push(ListRow::Hosts { count: others.len(), open: hosts_open });
        if hosts_open { rows.extend(others.into_iter().map(|choice| host_row(catalog, choice, pending))); }
    }
    cut(rows, here, if hosts_open { height.div_ceil(2) } else { height.div_ceil(4) })
}

fn cut(mut rows: Vec<ListRow>, here: Option<&str>, budget: usize) -> Vec<ListRow> {
    let mut hidden = 0;
    while rows.len() + usize::from(hidden > 0) > budget.max(3) {
        let Some(at) = rows.iter().rposition(|row| matches!(row, ListRow::Place { id, depth: 0, current: false, .. } if here != Some(id.as_str()))) else { break };
        rows.remove(at);
        hidden += 1;
    }
    if hidden > 0 { rows.push(ListRow::More(hidden)); }
    rows
}

fn plain_path(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    let path = path.trim_end_matches('/');
    if path.as_bytes().get(1) == Some(&b':') { path.to_ascii_lowercase() } else { path.to_owned() }
}

fn folder_of(session: &Session) -> String {
    plain_path(if session.path.is_empty() { &session.detail } else { &session.path })
}

fn project_of(folder: &str, mains: &[(String, usize)]) -> Option<usize> {
    mains.iter().rev()
        .filter(|(main, _)| !main.is_empty() && folder.strip_prefix(main.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
        .max_by_key(|(main, _)| main.len()).map(|(_, at)| *at)
}

#[derive(Debug, Default)]
pub(crate) struct List {
    pub(crate) catalog: Option<Catalog>,
    pub(crate) folded: BTreeSet<String>,
    pub(crate) pending: Option<String>,
    pub(crate) rows: Vec<ListRow>,
    pub(crate) cursor: Option<usize>,
    pub(crate) view: View,
    pub(crate) tags: Option<TagCatalog>,
    pub(crate) projects: Option<TagCatalog>,
}

const TREE_FLOOR: usize = 6;

impl List {
    pub(crate) fn relist(&mut self, height: usize) {
        let on = self.cursor.and_then(|at| self.rows.get(at)).map(|row| row.id().map(str::to_owned));
        self.rows = match (&self.catalog, self.shown()) {
            (Some(catalog), View::Machine) => by_machine(catalog, &self.folded, self.pending.as_deref(), height),
            _ => Vec::new(),
        };
        if self.rows.len() + 2 + TREE_FLOOR > height { self.rows.retain(ListRow::is_current); }
        self.cursor = match (self.cursor, on) {
            _ if self.rows.is_empty() => None,
            (Some(at), Some(Some(id))) => Some(self.rows.iter().position(|row| row.id() == Some(id.as_str())).unwrap_or(at.min(self.rows.len() - 1))),
            (at, _) => at.map(|at| at.min(self.rows.len() - 1)),
        };
    }

    pub(crate) fn shown(&self) -> View {
        match self.view {
            View::Tag if self.tags.is_none() => View::Machine,
            View::Project if self.projects.is_none() => View::Machine,
            view => view,
        }
    }

    pub(crate) fn headings(&self) -> Option<&TagCatalog> {
        match self.shown() { View::Project => self.projects.as_ref(), View::Tag => self.tags.as_ref(), View::Machine => None }
    }

    pub(crate) fn block(&self) -> usize {
        if self.catalog.is_none() { 0 } else { self.rows.len() + 1 }
    }

    pub(crate) fn split(&self) -> usize {
        self.current().map_or(self.rows.len(), |at| at + 1)
    }

    pub(crate) fn current(&self) -> Option<usize> {
        self.rows.iter().position(ListRow::is_current)
    }

    pub(crate) fn fold_hosts(&mut self, open: bool) {
        if open { self.folded.insert(HOSTS_OPEN.to_owned()); } else { self.folded.remove(HOSTS_OPEN); }
    }

    pub(crate) fn tags_of(&self, choice: &str) -> Vec<&str> {
        self.tags.as_ref().map_or_else(Vec::new, |tags| tags.tags.iter()
            .filter(|tag| tag.members.iter().any(|member| member.key == choice)).map(|tag| tag.label.as_str()).collect())
    }

    pub(crate) fn choice(&self, id: &str) -> Option<&Choice> {
        self.catalog.as_ref()?.choices.iter().find(|choice| choice.id == id)
    }

    pub(crate) fn starts(&self, id: &str) -> bool {
        self.choice(id).is_some_and(|choice| choice.role == Role::Project)
    }

    pub(crate) fn machine_id(&self, id: &str) -> Option<&str> {
        machine_of(self.catalog.as_ref()?, self.choice(id)?).map(|row| row.id.as_str())
    }

    pub(crate) fn workspace_choice(&self, workspace: &str) -> Option<&Choice> {
        let catalog = self.catalog.as_ref()?;
        let here = on_screen(catalog).and_then(|choice| machine_of(catalog, choice))?;
        catalog.choices.iter().find(|choice| matches!(&choice.role, Role::Workspace(id) if id == workspace)
            && machine_of(catalog, choice).is_some_and(|row| row.id == here.id))
    }

    pub(crate) fn arrangement(&self, tree: &Tree, elsewhere: &BTreeSet<SessionId>) -> Option<Arrangement> {
        let catalog = self.catalog.as_ref()?;
        let mut tags: Vec<_> = self.headings()?.tags.iter().collect();
        tags.sort_by(|a, b| (a.label.to_lowercase(), &a.id).cmp(&(b.label.to_lowercase(), &b.id)));
        let seats = model::seats(tree, elsewhere);
        let going = |id: &str| self.pending.as_deref().is_some_and(|going| going == id || main_host(catalog, id).is_some_and(|host| host.id == going));
        let place = |id: &str, label: String, machine: &str| Place { id: id.to_owned(), label, machine: machine.to_owned(), pending: going(id),
            offline: machines(catalog).find(|row| row.id == machine).is_none_or(offline) };
        if self.shown() == View::Tag {
            let bundles: Vec<Bundle> = tags.into_iter().map(|tag| {
                let (mut parts, mut places) = (Vec::new(), Vec::new());
                for member in &tag.members {
                    let label = format!("{} · {}", member.label, member.machine.label);
                    let Some(here) = &member.here else {
                        places.push(place(&member.key, label, &member.machine.key));
                        continue;
                    };
                    let held = |seat: &&Seat| match here {
                        Here::Source => true,
                        Here::Workspace(id) => tree.session(&seat.session).and_then(|session| session.workspace.as_ref()) == Some(id),
                    };
                    parts.push(Part { label: Some(label), seats: seats.iter().filter(held).cloned().collect() });
                }
                Bundle { id: tag.id.clone(), label: tag.label.clone(), parts, places }
            }).collect();
            let placed: BTreeSet<&SessionId> = bundles.iter().flat_map(Bundle::seats).map(|seat| &seat.session).collect();
            let rest = seats.iter().filter(|seat| !placed.contains(&seat.session)).cloned().collect();
            return Some(Arrangement { rest: Bundle::rest("Untagged", rest), bundles, idle: false });
        }
        let mains: Vec<(String, usize)> = tags.iter().enumerate()
            .flat_map(|(at, tag)| tag.folders.iter().map(move |folder| (plain_path(folder), at))).collect();
        let mut held: Vec<Vec<Seat>> = vec![Vec::new(); tags.len()];
        let mut rest = Vec::new();
        for seat in seats {
            match tree.session(&seat.session).and_then(|session| project_of(&folder_of(session), &mains)) {
                Some(at) => held[at].push(seat),
                None => rest.push(seat),
            }
        }
        let here = on_screen(catalog).and_then(|choice| machine_of(catalog, choice)).map_or(&catalog.current.label, |row| &row.label);
        let bundles = tags.into_iter().zip(held).map(|(tag, seats)| {
            let places: Vec<Place> = tag.members.iter().filter(|member| member.here.is_none() || (seats.is_empty() && self.starts(&member.key)))
                .map(|member| place(&member.key, member.label.clone(), &member.machine.key)).collect();
            let label = (!places.is_empty()).then(|| here.clone());
            Bundle { id: tag.id.clone(), label: tag.label.clone(), parts: vec![Part { label, seats }], places }
        }).collect();
        Some(Arrangement { rest: Bundle::rest("No project", rest), bundles, idle: true })
    }
}
