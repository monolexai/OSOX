use super::super::work_model_design::{
    self as design, Canvas, Edge, Intent, Session, TreeRow, Unit,
};
use super::*;
use lib_terminal_io::event::MouseEvent;
use monolex_model_core::{
    self as model, Command, Container, Member, ScopeRole, Selection as ModelSelection, Subject,
};
use serde_json::{json, Value};

pub(super) struct Mounted {
    pub session: Session,
    pub(super) modal_owner: Option<super::work_model_live_controller::ModalOwner>,
    pub(super) pointer_owner: Option<super::work_model_live_controller::ModalOwner>,
    rows: Vec<TreeRow>,
    marked: Vec<String>,
    tree_drag: Option<Carried>,
    last_report: Option<String>,
    chosen: Option<(crate::sidebar::SessionId, bool)>,
    spread: bool,
    home: Option<String>,
    away: bool,
    departed: Option<Departed>,
    entrance: Option<crate::sidebar::SessionId>,
    forwarded: Option<Forwarded>,
    seen_note: String,
}
static NO_FOLLOWED: std::collections::BTreeSet<model::Id> = std::collections::BTreeSet::new();
struct Departed {
    title: String,
    rows: Vec<String>,
    notice: &'static str,
}
struct Forwarded {
    said: std::time::Instant,
    text: String,
    work: Option<(String, std::time::Instant)>,
    previous: String,
}
pub(super) type Held = (String, bool, Vec<String>, Option<(String, Vec<String>)>);
#[derive(Clone)]
struct Carried {
    source: TreeRow,
    from: usize,
    pressed: usize,
    moved: bool,
}
impl Mounted {
    fn structure_rows(&self) -> Vec<crate::sidebar::panel::StructureRow> {
        fn walk(n: &model::StructureNode, depth: usize, parent: Option<&model::StructureNode>, hidden: bool,
            m: &Mounted, names: &std::collections::BTreeMap<model::Id, String>, out: &mut Vec<crate::sidebar::panel::StructureRow>) {
            if let [only] = n.children.as_slice() {
                if depth > 0 && n.tab().is_none() && only.tab().is_some() && only.title == n.title
                    && !matches!(n.subject, Subject::Workspace { .. }) {
                    walk(only, depth, Some(n), hidden, m, names, out);
                    return;
                }
            }
            let collapsed = m.session.collapsed.contains(&n.anchor);
            let live = m.session.live.as_ref();
            let listed = n.tab().and_then(|id| live.and_then(|live| live.rows.get(id)));
            let session = listed.cloned().or_else(|| n.tab().and_then(|id| live.and_then(|live| live.bindings.get(id)))
                .map(|binding| binding.session.clone()));
            out.push(crate::sidebar::panel::StructureRow {
                anchor: n.anchor.clone(), title: n.tab().and_then(|id| names.get(id)).cloned().unwrap_or_else(|| n.title.clone()),
                depth, leaf: n.tab().is_some(),
                collapsed, count: n.children.len(), session,
                origin: n.tab().is_some() && parent.is_some_and(|parent| matches!(parent.subject, Subject::Workspace { .. })),
                listed: listed.is_some(), hidden,
                marked: n.tab().is_some_and(|id| m.marked.iter().any(|marked| marked == id)),
                workspace: match &n.subject { Subject::Workspace { id } => Some(id.clone()), _ => None },
            });
            for child in &n.children { walk(child, depth + 1, Some(n), hidden || collapsed, m, names, out); }
        }
        let mut out = Vec::new();
        let names = self.work_names();
        if let Some(root) = self.session.last.as_ref().and_then(|canvas| canvas.frame.sidebar()) {
            walk(root, 0, None, false, self, &names, &mut out);
        }
        out
    }
    fn folded_on(&self) -> Option<&String> {
        let view = self.session.state.surface.active_view.as_ref()?;
        self.session.state.surface.views.get(view)?.zoom.as_ref()
    }
    fn first_shown(&self) -> Option<String> {
        let state = &self.session.state;
        let view = state.views.get(state.surface.active_view.as_ref()?)?;
        let tabs = model::view_tabs(state, view).ok()?;
        state.surface.views.get(&view.id).and_then(|surface| surface.focus.clone()).filter(|id| tabs.contains(id))
            .or_else(|| tabs.first().cloned())
    }
    fn fold_when_unfolded(&mut self) {
        if !self.session.enabled || self.session.live.is_none() || self.folded_on().is_some() {
            return;
        }
        let Some(work) = self.first_shown() else {
            return;
        };
        let shown = self.session.intent(Intent::Zoom { work: Some(work.clone()) }).and_then(|()| self.session.focus(&work));
        if let Err(reason) = shown {
            self.session.note(reason);
        }
    }
    fn forward_notice(&mut self, window: Option<(&str, std::time::Instant)>) {
        if self.forwarded.as_ref().is_some_and(|f| window.is_some_and(|(_, said)| said == f.said)) {
            return;
        }
        if let Some(f) = self.forwarded.take() {
            if let Some((id, at)) = f.work {
                if let Some(work) = self.session.works.get_mut(&id) {
                    work.native.transcript.withdraw_status(&f.text, at);
                }
            }
            if self.session.notice == f.text {
                self.session.note(f.previous);
            }
        }
        let Some((text, said)) = window else { return; };
        let shown = self.session.input_work.clone().or_else(|| self.session.navigation.clone())
            .or_else(|| self.folded_on().cloned());
        let work = shown.and_then(|id| {
            let work = self.session.works.get_mut(&id)?;
            work.native.notice(text);
            Some((id, work.native.transcript.status_said_at()?))
        });
        let previous = self.session.notice.clone();
        if work.is_none() {
            self.session.note(text);
        }
        self.forwarded = Some(Forwarded { said, text: text.to_owned(), work, previous });
    }
    fn followed(&self) -> &std::collections::BTreeSet<model::Id> {
        self.session.live.as_ref().map_or(&NO_FOLLOWED, |live| &live.followed)
    }
    fn work_names(&self) -> std::collections::BTreeMap<model::Id, String> {
        self.session.state.tabs.keys().map(|id| (id.clone(), self.session.work_label(id))).collect()
    }
    fn unfold_work(&mut self, work: &str) -> bool {
        fn find(n: &model::StructureNode, work: &str, path: &mut Vec<String>) -> bool {
            if n.tab().is_some_and(|id| id == work) {
                return true;
            }
            path.push(n.anchor.clone());
            for child in &n.children {
                if find(child, work, path) {
                    return true;
                }
            }
            path.pop();
            false
        }
        let mut path = Vec::new();
        let Some(root) = self.session.last.as_ref().and_then(|canvas| canvas.frame.sidebar()) else {
            return false;
        };
        if !find(root, work, &mut path) {
            return false;
        }
        let mut changed = false;
        for anchor in path {
            changed |= self.session.collapsed.remove(&anchor);
        }
        changed
    }
    fn show(&mut self, work: &str) -> Result<(), String> {
        self.departed = None;
        self.unfold_work(work);
        if self.spread || self.folded_on().is_some() {
            self.session.focus(work)
        } else {
            self.session.intent(Intent::Zoom { work: Some(work.into()) }).and_then(|()| self.session.focus(work))
        }
    }
    fn focus_anchor(&self) -> Option<String> {
        let work = self.session.input_work.as_ref()?;
        self.rows.iter().find(|row| matches!(&row.subject, Subject::Tab { id } if id == work)).map(|row| row.anchor.clone())
    }
}
fn action(label: &str, intent: Intent) -> Item {
    menu_row(
        label,
        &format!(
            "/work-model {}",
            serde_json::to_string(&intent).expect("typed fixture intent")
        ),
    )
}
fn apply_item(label: &str, commands: Vec<Command>) -> Item {
    action(label, Intent::Apply { commands })
}
fn container(subject: &Subject) -> Option<Container> {
    match subject {
        Subject::Workspace { id } => Some(Container::Workspace { id: id.clone() }),
        Subject::Group { id } => Some(Container::Group { id: id.clone() }),
        _ => None,
    }
}
fn member(subject: &Subject) -> Option<Member> {
    match subject {
        Subject::Tab { id } => Some(Member::Tab { id: id.clone() }),
        Subject::Group { id } => Some(Member::Group { id: id.clone() }),
        _ => None,
    }
}
fn tail(id: &str) -> String {
    let kept: Vec<char> = id.chars().filter(char::is_ascii_alphanumeric).collect();
    kept[kept.len().saturating_sub(4)..].iter().collect()
}
fn distinct(
    names: impl Iterator<Item = (model::Id, String)>,
    suffix: impl Fn(&model::Id) -> String,
) -> std::collections::BTreeMap<model::Id, String> {
    let names: Vec<(model::Id, String)> = names.collect();
    names.iter().map(|(id, name)| {
        let repeated = names.iter().filter(|(_, other)| other == name).count() > 1;
        (id.clone(), if repeated { format!("{name} {}", suffix(id)) } else { name.clone() })
    }).collect()
}
fn relation(source: &TreeRow, to: Container, followed: &std::collections::BTreeSet<model::Id>) -> Option<Command> {
    if source.derived {
        return None;
    }
    if matches!(&to, Container::Group { id } if followed.contains(id)) {
        return None;
    }
    let member = member(&source.subject)?;
    let from_followed = matches!(&source.parent, Some(Container::Group { id }) if followed.contains(id));
    if source.parent.is_none()
        || from_followed
        || (matches!(source.subject, Subject::Group { .. })
            && matches!(source.parent, Some(Container::Group { .. }))
            && matches!(to, Container::Workspace { .. }))
    {
        Some(Command::RelationLink {
            parent: to,
            member,
            at: None,
        })
    } else {
        Some(Command::RelationMove {
            from: source.parent.clone()?,
            to,
            member,
            at: None,
        })
    }
}
impl UiLoop {
    pub(super) fn mount_work_model(&mut self, session: Session) {
        let spread = crate::settings::layout_spread();
        let mut mounted = Mounted { session, modal_owner: None, pointer_owner: None, rows: vec![], marked: vec![], tree_drag: None,
            last_report: None, chosen: None, spread, home: self.workspace_sources.current_key(), away: false, departed: None, entrance: None,
            forwarded: None, seen_note: String::new() };
        if !spread {
            mounted.fold_when_unfolded();
        }
        self.work_model_design = Some(mounted);
        self.layout_work_model_sidebar();
        self.prev_frame.clear(); self.dirty = true;
    }
    pub(super) fn open_work_model_design(&mut self) -> Result<(), String> {
        if let Some(m) = self.work_model_design.as_mut() {
            m.session.enabled = true;
        } else {
            self.work_model_design = Some(Mounted {
                session: Session::new()?,
                modal_owner: None,
                pointer_owner: None,
                rows: vec![],
                marked: vec![],
                tree_drag: None,
                last_report: None,
                chosen: None,
                spread: false,
                home: None,
                away: false,
                departed: None,
                entrance: None,
                forwarded: None,
                seen_note: String::new(),
            });
        }
        self.sides.focus(None);
        self.layout_work_model_sidebar();
        self.prev_frame.clear();
        self.dirty = true;
        Ok(())
    }
    pub(super) fn layout_work_model_sidebar(&mut self) {
        if self.sidebar.is_none() && self.work_model_design.as_ref().is_some_and(|m| m.session.enabled) {
            self.open_sidebar(false);
        }
        let Some(m) = self.work_model_design.as_mut() else {
            return;
        };
        let Some(panel) = self.sidebar.as_mut() else {
            return;
        };
        if !m.session.enabled {
            panel.set_structure(None, None, &mut self.sides);
            return;
        }
        let rows = m.structure_rows();
        let focus = m.focus_anchor();
        panel.set_structure(Some(rows), focus.as_deref(), &mut self.sides);
    }
    pub(super) fn work_model_structure_request(&mut self, anchor: &str, act: crate::sidebar::panel::StructureAct) {
        use crate::sidebar::panel::StructureAct;
        let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.enabled) else {
            return;
        };
        let Some(row) = m.rows.iter().find(|row| row.anchor == anchor).cloned() else {
            return;
        };
        let mut menu = false;
        match act {
            StructureAct::Open => match &row.subject {
                Subject::Tab { id } => {
                    if let Err(error) = m.show(id) {
                        m.session.note(error);
                    }
                    self.sides.focus(None);
                }
                _ => menu = true,
            },
            StructureAct::Menu => menu = true,
            StructureAct::Fold(true) => {
                m.session.collapsed.insert(row.anchor.clone());
            }
            StructureAct::Fold(false) => {
                m.session.collapsed.remove(&row.anchor);
            }
            StructureAct::Mark => {
                if let Subject::Tab { id } = &row.subject {
                    if let Some(at) = m.marked.iter().position(|v| v == id) {
                        m.marked.remove(at);
                    } else {
                        m.marked.push(id.clone());
                    }
                }
            }
        }
        if menu {
            self.open_work_model_menu(Some(anchor));
        }
        self.prev_frame.clear();
        self.dirty = true;
    }
    pub(super) fn work_model_canvas(
        &mut self,
        chrome: &compose::FooterChrome,
    ) -> Result<Option<Canvas>, String> {
        let Some(m) = self
            .work_model_design
            .as_mut()
            .filter(|m| m.session.enabled)
        else {
            return Ok(None);
        };
        if self.overlay.is_some() || self.palette.is_some() {
            return Ok(m.session.last.clone());
        }
        m.session.raw_hint = crate::help::raw_hint(self.leader.label());
        m.session.host_hint = chrome.hint.clone().unwrap_or_else(|| {
            self.leader.key_of("edit_layout").map_or_else(
                || format!("{} m → Work layout", self.leader.label()),
                |key| {
                    format!(
                        "{} {key}: layout · {} m: menu",
                        self.leader.label(),
                        self.leader.label()
                    )
                },
            )
        });
        if m.session.notice != m.seen_note {
            m.seen_note = m.session.notice.clone();
            if m.folded_on().is_some() && !m.seen_note.is_empty() {
                self.transcript.show_status(&m.seen_note);
            }
        }
        m.forward_notice(self.transcript.work_notice().zip(self.transcript.status_said_at()));
        let rows = if matches!(self.device, device::Device::Scroll(_)) {
            self.view.live_region() as u16
        } else {
            self.view.rows
        };
        let mut canvas = m.session.paint(self.view.main_width() as u16, rows, true)?;
        m.rows = canvas.tree.clone();
        if let Some(departed) = m.departed.as_ref() {
            let width = self.view.main_width();
            let total = canvas.rows.len();
            let body = total.saturating_sub(3);
            let rule = super::super::compose::workzone_separator(width).unwrap_or_default();
            let said = self.transcript.work_notice().unwrap_or(departed.notice);
            let lines = departed.rows.iter().map(String::as_str).chain(std::iter::repeat("")).take(body)
                .chain([rule.as_str(), said, departed.title.as_str()]);
            for (row, line) in canvas.rows.iter_mut().zip(lines.skip((body + 3).saturating_sub(total))) {
                let clean = crate::paint::truncate_cells(&crate::paint::safe_row(line), width);
                *row = format!("{clean}{}", " ".repeat(width.saturating_sub(crate::paint::cells(&clean))));
            }
            canvas.caret = None;
        }
        let entrance = m.entrance.as_ref().and_then(|session| {
            let live = m.session.live.as_ref()?;
            let work = live.rows.iter().find(|(_, row)| *row == session).map(|(work, _)| work.clone())
                .or_else(|| live.bindings.iter().find(|(_, binding)| &binding.session == session).map(|(work, _)| work.clone()))?;
            m.rows.iter().find(|row| matches!(&row.subject, Subject::Tab { id } if *id == work)).map(|row| row.anchor.clone())
        });
        if entrance.is_some() || m.chosen.is_none() {
            m.entrance = None;
        }
        self.layout_work_model_sidebar();
        if let Some(anchor) = entrance {
            self.open_work_model_menu(Some(&anchor));
        }
        Ok(Some(canvas))
    }
    pub(super) fn work_model_offers_row(&self, session: &crate::sidebar::SessionId) -> bool {
        !crate::settings::classic_layout() && self.work_model_at_home()
            && self.work_model_design.as_ref().and_then(|m| m.session.live.as_ref()).is_some_and(|live| {
                live.rows.values().any(|row| row == session) || live.bindings.values().any(|binding| &binding.session == session)
            })
    }
    fn work_model_row_entrance(&mut self, verb: &str, session: crate::sidebar::SessionId) {
        if !self.work_model_offers_row(&session) {
            return;
        }
        if verb == "spread" {
            let _ = crate::settings::set_layout_spread(true);
        }
        if !self.work_model_design.as_ref().is_some_and(|m| m.session.enabled) {
            let _ = self.work_model_control_intent(json!({"action": "toggle"}));
        }
        let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.enabled) else {
            return;
        };
        match verb {
            "spread" => {
                m.spread = true;
                if m.folded_on().is_some() {
                    if let Err(reason) = m.session.intent(Intent::Zoom { work: None }) {
                        m.session.note(reason);
                    }
                }
            }
            "menu" => m.entrance = Some(session.clone()),
            _ => {}
        }
        self.work_model_choose(session);
        self.overlay = None;
        self.sides.focus(None);
        self.prev_frame.clear();
        self.dirty = true;
    }
    pub(super) fn work_model_painted(&mut self) {
        let Some(m) = self.work_model_design.as_mut() else {
            return;
        };
        let report = json!({"model":m.session.report(),"painted":true,"model_visible":m.session.enabled&&self.overlay.is_none()&&self.palette.is_none(),"overlay":self.overlay.is_some()||self.palette.is_some(),
            "device":self.device.mode_name(),"main_zone":{"left":self.view.left_col(),"cols":self.view.main_width(),"rows":self.view.rows},
            "legacy_draft":self.input.as_str(),"mouse_owned":self.device.owns_mouse(),"resolved_layout_key":self.leader.key_of("edit_layout"),"leader":self.leader.label()});
        let fingerprint = report.to_string();
        if m.last_report.as_ref() != Some(&fingerprint) {
            if let Some(control) = self.frontend.control.as_mut() {
                control.work_model_observed(report);
            }
            m.last_report = Some(fingerprint);
        }
    }
    pub(super) fn work_model_cancel_preview(&mut self, reason: &str) {
        if let Some(m) = self.work_model_design.as_mut() {
            m.tree_drag = None;
            m.session.cancel(reason);
        }
    }
    pub(super) fn work_model_key_release(&mut self, key: KeyEvent) -> bool {
        self.work_model_design
            .as_mut()
            .is_some_and(|m| m.session.key_release(key))
    }
    pub(super) fn work_model_key(&mut self, key: KeyEvent) -> Option<Result<Option<i32>, String>> {
        let quits = key.modifiers.contains(lib_terminal_io::event::KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'd'));
        if let Some(departed) = self.work_model_design.as_mut().filter(|m| m.session.enabled && !quits).and_then(|m| m.departed.as_mut()) {
            if key.kind != lib_terminal_io::event::KeyEventKind::Release {
                departed.notice = "Original terminal ended; last frame retained; input was not sent";
                self.prev_frame.clear();
                self.dirty = true;
            }
            return Some(Ok(None));
        }
        if let Some(result) = self.live_work_key(key) { return Some(result); }
        let m = self
            .work_model_design
            .as_mut()
            .filter(|m| m.session.enabled)?;
        if m.session.key(key) {
            self.dirty = true;
            return Some(Ok(None));
        }
        if key
            .modifiers
            .contains(lib_terminal_io::event::KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'd'))
        {
            let kept = std::mem::take(&mut self.input);
            let result = self.editor_key(key);
            self.input = kept;
            return Some(result);
        }
        m.session.note(if m.session.live.is_some() { "This action is unavailable for the selected Work; the host menu remains available" }
            else { "This inert input action is unavailable; the host menu remains available" });
        self.dirty = true;
        Some(Ok(None))
    }
    pub(super) fn work_model_paste(&mut self, text: &str) -> bool {
        let Some(m) = self
            .work_model_design
            .as_mut()
            .filter(|m| m.session.enabled)
        else {
            return false;
        };
        m.session.paste(text);
        self.dirty = true;
        true
    }
    pub(super) fn work_model_at_home(&self) -> bool {
        let current = self.workspace_sources.current_key();
        self.work_model_design.as_ref().is_none_or(|m| m.home.is_none() || m.home == current)
    }
    pub(super) fn work_model_follow_workspace(&mut self) {
        let at_home = self.work_model_at_home();
        let Some(m) = self.work_model_design.as_mut() else {
            return;
        };
        if !at_home && m.session.enabled {
            m.session.enabled = false;
            m.away = true;
        } else if at_home && m.away {
            m.session.enabled = true;
            m.away = false;
        } else {
            return;
        }
        self.layout_work_model_sidebar();
        self.prev_frame.clear();
        self.dirty = true;
    }
    fn work_model_away_notice(&mut self) {
        self.transcript.show_status("The Work layout shows the workspace it was opened in; go back to that workspace to use it");
        self.dirty = true;
    }
    pub(super) fn work_model_chord(&mut self, chord: &super::super::leader::Chord) -> bool {
        if self.live_work_chord(chord) { return true; }
        use super::super::leader::Chord;
        if matches!(chord, Chord::EditLayout) && !self.work_model_at_home() {
            self.work_model_away_notice();
            return true;
        }
        if matches!(chord, Chord::EditLayout) && !crate::settings::classic_layout()
            && self.work_model_design.as_ref().is_some_and(|m| m.session.live.is_some() && !m.session.enabled) {
            let _ = self.work_model_control_intent(json!({"action": "toggle"}));
            return true;
        }
        let Some(m) = self
            .work_model_design
            .as_mut()
            .filter(|m| m.session.enabled)
        else {
            return false;
        };
        match chord {
            Chord::New => {
                if m.session.live.is_some() { return false; }
                m.session.note("Inert sources have no native New. Use the Work layout menu to link/create a Group.");
            }
            Chord::EditLayout => {
                let _ = m.session.intent(Intent::Layout);
                self.sides.focus(None);
            }
            _ => return false,
        }
        self.layout_work_model_sidebar();
        self.prev_frame.clear();
        self.dirty = true;
        true
    }
    pub(super) fn model_relative_mouse(&self, mouse: MouseEvent) -> MouseEvent {
        let mut out = mouse;
        out.column = self.view.relative_col(mouse.column);
        out
    }
    pub(super) fn work_model_held_mouse(&mut self, mouse: MouseEvent) -> bool {
        if self.live_work_mouse(mouse, true) { return true; }
        let relative = self.model_relative_mouse(mouse);
        let Some(m) = self.work_model_design.as_mut() else {
            return false;
        };
        if m.session.held_mouse(relative) {
            self.dirty = true;
            return true;
        }
        if m.session.gesture.is_some()
            && matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_))
        {
            let anchor = m.session.mouse(relative);
            if let Some(anchor) = anchor {
                self.open_work_model_menu(Some(&anchor));
            }
            self.dirty = true;
            return true;
        }
        if let Some(carried) = m.tree_drag.clone() {
            if matches!(
                mouse.kind,
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
            ) {
                let up = matches!(mouse.kind, MouseEventKind::Up(_));
                let slice = self.sidebar.as_ref().map(crate::sidebar::panel::SidebarPanel::slice);
                let over = match self.view.hit(mouse.column, mouse.row) {
                    Hit::LeftZone { row, col } => self.sides.hit(Side::Left, usize::from(row), usize::from(col)),
                    Hit::RightZone { row, col } => self.sides.hit(Side::Right, usize::from(row), usize::from(col)),
                    _ => None,
                }
                .filter(|hit| Some(hit.id) == slice)
                .map(|hit| hit.row);
                if !carried.moved {
                    if up || over == Some(carried.pressed) {
                        if up {
                            m.tree_drag = None;
                        }
                        return false;
                    }
                    if let Some(held) = m.tree_drag.as_mut() {
                        held.moved = true;
                    }
                }
                let ended = |ui: &mut Self| {
                    ui.sidebar_press = None;
                    if let Some(panel) = ui.sidebar.as_mut() {
                        panel.drag_end(&mut ui.sides);
                    }
                    ui.dirty = true;
                };
                let mut lit = None;
                let mut said = "↕ no move here".to_owned();
                if let Some(row) = over {
                    let destination = self.sidebar.as_ref().and_then(|panel| panel.structure_at_row(row)).and_then(|(index, shown)| {
                        let n = m.rows.iter().find(|n| n.anchor == shown.anchor)?;
                        let to = (!n.derived && n.anchor != carried.source.anchor).then(|| container(&n.subject)).flatten()?;
                        Some((index, to, shown.title.clone()))
                    });
                    if let Some((index, to, title)) = destination {
                        if let Some(command) = relation(&carried.source, to.clone(), m.followed()) {
                            let link = matches!(command, Command::RelationLink { .. });
                            lit = Some(index);
                            said = format!("↕ {} {title}", if link { "link into" } else { "move to" });
                            if up {
                                match m.session.apply(&[command]) {
                                    Ok(()) => m.session.note(format!("{} {to:?} · original source retained; menu can open destination",
                                        if link { "Linked, nested reference kept:" } else { "Moved reference:" })),
                                    Err(error) => m.session.note(error),
                                }
                            }
                        }
                    }
                } else if matches!(self.view.hit(mouse.column, mouse.row), Hit::Main { .. }) {
                    let target = m.session.last.as_ref().and_then(|canvas| {
                        canvas.frame.placements().iter()
                            .find(|(_, p)| design::paint::contains(p.body, relative.column, relative.row))
                            .map(|(id, _)| id.clone())
                    });
                    let unit = match &carried.source.subject {
                        Subject::Tab { id } => Some(Unit::Work { id: id.clone() }),
                        Subject::Group { .. } => Some(Unit::Context { anchor: carried.source.anchor.clone() }),
                        _ => None,
                    };
                    if let (Some(target), Some(unit)) = (target, unit) {
                        match m.session.preview_move(unit, &target, Edge::Right) {
                            Ok(_) => "↕ place it here".clone_into(&mut said),
                            Err(error) => m.session.note(error),
                        }
                    }
                    if up && m.session.candidate.is_some() {
                        if let Err(error) = m.session.commit() {
                            m.session.note(error);
                        }
                    }
                }
                if up {
                    if m.session.candidate.is_some() {
                        m.session.cancel("Dropped off the layout; placement preview cancelled");
                    }
                    m.tree_drag = None;
                    ended(self);
                } else {
                    if let Some(panel) = self.sidebar.as_mut() {
                        panel.structure_drag(&mut self.sides, carried.from, lit, &said);
                    }
                    self.dirty = true;
                }
                return true;
            }
        }
        false
    }
    pub(super) fn work_model_press(&mut self, slice_row: usize) {
        let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.enabled) else {
            return;
        };
        m.tree_drag = None;
        let Some((from, anchor)) = self.sidebar.as_ref()
            .and_then(|panel| panel.structure_at_row(slice_row).map(|(from, shown)| (from, shown.anchor.clone())))
        else {
            return;
        };
        let Some(source) = m.rows.iter().find(|row| row.anchor == anchor).cloned() else {
            return;
        };
        if matches!(source.subject, Subject::Tab { .. } | Subject::Group { .. }) && !source.derived {
            m.tree_drag = Some(Carried {
                source,
                from,
                pressed: slice_row,
                moved: false,
            });
        }
    }
    pub(super) fn work_model_mouse(&mut self, mouse: MouseEvent) -> bool {
        let relative = self.model_relative_mouse(mouse);
        let active = self
            .work_model_design
            .as_ref()
            .is_some_and(|m| m.session.enabled);
        if !active {
            return false;
        }
        match self.view.hit(mouse.column, mouse.row) {
            Hit::Main { .. } => {
                if self.work_model_design.as_ref().is_some_and(|m| m.departed.is_some()) {
                    if matches!(mouse.kind, lib_terminal_io::event::MouseEventKind::Down(_)) {
                        if let Some(m) = self.work_model_design.as_mut() { m.departed = None; }
                        self.prev_frame.clear();
                        self.dirty = true;
                    }
                    return true;
                }
                if self.live_work_mouse(mouse, false) { return true; }
                let anchor = self
                    .work_model_design
                    .as_mut()
                    .unwrap()
                    .session
                    .mouse(relative);
                if let Some(anchor) = anchor {
                    self.open_work_model_menu(Some(&anchor));
                }
                self.sides.focus(None);
                self.dirty = true;
                true
            }
            _ => false,
        }
    }
    pub(super) fn work_model_command(&mut self, command: &str) -> bool {
        if command.starts_with("/work-model") && !self.work_model_at_home() {
            self.work_model_away_notice();
            return true;
        }
        if let Some(rest) = command.strip_prefix("/work-model-row ") {
            if let Some((verb, value)) = rest.split_once(' ') {
                if let Ok(session) = serde_json::from_str::<crate::sidebar::SessionId>(value) {
                    self.work_model_row_entrance(verb, session);
                }
            }
            return true;
        }
        if let Some(value) = command.strip_prefix("/work-model-native ") {
            let result = serde_json::from_str::<String>(value).map_err(|e|e.to_string()).and_then(|id|self.open_work_native_menu(&id));
            if let Err(reason) = result { if let Some(m) = self.work_model_design.as_mut() { m.session.note(reason); } }
            return true;
        }
        let Some(text) = command.strip_prefix("/work-model ") else {
            return false;
        };
        if text == "menu" {
            self.open_work_model_menu(None);
            return true;
        }
        let result = serde_json::from_str::<Value>(text)
            .map_err(|e| e.to_string())
            .and_then(|value| self.work_model_control_intent(value));
        if let Err(error) = result {
            if let Some(m) = self.work_model_design.as_mut() {
                m.session.note(error);
            }
        }
        true
    }
    pub(super) fn work_model_control_intent(&mut self, value: Value) -> Result<(), String> {
        let intent: Intent = serde_json::from_value(value).map_err(|e| e.to_string())?;
        let m = self
            .work_model_design
            .as_mut()
            .ok_or("Work model display is not open")?;
        m.departed = None;
        let was_on = m.session.enabled;
        let was_folded = m.folded_on().is_some();
        let result = m.session.intent(intent);
        if let Err(error) = &result {
            m.session.note(error.clone());
        }
        if m.folded_on().is_some() {
            if was_on && !was_folded && result.is_ok() {
                let _ = crate::settings::set_layout_spread(false);
            }
            m.spread = false;
        } else if was_on && was_folded && result.is_ok() {
            m.spread = true;
            let _ = crate::settings::set_layout_spread(true);
            m.session.note("Every session of this view is shown · Fold in the menu shows one");
        }
        if !was_on && m.session.enabled {
            m.spread = crate::settings::layout_spread();
            self.work_model_keep_the_open_session();
            if let Some(m) = self.work_model_design.as_mut() {
                let held = m.session.input_work.as_ref().filter(|id| m.session.state.tabs.contains_key(*id)).map(|id| m.session.work_label(id));
                m.session.note(match held {
                    Some(title) => format!("Work layout on · keys go to {title}"),
                    None => "Work layout on · open a session from the sidebar or start one with New".to_owned(),
                });
            }
        }
        self.overlay = None;
        self.layout_work_model_sidebar();
        self.sides.focus(None);
        self.prev_frame.clear();
        self.dirty = true;
        result
    }
    pub(super) fn work_model_choose(&mut self, session: crate::sidebar::SessionId) {
        self.choose_work_session(session, false);
    }
    pub(super) fn work_model_choose_split(&mut self, session: crate::sidebar::SessionId) {
        self.choose_work_session(session, true);
    }
    fn choose_work_session(&mut self, session: crate::sidebar::SessionId, split: bool) {
        if let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.live.is_some() && m.session.enabled) {
            m.chosen = Some((session, split));
            if split {
                if let Some(live) = m.session.live.as_mut() { live.refresh_requested = true; }
            }
        }
        self.work_model_settle_choice();
    }
    pub(super) fn work_model_settle_choice(&mut self) {
        let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.enabled) else {
            return;
        };
        let Some((chosen, split)) = m.chosen.as_ref() else {
            return;
        };
        let Some(work) = m.session.live.as_ref().and_then(|live| {
            live.rows.iter().find(|(_, row)| *row == chosen).map(|(work, _)| work.clone())
                .or_else(|| live.bindings.iter().find(|(_, binding)| &binding.session == chosen).map(|(work, _)| work.clone()))
        }) else {
            return;
        };
        if !m.session.works.contains_key(&work) {
            return;
        }
        let split = *split;
        m.chosen = None;
        if !split && m.session.navigation.as_ref() == Some(&work) && m.session.input_work.as_ref() == Some(&work) {
            if m.unfold_work(&work) {
                self.layout_work_model_sidebar();
                self.dirty = true;
            }
            return;
        }
        let shown = if split && m.folded_on().is_some() {
            m.session.intent(Intent::Zoom { work: None })
        } else {
            Ok(())
        }.and_then(|()| {
            m.spread |= split;
            m.show(&work)
        });
        if let Err(reason) = shown {
            m.session.note(reason);
        }
        self.sides.focus(None);
        self.prev_frame.clear();
        self.dirty = true;
    }
    pub(super) fn work_model_classic(&mut self) {
        if !crate::settings::classic_layout() {
            return;
        }
        let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.live.is_some() && m.session.enabled) else {
            return;
        };
        m.session.enabled = false;
        m.chosen = None;
        self.layout_work_model_sidebar();
        self.prev_frame.clear();
        self.dirty = true;
    }
    pub(super) fn work_model_held(&self) -> Option<Held> {
        let m = self.work_model_design.as_ref().filter(|m| m.session.live.is_some() && m.session.enabled)?;
        let view = m.session.state.surface.active_view.as_ref()?;
        let folded = m.session.state.surface.views.get(view).and_then(|surface| surface.zoom.clone());
        let held = folded.clone().or_else(|| m.session.input_work.clone())?;
        let order = m.rows.iter().filter_map(|row| match &row.subject {
            Subject::Tab { id } => Some(id.clone()),
            _ => None,
        }).collect();
        let frame = m.session.works.get(&held).filter(|work| !work.rows.is_empty()).and_then(|work| {
            let tab = m.session.state.tabs.get(&held)?;
            (work.native.kind(tab.kind) == model::TabKind::Terminal).then(|| (tab.title.clone(), work.rows.clone()))
        });
        Some((held, folded.is_some(), order, frame))
    }
    pub(super) fn work_model_follow_departure(&mut self, before: Option<Held>) {
        let Some((held, _, order, frame)) = before else {
            return;
        };
        let departed = frame.map(|(title, rows)| Departed { title, rows, notice: "Original terminal ended; last frame retained" });
        let Some(m) = self.work_model_design.as_mut().filter(|m| m.session.live.is_some() && m.session.enabled) else {
            return;
        };
        if m.session.state.tabs.contains_key(&held) {
            return;
        }
        let at = order.iter().position(|id| *id == held).unwrap_or(0);
        let Some(next) = order[at..].iter().chain(order[..at].iter().rev())
            .find(|id| m.session.state.tabs.contains_key(*id)).cloned() else {
            m.departed = departed;
            self.prev_frame.clear();
            self.dirty = true;
            return;
        };
        match m.show(&next) {
            Ok(()) => {
                let title = m.session.state.tabs.get(&next).map(|tab| tab.title.clone()).unwrap_or_default();
                m.session.note(format!("The session you were in left this view · now on {title}"));
            }
            Err(reason) => m.session.note(reason),
        }
        m.departed = departed;
        self.prev_frame.clear();
        self.dirty = true;
    }
    fn work_model_keep_the_open_session(&mut self) {
        let open = self.active_session();
        let Some(m) = self.work_model_design.as_mut() else {
            return;
        };
        let kept = open.and_then(|open| m.session.live.as_ref().and_then(|live| {
            live.rows.iter().find(|(_, row)| **row == open).map(|(work, _)| work.clone())
                .or_else(|| live.bindings.iter().find(|(_, binding)| binding.session == open).map(|(work, _)| work.clone()))
        }));
        let Some(work) = kept.or_else(|| m.first_shown()) else {
            return;
        };
        let shown = if m.spread {
            let unfolded = if m.folded_on().is_some() { m.session.intent(Intent::Zoom { work: None }) } else { Ok(()) };
            unfolded.and_then(|()| m.session.focus(&work))
        } else {
            m.session.intent(Intent::Zoom { work: Some(work.clone()) }).and_then(|()| m.session.focus(&work))
        };
        if let Err(reason) = shown {
            m.session.note(reason);
        }
    }
    pub(super) fn open_work_model_menu(&mut self, anchor: Option<&str>) {
        let Some(m) = self.work_model_design.as_ref() else {
            return;
        };
        let s = &m.session;
        let state = &s.state;
        let Some(view_id) = state.surface.active_view.as_ref() else {
            let mut items = state.views.values().map(|view| apply_item(&format!("Open View: {}", view.name),
                vec![Command::ViewActivate { id: Some(view.id.clone()) }])).collect::<Vec<_>>();
            if s.live.is_some() { items.push(action("Refresh original sources", Intent::RefreshSources)); }
            items.push(action("Classic view (the layout is kept)", Intent::Toggle));
            self.overlay = Some(Overlay::menu("Choose a View · original sources retained", items));
            self.menu_object = None; self.sides.focus(None); self.dirty = true;
            return;
        };
        let view = &state.views[view_id];
        let followed = m.followed();
        let works = m.work_names();
        let groups = distinct(state.groups.values().map(|g| (g.id.clone(), g.name.clone())), |id| tail(id));
        let views = distinct(state.views.values().map(|v| (v.id.clone(), v.name.clone())), |id| tail(id));
        let node = anchor.and_then(|a| s.last.as_ref()?.frame.sidebar()?.find(a));
        let context = anchor.and_then(|a| {
            s.last
                .as_ref()?
                .frame
                .contexts()
                .values()
                .find(|c| c.anchor == a)
        });
        let subject = node
            .map(|n| n.subject.clone())
            .or_else(|| context.map(|c| c.subject.clone()));
        let derived = node
            .and_then(|n| {
                if let ScopeRole::Derived { rule } = &n.role {
                    Some(rule)
                } else {
                    None
                }
            })
            .or_else(|| {
                context.and_then(|c| {
                    if let ScopeRole::Derived { rule } = &c.role {
                        Some(rule)
                    } else {
                        None
                    }
                })
            });
        let mut items = Vec::new();
        if let Some((frame, group)) = s.last.as_ref().map(|canvas| &canvas.frame).zip(context)
            .filter(|(_, group)| matches!(group.subject, Subject::Group { .. }))
        {
            let contains = |id: &str| {
                let mut at = frame.contexts().get(id);
                for _ in 0..frame.contexts().len() {
                    let Some(current) = at else { break; };
                    if current.id == group.id { return true; }
                    at = current.parent.as_ref().and_then(|parent| frame.contexts().get(parent));
                }
                false
            };
            let placements = frame.placements();
            if let Some(beside) = frame.input_target().as_deref()
                .filter(|work| placements.get(*work).is_some_and(|p| !contains(&p.context)))
            {
                items.push(apply_item("Place group beside focused work", vec![Command::LayoutMoveContext {
                    view: view_id.clone(), anchor: group.anchor.clone(), beside: beside.to_owned(),
                    axis: model::Axis::Horizontal, ratio_millis: 500, before: false,
                }]));
            }
            let tabs: Vec<_> = placements.iter().filter(|(_, p)| contains(&p.context)).map(|(work, _)| work.clone()).collect();
            if tabs.len() > 1 {
                items.push(apply_item("Stack visible group work", vec![Command::LayoutStack { view: view_id.clone(), tabs }]));
            }
        }
        if let Some(rule) = derived {
            items.push(apply_item(
                "Remove this grouping rule (keep object tags)",
                vec![Command::ViewRules {
                    view: view_id.clone(),
                    filters: view.policy.filters.clone(),
                    grouping: view
                        .policy
                        .grouping
                        .iter()
                        .filter(|r| &r.id != rule)
                        .cloned()
                        .collect(),
                }],
            ));
            if let Some(current) = view.policy.grouping.iter().find(|r| &r.id == rule) {
                for tag in state.tags.keys() {
                    let mut grouping = view.policy.grouping.clone();
                    let r = grouping.iter_mut().find(|r| r.id == current.id).unwrap();
                    if !r.tags.insert(tag.clone()) {
                        r.tags.remove(tag);
                    }
                    if !r.tags.is_empty() {
                        items.push(apply_item(
                            &format!("Toggle grouping criterion #{}", state.tags[tag].name),
                            vec![Command::ViewRules {
                                view: view_id.clone(),
                                filters: view.policy.filters.clone(),
                                grouping,
                            }],
                        ));
                    }
                }
            }
        } else {
            items.push(action(if s.live.is_some() { "Edit layout: move or resize the sessions" } else { "Edit layout (same core candidate)" }, Intent::Layout));
            for id in &view.hidden {
                if let Some(work) = state.tabs.get(id) {
                    items.push(apply_item(
                        &format!("Show hidden {}", works.get(id).map_or(work.title.as_str(), String::as_str)),
                        vec![Command::ViewShow {
                            view: view_id.clone(),
                            tab: id.clone(),
                        }],
                    ));
                }
            }
            for tag in state.tags.values() {
                let scope = subject.clone();
                let mut filters = view.policy.filters.clone();
                filters.retain(|f| f.scope != scope);
                filters.push(model::FilterRule {
                    scope: scope.clone(),
                    anchor: None,
                    tags: std::collections::BTreeSet::from([tag.id.clone()]),
                    branch: false,
                });
                items.push(apply_item(
                    &format!(
                        "Filter {} by #{}",
                        scope
                            .as_ref()
                            .map_or("View root".into(), |s| s.title(state).unwrap_or_default()),
                        tag.name
                    ),
                    vec![Command::ViewRules {
                        view: view_id.clone(),
                        filters,
                        grouping: view.policy.grouping.clone(),
                    }],
                ));
                if let Some(scope) = scope.filter(|s| !matches!(s, Subject::Tab { .. })) {
                    let mut grouping = view.policy.grouping.clone();
                    grouping.retain(|g| g.scope != scope);
                    grouping.push(model::GroupRule {
                        id: String::new(),
                        scope,
                        anchor: None,
                        tags: std::collections::BTreeSet::from([tag.id.clone()]),
                    });
                    items.push(apply_item(
                        &format!("Group immediate children by #{}", tag.name),
                        vec![Command::ViewRules {
                            view: view_id.clone(),
                            filters: view.policy.filters.clone(),
                            grouping,
                        }],
                    ));
                }
            }

            if let Some(subject) = subject.as_ref() {
                if let Subject::Tab { id } = subject {
                    if s.live.is_some() {
                        items.push(menu_row("Original terminal / Chat actions", &format!("/work-model-native {}", serde_json::to_string(id).expect("Work ID"))));
                    }
                    items.push(action(
                        "Select this Work",
                        Intent::Focus { work: id.clone() },
                    ));
                    items.push(action(
                        "Fold: show this session alone",
                        Intent::Zoom {
                            work: Some(id.clone()),
                        },
                    ));
                    items.push(apply_item(
                        "Hide from this View; preserve source",
                        vec![Command::ViewHide {
                            view: view_id.clone(),
                            tab: id.clone(),
                        }],
                    ));
                    items.push(action(
                        if s.live.is_some() { "Retry the same original read" } else { "Retry the same inert read" },
                        Intent::Recover { work: id.clone() },
                    ));
                    for other in state.views.values().filter(|v| &v.id != view_id) {
                        let eligible =
                            model::view_tabs(state, other).is_ok_and(|ids| ids.contains(id));
                        if eligible {
                            items.push(apply_item(
                                &format!("Move to {} and open", views.get(&other.id).map_or(other.name.as_str(), String::as_str)),
                                vec![Command::LayoutTransfer {
                                    from: view_id.clone(),
                                    to: other.id.clone(),
                                    tab: id.clone(),
                                    activate: true,
                                }],
                            ));
                        } else {
                            items.push(menu_row(
                                &format!(
                                    "{} excludes this Work · edit scope separately",
                                    views.get(&other.id).map_or(other.name.as_str(), String::as_str)
                                ),
                                "",
                            ));
                        }
                    }
                } else if let Some(anchor) = anchor {
                    items.push(apply_item(
                        "Fold only this occurrence",
                        vec![Command::ViewFoldOccurrence {
                            view: view_id.clone(),
                            anchor: anchor.into(),
                            folded: true,
                        }],
                    ));
                    items.push(apply_item(
                        "Expand this occurrence",
                        vec![Command::ViewFoldOccurrence {
                            view: view_id.clone(),
                            anchor: anchor.into(),
                            folded: false,
                        }],
                    ));
                }
                let unit = match subject {
                    Subject::Tab { id } => Some(Unit::Work { id: id.clone() }),
                    _ => anchor.map(|a| Unit::Context { anchor: a.into() }),
                };
                if let (Some(unit), Some(canvas)) = (unit, s.last.as_ref()) {
                    for target in canvas.frame.placements().keys() {
                        items.push(action(
                            &format!("Preview area beside {}", works.get(target).map_or(state.tabs[target].title.as_str(), String::as_str)),
                            Intent::Move {
                                unit: unit.clone(),
                                target: target.clone(),
                                edge: Edge::Right,
                            },
                        ));
                    }
                }
                if let Some(row) = node.map(|n| TreeRow {
                    anchor: n.anchor.clone(),
                    subject: n.subject.clone(),
                    parent: n.edge_parent.clone(),
                    derived: n.derived,
                    text: n.title.clone(),
                }) {
                    for g in state.groups.values() {
                        if let Some(command) = relation(&row, Container::Group { id: g.id.clone() }, followed)
                        {
                            if model::apply(state, &[command.clone()]).is_ok()
                            {
                                items.push(apply_item(
                                    &format!("Move/link reference to Group {}", groups.get(&g.id).map_or(g.name.as_str(), String::as_str)),
                                    vec![command],
                                ));
                            }
                        }
                    }
                    for (index, w) in state.workspaces.values().enumerate() {
                        if let Some(command) =
                            relation(&row, Container::Workspace { id: w.id.clone() }, followed)
                        {
                            let link = matches!(command, Command::RelationLink { .. });
                            items.push(apply_item(
                                &format!(
                                    "{} [{}] {} · {} / {} · original source kept",
                                    if link {
                                        "Link, keep nested ref →"
                                    } else {
                                        "Move reference →"
                                    },
                                    index + 1,
                                    w.name,
                                    w.source.machine,
                                    w.source.native_workspace
                                ),
                                vec![command],
                            ));
                        }
                    }
                }
                for tag in state.tags.values() {
                    items.push(apply_item(
                        &format!("Attach #{} to this {:?} only", tag.name, subject),
                        vec![Command::TagAttach {
                            tag: tag.id.clone(),
                            subject: subject.clone(),
                        }],
                    ));
                }
                if let Some(parent) = container(subject)
                    .filter(|parent| !matches!(parent, Container::Group { id } if followed.contains(id)))
                {
                    for work in state.tabs.values() {
                        items.push(apply_item(
                            &format!("Link existing {} here", works.get(&work.id).map_or(work.title.as_str(), String::as_str)),
                            vec![Command::RelationLink {
                                parent: parent.clone(),
                                member: Member::Tab {
                                    id: work.id.clone(),
                                },
                                at: None,
                            }],
                        ));
                    }
                    let mut n = 1;
                    while state.groups.contains_key(&format!("new-group-{n}")) {
                        n += 1;
                    }
                    let id = format!("new-group-{n}");
                    items.push(apply_item(
                        "Create a Group here",
                        vec![
                            Command::GroupCreate {
                                id: id.clone(),
                                name: "New Group".into(),
                            },
                            Command::RelationLink {
                                parent,
                                member: Member::Group { id },
                                at: None,
                            },
                        ],
                    ));
                }
            }
            if !m.marked.is_empty() {
                items.push(apply_item(
                    &format!("Stack the {} marked Works", m.marked.len()),
                    vec![Command::LayoutStack {
                        view: view_id.clone(),
                        tabs: m.marked.clone(),
                    }],
                ));
            }
            let folded = state.surface.views.get(view_id).is_some_and(|surface| surface.zoom.is_some());
            let here = s.input_work.clone().or_else(|| s.navigation.clone()).filter(|id| state.tabs.contains_key(id));
            if folded {
                items.push(action(
                    "Spread: show every session of this view",
                    Intent::Zoom { work: None },
                ));
            } else if let Some(work) = here.filter(|_| !matches!(subject, Some(Subject::Tab { .. }))) {
                items.push(action(
                    "Fold: show this session alone",
                    Intent::Zoom { work: Some(work) },
                ));
            }
            items.push(apply_item(
                "Clear filters and grouping",
                vec![Command::ViewRules {
                    view: view_id.clone(),
                    filters: vec![],
                    grouping: vec![],
                }],
            ));
            for (index, w) in state.workspaces.values().enumerate() {
                items.push(apply_item(
                    &format!("Show workspace [{}] {} · {} / {}",
                        index + 1, w.name, w.source.machine, w.source.native_workspace),
                    vec![Command::ViewScope {
                        view: view_id.clone(),
                        scope: ModelSelection::Workspace { id: w.id.clone() },
                    }],
                ));
            }
            for p in state.projects.values() {
                items.push(apply_item(
                    &format!("Show project {}", p.name),
                    vec![Command::ViewScope {
                        view: view_id.clone(),
                        scope: ModelSelection::Project { id: p.id.clone() },
                    }],
                ));
            }
            for (basis, label) in [
                (model::Basis::Organization, "Arrange by groups"),
                (model::Basis::Origin, "Arrange by machine and workspace"),
                (model::Basis::Flat, "Arrange as one list"),
            ] {
                items.push(apply_item(
                    label,
                    vec![Command::ViewBasis {
                        view: view_id.clone(),
                        basis,
                    }],
                ));
            }
            if s.live.is_none() {
            for id in state.tabs.keys() {
                items.push(action(
                    &format!("Simulate unavailable read: {id}"),
                    Intent::Availability {
                        work: id.clone(),
                        value: design::Availability::Unreachable {
                            reason: "synthetic read unavailable".into(),
                        },
                    },
                ));
                items.push(action(
                    &format!("Recover same read: {id}"),
                    Intent::Recover { work: id.clone() },
                ));
            }
            for op in s.operations.values().filter(|o| !o.observed) {
                items.push(action(
                    &format!("Inspect original operation {}", op.id),
                    Intent::ObserveOperation {
                        operation: op.id.clone(),
                    },
                ));
            }
            for case in ["default", "nested", "empty"] {
                items.push(action(
                    &format!("Load synthetic {case} case"),
                    Intent::Reset { case: case.into() },
                ));
            }
            } else if let Some(live) = s.live.as_ref() {
                items.push(action("Refresh the sessions", Intent::RefreshSources));
                if live.desired.is_some() { items.push(action("Retry saving the retained display", Intent::RetrySurface)); }
                for operation in live.uncertain.keys() {
                    items.push(action(&format!("Inspect original operation {operation}"), Intent::ObserveOperation { operation: operation.clone() }));
                }
            }
            items.push(action(
                if s.enabled {
                    "Classic view (the layout is kept)"
                } else {
                    "Show the Work layout"
                },
                Intent::Toggle,
            ));
        }
        self.overlay = Some(Overlay::menu(
            if derived.is_some() {
                "Computed bucket · rule actions"
            } else if s.live.is_some() { "Work layout" } else {
                "Work model · inert actions"
            },
            items,
        ));
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }
}

