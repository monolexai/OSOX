use super::*;
use crate::terminal_source::{UnheldPage, UnheldUpdate};

pub(super) const TITLE: &str = "Terminals without a tab";
pub(super) const SCOPE: &str = "unheld-terminals";

#[derive(Default)]
pub(super) struct Screen {
    pub(super) waiting: bool,
    page: Option<UnheldPage>,
}

impl UiLoop {
    fn unheld_menu(&mut self, title: &str, items: Vec<Item>) {
        let mut menu = Overlay::value_menu(title, items).scoped_to(SCOPE);
        menu.highlight(0);
        self.overlay = Some(menu);
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
    }

    fn unheld_rows(&mut self, message: Option<&str>) {
        let mut items = Vec::new();
        if let Some(words) = message { items.push(menu_row(words, "")); }
        if let Some(page) = &self.unheld.page {
            if !page.complete { items.push(menu_row("The host could read only part of the list.", "")); }
            items.extend(page.issues.iter().map(|issue| menu_row(issue, "")));
            if page.complete && page.rows.is_empty() {
                items.push(menu_row("There are no terminals without a tab.", ""));
            }
            for row in &page.rows {
                items.push(Item {
                    value: format!("row {}", row.key),
                    label: row.title.clone(), description: row.detail.clone(), ..Default::default()
                });
            }
            if page.more { items.push(menu_row("Next page", "next")); }
        }
        for check in self.terminals.unheld_checks() {
            items.push(menu_row(&format!("Check result for {}", check.label), &format!("check {}", check.name)));
        }
        items.push(menu_row("Refresh list", "refresh"));
        self.unheld_menu(TITLE, items);
    }

    fn unheld_wait(&mut self, start: Result<(), String>, words: &str) {
        match start {
            Ok(()) => {
                self.unheld.waiting = true;
                self.unheld_menu(TITLE, vec![menu_row(words, "")]);
            }
            Err(why) => self.unheld_rows(Some(&why)),
        }
    }

    pub(super) fn read_unheld(&mut self, next: bool) {
        if self.unheld.waiting {
            self.unheld_menu(TITLE, vec![menu_row("Waiting for the host to answer.", "")]);
            return;
        }
        let start = self.terminals.list_unheld(next);
        if let Some(page) = self.unheld.page.as_mut() {
            page.complete = false;
            page.issues = vec!["Showing the previous page. Refresh the list to check its terminals.".into()];
        }
        self.unheld_wait(start, "Reading terminals without a tab.");
    }

    pub(super) fn pick_unheld(&mut self, value: &str) {
        match value {
            "refresh" | "next" => { self.read_unheld(value == "next"); return; }
            "back" => { self.unheld_rows(None); return; }
            _ => {}
        }
        let Some((verb, key)) = value.split_once(' ') else { return };
        if verb == "check" {
            let start = self.terminals.check_unheld(key);
            self.unheld_wait(start, "Checking the original request.");
            return;
        }
        let Some(row) = self.unheld.page.as_ref().and_then(|page| page.rows.iter().find(|row| row.key == key)) else { return };
        match verb {
            "row" => {
                let title = row.title.clone();
                let mut items = Vec::new();
                items.push(menu_row("Open in a tab", &format!("review {key}")));
                items.push(menu_row("End", &format!("question {key}")));
                items.push(menu_row("Back", "back"));
                self.unheld_menu(&title, items);
            }
            "question" => {
                let title = format!("End {}? The program running in it will stop.", row.title);
                self.unheld_menu(&title, vec![menu_row("Cancel", "back"), menu_row("End", &format!("end {key}"))]);
            }
            "review" => {
                let start = self.terminals.review_unheld_open(key);
                self.unheld_wait(start, "Reading the destination workspace.");
            }
            "open" | "end" => {
                let (start, words) = if verb == "open" {
                    (self.terminals.open_unheld(key), "Opening the terminal in a tab.")
                } else {
                    (self.terminals.end_unheld(key), "Asking the host to end this terminal.")
                };
                if let Some(row) = self.unheld.page.as_mut().and_then(|page| page.rows.iter_mut().find(|row| row.key == key)) {
                    row.detail = "Refresh the list to check who holds this terminal now.".into();
                }
                self.unheld_wait(start, words);
            }
            _ => {}
        }
    }

    pub(super) fn poll_unheld(&mut self) {
        let Some(result) = self.terminals.poll_unheld() else { return };
        self.unheld.waiting = false;
        let visible = self.overlay.as_ref().is_some_and(|menu| menu.in_scope(SCOPE));
        match result {
            Ok(UnheldUpdate::Page(page)) => {
                self.unheld.page = Some(page);
                if visible { self.unheld_rows(None); }
            }
            Ok(UnheldUpdate::ConfirmOpen { key, terminal, workspace }) if visible => {
                self.unheld_menu(&format!("Open {terminal} in a tab in {workspace}?"),
                    vec![menu_row("Cancel", "back"), menu_row("Open in a tab", &format!("open {key}"))]);
            }
            Ok(UnheldUpdate::ConfirmOpen { .. }) => {}
            Ok(UnheldUpdate::Opened(session)) => {
                self.read_sidebar();
                if visible {
                    self.overlay = None;
                    self.bind(session);
                } else {
                    self.transcript.show_status("The terminal opened in a tab. Select it to see it.");
                }
            }
            Ok(UnheldUpdate::Notice(words)) | Err(words) => {
                if visible { self.unheld_rows(Some(&words)); }
                else { self.transcript.show_status(&words); }
            }
        }
        self.dirty = true;
    }
}
