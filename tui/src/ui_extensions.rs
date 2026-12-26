use std::collections::{BTreeMap, BTreeSet};
pub use lib_ui_package::{Capability, CanonicalSnapshot, NodeStatus, Presentation, SurfaceModel, SurfaceNode, ViewScope};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FoldMode {
    #[default]
    ActiveTurn,
    Expanded,
    Compact,
}

impl FoldMode {
    pub fn parse(value: &str) -> Self {
        match value {
            "expanded" => Self::Expanded,
            "compact" => Self::Compact,
            _ => Self::ActiveTurn,
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::ActiveTurn => Self::Expanded,
            Self::Expanded => Self::Compact,
            Self::Compact => Self::ActiveTurn,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ActiveTurn => "active",
            Self::Expanded => "all",
            Self::Compact => "turns",
        }
    }
}

fn is_run_wrapper(node: &SurfaceNode) -> bool {
    node.parent_id.is_some()
        && node.label.eq_ignore_ascii_case("run")
        && node.status.is_none()
        && node.preview.is_none()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContributionKey {
    pub package: String,
    pub instance_epoch: String,
    pub local_id: String,
}

pub trait UiExtensionHost: Send {
    fn set_wake(&mut self, _wake: crate::terminal_source::Wake) {}
    fn enabled(&self) -> bool { false }
    fn set_enabled(&mut self, enabled: bool) -> Result<(), String>;
    fn publish_snapshot(&mut self, snapshot: CanonicalSnapshot) -> Result<(), String>;
    fn poll(&mut self) -> Option<UiExtensionUpdate>;
    fn shutdown(&mut self) -> Result<(),String> { Ok(()) }
}

#[derive(Clone, Debug)]
pub enum UiExtensionUpdate {
    Mount { package: String, instance_epoch: String, contribution_id: String, label: String, capabilities: Vec<Capability> },
    Model { package: String, model: SurfaceModel },
    Disconnected { package: String, instance_epoch: String, reason: String },
    Status { reason: String },
    Catalog { packages: usize },
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub key: ContributionKey,
    pub visible: bool,
    pub presentation: Presentation,
    pub fold_mode: FoldMode,
    model: Option<SurfaceModel>,
    selected: Option<String>,
    active_turn: Option<String>,
    collapsed: BTreeSet<String>,
    unfolded: BTreeSet<String>,
    first: usize,
    follow_tail: bool,
    height: usize,
    compact_layout: bool,
    top_select: bool,
}
impl Surface {
    pub fn model(&self) -> Option<&SurfaceModel> { self.model.as_ref() }
    pub fn selected(&self) -> Option<&SurfaceNode> {
        self.model.as_ref()?.nodes.iter().find(|node| Some(&node.id) == self.selected.as_ref())
    }
    pub fn first(&self) -> usize { self.first }
    pub fn active_turn(&self) -> Option<&str> { self.active_turn.as_deref() }
    pub fn set_active_turn(&mut self, turn: Option<String>) {
        if self.active_turn == turn { return; }
        let anchor = self.rows().get(self.first).map(|n| n.id.clone());
        self.active_turn = turn;
        let rows = self.rows();
        if let Some(target) = anchor.and_then(|id| rows.iter().position(|n| n.id == id)) {
            self.first = target.min(rows.len().saturating_sub(self.height));
        } else {
            self.first = self.first.min(rows.len().saturating_sub(self.height));
        }
    }
    pub fn set_fold_mode(&mut self, mode: FoldMode) {
        let anchor = self.rows().get(self.first).map(|n| n.id.clone());
        self.fold_mode = mode;
        self.presentation = if mode == FoldMode::Compact { Presentation::Compact } else { Presentation::Expanded };
        self.collapsed.clear();
        self.unfolded.clear();
        if mode == FoldMode::Compact {
            if let Some(root) = self.selected.as_deref().map(|id| self.top_ancestor(id)) {
                self.selected = Some(root);
            }
        }
        let rows = self.rows();
        let target = anchor.and_then(|id| rows.iter().position(|n| n.id == id))
            .or_else(|| rows.iter().position(|n| Some(&n.id) == self.selected.as_ref()))
            .unwrap_or(0);
        self.first = target.min(rows.len().saturating_sub(self.height));
    }
    pub fn effective_parent<'a>(&'a self, node: &'a SurfaceNode) -> Option<&'a str> {
        let model = self.model.as_ref()?;
        let mut parent = node.parent_id.as_deref();
        for _ in 0..8 {
            let id = parent?;
            let Some(found) = model.nodes.iter().find(|n| n.id == id) else { return None; };
            if !is_run_wrapper(found) { return Some(found.id.as_str()); }
            parent = found.parent_id.as_deref();
        }
        None
    }
    pub fn depth_of(&self, node: &SurfaceNode) -> usize {
        let Some(model) = self.model.as_ref() else { return 0; };
        let mut depth = 0;
        let mut current = node;
        while let Some(pid) = self.effective_parent(current) {
            depth += 1;
            if depth >= 8 { break; }
            let Some(parent) = model.nodes.iter().find(|n| n.id == pid) else { break; };
            current = parent;
        }
        depth
    }
    pub fn top_ancestor(&self, id: &str) -> String {
        let Some(model) = self.model.as_ref() else { return id.to_owned(); };
        let mut cur = id;
        for _ in 0..8 {
            let Some(node) = model.nodes.iter().find(|n| n.id == cur) else { break; };
            let Some(pid) = self.effective_parent(node) else { break; };
            cur = pid;
        }
        cur.to_owned()
    }
    pub fn has_children(&self, id: &str) -> bool {
        self.model.as_ref().is_some_and(|model| {
            model.nodes.iter().any(|n| !is_run_wrapper(n) && self.effective_parent(n) == Some(id))
        })
    }
    fn default_unfolded_turn(&self) -> Option<&str> {
        if let Some(active) = self.active_turn.as_deref() {
            return Some(active);
        }
        let model = self.model.as_ref()?;
        model.nodes.iter().rev()
            .find(|n| !is_run_wrapper(n) && self.effective_parent(n).is_none() && n.source_origin.is_some())
            .map(|n| n.id.as_str())
    }
    pub fn is_folded(&self, id: &str) -> bool {
        if self.collapsed.contains(id) { return true; }
        if self.unfolded.contains(id) { return false; }
        match self.fold_mode {
            FoldMode::Expanded => false,
            FoldMode::Compact => true,
            FoldMode::ActiveTurn => self.default_unfolded_turn() != Some(id),
        }
    }
    pub fn fold_node(&mut self, id: &str, collapse: bool) -> bool {
        if !self.has_children(id) { return false; }
        let before = self.is_folded(id);
        if collapse {
            self.unfolded.remove(id);
            self.collapsed.insert(id.to_owned());
        } else {
            self.collapsed.remove(id);
            self.unfolded.insert(id.to_owned());
        }
        if before == collapse { return false; }
        let (keep_selected, len) = {
            let rows = self.rows();
            let keep = self.selected.as_deref().is_some_and(|sel| rows.iter().any(|n| n.id == sel));
            (keep, rows.len())
        };
        if self.selected.is_some() && !keep_selected {
            self.selected = Some(id.to_owned());
        }
        self.first = self.first.min(len.saturating_sub(self.height));
        true
    }
    pub fn toggle_fold(&mut self, id: &str) -> bool {
        let folded = self.is_folded(id);
        self.fold_node(id, !folded)
    }
    pub(crate) fn turn_activity(&self, id: &str) -> (bool, bool) {
        let Some(model) = self.model.as_ref() else { return (false, false); };
        let mut failed = false;
        let mut running = false;
        for node in &model.nodes {
            if is_run_wrapper(node) || node.id == id { continue; }
            if self.top_ancestor(&node.id) == id {
                if matches!(node.status, Some(NodeStatus::Failed | NodeStatus::Cancelled)) { failed = true; }
                if matches!(node.status, Some(NodeStatus::Running | NodeStatus::Pending)) { running = true; }
            }
        }
        (failed, running)
    }
    pub fn turn_number(&self, id: &str) -> Option<usize> {
        let model = self.model.as_ref()?;
        let mut idx = 0usize;
        for node in &model.nodes {
            if !is_run_wrapper(node) && self.effective_parent(node).is_none() && node.source_origin.is_some() {
                idx += 1;
                if node.id == id { return Some(idx); }
            }
        }
        None
    }
    pub fn is_last_sibling(&self, node: &SurfaceNode, rows: &[&SurfaceNode], at: usize) -> bool {
        let parent = self.effective_parent(node);
        for next in rows.iter().skip(at + 1) {
            let np = self.effective_parent(next);
            if np == parent { return false; }
            if self.depth_of(next) < self.depth_of(node) { return true; }
        }
        true
    }
    pub fn follow_tail(&mut self, follow: bool) { self.follow_tail = follow; if follow {self.first=self.rows().len().saturating_sub(self.height);} }
    pub fn set_viewport(&mut self, height:usize) {
        self.height=height;
        self.first=if self.follow_tail {self.rows().len().saturating_sub(height)}else{self.first.min(self.rows().len().saturating_sub(height))};
    }
    pub fn set_compact_layout(&mut self, compact:bool) {
        if self.compact_layout==compact{return;}
        let anchor=self.rows().get(self.first).map(|n|n.id.clone());
        let requested=self.presentation;
        if compact {self.set_presentation(Presentation::Compact);}
        self.compact_layout=compact;self.presentation=requested;
        let rows=self.rows();
        self.first=anchor.and_then(|id|rows.iter().position(|n|n.id==id)).or_else(||rows.iter().position(|n|Some(&n.id)==self.selected.as_ref())).unwrap_or(self.first);
        self.set_viewport(self.height);
    }
    pub fn set_presentation(&mut self, presentation:Presentation) {
        if self.presentation==presentation{return;}
        let mode = if presentation == Presentation::Compact { FoldMode::Compact } else { FoldMode::parse(&crate::settings::right_sidebar_mode()) };
        self.set_fold_mode(mode);
        self.presentation = presentation;
    }
    pub fn scroll(&mut self, delta: i32, height: usize) {
        let count = self.rows().len();
        self.first = self.first.saturating_add_signed(delta as isize).min(count.saturating_sub(height));
        self.follow_tail = false;
    }
    pub fn select(&mut self, id: &str) -> bool {
        if !self.model.as_ref().is_some_and(|m| m.nodes.iter().any(|n| n.id == id)) { return false; }
        self.selected = Some(id.to_owned());
        true
    }
    pub fn step(&mut self, delta: i32, height: usize) {
        let rows = self.rows();
        if rows.is_empty() { return; }
        let at = rows.iter().position(|node| Some(&node.id) == self.selected.as_ref()).unwrap_or(0);
        let next = at.saturating_add_signed(delta as isize).min(rows.len()-1);
        let id = rows[next].id.clone();
        self.selected = Some(id);
        if next < self.first { self.first = next; }
        if next >= self.first + height.max(1) { self.first = next + 1 - height.max(1); }
        self.follow_tail = false;
    }
    pub fn rows(&self) -> Vec<&SurfaceNode> {
        let Some(model) = self.model.as_ref() else { return Vec::new(); };
        let mut out = Vec::new();
        for node in &model.nodes {
            if is_run_wrapper(node) { continue; }
            let parent = self.effective_parent(node);
            if self.compact_layout {
                if parent.is_none() { out.push(node); }
                continue;
            }
            let mut hidden = false;
            let mut cursor = parent;
            for _ in 0..8 {
                let Some(pid) = cursor else { break; };
                if self.is_folded(pid) { hidden = true; break; }
                cursor = model.nodes.iter().find(|n| n.id == pid).and_then(|n| self.effective_parent(n));
            }
            if !hidden { out.push(node); }
        }
        out
    }
    pub fn row(&self, row: usize) -> Option<&SurfaceNode> { self.rows().get(self.first + row).copied() }
}

#[derive(Default)]
pub struct SurfaceApi { surfaces: BTreeMap<ContributionKey, Surface> }
impl SurfaceApi {
    pub fn mount(&mut self, key: ContributionKey) {
        let fold_mode = FoldMode::parse(&crate::settings::right_sidebar_mode());
        self.mount_with_mode(key, fold_mode, false);
    }
    pub fn mount_with_mode(&mut self, key: ContributionKey, fold_mode: FoldMode, top_select: bool) {
        let presentation = if fold_mode == FoldMode::Compact { Presentation::Compact } else { Presentation::Expanded };
        self.surfaces.entry(key.clone()).or_insert(Surface {
            key, visible: true, presentation, fold_mode, model: None, selected: None,
            active_turn: None, collapsed: BTreeSet::new(), unfolded: BTreeSet::new(),
            first: 0, follow_tail: false, height: 1, compact_layout: false, top_select,
        });
    }
    pub fn publish_model(&mut self, key: &ContributionKey, model: SurfaceModel) -> Result<(), String> {
        let surface = self.surfaces.get_mut(key).ok_or("UI surface is not mounted")?;
        let anchor = surface.rows().get(surface.first).map(|node| node.id.clone());
        surface.selected = surface.selected.take().filter(|id| model.nodes.iter().any(|n| &n.id == id && !is_run_wrapper(n)))
            .or_else(|| {
                if surface.top_select {
                    model.nodes.iter().find(|n| !is_run_wrapper(n) && n.source_origin.is_some())
                } else {
                    model.nodes.iter().rev().find(|n| !is_run_wrapper(n) && n.source_origin.is_some())
                }
                .or_else(|| model.nodes.first())
                .map(|n| n.id.clone())
            });
        surface.model = Some(model);
        let rows = surface.rows();
        surface.first = if surface.follow_tail { rows.len().saturating_sub(surface.height) }
            else { anchor.and_then(|id| rows.iter().position(|n| n.id == id)).unwrap_or(surface.first).min(rows.len().saturating_sub(surface.height)) };
        Ok(())
    }
    pub fn surface(&self, key: &ContributionKey) -> Option<&Surface> { self.surfaces.get(key) }
    pub fn surface_mut(&mut self, key: &ContributionKey) -> Option<&mut Surface> { self.surfaces.get_mut(key) }
    pub fn set_presentation(&mut self, key: &ContributionKey, presentation: Presentation) {
        if let Some(surface) = self.surfaces.get_mut(key) { surface.set_presentation(presentation); }
    }
    pub fn set_visible(&mut self, key: &ContributionKey, visible: bool) {
        if let Some(surface) = self.surfaces.get_mut(key) { surface.visible = visible; }
    }
    pub fn unmount(&mut self, key: &ContributionKey) { self.surfaces.remove(key); }
    pub fn dispose_instance(&mut self, package: &str, epoch: &str) {
        self.surfaces.retain(|key,_| key.package != package || key.instance_epoch != epoch);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect { pub x: usize, pub y: usize, pub width: usize, pub height: usize }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayPlacement { Auto, Anchor(Rect) }
#[derive(Clone, Debug)]
pub struct PassiveOverlay {
    pub text: String,
    pub placement: OverlayPlacement,
    pub visible: bool,
    order: u64,
}
#[derive(Default)]
pub struct OverlayApi { overlays: BTreeMap<ContributionKey, PassiveOverlay>, order:u64 }
impl OverlayApi {
    pub fn open(&mut self, key: ContributionKey, text: String, placement: OverlayPlacement) -> Result<(), String> {
        if !lib_ui_package::display_text(&text,4096,true) { return Err("Invalid UI overlay text".into()); }
        self.order=self.order.wrapping_add(1);
        self.overlays.insert(key, PassiveOverlay {text,placement,visible:true,order:self.order}); Ok(())
    }
    pub fn update(&mut self, key: &ContributionKey, text: String) -> Result<(), String> {
        let placement = self.overlays.get(key).ok_or("UI overlay is not open")?.placement;
        let visible = self.overlays[key].visible;
        self.open(key.clone(),text,placement)?;
        self.set_visible(key,visible); Ok(())
    }
    pub fn set_visible(&mut self, key:&ContributionKey, visible:bool) { if let Some(item)=self.overlays.get_mut(key) {item.visible=visible;} }
    pub fn close(&mut self, key:&ContributionKey) {self.overlays.remove(key);}
    pub fn dispose_instance(&mut self, package:&str, epoch:&str) {self.overlays.retain(|key,_|key.package!=package || key.instance_epoch!=epoch);}
    pub fn top(&self) -> Option<&PassiveOverlay> {self.overlays.values().filter(|item|item.visible).max_by_key(|item|item.order)}
}

pub fn overlay_rect(placement: OverlayPlacement, work: Rect, width: usize, height:usize) -> Rect {
    let width=width.min(work.width); let height=height.min(work.height);
    let (x,y)=match placement {OverlayPlacement::Auto=>(work.x+work.width.saturating_sub(width),work.y), OverlayPlacement::Anchor(anchor)=>(anchor.x.saturating_sub(width),anchor.y)};
    Rect {x:x.clamp(work.x,work.x+work.width-width), y:y.clamp(work.y,work.y+work.height-height),width,height}
}

