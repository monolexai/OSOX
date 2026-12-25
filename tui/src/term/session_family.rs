use super::*;
use crate::{sidebar::SessionId, terminal_source::{FamilyRelation, FamilyRow}};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct State {
    serial: u64,
    pending: Option<Reading>,
    view: Option<View>,
}
struct Reading {
    token: u64,
    selected: Option<SessionId>,
}
struct View {
    anchor: SessionId,
    rows: BTreeMap<(FamilyRelation, String), FamilyRow>,
    scanned: usize,
    unavailable: usize,
}
impl State {
    pub(super) fn owes_a_reply(&self) -> bool { self.pending.is_some() }
    pub(super) fn rows_for(&self, anchor: Option<&SessionId>) -> Vec<&FamilyRow> {
        let Some(view) = self.view.as_ref() else { return Vec::new(); };
        if anchor.is_some_and(|expected| expected != &view.anchor) { return Vec::new(); }
        view.rows.values().collect()
    }
}
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect()
}
pub(super) fn family_menu_value(anchor: &SessionId, cursor: Option<&str>) -> String {
    format!("/sidebar session-family-menu {}", serde_json::to_string(&(anchor, cursor)).expect("session family menu data serializes"))
}
fn rows(view: &View, next: Option<&str>) -> Vec<Item> {
    let mut items = view.rows.values().map(|row| {
        let relation = match row.relation {
            FamilyRelation::Parent => "Parent", FamilyRelation::Current => "Selected session", FamilyRelation::Child => "  ↳ Child",
        };
        let label = row.label.as_deref().filter(|label| !label.trim().is_empty()).unwrap_or(&row.native_id);
        let mut item = menu_row(&format!("{relation} · {}", one_line(label)),
            &row.session.as_ref().map(|session| format!("/sidebar open-session {}", session.selector())).unwrap_or_default());
        item.description = one_line(row.unavailable.as_deref().unwrap_or(&row.native_id));
        item
    }).collect::<Vec<_>>();
    if let Some(cursor) = next {
        items.push(menu_row("Scan more sessions…", &family_menu_value(&view.anchor, Some(cursor))));
    }
    items.push(menu_row("Refresh family", &family_menu_value(&view.anchor, None)));
    items
}
impl UiLoop {
    pub(super) fn ask_family(&mut self, text: &str) {
        self.dirty = true;
        if self.family.pending.is_some() {
            self.transcript.show_status("The session family is still being read");
            return;
        }
        let (selector, cursor) = text.trim().split_once(' ').map_or((text.trim(), None), |(selector, cursor)| (selector, Some(cursor.trim())));
        let anchor = if selector.is_empty() { self.active_session() } else { SessionId::from_selector(selector) };
        let Some(anchor) = anchor else { self.transcript.show_warning("Select a native session first"); return; };
        self.ask_family_exact(anchor, cursor);
    }
    pub(super) fn ask_family_exact(&mut self, anchor: SessionId, cursor: Option<&str>) {
        self.dirty = true;
        if self.family.pending.is_some() {
            self.transcript.show_status("The session family is still being read");
            return;
        }
        if cursor.is_some() && self.family.view.as_ref().is_none_or(|view| view.anchor != anchor) {
            self.transcript.show_status("Refresh this session family before reading another page");
            return;
        }
        if let Err(error) = self.terminals.begin_family(&anchor, cursor) {
            self.transcript.show_status(&format!("Session family: {}", bound_controller::reason_words(&error)));
            return;
        }
        self.family.serial = self.family.serial.wrapping_add(1);
        let token = self.family.serial;
        self.family.pending = Some(Reading { token, selected: self.active_session() });
        if cursor.is_none() { self.family.view = Some(View { anchor, rows: BTreeMap::new(), scanned: 0, unavailable: 0 }); }
        let had_overlay = self.overlay.is_some();
        let mut overlay = Overlay::menu("Reading session family…", vec![]);
        overlay.family_request = Some(token);
        self.overlay = Some(overlay);
        self.menu_object = None;
        self.sides.focus(None);
        if !had_overlay && self.device.is_scroll() {
            self.overlay_from_scroll = true;
            if let Err(error) = self.park_device() { self.transcript.show_warning(&error); }
        }
    }
    pub(super) fn poll_family(&mut self) -> Result<(), String> {
        if self.family.pending.is_none() { return Ok(()); }
        let Some(answer) = self.terminals.poll_family() else { return Ok(()); };
        let reading = self.family.pending.take().expect("pending read");
        if self.overlay.as_ref().and_then(|overlay| overlay.family_request) != Some(reading.token)
            || self.active_session() != reading.selected { return Ok(()); }
        self.dirty = true;
        let page = match answer {
            Ok(page) => page,
            Err(error) => return self.family_error(&bound_controller::reason_words(&error)),
        };
        let Some(view) = self.family.view.as_mut().filter(|view| view.anchor == page.anchor) else { return Ok(()); };
        view.scanned += usize::from(page.scanned);
        view.unavailable += usize::from(page.unavailable);
        for row in page.rows { view.rows.insert((row.relation, row.native_id.clone()), row); }
        let status = if page.next_cursor.is_some() { "More native sessions remain to be scanned" }
            else if view.unavailable > 0 { "Native scan finished; family may be incomplete" }
            else { "Native candidate scan complete" };
        let unavailable = if view.unavailable > 0 { format!(" · unavailable sources: {}", view.unavailable) } else { String::new() };
        self.transcript.show_status(&format!("{status} · {} candidates checked{unavailable}", view.scanned));
        let mut overlay = Overlay::menu("Session family · read-only", rows(view, page.next_cursor.as_deref()));
        overlay.family_request = Some(reading.token);
        self.overlay = Some(overlay);
        Ok(())
    }
    fn family_error(&mut self, error: &str) -> Result<(), String> {
        self.transcript.show_status(&format!("Session family: {error}"));
        if let Some(view) = self.family.view.as_mut() { view.rows.clear(); view.scanned = 0; view.unavailable = 0; }
        let items = self.family.view.as_ref().map(|view| rows(view, None)).unwrap_or_default();
        self.overlay = Some(Overlay::menu("Session family unavailable", items));
        Ok(())
    }
}

