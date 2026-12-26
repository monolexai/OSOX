use super::browser::{BrowserCategory, BrowserColumn, BrowserFilter, BrowserRow, BrowserView};
use super::*;
use crate::login::LoginRow;
use crate::runtime_setup::SecretBuffer;

const KEY_BYTES: usize = 4096;
const ANOTHER_SERVER: &str = "another-server";
const MORE_COMPANIES: &str = "more-companies";

#[derive(Debug)]
pub(super) struct Field {
    row: LoginRow,
    key: SecretBuffer,
    asks_address: bool,
    waiting: bool,
    notice: String,
}

fn value(row: &LoginRow) -> String {
    format!("{}:{}", row.kind, row.id)
}

fn listing(rows: &[LoginRow], current: &str) -> BrowserView {
    let mut listed: Vec<&LoginRow> = rows.iter().collect();
    listed.sort_by_key(|row| (row.id != current, !row.signed_in(), row.state != "running", row.kind != "oauth", row.kind == "server"));
    let signed_in = rows.iter().filter(|row| row.signed_in()).count();
    let category = |row: &LoginRow| match row.kind.as_str() { "oauth" => "account", _ if row.how == "address" => "server", _ => "key" };
    BrowserView {
        context: if signed_in > 0 { format!("{signed_in} configured") } else { String::new() },
        summary: if current.is_empty() {"Choose a connection · Draft kept".into()} else {format!("Now {current} · Draft kept")},
        categories: [("server", "Server"), ("account", "Account"), ("key", "API key")].into_iter()
            .filter(|(id, _)| rows.iter().any(|row| category(row) == *id))
            .map(|(id, label)| BrowserCategory { id: id.into(), label: label.into() }).collect(),
        filters: (signed_in > 0).then(|| BrowserFilter { id: "signed-in".into(), label: "Configured".into() })
            .into_iter().collect(),
        columns: vec![
            BrowserColumn { id: "with".into(), label: "With".into(), width: 7, priority: 1 },
            BrowserColumn { id: "state".into(), label: "State".into(), width: 11, priority: 0 },
        ],
        rows: listed.into_iter().map(|row| BrowserRow {
            id: value(row), action: value(row), label: row.name.clone(), description: row.needs(),
            category: category(row).into(),
            filters: if row.signed_in() { vec!["signed-in".into()] } else { Vec::new() },
            primary: match row.how.as_str() {
                "browser" => "Open browser", "code" => "Show code",
                "key" if row.state=="environment" && !row.address.is_empty() => "Use environment",
                "key" if row.state=="saved" => "Replace key",
                "key" => "Add key", "address" if row.state=="running" => "Connect",
                "address" => "Address", _ => "Sign in",
            }.into(),
            facts: vec![
                ("Connection".into(),row.id.clone()),
                ("Source".into(),match row.state.as_str() {
                    "saved" if row.kind=="server"=>"Saved connection", "saved"=>"Saved credential",
                    "environment"=>"Environment", "running"=>"Local server answered",
                    _ if row.kind=="server"=>"Local endpoint", _=>"No saved connection",
                }.into()),
                ("Model access".into(),if row.kind=="server" {"Check a model separately with Ctrl+T in the model picker."}
                    else {"Check a model separately with Ctrl+T in the model picker. A trial may cost money."}.into()),
            ],
            cells: vec![match row.how.as_str() {"browser"=>"Browser","code"=>"Code","address"=>"server",_=>crate::login::auth_type_label(&row.kind)}.into(),
                if !row.server_status.is_empty() {row.server_status.clone()}
                else if row.state=="saved" {"Saved".into()} else {row.standing().into()},row.id.clone()],
            words: row.models.clone(),
            enabled: true, current: row.signed_in() && row.id == current, ..Default::default()
        }).collect(),
        status: String::new(),
        primary_label: "Sign in".into(),
        empty_message: "No company by that name".into(),
        ..Default::default()
    }
}

impl Overlay {
    #[must_use]
    pub(crate) fn login(rows: Vec<LoginRow>, current: &str, said: &str) -> Self {
        let mut view = listing(&rows, current);
        view.status = said.to_owned();
        if rows.iter().any(|row| !row.address.is_empty()) {
            let always = |id: &str, label: &str, description: &str, category: &str| BrowserRow {
                id: id.into(), action: id.into(), label: label.into(), description: description.into(), category: category.into(),
                primary:if id==MORE_COMPANIES {"Browse"} else {"Address"}.into(),enabled: true, always: true, ..Default::default()
            };
            view.rows.push(always(MORE_COMPANIES, "More companies…", "Looks in the public list at models.dev", "key"));
            view.rows.push(always(ANOTHER_SERVER, "Another server…", "Any server that speaks the OpenAI format, by its address", "server"));
        }
        Self::companies("Sign in", Kind::Login, rows, view)
    }

    #[must_use]
    pub(crate) fn more_companies(rows: Vec<LoginRow>, wanted: &str) -> Self {
        let mut view = listing(&rows, "");
        view.context = format!("{} at models.dev", rows.len());
        view.summary = "Public catalog · Access unverified".into();
        view.categories.clear();
        view.columns = vec![BrowserColumn { id: "models".into(), label: "Models".into(), width: 6, priority: 0 },
            BrowserColumn { id: "state".into(), label: "Key".into(), width: 11, priority: 1 }];
        for row in &mut view.rows {
            row.cells[0] = row.words.split_whitespace().count().to_string();
        }
        view.status = "OX has not tried these. A key goes only to the company you choose.".into();
        Self::companies("More companies", Kind::Login, rows, view).with_filter(wanted)
    }

    #[must_use]
    pub(crate) fn logout(rows: Vec<LoginRow>, current: &str) -> Self {
        let mut view = listing(&rows, current);
        view.summary = "Remove saved access · Keep conversations".into();
        view.columns.truncate(1);
        view.status = "Environment variables and models.json stay as they are".into();
        view.primary_label = "Sign out".into();
        for row in &mut view.rows {
            row.primary = "Sign out".into();
            row.facts.retain(|(key,_)| key=="Connection");
            row.current = row.cells.get(2).is_some_and(|id| id == current);
            row.description = row.cells.pop().unwrap_or_default();
        }
        Self::companies("Sign out", Kind::Logout, rows, view)
    }

    fn companies(title: &str, kind: Kind, rows: Vec<LoginRow>, view: BrowserView) -> Self {
        let mut overlay = Self::new(title, kind, Vec::new(), "").with_browser(view);
        overlay.companies = rows;
        overlay
    }

    pub(crate) fn company(&self, chosen: &str) -> Option<LoginRow> {
        let query = self.browser_state().map(|state| state.query.trim().to_lowercase()).unwrap_or_default();
        let offered = |how: &str, wanted: &str| LoginRow {
            name: "the server".into(), kind: "server".into(), how: how.into(), wanted: wanted.into(), ..Default::default()
        };
        match chosen {
            ANOTHER_SERVER => return Some(offered("address", "")),
            MORE_COMPANIES => return Some(offered("companies", if "more companies".contains(&query) { "" } else { &query })),
            _ => {}
        }
        let mut row = self.companies.iter().find(|row| value(row) == chosen)?.clone();
        if !query.is_empty() && !row.name.to_lowercase().contains(&query) && row.models.to_lowercase().contains(&query) {
            row.wanted = query;
        }
        Some(row)
    }

    pub(crate) fn list_status(&mut self, status: &str) {
        if let Some(browser) = &mut self.browser { browser.view.status = status.into(); }
    }

    #[must_use]
    pub(crate) fn key(row: LoginRow, notice: &str) -> Self {
        Self::field(&format!("{} API key", row.name), row, false, notice)
    }

    #[must_use]
    pub(crate) fn address(row: LoginRow, notice: &str) -> Self {
        Self::field(&format!("Address of {}", row.name), row, true, notice)
    }

    fn field(title: &str, row: LoginRow, asks_address: bool, notice: &str) -> Self {
        let mut overlay = Self::new(title, Kind::Key, Vec::new(), "");
        overlay.sign_in_field = Some(Field {
            row, key: SecretBuffer::new(KEY_BYTES), asks_address, waiting: false, notice: notice.to_owned(),
        });
        overlay
    }

    pub(crate) fn typed(&self) -> Option<(&LoginRow, &SecretBuffer)> {
        self.sign_in_field.as_ref().map(|field| (&field.row, &field.key))
    }

    pub(crate) fn wait_for_answer(&mut self) {
        if let Some(field) = &mut self.sign_in_field {
            field.waiting = true;
            field.notice = format!("Asking {}…", field.row.address);
        }
    }

    pub(crate) fn refused(&mut self, reason: &str, wants_key: bool) {
        let Some(field) = &mut self.sign_in_field else { return };
        field.waiting = false;
        let named = if field.row.id.is_empty() { &field.row.address } else { &field.row.name };
        field.notice = if wants_key && !field.key.is_empty() { format!("{named} did not accept this key") } else { reason.to_owned() };
        if wants_key {
            self.title=format!("{named} API key");
            field.asks_address = false;
            field.key.clear();
        }
    }

    pub(super) fn paste_key(&mut self, text: &str) {
        let Some(field) = self.sign_in_field.as_mut().filter(|field| !field.waiting) else { return };
        let text = text.trim();
        let taken = if field.asks_address {
            let one_line = !text.chars().any(char::is_control);
            if one_line { field.row.address.push_str(text); }
            one_line
        } else {
            field.key.insert(text)
        };
        field.notice = if taken { String::new() }
            else { format!("{} is one line; nothing was taken", if field.asks_address { "An address" } else { "A key" }) };
    }

    pub(super) fn key_view(&self, width: usize, height: usize) -> OverlayView {
        let Some(field) = &self.sign_in_field else { return OverlayView::default() };
        let row = &field.row;
        let typed = if field.asks_address { row.address.clone() } else { field.key.masked() };
        let shown = input_tail(&typed, width.saturating_sub(cells(SEARCH_PROMPT)));
        let told = if field.asks_address {
            vec![if field.waiting || !field.notice.is_empty() && row.server_status == "No models" { String::new() }
                else if row.page.is_empty() { "Like http://localhost:8080/v1, or 192.168.0.5:8000 for a machine nearby".into() }
                else { row.server_help() }]
        } else if row.how=="address" {
            vec![format!("Server  {}",row.address),"Enter the key configured on this server.".into()]
        } else {
            vec![if row.address.is_empty() { String::new() } else {format!("Destination  {}",row.address)},
                if row.page.is_empty() { String::new() } else { format!("Make one at {}", row.page) },
                match (row.state.as_str(), row.variable.as_str()) {
                    (_, "") => String::new(),
                    ("saved", _) => "This key replaces the saved one".into(),
                    ("environment", variable) => format!("{variable} in the environment is used before a saved key"),
                    (_, variable) => format!("{variable} in the environment works too"),
                }]
        };
        let notes: Vec<String> = told.iter().filter(|note| !note.is_empty()).flat_map(|note| crate::paint::wrap_words(note, width)).collect();
        let heading = crate::paint::wrap_words(if field.notice.is_empty() { &self.title } else { &field.notice }, width);
        let tall = height >= heading.len() + notes.len() + 8;
        let mut lines = Vec::new();
        let mut border_rows = Vec::new();
        if tall {
            push_border(&mut lines, &mut border_rows, width);
            lines.push(String::new());
        }
        lines.extend(heading);
        if tall { lines.push(String::new()); }
        let search_row = lines.len();
        lines.push(format!("{SEARCH_PROMPT}{shown}"));
        if tall { lines.push(String::new()); }
        lines.extend(notes);
        lines.push(match (field.waiting, field.asks_address) {
            (true, _) => "Esc stops",
            (false, true) if !field.notice.is_empty() => "Enter retry · Ctrl+U clear · Esc back",
            (false, true) => "Enter connects · Ctrl+U clears · Esc goes back",
            (false, false) if row.how=="address" => "Enter connects · Ctrl+U clear · Esc back",
            (false, false) => "Enter saves · Ctrl+U clears · Esc goes back",
        }.into());
        if tall { push_border(&mut lines, &mut border_rows, width); }
        lines.truncate(height.max(search_row + 1));
        let column = (cells(SEARCH_PROMPT) + cells(&shown)).min(width.saturating_sub(1));
        OverlayView {
            lines, border_rows, search_row: Some(search_row),
            search_col: Some(u16::try_from(column).unwrap_or(u16::MAX)),
            ..OverlayView::default()
        }
    }

    pub(super) fn handle_key_entry(&mut self, key: KeyEvent) -> OverlayAction {
        let Some(field) = &mut self.sign_in_field else { return OverlayAction::Cancel };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let empty = if field.asks_address { field.row.address.is_empty() } else { field.key.is_empty() };
        match key.code {
            KeyCode::Esc => return OverlayAction::Cancel,
            KeyCode::Char('c') if ctrl => return OverlayAction::Cancel,
            _ if field.waiting => {}
            KeyCode::Enter if !empty => return OverlayAction::Confirm { value: String::new(), persist: false },
            KeyCode::Char('u') if ctrl && field.asks_address => field.row.address.clear(),
            KeyCode::Char('u') if ctrl => field.key.clear(),
            KeyCode::Backspace if field.asks_address => { field.row.address.pop(); }
            KeyCode::Backspace => { field.key.backspace(); }
            KeyCode::Char(ch) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.paste_key(ch.encode_utf8(&mut [0; 4]));
            }
            _ => {}
        }
        OverlayAction::Redraw
    }
}
