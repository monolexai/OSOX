use crate::workspace_source::{Catalog, ChoiceKind, Presence, TagCatalog};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum View { #[default] Machine, Flat, Tag, Project }

impl View {
    pub(crate) fn parse(value: &str) -> Self {
        match value { "flat" => View::Flat, "tag" => View::Tag, "project" => View::Project, _ => View::Machine }
    }
    pub(crate) fn name(self) -> &'static str {
        match self { View::Machine => "machine", View::Flat => "flat", View::Tag => "tag", View::Project => "project" }
    }
    pub(crate) fn next(self, tags: bool, projects: bool) -> Self {
        match self {
            View::Machine => View::Flat,
            View::Flat if tags => View::Tag,
            View::Flat | View::Tag if projects => View::Project,
            _ => View::Machine,
        }
    }
}

pub(crate) fn is_project_heading(id: &str) -> bool { id.starts_with("project:") }

pub(crate) const UNTAGGED_OPEN: &str = "tag:@untagged";
pub(crate) const PROJECTS_ALL: &str = "tag:@all-projects";
pub(crate) const UNTAGGED: &str = "@untagged";

pub(crate) fn tag_fold(id: &str) -> String { format!("tag:{id}") }

pub(crate) const TAG_OPENED: &str = "opened:";
pub(crate) fn tag_opened(id: &str) -> String { format!("{TAG_OPENED}{id}") }

pub(crate) const MACHINE_OPENED: &str = "machine-opened:";
pub(crate) fn machine_opened(id: &str) -> String { format!("{MACHINE_OPENED}{id}") }

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListRow {
    Source { id: String, label: String, depth: u8, current: bool, pending: bool, enabled: bool,
        chip: Option<String>, read_first: Option<String>, offline: bool, tag: Option<String>, kept: bool },
    Machine { id: String, label: String, open: bool, listed: bool, offline: bool, holds_current: bool, reading: bool, enabled: bool },
    Tag { id: String, label: String, count: Option<usize>, open: bool, holds_current: bool },
    More(usize),
}

impl ListRow {
    pub(crate) fn id(&self) -> Option<&str> {
        match self {
            ListRow::Source { id, .. } | ListRow::Machine { id, .. } => Some(id),
            ListRow::Tag { .. } | ListRow::More(_) => None,
        }
    }

    fn place(&self) -> Option<(Option<&str>, &str)> {
        match self {
            ListRow::Source { id, tag, .. } => Some((tag.as_deref(), id.as_str())),
            ListRow::Machine { id, .. } => Some((None, id.as_str())),
            ListRow::Tag { id, .. } => Some((Some(id.as_str()), "")),
            ListRow::More(_) => None,
        }
    }
}

enum Entry { Top(usize, Vec<usize>), Machine(usize, Vec<usize>) }

fn entries(catalog: &Catalog) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (index, choice) in catalog.choices.iter().enumerate() {
        if choice.id.starts_with("local:project:") { continue; }
        match (choice.depth, choice.kind) {
            (0, ChoiceKind::Expand) => entries.push(Entry::Machine(index, Vec::new())),
            (0, ChoiceKind::Select) => entries.push(Entry::Top(index, Vec::new())),
            _ => if let Some(Entry::Machine(_, profiles) | Entry::Top(_, profiles)) = entries.last_mut() { profiles.push(index); },
        }
    }
    entries
}

pub(crate) fn project(catalog: &Catalog, folded: &BTreeSet<String>, pending: Option<&str>,
    expanding: &[String], budget: usize) -> Vec<ListRow> {
    let entries = entries(catalog);
    let current = catalog.current.key.as_str();
    let holds = |profiles: &[usize]| profiles.iter().any(|index| catalog.choices[*index].id == current);
    let rows_of = |entry: &Entry, others_open: bool| -> Vec<ListRow> {
        match entry {
            Entry::Top(index, profiles) => {
                let mut rows = vec![source(catalog, *index, current, pending, None, false)];
                if others_open || holds(profiles) || catalog.choices[*index].id == current {
                    rows.extend(profiles.iter().map(|index| source(catalog, *index, current, pending, None, false)));
                }
                rows
            },
            Entry::Machine(index, profiles) => {
                let choice = &catalog.choices[*index];
                let holds_current = holds(profiles);
                let open = !profiles.is_empty() && !folded.contains(&choice.id)
                    && (others_open || holds_current || folded.contains(&machine_opened(&choice.id)));
                let offline = machine_offline(choice);
                let mut rows = vec![ListRow::Machine { id: choice.id.clone(), label: choice.label.clone(), open,
                    listed: !profiles.is_empty(), offline, holds_current, reading: expanding.contains(&choice.id),
                    enabled: choice.enabled }];
                if open { rows.extend(profiles.iter().map(|index| source(catalog, *index, current, pending, None, false))); }
                rows
            },
        }
    };
    let all: Vec<ListRow> = entries.iter().flat_map(|entry| rows_of(entry, true)).collect();
    let budget = budget.max(3);
    if all.len() <= budget { return all; }
    let narrowed: Vec<Vec<ListRow>> = entries.iter().map(|entry| rows_of(entry, false)).collect();
    if narrowed.iter().map(Vec::len).sum::<usize>() <= budget { return narrowed.into_iter().flatten().collect(); }
    let must = |entry: &Entry| match entry { Entry::Top(..) => true,
        Entry::Machine(index, profiles) => holds(profiles) || folded.contains(&machine_opened(&catalog.choices[*index].id)) };
    let mut used: usize = entries.iter().zip(&narrowed).filter(|(entry, _)| must(entry)).map(|(_, rows)| rows.len()).sum();
    let mut kept = vec![false; entries.len()];
    for (index, entry) in entries.iter().enumerate() {
        if must(entry) { kept[index] = true; continue; }
        if used + narrowed[index].len() < budget { kept[index] = true; used += narrowed[index].len(); }
    }
    let hidden = entries.iter().zip(&kept).filter(|(entry, kept)| !**kept && matches!(entry, Entry::Machine(..))).count();
    let mut rows: Vec<ListRow> = narrowed.into_iter().zip(&kept).filter(|(_, kept)| **kept).flat_map(|(rows, _)| rows).collect();
    if hidden > 0 { rows.push(ListRow::More(hidden)); }
    rows
}

pub(crate) fn project_flat(catalog: &Catalog, pending: Option<&str>, expanding: &[String], budget: usize) -> Vec<ListRow> {
    let entries = entries(catalog);
    let rows = flat_rows(catalog, &entries, pending, Some(expanding));
    let budget = budget.max(3);
    if rows.len() <= budget { return rows; }
    let must = |row: &ListRow| matches!(row, ListRow::Source { depth: 0, .. } | ListRow::Source { current: true, .. });
    let mut used = rows.iter().filter(|row| must(row)).count();
    let mut kept = Vec::new();
    let mut hidden = 0;
    for row in rows {
        if must(&row) { kept.push(row); }
        else if used + 1 < budget { used += 1; kept.push(row); }
        else { hidden += 1; }
    }
    kept.push(ListRow::More(hidden));
    kept
}

fn flat_rows(catalog: &Catalog, entries: &[Entry], pending: Option<&str>, machines: Option<&[String]>) -> Vec<ListRow> {
    let current = catalog.current.key.as_str();
    let mut rows: Vec<((bool, bool, String, String, String), ListRow)> = Vec::new();
    for entry in entries {
        match entry {
            Entry::Top(index, profiles) => {
                let top = &catalog.choices[*index];
                rows.push(((false, false, String::new(), String::new(), top.id.clone()),
                    source(catalog, *index, current, pending, None, false)));
                for index in profiles {
                    let choice = &catalog.choices[*index];
                    rows.push(((true, false, choice.label.clone(), top.label.clone(), choice.id.clone()),
                        source(catalog, *index, current, pending, Some(top.label.clone()), false)));
                }
            }
            Entry::Machine(index, profiles) => {
                let machine = &catalog.choices[*index];
                let offline = machine_offline(machine);
                if let (true, Some(expanding)) = (profiles.is_empty(), machines) {
                    rows.push(((true, offline, machine.label.clone(), String::new(), machine.id.clone()),
                        ListRow::Machine { id: machine.id.clone(), label: machine.label.clone(), open: false, listed: false,
                            offline, holds_current: false, reading: expanding.contains(&machine.id), enabled: machine.enabled }));
                }
                for index in profiles {
                    let choice = &catalog.choices[*index];
                    rows.push(((true, offline, choice.label.clone(), machine.label.clone(), choice.id.clone()),
                        source(catalog, *index, current, pending, Some(machine.label.clone()), offline)));
                }
            }
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter().map(|(_, row)| row).collect()
}

pub(crate) fn project_tags(catalog: &Catalog, tags: &TagCatalog, folded: &BTreeSet<String>, pending: Option<&str>,
    budget: usize) -> Vec<ListRow> {
    project_headings(catalog, tags, folded, pending, budget, "Untagged", false)
}

fn project_headings(catalog: &Catalog, tags: &TagCatalog, folded: &BTreeSet<String>, pending: Option<&str>,
    budget: usize, rest: &str, rest_shows_current: bool) -> Vec<ListRow> {
    let entries = entries(catalog);
    if entries.is_empty() { return Vec::new(); }
    let current = catalog.current.key.as_str();
    let mut order: Vec<&crate::workspace_source::Tag> = tags.tags.iter().collect();
    order.sort_by(|a, b| (a.label.to_lowercase(), &a.id).cmp(&(b.label.to_lowercase(), &b.id)));
    let tagged: BTreeSet<&str> = tags.tags.iter().flat_map(|tag| tag.members.iter().map(|member| member.key.as_str())).collect();
    let mut sections: Vec<(String, String, Option<usize>, bool, Vec<ListRow>)> = order.iter().map(|tag| {
        let members = tag.members.iter().map(|member| member_row(catalog, member, &tag.id, current, pending)).collect();
        (tag.id.clone(), tag.label.clone(), Some(tag.members.len()), !folded.contains(&tag_fold(&tag.id)), members)
    }).collect();
    let untagged: Vec<ListRow> = flat_rows(catalog, &entries, pending, None).into_iter()
        .filter(|row| row.id().is_some_and(|id| !tagged.contains(id)))
        .map(|row| match row {
            ListRow::Source { id, label, depth, current, pending, enabled, chip, read_first, offline, kept, .. } =>
                ListRow::Source { id, label, depth, current, pending, enabled, chip, read_first, offline, tag: Some(UNTAGGED.into()), kept },
            row => row,
        }).collect();
    let holds = |members: &[ListRow]| members.iter().any(|row| matches!(row, ListRow::Source { current: true, .. }));
    let rest_open = folded.contains(UNTAGGED_OPEN) || (rest_shows_current && holds(&untagged));
    sections.push((UNTAGGED.into(), rest.into(), None, rest_open, untagged));
    let first = sections.iter().position(|section| holds(&section.4));
    let kept = |at: usize| first == Some(at) || folded.contains(&tag_opened(&sections[at].0));
    let rows_of = |at: usize, others_open: bool| {
        let (id, label, count, open, members) = &sections[at];
        let open = *open && !members.is_empty() && (others_open || kept(at));
        let mut rows = vec![ListRow::Tag { id: id.clone(), label: label.clone(), count: *count, open, holds_current: holds(members) }];
        if open { rows.extend(members.iter().cloned()); }
        rows
    };
    let all: Vec<ListRow> = (0..sections.len()).flat_map(|at| rows_of(at, true)).collect();
    let budget = budget.max(3);
    if all.len() <= budget { return all; }
    let narrowed: Vec<Vec<ListRow>> = (0..sections.len()).map(|at| rows_of(at, false)).collect();
    if narrowed.iter().map(Vec::len).sum::<usize>() <= budget { return narrowed.into_iter().flatten().collect(); }
    let mut used: usize = narrowed.iter().enumerate().filter(|(at, _)| kept(*at)).map(|(_, rows)| rows.len()).sum();
    let mut rows = Vec::new();
    let mut hidden = 0;
    for (at, section_rows) in narrowed.into_iter().enumerate() {
        if kept(at) { rows.extend(section_rows); }
        else if used + section_rows.len() < budget { used += section_rows.len(); rows.extend(section_rows); }
        else { hidden += 1; }
    }
    if hidden > 0 { rows.push(ListRow::More(hidden)); }
    rows
}

fn member_row(catalog: &Catalog, member: &crate::workspace_source::TagMember, tag: &str, current: &str,
    pending: Option<&str>) -> ListRow {
    let machine = catalog.choices.iter().find(|choice| choice.depth == 0 && choice.kind == ChoiceKind::Expand && choice.id == member.machine.key);
    let offline = machine.is_none_or(machine_offline);
    let chip = Some(member.machine.label.clone());
    if let Some(index) = catalog.choices.iter().position(|choice| choice.id == member.key && choice.kind == ChoiceKind::Select) {
        return match source(catalog, index, current, pending, chip, machine.is_some_and(machine_offline)) {
            ListRow::Source { id, label, depth, current, pending, enabled, chip, read_first, offline, .. } =>
                ListRow::Source { id, label, depth, current, pending, enabled, chip, read_first, offline, tag: Some(tag.into()), kept: member.cached },
            row => row,
        };
    }
    let read = catalog.choices.iter().any(|choice| !choice.cached && choice.machine.as_ref().is_some_and(|owner| owner.key == member.machine.key));
    let read_first = machine.filter(|machine| !offline && !read && machine.enabled).map(|machine| machine.id.clone());
    ListRow::Source { id: member.key.clone(), label: member.label.clone(), depth: 1, current: member.key == current,
        pending: pending == Some(member.key.as_str()), enabled: read_first.is_some(), chip, read_first, offline, tag: Some(tag.into()), kept: member.cached }
}

fn machine_offline(choice: &crate::workspace_source::Choice) -> bool {
    match choice.presence { Some(presence) => presence == Presence::Offline, None => !choice.enabled }
}

fn source(catalog: &Catalog, index: usize, current: &str, pending: Option<&str>, chip: Option<String>, offline: bool) -> ListRow {
    let choice = &catalog.choices[index];
    ListRow::Source { id: choice.id.clone(), label: choice.label.clone(), depth: choice.depth,
        current: choice.id == current, pending: pending == Some(choice.id.as_str()), enabled: choice.enabled, chip,
        read_first: choice.cached.then(|| choice.machine.as_ref().map(|machine| machine.key.clone())).flatten(), offline, tag: None, kept: false }
}

#[derive(Debug, Default)]
pub(crate) struct List {
    pub(crate) catalog: Option<Catalog>,
    pub(crate) folded: BTreeSet<String>,
    pub(crate) pending: Option<String>,
    pub(crate) expanding: Vec<String>,
    pub(crate) rows: Vec<ListRow>,
    pub(crate) cursor: Option<usize>,
    pub(crate) view: View,
    pub(crate) tags: Option<TagCatalog>,
    pub(crate) projects: Option<TagCatalog>,
}

const TREE_FLOOR: usize = 6;

fn compact_current(catalog: &Catalog, pending: Option<&str>) -> ListRow {
    if let Some(mut row) = flat_rows(catalog, &entries(catalog), pending, None).into_iter()
        .find(|row| matches!(row, ListRow::Source { current: true, .. })) {
        if let ListRow::Source { depth, .. } = &mut row { *depth = 0; }
        return row;
    }
    ListRow::Source { id: catalog.current.key.clone(), label: catalog.current.label.clone(), depth: 0,
        current: true, pending: pending == Some(catalog.current.key.as_str()), enabled: false,
        chip: None, read_first: None, offline: false, tag: None, kept: true }
}

impl List {
    pub(crate) fn relist(&mut self, height: usize) {
        let on = self.cursor.and_then(|at| self.rows.get(at))
            .map(|row| row.place().map(|(tag, id)| (tag.map(str::to_owned), id.to_owned())));
        let (pending, expanding, budget) = (self.pending.as_deref(), self.expanding.as_slice(), height.div_ceil(4));
        let room = height.saturating_sub(TREE_FLOOR + 2);
        let headings = if self.folded.contains(PROJECTS_ALL) { room } else { height.div_ceil(2).min(room) };
        self.rows = self.catalog.as_ref().map_or_else(Vec::new, |catalog| match (self.view, &self.tags, &self.projects) {
            (View::Flat, _, _) => project_flat(catalog, pending, expanding, budget),
            (View::Tag, Some(tags), _) => project_tags(catalog, tags, &self.folded, pending, budget),
            (View::Project, _, Some(projects)) => project_headings(catalog, projects, &self.folded, pending, headings, "No project", true),
            _ => project(catalog, &self.folded, pending, expanding, budget),
        });
        if height == 0 { self.rows.clear(); }
        else if self.rows.is_empty() || height.saturating_sub(self.rows.len() + 2) < TREE_FLOOR {
            self.rows = self.catalog.as_ref().map(|catalog| vec![compact_current(catalog, pending)]).unwrap_or_default();
        }
        self.cursor = match (self.cursor, on) {
            _ if self.rows.is_empty() => None,
            (Some(at), Some(place)) => Some(self.rows.iter()
                .position(|row| row.place() == place.as_ref().map(|(tag, id)| (tag.as_deref(), id.as_str())))
                .unwrap_or(at.min(self.rows.len() - 1))),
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
        match self.shown() { View::Project => self.projects.as_ref(), _ => self.tags.as_ref() }
    }

    pub(crate) fn block(&self) -> usize {
        if self.rows.is_empty() { 0 } else { self.rows.len() + 1 }
    }

    pub(crate) fn current(&self) -> Option<usize> {
        self.rows.iter().position(|row| matches!(row, ListRow::Source { current: true, .. }))
            .or_else(|| self.rows.iter().position(|row|
                matches!(row, ListRow::Machine { holds_current: true, .. } | ListRow::Tag { holds_current: true, .. })))
    }

    pub(crate) fn parent_of(&self, at: usize) -> Option<usize> {
        match (self.shown(), self.rows.get(at)?) {
            (View::Machine, ListRow::Source { depth: 1.., .. }) =>
                self.rows[..at].iter().rposition(|row| matches!(row, ListRow::Machine { .. } | ListRow::Source { depth: 0, .. })),
            (View::Tag | View::Project, ListRow::Source { tag: Some(_), .. }) =>
                self.rows[..at].iter().rposition(|row| matches!(row, ListRow::Tag { .. })),
            _ => None,
        }
    }

    pub(crate) fn tags_of(&self, choice: &str) -> Vec<&str> {
        self.tags.as_ref().map_or_else(Vec::new, |tags| tags.tags.iter()
            .filter(|tag| tag.members.iter().any(|member| member.key == choice)).map(|tag| tag.id.as_str()).collect())
    }

    pub(crate) fn detail(&self, id: &str) -> Option<&str> {
        self.catalog.as_ref()?.choices.iter().find(|choice| choice.id == id).map(|choice| choice.detail.as_str())
            .filter(|detail| !detail.is_empty())
    }
}

