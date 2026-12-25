use super::presentation;
use super::{Kind, Overlay, OverlayAction, OverlayView};
use crate::paint::{cells, truncate_cells, wrap_words};
use crate::palette::{self, Style};
use crate::status_style::Role;
use crate::ui::text_style::{self, Level};
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use lib_presentation::workzone::LayoutMode;
use std::cell::Cell;
use unicode_segmentation::UnicodeSegmentation;

mod picker;

fn model_identity_order(left:&str,right:&str)->std::cmp::Ordering {
    fn parts(action:&str)->(String,Vec<u64>,bool,Option<String>,String) {
        let action=action.to_ascii_lowercase();
        let (provider,id)=action.split_once('/').unwrap_or(("",action.as_str()));
        let latest=id.ends_with("-latest");
        let without_latest=id.strip_suffix("-latest").unwrap_or(id);
        let date=without_latest.rsplit_once('-').and_then(|(_,tail)|
            (tail.len()==8&&tail.bytes().all(|byte|byte.is_ascii_digit())).then(||tail.to_owned()))
            .or_else(||without_latest.len().checked_sub(10).and_then(|start| {
                if start==0||without_latest.as_bytes().get(start-1)!=Some(&b'-') {return None;}
                let tail=without_latest.get(start..)?;
                (tail.as_bytes().get(4)==Some(&b'-')&&tail.as_bytes().get(7)==Some(&b'-')
                    &&tail.bytes().enumerate().all(|(index,byte)|matches!(index,4|7)||byte.is_ascii_digit()))
                    .then(||tail.replace('-',""))
            }));
        let version_end=if date.is_some() {
            if without_latest.rsplit_once('-').is_some_and(|(_,tail)|tail.len()==8) {without_latest.len().saturating_sub(9)}
            else {without_latest.len().saturating_sub(11)}
        }else{without_latest.len()};
        let version=without_latest[..version_end].split(|ch:char|!ch.is_ascii_digit())
            .filter(|part|!part.is_empty()).map(|part|part.parse::<u64>().unwrap_or(u64::MAX)).collect();
        (provider.into(),version,latest,date,id.into())
    }
    let (lp,lv,ll,ld,li)=parts(left);
    let (rp,rv,rl,rd,ri)=parts(right);
    lp.cmp(&rp).then_with(||rv.cmp(&lv)).then_with(||rl.cmp(&ll))
        .then_with(||rd.cmp(&ld)).then_with(||li.cmp(&ri))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserCategory {
    pub id: String,
    pub label: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserFilter {
    pub id: String,
    pub label: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserColumn {
    pub id: String,
    pub label: String,
    pub width: usize,
    pub priority: u8,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserBadge {
    pub normal: String,
    pub selected: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserRow {
    pub id: String,
    pub action: String,
    pub label: String,
    pub description: String,
    pub search: String,
    pub category: String,
    pub filters: Vec<String>,
    pub cells: Vec<String>,
    pub enabled: bool,
    pub current: bool,
    pub step: Option<String>,
    pub word: String,
    pub badge: Option<BrowserBadge>,
    pub divider: bool,
    pub reason: String,
    pub words: String,
    pub always: bool,
    pub primary: String,
    pub facts: Vec<(String, String)>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserView {
    pub context: String,
    pub summary: String,
    pub next: String,
    pub categories: Vec<BrowserCategory>,
    pub filters: Vec<BrowserFilter>,
    pub columns: Vec<BrowserColumn>,
    pub rows: Vec<BrowserRow>,
    pub status: String,
    pub primary_label: String,
    pub secondary: Option<(String, String)>,
    pub empty_message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserFocus {
    Query,
    Categories,
    Filters,
    Results,
    Primary,
    Secondary,
    Layout,
}

#[derive(Clone, Debug)]
pub struct BrowserState {
    pub query: String,
    pub category: String,
    pub filter: String,
    pub selected: Option<String>,
    before_search: Option<String>,
    pub mode: LayoutMode,
    pub focus: BrowserFocus,
    category_offset: usize,
    result_offset: Cell<Option<usize>>,
    capacity: Cell<usize>,
    category_capacity: Cell<usize>,
    focus_mask: Cell<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrowserRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}
impl BrowserRect {
    pub fn contains(self, x: usize, y: usize) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add(self.width)
            && y < self.y.saturating_add(self.height)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserTarget {
    Query,
    Category(String),
    CategoryCycle,
    Filter(String),
    FilterCycle,
    ToggleLayout,
    Row(String),
    Apply(String),
    Inspect(String),
    Shortcut(String, char),
    Primary,
    Secondary,
    Categories,
    Results,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserHit {
    pub rect: BrowserRect,
    pub target: BrowserTarget,
}

#[derive(Clone, Debug)]
pub(super) struct Browser {
    pub view: BrowserView,
    pub state: BrowserState,
    pack: crate::workzone_packs::Snapshot,
}

impl Overlay {
    #[must_use]
    pub fn with_browser(self, view: BrowserView) -> Self {
        self.with_browser_pack(view, crate::workzone_packs::capture())
    }
    #[must_use]
    pub(crate) fn with_browser_pack(
        mut self,
        view: BrowserView,
        pack: crate::workzone_packs::Snapshot,
    ) -> Self {
        let action = self.selected_value();
        let mut browser = Browser::new(view, pack);
        browser.select_action(&action);
        if !self.filter.is_empty() {
            browser.set_query(&self.filter);
        }
        self.browser = Some(browser);
        self
    }
    pub fn replace_browser(&mut self, view: BrowserView) {
        if let Some(browser) = &mut self.browser {
            browser.replace(view);
        } else {
            self.browser = Some(Browser::new(view, crate::workzone_packs::capture()));
        }
    }
    pub fn set_browser_filter(&mut self, id: &str) {
        if let Some(browser) = &mut self.browser {
            if id.is_empty() || browser.view.filters.iter().any(|filter| filter.id == id) {
                browser.state.filter = id.into();
                browser.reconcile(true);
            }
        }
    }
    pub(crate) fn set_browser_category(&mut self, id: &str) {
        if let Some(browser) = &mut self.browser {
            if browser.view.categories.iter().any(|category| category.id == id) {
                browser.state.category = id.into();
                browser.state.filter.clear();
                browser.state.selected = None;
                browser.reconcile(true);
            }
        }
    }
    pub(crate) fn browser_needs_choice(&self) -> bool {
        self.browser.as_ref().is_some_and(|browser| browser.state.selected.is_none()
            || !browser.view.rows.iter().any(|row| row.enabled && !row.always))
    }
    pub(crate) fn browser_select_top(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.state.selected=None;
            browser.reconcile(true);
        }
    }
    pub fn browser_state(&self) -> Option<&BrowserState> {
        self.browser.as_ref().map(|browser| &browser.state)
    }
    pub fn browser_view(&self) -> Option<&BrowserView> {
        self.browser.as_ref().map(|browser| &browser.view)
    }
    pub(crate) fn browser_pointer(
        &mut self,
        target: &BrowserTarget,
        activate: bool,
    ) -> Option<KeyEvent> {
        self.browser.as_mut()?.pointer(target, activate)
    }
    pub(crate) fn browser_scroll(&mut self, target: Option<&BrowserTarget>, delta: i32) {
        if let Some(browser) = &mut self.browser {
            browser.scroll(target, delta);
        }
    }
}

fn clean(text: &str) -> String {
    crate::paint::strip_ansi(text)
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}
fn fit(text: &str, width: usize) -> String {
    truncate_cells(&clean(text), width)
}
fn pad(text: &str, width: usize) -> String {
    let text = fit(text, width);
    format!("{text}{}", " ".repeat(width.saturating_sub(cells(&text))))
}
fn wrapped(text: &str, width: usize, limit: usize) -> Vec<String> {
    if text.is_empty() || width == 0 || limit == 0 {
        return Vec::new();
    }
    let mut lines = wrap_words(text, width);
    if lines.len() > limit {
        lines.truncate(limit);
        if let Some(last) = lines.last_mut() {
            *last = format!("{}…", truncate_cells(last, width.saturating_sub(1)));
        }
    }
    lines
}
fn word_distance(text: &str, query: &str) -> Option<i32> {
    let text = text.to_lowercase();
    text.match_indices(query)
        .map(|(at, _)| i32::from(!text[..at].chars().next_back().map_or(true, |ch| matches!(ch, ' ' | '-' | '_' | '.' | '/' | ':' | '('))))
        .min()
}
fn tail(text: &str, width: usize) -> String {
    if cells(text) <= width {
        return text.into();
    }
    let mut used = 0;
    let parts: Vec<&str> = text
        .graphemes(true)
        .rev()
        .take_while(|part| {
            used += cells(part);
            used <= width.saturating_sub(1)
        })
        .collect();
    if width == 0 {
        String::new()
    } else {
        format!("…{}", parts.into_iter().rev().collect::<String>())
    }
}

impl Browser {
    fn new(mut view: BrowserView, pack: crate::workzone_packs::Snapshot) -> Self {
        bounded(&mut view);
        let selected = view
            .rows
            .iter()
            .find(|row| row.current && row.enabled)
            .or_else(|| view.rows.iter().find(|row| row.enabled))
            .map(|row| row.id.clone());
        Self {
            state: BrowserState {
                query: String::new(),
                category: String::new(),
                filter: String::new(),
                selected,
                before_search: None,
                mode: pack.default_mode(),
                focus: BrowserFocus::Query,
                category_offset: 0,
                result_offset: Cell::new(None),
                capacity: Cell::new(1),
                category_capacity: Cell::new(1),
                focus_mask: Cell::new(u8::MAX),
            },
            view,
            pack,
        }
    }
    pub(super) fn visible(&self) -> Vec<&BrowserRow> {
        let query = self.state.query.to_lowercase();
        let terms: Vec<_> = query.split(|ch:char| ch.is_whitespace() || ch=='/').filter(|s|!s.is_empty()).collect();
        let mut scored = self
            .view
            .rows
            .iter()
            .filter_map(|row| {
                if row.divider {
                    return (query.is_empty() && self.state.category.is_empty() && self.state.filter.is_empty())
                        .then_some(((0, 0), row));
                }
                if row.always {
                    let exact = !query.is_empty() && row.label.trim_end_matches('…').eq_ignore_ascii_case(query.trim());
                    return (self.state.filter.is_empty() && (self.state.category.is_empty() || row.category == self.state.category))
                        .then_some(((if exact {0} else {4}, i32::from(!row.label.to_lowercase().contains(&query))), row));
                }
                if !self.state.category.is_empty() && row.category != self.state.category
                    || !self.state.filter.is_empty() && !row.filters.contains(&self.state.filter) { return None; }
                if query.is_empty() { return Some(((0,0),row)); }
                let hay = format!(
                    "{} {} {} {}",
                    row.label,
                    row.description,
                    row.cells.join(" "),
                    row.search
                );
                let default_match = super::is_default_model_search(&query)
                    && row.filters.iter().any(|filter| filter == "default");
                let score = if default_match {
                    Some(i32::MIN)
                } else if row.search.is_empty() {
                    [&row.label, &hay, &row.words].into_iter().zip([0, 2, 4])
                        .find_map(|(text, far)| Some(far + word_distance(text, &query)?))
                } else if !self.view.summary.is_empty() {
                    terms.iter().try_fold(0, |score, term| {
                        hay.split_whitespace().filter_map(|word|crate::slash::fuzzy_score(term,word)).min()
                            .map(|value|score+value)
                    })
                } else {
                    crate::slash::fuzzy_query_score(&query, &hay)
                };
                let tier = if default_match || row.label.eq_ignore_ascii_case(&query)
                    || row.action.eq_ignore_ascii_case(&query)
                    || row.id.starts_with("model:") && row.action.split_once('/').is_some_and(|(_,id)|id.eq_ignore_ascii_case(&query)) {0}
                    else if row.label.to_lowercase().starts_with(&query) {1}
                    else if hay.to_lowercase().contains(&query) {2} else {3};
                score.map(|score| ((tier,score), row))
            })
            .collect::<Vec<_>>();
        if !query.is_empty() {
            scored.sort_by(|(a, a_row), (b, b_row)| a.cmp(b).then_with(|| {
                if a_row.id.starts_with("model:") && b_row.id.starts_with("model:") {model_identity_order(&a_row.action,&b_row.action)}
                else {std::cmp::Ordering::Equal}
            }));
        }
        scored.into_iter().map(|(_, row)| row).collect()
    }
    fn described(&self, row: &BrowserRow) -> String {
        let query = self.state.query.to_lowercase();
        let told = |text: &str| text.to_lowercase().contains(&query);
        let found: Vec<&str> = if query.is_empty() || told(&row.label) || told(&row.description) { Vec::new() }
            else { row.words.split_whitespace().filter(|word| told(word)).collect() };
        match found.len() {
            0 => row.description.clone(),
            1..=3 => format!("Has {}", found.join(", ")),
            more => format!("Has {} and {} more", found[..3].join(", "), more - 3),
        }
    }
    fn selected_row(&self) -> Option<&BrowserRow> {
        self.visible()
            .into_iter()
            .find(|row| Some(&row.id) == self.state.selected.as_ref())
    }
    fn reason_lines(&self, width: usize, limit: usize) -> Vec<String> {
        let Some(row) = self.selected_row().filter(|row| !row.enabled || !row.reason.is_empty()) else {
            return Vec::new();
        };
        wrapped(if row.reason.is_empty() { row.description.trim() } else { row.reason.trim() }, width, limit)
    }
    fn status_lines(&self, width: usize, limit: usize) -> Vec<String> {
        if self.pack.diagnostics().is_empty() {
            wrapped(&self.view.status, width, limit)
        } else {
            wrapped(&format!("{} · {}", self.pack.diagnostics().join("; "), self.view.status), width, limit)
        }
    }
    pub(super) fn selected_action(&self) -> Option<&str> {
        self.selected_row()
            .filter(|row| !row.action.is_empty())
            .map(|row| row.action.as_str())
    }
    pub(super) fn select_action(&mut self, action: &str) {
        self.state.result_offset.set(None);
        if let Some(row) = self
            .visible()
            .into_iter()
            .find(|row| row.action == action && row.enabled)
        {
            self.state.selected = Some(row.id.clone());
        }
    }
    pub(super) fn highlight(&mut self, index: usize) -> bool {
        let id = self.visible().get(index).filter(|row| !row.divider).map(|row| row.id.clone());
        let changed = self.state.selected != id;
        if id.is_some() {
            self.state.selected = id;
        }
        changed
    }
    fn reconcile(&mut self, choose: bool) {
        if self.selected_row().is_none() {
            self.state.selected = if choose {
                self.visible()
                    .iter()
                    .find(|row| row.enabled)
                    .map(|row| row.id.clone())
            } else {
                None
            };
        }
        self.state.result_offset.set(None);
    }
    fn result_start(&self, focus: Option<usize>, length: usize, capacity: usize, before: usize) -> usize {
        let start = focus.map_or(0, |index| {
            self.state.result_offset.get()
                .filter(|&first| (first..first + capacity).contains(&index))
                .unwrap_or_else(|| index.saturating_sub(before).min(length.saturating_sub(capacity)))
        });
        self.state.result_offset.set(Some(start));
        start
    }
    fn replace(&mut self, mut view: BrowserView) {
        let first_match = self.state.selected == self.visible().iter().find(|row| row.enabled).map(|row| row.id.clone());
        bounded(&mut view);
        self.view = view;
        if !self
            .view
            .categories
            .iter()
            .any(|category| category.id == self.state.category)
        {
            self.state.category.clear();
        }
        if !self
            .view
            .filters
            .iter()
            .any(|filter| filter.id == self.state.filter)
        {
            self.state.filter.clear();
        }
        self.reconcile(first_match);
    }
    pub(super) fn set_query(&mut self, query: &str) {
        if self.state.query.is_empty() && !query.is_empty() {
            self.state.before_search = self.state.selected.clone();
        } else if !self.state.query.is_empty() && query.is_empty() {
            self.state.selected = self.state.before_search.take();
        }
        self.state.query = clean(query).chars().take(512).collect();
        if !self.state.query.is_empty() { self.state.selected = None; }
        self.reconcile(true);
    }
    pub(super) fn paste(&mut self, text: &str) {
        let query = format!("{}{}", self.state.query, clean(text));
        self.set_query(&query);
        self.state.focus = BrowserFocus::Query;
    }
    fn move_results(&mut self, delta: i32) {
        let shown = self.visible();
        if shown.is_empty() {
            self.state.selected = None;
            return;
        }
        let at = shown
            .iter()
            .position(|row| Some(&row.id) == self.state.selected.as_ref());
        let mut next = match at {
            Some(at) => (at as i64 + i64::from(delta))
                .clamp(0, shown.len().saturating_sub(1) as i64) as usize,
            None if delta < 0 => shown.len() - 1,
            None => 0,
        };
        let back = delta < 0;
        while shown[next].divider {
            match if back { next.checked_sub(1) } else { Some(next + 1).filter(|at| *at < shown.len()) } {
                Some(at) => next = at,
                None => return,
            }
        }
        self.state.selected = Some(shown[next].id.clone());
    }
    fn move_category(&mut self, delta: i32) {
        let at = self
            .view
            .categories
            .iter()
            .position(|category| category.id == self.state.category)
            .map_or(0, |at| at + 1);
        let next = (at as i32 + delta).rem_euclid(self.view.categories.len() as i32 + 1) as usize;
        self.state.category = if next == 0 {
            String::new()
        } else {
            self.view.categories[next - 1].id.clone()
        };
        let capacity = self.state.category_capacity.get().max(1);
        if next < self.state.category_offset {
            self.state.category_offset = next;
        }
        if next >= self.state.category_offset + capacity {
            self.state.category_offset = next + 1 - capacity;
        }
        self.reconcile(true);
    }
    fn move_filter(&mut self, delta: i32) {
        let at = self
            .view
            .filters
            .iter()
            .position(|filter| filter.id == self.state.filter)
            .map_or(0, |at| at + 1);
        let next = (at as i32 + delta).rem_euclid(self.view.filters.len() as i32 + 1) as usize;
        self.state.filter = if next == 0 {
            String::new()
        } else {
            self.view.filters[next - 1].id.clone()
        };
        self.reconcile(true);
    }
    fn toggle(&mut self) {
        self.state.result_offset.set(None);
        self.state.mode = match self.state.mode {
            LayoutMode::Compact => LayoutMode::Browser,
            LayoutMode::Browser => LayoutMode::Compact,
        };
    }
    fn focus_next(&mut self, backwards: bool) {
        let mut order = vec![BrowserFocus::Query];
        if !self.view.categories.is_empty() {
            order.push(BrowserFocus::Categories);
        }
        if !self.view.filters.is_empty() {
            order.push(BrowserFocus::Filters);
        }
        order.extend([
            BrowserFocus::Results,
            BrowserFocus::Secondary,
            BrowserFocus::Primary,
            BrowserFocus::Layout,
        ]);
        order.retain(|focus| self.state.focus_mask.get() & (1 << *focus as u8) != 0);
        if order.is_empty() {
            return;
        }
        let at = order
            .iter()
            .position(|focus| *focus == self.state.focus)
            .unwrap_or(0);
        let at = if backwards {
            (at + order.len() - 1) % order.len()
        } else {
            (at + 1) % order.len()
        };
        self.state.focus = order[at];
    }
    fn selected_step(&self) -> Option<&str> {
        self.selected_row().filter(|row| !row.enabled).and_then(|row| row.step.as_deref())
    }
    fn confirm(&self) -> OverlayAction {
        if let Some(step) = self.selected_step() { return OverlayAction::BrowserStep(step.into()); }
        self.selected_action()
            .map_or(OverlayAction::Redraw, |action| OverlayAction::Confirm {
                value: action.into(),
                persist:false,
            })
    }
    pub(super) fn inspecting(&self, key: KeyEvent) -> bool {
        !self.view.summary.is_empty() && (key.code == KeyCode::F(1)
            || (key.code == KeyCode::Enter && matches!(self.state.focus, BrowserFocus::Query | BrowserFocus::Results | BrowserFocus::Primary)
                && self.selected_row().is_some_and(|row| row.action.is_empty() && row.step.is_none())))
    }
    pub(super) fn handle(&mut self, key: KeyEvent, kind: Kind) -> OverlayAction {
        if key.code != KeyCode::Enter { self.state.result_offset.set(None); }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.state.focus_mask.get() & (1 << self.state.focus as u8) == 0 {
            self.state.focus = BrowserFocus::Query;
        }
        match key.code {
            KeyCode::Esc => {
                if !self.state.query.is_empty() {
                    self.set_query("");
                } else if !self.state.filter.is_empty() || !self.state.category.is_empty() {
                    self.state.filter.clear();
                    self.state.category.clear();
                    self.reconcile(true);
                } else if self.state.mode == LayoutMode::Browser
                    && self.pack.default_mode() == LayoutMode::Compact
                {
                    self.state.mode = LayoutMode::Compact;
                } else {
                    return OverlayAction::Cancel;
                }
            }
            KeyCode::Char('c') if ctrl => return OverlayAction::Cancel,
            KeyCode::Tab | KeyCode::BackTab => self.focus_next(
                key.code == KeyCode::BackTab || key.modifiers.contains(KeyModifiers::SHIFT),
            ),
            KeyCode::Char('b') if ctrl => self.toggle(),
            KeyCode::Char('s') if ctrl && kind == Kind::Model => {
                return self.selected_row().filter(|row|row.enabled && !row.always && !row.action.is_empty())
                    .map_or(OverlayAction::Redraw, |row|OverlayAction::Confirm{value:row.action.clone(),persist:true});
            }
            KeyCode::Char(ch @ ('f' | 't')) if ctrl && kind == Kind::Model => {
                return self.selected_row().filter(|row| !row.always && !row.action.is_empty()).map_or(OverlayAction::Redraw, |row|
                    if ch == 'f' { OverlayAction::StarModel(row.action.clone()) } else { OverlayAction::TryModel(row.action.clone()) });
            }
            KeyCode::Char('p') if ctrl => self.move_results(-1),
            KeyCode::Char('n') if ctrl => self.move_results(1),
            KeyCode::Char('u') if ctrl => self.set_query(""),
            KeyCode::Enter => match self.state.focus {
                BrowserFocus::Layout => self.toggle(),
                BrowserFocus::Categories => self.move_category(1),
                BrowserFocus::Filters => self.move_filter(1),
                BrowserFocus::Secondary => {
                    if let Some((_, value)) = &self.view.secondary {
                        return OverlayAction::Confirm { value: value.clone(), persist: false };
                    }
                }
                _ => return self.confirm(),
            },
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right => {
                let delta = if matches!(key.code, KeyCode::Up | KeyCode::Left) {
                    -1
                } else {
                    1
                };
                match self.state.focus {
                    BrowserFocus::Categories => self.move_category(delta),
                    BrowserFocus::Filters => self.move_filter(delta),
                    _ if matches!(key.code, KeyCode::Up | KeyCode::Down) => {
                        self.move_results(delta)
                    }
                    _ => {}
                }
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                self.move_results(if key.code == KeyCode::PageUp {
                    -(self.state.capacity.get().max(1) as i32)
                } else {
                    self.state.capacity.get().max(1) as i32
                })
            }
            KeyCode::Home => {
                self.state.selected = self.visible().into_iter().find(|row| !row.divider).map(|row| row.id.clone());
            }
            KeyCode::End => {
                self.state.selected = self.visible().into_iter().rev().find(|row| !row.divider).map(|row| row.id.clone());
            }
            KeyCode::Backspace => {
                if let Some((at, _)) = self.state.query.grapheme_indices(true).next_back() {
                    let query = self.state.query[..at].to_owned();
                    self.set_query(&query);
                }
                self.state.focus = BrowserFocus::Query;
            }
            KeyCode::Char(ch)
                if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !ch.is_control() =>
            {
                self.paste(&ch.to_string())
            }
            _ => {}
        }
        OverlayAction::Redraw
    }
    fn pointer(&mut self, target: &BrowserTarget, activate: bool) -> Option<KeyEvent> {
        match target {
            BrowserTarget::Inspect(id) if activate => {
                self.state.selected = Some(self.visible().into_iter().find(|row| &row.id == id)?.id.clone());
                return Some(KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
            }
            BrowserTarget::Shortcut(id, ch) if activate => {
                self.state.selected = Some(self.visible().into_iter().find(|row| &row.id == id)?.id.clone());
                return Some(KeyEvent::new(KeyCode::Char(*ch), KeyModifiers::CONTROL));
            }
            BrowserTarget::Row(id) => {
                if !self.visible().iter().any(|row| row.id == *id) {
                    return None;
                }
                self.state.selected = Some(id.clone());
                self.state.focus = BrowserFocus::Results;
                if activate {
                    return Some(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
            }
            BrowserTarget::Apply(id) if activate => {
                self.state.selected = Some(self.visible().into_iter().find(|row| &row.id==id)?.id.clone());
                self.state.focus = BrowserFocus::Primary;
                return Some(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
            BrowserTarget::Category(id) if activate => {
                if !id.is_empty()
                    && !self
                        .view
                        .categories
                        .iter()
                        .any(|category| category.id == *id)
                {
                    return None;
                }
                self.state.category = id.clone();
                self.state.focus = BrowserFocus::Categories;
                self.reconcile(true);
            }
            BrowserTarget::CategoryCycle if activate => {
                self.state.focus = BrowserFocus::Categories;
                self.move_category(1);
            }
            BrowserTarget::Filter(id) if activate => {
                if !id.is_empty() && !self.view.filters.iter().any(|filter| filter.id == *id) {
                    return None;
                }
                self.state.filter = id.clone();
                self.state.focus = BrowserFocus::Filters;
                self.reconcile(true);
            }
            BrowserTarget::FilterCycle if activate => {
                self.state.focus = BrowserFocus::Filters;
                self.move_filter(1);
            }
            BrowserTarget::Query if activate => self.state.focus = BrowserFocus::Query,
            BrowserTarget::ToggleLayout if activate => {
                self.toggle();
                self.state.focus = BrowserFocus::Layout;
            }
            BrowserTarget::Primary | BrowserTarget::Secondary if activate => {
                self.state.focus = if *target == BrowserTarget::Primary {
                    BrowserFocus::Primary
                } else {
                    BrowserFocus::Secondary
                };
                return Some(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
            _ => {}
        }
        None
    }
    fn scroll(&mut self, target: Option<&BrowserTarget>, delta: i32) {
        if matches!(
            target,
            Some(
                BrowserTarget::Category(_)
                    | BrowserTarget::CategoryCycle
                    | BrowserTarget::Categories
            )
        ) {
            let max = (self.view.categories.len() + 1)
                .saturating_sub(self.state.category_capacity.get().max(1));
            self.state.category_offset = (self.state.category_offset as i64 + i64::from(delta))
                .clamp(0, max as i64) as usize;
        } else {
            self.state.result_offset.set(None);
            self.move_results(delta);
        }
    }
}

fn bounded(view: &mut BrowserView) {
    let mut seen = std::collections::HashSet::new();
    view.rows
        .retain(|row| !row.id.is_empty() && seen.insert(row.id.clone()));
}

#[derive(Clone, Copy)]
enum CellInk {
    Level(Level),
    Palette(Style),
}

struct Fragment {
    x: usize,
    text: String,
    style: Option<(CellInk, bool, bool)>,
}
struct Canvas {
    width: usize,
    rows: Vec<Vec<Fragment>>,
    selected_bands: Vec<Option<(usize, usize)>>,
    hits: Vec<BrowserHit>,
    cursor: Option<(usize, usize)>,
}
impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            rows: (0..height).map(|_| Vec::new()).collect(),
            selected_bands: vec![None; height],
            hits: Vec::new(),
            cursor: None,
        }
    }
    fn select_band(&mut self, x: usize, y: usize, width: usize) {
        if y < self.selected_bands.len() && width > 0 {
            self.selected_bands[y] = Some((x, x.saturating_add(width).min(self.width)));
        }
    }
    fn put(
        &mut self,
        x: usize,
        y: usize,
        width: usize,
        text: &str,
        level: Level,
        selected: bool,
        bold: bool,
    ) {
        if y >= self.rows.len() || x >= self.width || width == 0 {
            return;
        }
        self.rows[y].push(Fragment {
            x,
            text: fit(text, width.min(self.width - x)),
            style: Some((CellInk::Level(level), selected, bold)),
        });
    }
    fn put_style(
        &mut self,
        x: usize,
        y: usize,
        width: usize,
        text: &str,
        style: Style,
        selected: bool,
        bold: bool,
    ) {
        if y >= self.rows.len() || x >= self.width || width == 0 {
            return;
        }
        self.rows[y].push(Fragment {
            x,
            text: fit(text, width.min(self.width - x)),
            style: Some((CellInk::Palette(style), selected, bold)),
        });
    }
    fn put_painted(&mut self, x: usize, y: usize, text: String) {
        if y >= self.rows.len() || x >= self.width {
            return;
        }
        self.rows[y].push(Fragment { x, text, style: None });
    }
    fn hit(&mut self, x: usize, y: usize, width: usize, height: usize, target: BrowserTarget) {
        let width = width.min(self.width.saturating_sub(x));
        let height = height.min(self.rows.len().saturating_sub(y));
        if width > 0 && height > 0 {
            self.hits.push(BrowserHit {
                rect: BrowserRect {
                    x,
                    y,
                    width,
                    height,
                },
                target,
            });
        }
    }
    fn finish(mut self, painted: bool) -> OverlayView {
        let theme = crate::theme::current();
        let fill = if painted { palette::background(theme.selected_bg) } else { String::new() };
        let width = self.width;
        let lines = self
            .rows
            .iter_mut()
            .enumerate()
            .map(|(y, fragments)| {
                let band = self.selected_bands.get(y).copied().flatten();
                fragments.sort_by_key(|fragment| fragment.x);
                let mut line = String::new();
                let mut end = 0;
                for fragment in fragments {
                    if fragment.x < end {
                        continue;
                    }
                    push_gap(&mut line, end, fragment.x, band, &fill);
                    end = fragment.x + cells(&fragment.text);
                    match (painted, fragment.style) {
                        (true, Some((CellInk::Level(level), selected, bold))) => {
                            line.push_str(&text_style::paint(
                                &fragment.text,
                                level,
                                selected.then_some(theme.selected_bg),
                                selected,
                                bold,
                            ));
                        }
                        (true, Some((CellInk::Palette(style), selected, bold))) => {
                            line.push_str(&palette::styled_on(
                                &fragment.text,
                                style,
                                selected.then_some(theme.selected_bg),
                                bold,
                            ));
                        }
                        (false, None) => line.push_str(&crate::paint::strip_ansi(&fragment.text)),
                        _ => line.push_str(&fragment.text),
                    }
                }
                if let Some((_, be)) = band {
                    let target = be.min(width);
                    if end < target {
                        push_gap(&mut line, end, target, band, &fill);
                    }
                }
                line
            })
            .collect();
        OverlayView {
            lines,
            search_row: self.cursor.map(|(row, _)| row),
            search_col: self
                .cursor
                .map(|(_, col)| u16::try_from(col).unwrap_or(u16::MAX)),
            browser_hits: self.hits,
            ..Default::default()
        }
    }
}

fn push_gap(line: &mut String, from: usize, to: usize, band: Option<(usize, usize)>, fill: &str) {
    if to <= from {
        return;
    }
    let Some((bs, be)) = band.filter(|_| !fill.is_empty()) else {
        line.push_str(&" ".repeat(to - from));
        return;
    };
    let mid_s = from.max(bs).min(to);
    let mid_e = to.min(be).max(mid_s);
    if mid_s > from {
        line.push_str(&" ".repeat(mid_s - from));
    }
    if mid_e > mid_s {
        line.push_str(fill);
        line.push_str(&" ".repeat(mid_e - mid_s));
        line.push_str(palette::RESET);
    }
    if to > mid_e {
        line.push_str(&" ".repeat(to - mid_e));
    }
}

impl Browser {
    pub(super) fn render(
        &self,
        overlay: &Overlay,
        width: usize,
        height: usize,
        painted: bool,
    ) -> OverlayView {
        let width = width.max(1);
        let mode =
            if (self.view.summary.is_empty() && width < usize::from(self.pack.layout(self.state.mode).min_width)) || height < 12 {
                LayoutMode::Compact
            } else {
                self.state.mode
            };
        let spec = self.pack.layout(mode);
        let body = usize::from(spec.min_body_rows).min(height.saturating_sub(6));
        let available = height.saturating_sub(body + 2).max(1);
        let desired = (height * usize::from(spec.preferred_height_percent) / 100).max(4);
        let rows = desired
            .min(usize::from(spec.max_rows))
            .min(available)
            .max(1);
        let padding = usize::from(spec.horizontal_padding).min(width.saturating_sub(8) / 2);
        if !self.view.summary.is_empty() {
            return self.render_picker(overlay, width, rows, padding, painted);
        }
        let mut canvas = Canvas::new(width, rows);
        let inner = width.saturating_sub(padding * 2);
        let rich = rows >= 9;
        let category_width = if rich
            && spec.categories
            && !self.view.categories.is_empty()
            && width >= usize::from(spec.category_min_width)
        {
            usize::from(spec.category_width).min(inner / 3)
        } else {
            0
        };
        let gap = if category_width > 0 { 2 } else { 0 };
        let result_x = padding + category_width + gap;
        let result_width = width.saturating_sub(padding + result_x);
        let show_heading = rich && !self.view.columns.is_empty();
        let header_rows = if rich {
            4 + usize::from(show_heading)
        } else if rows >= 4 {
            2
        } else {
            1
        };
        let status = if rich {
            self.status_lines(inner, rows.saturating_sub(header_rows + 6).max(1))
        } else if matches!(overlay.kind, Kind::Model | Kind::Login | Kind::Logout) {
            self.status_lines(inner, rows.saturating_sub(header_rows + 2).min(2))
        } else { Vec::new() };
        let own_footer_rows = if rich { 2 + status.len().max(1) } else { 1 + status.len() };
        let reason = self.reason_lines(inner, rows.saturating_sub(header_rows + own_footer_rows + 1));
        let footer_rows = own_footer_rows + reason.len();
        let result_capacity = rows.saturating_sub(header_rows + footer_rows);
        let shown = self.visible();
        let two_lines = rich && spec.show_descriptions && result_capacity >= 4
            && shown.iter().any(|row| row.enabled && !row.description.is_empty());
        let stride = if two_lines { 2 } else { 1 };
        let capacity = (result_capacity / stride).max(1);
        self.state.capacity.set(capacity);
        let selected_at = shown
            .iter()
            .position(|row| Some(&row.id) == self.state.selected.as_ref());
        let offset = self.result_start(selected_at, shown.len(), capacity, capacity - 1);

        let header_y = if rich { 1 } else { 0 };
        if rows >= 4 {
            let toggle = if self.state.mode == LayoutMode::Browser {
                "[Compact]"
            } else {
                "[Browse]"
            };
            let toggle_width = cells(toggle).min(inner);
            let toggle_x = width.saturating_sub(padding + toggle_width);
            canvas.put_style(
                padding,
                header_y,
                toggle_x.saturating_sub(padding + 1),
                &format!("{}  {}", overlay.title, self.view.context),
                Style::Accent,
                false,
                true,
            );
            canvas.put_style(
                toggle_x,
                header_y,
                toggle_width,
                toggle,
                if self.state.focus == BrowserFocus::Layout { Style::Accent } else { Style::Dim },
                self.state.focus == BrowserFocus::Layout,
                self.state.focus == BrowserFocus::Layout,
            );
            canvas.hit(
                toggle_x,
                header_y,
                toggle_width,
                1,
                BrowserTarget::ToggleLayout,
            );
        }
        if rich {
            canvas.put_style(
                0,
                0,
                width,
                &crate::glyphs::pick("─", "─", "-").repeat(width),
                Style::Border,
                false,
                false,
            );
            self.render_facets(&mut canvas, result_x, 2, result_width, category_width == 0);
        }
        let query_y = if rich {
            3
        } else if rows >= 4 {
            1
        } else {
            0
        };
        if rows > 1 {
            let query_width = if rich { result_width } else { inner };
            let query_x = if rich { result_x } else { padding };
            let text = tail(&self.state.query, query_width.saturating_sub(3));
            canvas.put_style(query_x, query_y, 2, "> ", Style::Accent, false, true);
            if query_width > 2 {
                canvas.put(
                    query_x + 2,
                    query_y,
                    query_width - 2,
                    &text,
                    Level::Primary,
                    false,
                    self.state.focus == BrowserFocus::Query,
                );
            }
            canvas.hit(query_x, query_y, query_width, 1, BrowserTarget::Query);
            if self.state.focus == BrowserFocus::Query {
                canvas.cursor = Some((query_y, (query_x + 2 + cells(&text)).min(width - 1)));
            }
        }

        let mut columns: Vec<(usize, &BrowserColumn)> =
            self.view.columns.iter().enumerate().collect();
        columns.sort_by_key(|(_, column)| column.priority);
        columns.truncate(usize::from(spec.max_visible_columns));
        let column_gap = usize::from(spec.column_gap);
        while columns
            .iter()
            .map(|(_, column)| column.width.min(48) + column_gap)
            .sum::<usize>()
            + 24
            > result_width
        {
            if columns.pop().is_none() {
                break;
            }
        }
        let metadata_width: usize = columns
            .iter()
            .map(|(_, column)| column.width.min(48) + column_gap)
            .sum();
        let label_width = result_width.saturating_sub(metadata_width);
        let col_div = crate::glyphs::pick("│", "│", "|");
        let theme = crate::theme::current();
        if show_heading {
            let hdr_cell = |text: &str, w: usize| {
                let s = pad(&fit(text, w), w);
                if painted {
                    format!("\x1b[4m{}", palette::styled_on(&s, Style::Accent, None, true))
                } else {
                    s
                }
            };
            canvas.put_painted(result_x + 2, 4, hdr_cell("Choice", label_width.saturating_sub(2)));
            let mut x = result_x + label_width;
            for (_, column) in &columns {
                if column_gap >= 2 {
                    canvas.put_style(x + column_gap / 2, 4, 1, col_div, Style::Border, false, false);
                }
                x += column_gap;
                let cw = column.width.min(48);
                canvas.put_painted(x, 4, hdr_cell(&column.label, cw));
                x += cw;
            }
        }
        if result_capacity > 0 {
            canvas.hit(
                result_x,
                header_rows,
                result_width,
                result_capacity,
                BrowserTarget::Results,
            );
            if shown.is_empty() {
                let message = if self.view.empty_message.is_empty() {
                    "No matches. Clear the query or choose All."
                } else {
                    &self.view.empty_message
                };
                canvas.put(
                    result_x,
                    header_rows,
                    result_width,
                    message,
                    Level::Secondary,
                    false,
                    false,
                );
            }
            let has_groups = shown.iter().any(|row| row.divider && !row.label.is_empty());
            for (index, row) in shown.iter().enumerate().skip(offset).take(capacity) {
                let y = header_rows + (index - offset) * stride;
                if y >= rows - footer_rows {
                    break;
                }
                if row.divider {
                    if !row.label.is_empty() {
                        canvas.put_painted(
                            result_x,
                            y,
                            presentation::section_heading(&row.label, result_width, painted),
                        );
                    } else {
                        let rule = result_width.saturating_sub(2);
                        canvas.put_style(
                            result_x + 2,
                            y,
                            rule,
                            &crate::glyphs::pick("─", "─", "-").repeat(rule),
                            Style::Border,
                            false,
                            false,
                        );
                    }
                    continue;
                }
                let selected = Some(&row.id) == self.state.selected.as_ref();
                if selected {
                    canvas.select_band(result_x, y, result_width);
                }
                let bg = selected.then_some(theme.selected_bg);
                let marker = if selected { crate::glyphs::pick("› ", "› ", "> ") } else { "  " };
                let star = row.filters.iter().any(|filter| filter == "starred");
                let under = has_groups
                    && (0..index).rev().any(|prev| shown[prev].divider && !shown[prev].label.is_empty());
                let is_last = under && (index + 1 >= shown.len() || shown[index + 1].divider);
                let rail_str = if under && label_width >= 14 { presentation::rail(true, is_last) } else { "" };
                let described = self.described(row);
                let muted = !row.enabled || !row.reason.is_empty() || row.filters.iter().any(|filter| filter == "over-context");
                let level = if muted { Level::Secondary } else { Level::Primary };
                let mut label_x = result_x;
                if selected {
                    canvas.put_style(label_x, y, 2, marker, Style::Accent, true, true);
                } else {
                    canvas.put(label_x, y, 2, marker, level, false, false);
                }
                label_x += 2;
                if !rail_str.is_empty() {
                    canvas.put_style(label_x, y, 2, rail_str, Style::Border, selected, false);
                    label_x += 2;
                }
                if let Some(badge) = &row.badge {
                    let text = if selected { &badge.selected } else { &badge.normal };
                    let badge_width = cells(text);
                    if label_width >= (label_x - result_x) + badge_width + 4 {
                        canvas.put_painted(label_x, y, text.clone());
                        label_x += badge_width + 1;
                    }
                }
                let room = (result_x + label_width).saturating_sub(label_x);
                let suffix = match (star, row.current) {
                    (true, true) => " ★ ✓",
                    (true, false) => " ★",
                    (false, true) => " ✓",
                    (false, false) => "",
                };
                let unavailable_tag = if row.enabled && row.reason.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", if row.word.is_empty() { "unavailable" } else { row.word.as_str() })
                };
                let label_plain = if !two_lines && spec.show_descriptions && !described.is_empty() {
                    format!("{}{suffix}{unavailable_tag}  {described}", row.label)
                } else {
                    format!("{}{suffix}{unavailable_tag}", row.label)
                };
                let fitted_label = pad(&fit(&label_plain, room), room);
                if painted && (!suffix.is_empty() || !unavailable_tag.is_empty()) {
                    let base = fit(&row.label, room);
                    let mut painted_cell = text_style::paint(&base, level, bg, selected, selected);
                    let mut used = cells(&base);
                    if star && used + 2 <= room {
                        painted_cell.push_str(&palette::styled_on(" ★", Style::Accent, bg, true));
                        used += 2;
                    }
                    if row.current && used + 2 <= room {
                        painted_cell.push_str(&palette::styled_on(" ✓", Style::Status(Role::Complete), bg, true));
                        used += 2;
                    }
                    if !unavailable_tag.is_empty() && used < room {
                        let tag = fit(&unavailable_tag, room - used);
                        used += cells(&tag);
                        painted_cell.push_str(&presentation::paint_value(&tag, bg, selected, false, &theme));
                    }
                    if !two_lines && spec.show_descriptions && !described.is_empty() && used + 2 < room {
                        let d = fit(&format!("  {described}"), room - used);
                        used += cells(&d);
                        painted_cell.push_str(&presentation::paint_description(&d, bg, selected, &theme));
                    }
                    if room > used {
                        painted_cell.push_str(&text_style::paint(&" ".repeat(room - used), level, bg, selected, false));
                    }
                    canvas.put_painted(label_x, y, painted_cell);
                } else {
                    canvas.put(label_x, y, room, &fitted_label, level, selected, selected);
                }
                let mut x = result_x + label_width;
                for (column_index, column) in &columns {
                    if column_gap >= 2 {
                        canvas.put_style(x + column_gap / 2, y, 1, col_div, Style::Border, selected, false);
                    }
                    x += column_gap;
                    let cw = column.width.min(48);
                    let raw = row.cells.get(*column_index).map_or("", String::as_str);
                    let cell_text = pad(&fit(raw, cw), cw);
                    if painted && matches!(column.id.as_str(), "state" | "status" | "source") {
                        canvas.put_painted(x, y, presentation::paint_value(&cell_text, bg, selected, true, &theme));
                    } else {
                        canvas.put(x, y, cw, &cell_text, Level::Secondary, selected, false);
                    }
                    x += cw;
                }
                if two_lines && y + 1 < rows - footer_rows {
                    if selected {
                        canvas.select_band(result_x, y + 1, result_width);
                    }
                    let detail_x = result_x + 2 + usize::from(!rail_str.is_empty()) * 2;
                    let detail_w = result_width.saturating_sub(detail_x - result_x);
                    if painted {
                        canvas.put_painted(
                            detail_x,
                            y + 1,
                            presentation::paint_description(&fit(&described, detail_w), bg, selected, &theme),
                        );
                    } else {
                        canvas.put(detail_x, y + 1, detail_w, &described, Level::Secondary, selected, false);
                    }
                }
                canvas.hit(
                    result_x,
                    y,
                    result_width,
                    stride.min(rows - footer_rows - y),
                    BrowserTarget::Row(row.id.clone()),
                );
            }
        }
        if category_width > 0 {
            let first = 2;
            let capacity = rows.saturating_sub(first + footer_rows);
            self.state.category_capacity.set(capacity.max(1));
            canvas.hit(
                padding,
                first,
                category_width,
                capacity,
                BrowserTarget::Categories,
            );
            let groups = std::iter::once(("", "All"))
                .chain(
                    self.view
                        .categories
                        .iter()
                        .map(|category| (category.id.as_str(), category.label.as_str())),
                )
                .collect::<Vec<_>>();
            let start = self
                .state
                .category_offset
                .min(groups.len().saturating_sub(capacity));
            for (at, (id, label)) in groups.into_iter().skip(start).take(capacity).enumerate() {
                let count = self
                    .view
                    .rows
                    .iter()
                    .filter(|row| !row.divider && !row.always && (id.is_empty() || row.category == id))
                    .count();
                let count = format!("  {count}");
                let selected = self.state.category == id;
                let mark = if selected { crate::glyphs::pick("› ", "› ", "> ") } else { "  " };
                let label_w = category_width.saturating_sub(cells(mark) + cells(&count));
                let label_fitted = pad(&fit(label, label_w), label_w);
                let bg = selected.then_some(theme.selected_bg);
                if painted {
                    let row_text = format!(
                        "{}{}{}",
                        palette::styled_on(mark, if selected { Style::Accent } else { Style::Dim }, bg, selected),
                        if selected {
                            palette::styled_on(&label_fitted, Style::Accent, bg, true)
                        } else {
                            text_style::paint(&label_fitted, Level::Primary, bg, false, false)
                        },
                        palette::styled_on(&count, Style::Metadata, bg, false),
                    );
                    canvas.put_painted(padding, first + at, row_text);
                } else {
                    canvas.put(
                        padding,
                        first + at,
                        category_width,
                        &pad(&format!("{mark}{label_fitted}{count}"), category_width),
                        Level::Primary,
                        selected,
                        selected,
                    );
                }
                canvas.hit(
                    padding,
                    first + at,
                    category_width,
                    1,
                    BrowserTarget::Category(id.into()),
                );
            }
            let divider = palette::styled(crate::glyphs::pick("│", "│", "|"), Style::Border);
            for y in first..rows.saturating_sub(footer_rows) {
                canvas.put_painted(padding + category_width, y, divider.clone());
            }
        } else {
            self.state.category_capacity.set(1);
        }
        self.render_footer(&mut canvas, &shown, rows, padding, inner, rich, &reason, &status);
        self.remember_focus(&canvas);
        canvas.finish(painted)
    }

    fn remember_focus(&self, canvas: &Canvas) {
        let mut focus_mask = 0;
        for hit in &canvas.hits {
            let focus = match &hit.target {
                BrowserTarget::Query => Some(BrowserFocus::Query),
                BrowserTarget::Category(_) | BrowserTarget::CategoryCycle => {
                    Some(BrowserFocus::Categories)
                }
                BrowserTarget::Filter(_) | BrowserTarget::FilterCycle => {
                    Some(BrowserFocus::Filters)
                }
                BrowserTarget::Row(_) | BrowserTarget::Results => Some(BrowserFocus::Results),
                BrowserTarget::Primary | BrowserTarget::Apply(_) => Some(BrowserFocus::Primary),
                BrowserTarget::Secondary => Some(BrowserFocus::Secondary),
                BrowserTarget::ToggleLayout => Some(BrowserFocus::Layout),
                _ => None,
            };
            if let Some(focus) = focus {
                focus_mask |= 1 << focus as u8;
            }
        }
        self.state.focus_mask.set(focus_mask);
    }
    fn render_facets(
        &self,
        canvas: &mut Canvas,
        x: usize,
        y: usize,
        width: usize,
        collapsed_categories: bool,
    ) {
        let mut at = x;
        if collapsed_categories && !self.view.categories.is_empty() {
            let all = if !self.view.summary.is_empty() && width>=45 { "All sources" } else { "All" };
            let groups = self.view.categories.iter().map(|group|cells(&group.label)+3).sum::<usize>() + cells(all) + 3;
            let reserve = if self.view.filters.is_empty() {0} else {14};
            if !self.view.summary.is_empty() && groups+reserve<=width {
                for (id,label) in std::iter::once(("",all)).chain(self.view.categories.iter().map(|c|(c.id.as_str(),c.label.as_str()))) {
                    let selected = self.state.category==id;
                    let text=format!("[{label}]");
                    let used=cells(&text);
                    canvas.put_style(
                        at,
                        y,
                        used,
                        &text,
                        if selected { Style::Accent } else { Style::Dim },
                        selected,
                        selected,
                    );
                    canvas.hit(at,y,used,1,BrowserTarget::Category(id.into()));
                    at+=used+1;
                }
                at+=1;
            } else {
                let name = self.view.categories.iter().find(|category| category.id == self.state.category)
                    .map_or(all, |category| category.label.as_str());
                let size = if self.view.filters.is_empty() {width} else {width/2};
                let text = fit(&format!("[{} ▾]",fit(name,size.min(22).saturating_sub(4))),size);
                let used = cells(&text);
                let active = !self.state.category.is_empty() || self.state.focus == BrowserFocus::Categories;
                canvas.put_style(at,y,used,&text,if active { Style::Accent } else { Style::Dim },self.state.focus == BrowserFocus::Categories,active);
                canvas.hit(at,y,used,1,BrowserTarget::CategoryCycle);
                at+=used+2;
            }
        }
        let filters = std::iter::once(("", "All"))
            .chain(
                self.view
                    .filters
                    .iter()
                    .map(|filter| (filter.id.as_str(), filter.label.as_str())),
            )
            .collect::<Vec<_>>();
        if !self.view.filters.is_empty()
            && filters
                .iter()
                .map(|(_, label)| cells(label) + 3)
                .sum::<usize>()
                > (x + width).saturating_sub(at)
        {
            let label = filters
                .iter()
                .find(|(id, _)| *id == self.state.filter)
                .map_or("All", |(_, label)| *label);
            let space = (x + width).saturating_sub(at);
            let text = fit(&format!("[{} ▾]",fit(label,space.saturating_sub(4))),space);
            let used = cells(&text);
            let active = !self.state.filter.is_empty() || self.state.focus == BrowserFocus::Filters;
            canvas.put_style(
                at,
                y,
                used,
                &text,
                if active { Style::Accent } else { Style::Dim },
                self.state.focus == BrowserFocus::Filters,
                active,
            );
            canvas.hit(at, y, used, 1, BrowserTarget::FilterCycle);
            return;
        }
        for (id, label) in filters {
            if self.view.filters.is_empty() {
                break;
            }
            let text = format!("[{label}]");
            let used = cells(&text);
            if at + used > x + width {
                break;
            }
            let selected = self.state.filter == id;
            canvas.put_style(
                at,
                y,
                used,
                &text,
                if selected { Style::Accent } else { Style::Dim },
                selected,
                selected,
            );
            canvas.hit(at, y, used, 1, BrowserTarget::Filter(id.into()));
            at += used + 1;
        }
    }
    fn render_footer(
        &self,
        canvas: &mut Canvas,
        shown: &[&BrowserRow],
        rows: usize,
        padding: usize,
        inner: usize,
        rich: bool,
        reason: &[String],
        status: &[String],
    ) {
        let y = rows.saturating_sub(if rich { 2 + status.len().max(1) } else { 1 + status.len() });
        for (index, line) in reason.iter().enumerate() {
            canvas.put_style(
                padding,
                y.saturating_sub(reason.len() - index),
                inner,
                line,
                Style::Status(Role::Attention),
                false,
                false,
            );
        }
        let stepped = self.selected_step().is_some();
        let primary = if stepped {
            "Set up"
        } else if self.view.primary_label.is_empty() {
            "Use selected"
        } else {
            &self.view.primary_label
        };
        let primary = format!("[{primary}]");
        let secondary = self.view.secondary.as_ref().map(|(label, _)| format!("[{label}]"));
        let secondary_width = secondary.as_ref().map_or(0, |label| cells(label).min(inner / 2));
        let gap = usize::from(secondary_width > 0 && inner > 2);
        let primary_width = cells(&primary).min(inner - secondary_width - gap);
        let primary_x = canvas.width.saturating_sub(padding + primary_width);
        let secondary_x = primary_x - secondary_width - gap;
        if let Some(label) = &secondary {
            canvas.put_style(secondary_x, y, secondary_width, label,
                if self.state.focus == BrowserFocus::Secondary { Style::Accent } else { Style::Normal },
                self.state.focus == BrowserFocus::Secondary, true);
            canvas.hit(secondary_x, y, secondary_width, 1, BrowserTarget::Secondary);
        }
        let selected = self.selected_row();
        let results = shown.iter().filter(|row| !row.divider && !row.always).count();
        let summary = if reason.is_empty() { selected.map_or_else(
            || format!("{results} results · no selection"),
            |row| {
                format!(
                    "{} results · {}",
                    results,
                    self.described(row).trim()
                )
                .trim_end_matches(" · ")
                .to_owned()
            },
        ) } else { format!("{results} results") };
        if secondary_x > padding + 2 {
            canvas.put(
                padding,
                y,
                secondary_x - padding - 2,
                &summary,
                Level::Secondary,
                false,
                false,
            );
        }
        let enabled = stepped || self.selected_action().is_some();
        canvas.put_style(
            primary_x,
            y,
            primary_width,
            &primary,
            if enabled { Style::Accent } else { Style::Dim },
            enabled && self.state.focus == BrowserFocus::Primary,
            true,
        );
        canvas.hit(primary_x, y, primary_width, 1, BrowserTarget::Primary);
        for (index, line) in status.iter().enumerate() {
            canvas.put(padding, y + 1 + index, inner, line, Level::Secondary, false, false);
        }
        if rich {
            let text = if stepped {
                "Tab focus · ↑/↓ choose · Enter set up · Ctrl+B layout · Esc back"
            } else {
                "Tab focus · ↑/↓ choose · Enter apply · Ctrl+B layout · Esc back"
            };
            canvas.put_painted(padding, rows - 1, presentation::hint(&fit(text, inner)));
        }
    }
}
