use super::*;
use crate::terminal_source::{RuntimeManageAct, RuntimeManageList, RuntimeManageRequest};

const NOTICE_ROWS: usize = 3;
const ACTION_ROWS: usize = 3;
const TEXT_BYTES: usize = 4096;
const NOTICE_BYTES: usize = 1024;
const BORDERS: usize = 0;
const BLANKS: usize = 1;
const COUNT: usize = 2;
const FOOTER: usize = 3;
const TITLE: usize = 4;

fn act_key(act: &RuntimeManageAct) -> String {
    match act {
        RuntimeManageAct::Start { offer } => format!("start:{offer}"),
        RuntimeManageAct::AdapterDetails { plugin } => format!("adapter:{plugin}"),
        RuntimeManageAct::SignIn { runtime } => format!("sign-in:{runtime}"),
        RuntimeManageAct::Plan { installer } => format!("plan:{installer}"),
    }
}

fn cut(text: &mut String, bytes: usize) {
    if text.len() > bytes {
        let mut end = bytes;
        while !text.is_char_boundary(end) { end -= 1; }
        text.truncate(end);
    }
}

fn wrap_paths(text: &str, width: usize) -> Vec<String> {
    if width == 0 { return Vec::new(); }
    let mut lines = vec![String::new()];
    let mut rest = text;
    while !rest.is_empty() {
        let (spaces, tail) = rest.split_at(rest.len() - rest.trim_start_matches(' ').len());
        let (word, next) = tail.split_at(tail.find(' ').unwrap_or(tail.len()));
        rest = next;
        let mut lead = spaces;
        for part in word.split_inclusive('/') {
            let used = lines.last().map_or(0, |line| crate::paint::cells(line));
            let gap = if used > 0 { lead.len() } else { 0 };
            if used + gap + crate::paint::cells(part) <= width {
                if lines.is_empty() { lines.push(String::new()); }
                let line = lines.last_mut().expect("a line");
                if used > 0 { line.push_str(lead); }
                line.push_str(part);
            } else {
                if used == 0 { lines.pop(); }
                lines.extend(crate::paint::wrap_words(part, width));
            }
            lead = "";
        }
    }
    lines
}

fn admitted(mut list: RuntimeManageList) -> RuntimeManageList {
    cut(&mut list.notice, NOTICE_BYTES);
    if let Some(review) = &mut list.review {
        cut(&mut review.title, 256);
        cut(&mut review.reason, NOTICE_BYTES);
        for (label, value) in &mut review.rows { cut(label, 128); cut(value, TEXT_BYTES); }
        for note in &mut review.notes { cut(note, TEXT_BYTES); }
        if let Some(source) = &mut review.source_url { cut(source, TEXT_BYTES); }
    }
    for row in &mut list.rows {
        for line in &mut row.lines { cut(line, TEXT_BYTES); }
    }
    list
}

impl Overlay {
    pub(crate) fn runtimes(list: RuntimeManageList, at: Option<String>) -> Self {
        let mut overlay = Self::new("Runtimes", Kind::Runtimes, Vec::new(), "");
        let at = at.filter(|key| list.rows.iter().any(|row| &row.key == key));
        overlay.runtime_detail = at.clone();
        overlay.runtime_entry = at;
        overlay.accept_runtimes(list);
        overlay
    }

    pub(crate) fn accept_runtimes(&mut self, list: RuntimeManageList) -> bool {
        if self.kind != Kind::Runtimes { return false; }
        let mut list = admitted(list);
        if list.review.as_ref().is_some_and(|review| self.runtime_review.as_ref() != Some(&(review.runtime.clone(), review.installer.clone()))) {
            list.review = None;
        }
        if list.review.is_none() && !list.busy { self.runtime_review = None; }
        if self.runtimes.as_ref() == Some(&list) { return false; }
        let reading = self.review().is_some_and(|review| review.state.is_empty());
        let selected = self.items.get(self.index).map(|item| item.value.clone());
        let shown = self.runtime_detail.clone();
        self.runtimes = Some(list);
        self.rebuild_runtimes();
        if shown != self.runtime_detail { self.runtime_scroll = 0; }
        self.index = if reading { 0 } else { selected.and_then(|selected| self.items.iter().position(|item| item.value == selected)).unwrap_or(0) };
        true
    }

    pub(crate) fn runtimes_notice(&mut self, notice: &str) {
        if let Some(list) = &mut self.runtimes {
            list.notice = notice.to_owned();
            cut(&mut list.notice, NOTICE_BYTES);
        }
    }

    pub(crate) fn runtimes_busy(&self) -> bool {
        self.kind == Kind::Runtimes && self.runtimes.as_ref().is_some_and(|list| list.busy)
    }

    pub(crate) fn runtimes_review(&mut self, runtime: String, installer: String) {
        self.runtime_review = Some((runtime, installer));
        self.runtime_scroll = 0;
        self.index = 0;
        self.rebuild_runtimes();
    }

    fn review(&self) -> Option<&crate::terminal_source::RuntimeManageReview> {
        let (runtime, installer) = self.runtime_review.as_ref()?;
        self.runtimes.as_ref()?.review.as_ref().filter(|review| &review.runtime == runtime && &review.installer == installer)
    }

    fn rebuild_runtimes(&mut self) {
        self.runtime_epoch = self.runtime_epoch.wrapping_add(1);
        let Some(list) = &self.runtimes else { return; };
        let row = self.runtime_detail.as_ref().and_then(|key| list.rows.iter().find(|row| &row.key == key));
        self.items = if let Some(review) = self.review().filter(|_| row.is_some()) {
            let mut items = Vec::new();
            if review.ready || review.retry {
                items.push(Item { value: if review.ready { "install" } else { "check" }.into(),
                    label: if review.ready { "Open installation terminal" } else { "Check again" }.into(), ..Item::default() });
            }
            items.push(Item { value: "back".into(), label: "Back".into(), ..Item::default() });
            items
        } else if let Some(row) = row {
            row.actions.iter().map(|action| Item { value: act_key(&action.act),
                label: action.label.clone(), ..Item::default() }).collect()
        } else {
            self.runtime_detail = None;
            self.runtime_entry = None;
            self.runtime_review = None;
            list.rows.iter().map(|row| Item { value: row.key.clone(), label: row.label.clone(),
                description: row.state.clone(), ..Item::default() }).collect()
        };
        self.source = self.items.clone();
        self.index = self.index.min(self.items.len().saturating_sub(1));
    }

    pub(super) fn handle_runtimes(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c')) {
            if let Some((_, installer)) = self.runtime_review.take() {
                if let Some(list) = &mut self.runtimes { list.review = None; }
                self.runtime_scroll = 0;
                self.rebuild_runtimes();
                let reviewed = act_key(&RuntimeManageAct::Plan { installer });
                self.index = self.items.iter().position(|item| item.value == reviewed).unwrap_or(0);
                return OverlayAction::Runtimes(RuntimeManageRequest::Refresh { fresh: true });
            }
            let Some(row) = self.runtime_detail.take() else { return OverlayAction::Cancel; };
            if self.runtime_entry.take().as_deref() == Some(row.as_str()) { return OverlayAction::Cancel; }
            self.runtime_scroll = 0;
            self.rebuild_runtimes();
            self.index = self.items.iter().position(|item| item.value == row).unwrap_or(0);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p')) { self.move_sel(-1); return OverlayAction::Redraw; }
        if key.code == KeyCode::Down { self.move_sel(1); return OverlayAction::Redraw; }
        if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            let (last, held) = self.runtime_text.get();
            let at = self.runtime_scroll.min(last);
            self.runtime_scroll = if key.code == KeyCode::PageUp { at.saturating_sub(held) }
                else { at.saturating_add(held).min(last) };
            return OverlayAction::Redraw;
        }
        let Some(list) = self.runtimes.as_ref() else { return OverlayAction::Redraw; };
        if key.code == KeyCode::Char('r') && !ctrl {
            if let Some(review) = self.review() {
                return OverlayAction::Runtimes(RuntimeManageRequest::Plan { runtime: review.runtime.clone(), installer: review.installer.clone() });
            }
            return OverlayAction::Runtimes(RuntimeManageRequest::Refresh { fresh: true });
        }
        if key.code != KeyCode::Enter && !(key.code == KeyCode::F(1) && self.runtime_detail.is_none()) {
            return OverlayAction::Redraw;
        }
        let Some(item) = self.items.get(self.index) else { return OverlayAction::Redraw; };
        if let Some(review) = self.review() {
            if item.value == "back" {
                let reviewed = act_key(&RuntimeManageAct::Plan { installer: review.installer.clone() });
                self.runtime_review = None;
                if let Some(list) = &mut self.runtimes { list.review = None; }
                self.runtime_scroll = 0;
                self.rebuild_runtimes();
                self.index = self.items.iter().position(|item| item.value == reviewed).unwrap_or(0);
                return OverlayAction::Runtimes(RuntimeManageRequest::Refresh { fresh: true });
            }
            return OverlayAction::Runtimes(if item.value == "install" {
                RuntimeManageRequest::Install { runtime: review.runtime.clone(), installer: review.installer.clone(), cols: 0, rows: 0 }
            } else if item.value == "check" {
                RuntimeManageRequest::Plan { runtime: review.runtime.clone(), installer: review.installer.clone() }
            } else { return OverlayAction::Redraw; });
        }
        if let Some(runtime) = &self.runtime_detail {
            let act = list.rows.iter().find(|row| &row.key == runtime)
                .and_then(|row| row.actions.iter().find(|action| act_key(&action.act) == item.value))
                .map(|action| action.act.clone());
            return match act {
                Some(act) => OverlayAction::RuntimeAct { runtime: runtime.clone(), act },
                None => OverlayAction::Redraw,
            };
        }
        self.runtime_detail = Some(item.value.clone());
        self.runtime_scroll = 0;
        self.index = 0;
        self.rebuild_runtimes();
        OverlayAction::Redraw
    }

    fn wrapped(&self, lines: &[String], width: usize) -> std::cell::Ref<'_, Vec<String>> {
        let key = (self.runtime_epoch, width);
        if self.runtime_wrap.borrow().0 != key {
            let text = lines.iter().flat_map(|line| if line.is_empty() { vec![String::new()] }
                else { line.lines().flat_map(|line| crate::paint::wrap_words(line, width)).collect() }).collect();
            *self.runtime_wrap.borrow_mut() = (key, text);
        }
        std::cell::Ref::map(self.runtime_wrap.borrow(), |kept| &kept.1)
    }

    pub(super) fn runtimes_view(&self, width: usize, height: usize) -> OverlayView {
        if self.review().is_some() { return self.runtimes_review_view(width, height); }
        let mut view = OverlayView::default();
        let Some(list) = &self.runtimes else { return view; };
        let row = self.runtime_detail.as_ref().and_then(|key| list.rows.iter().find(|row| &row.key == key));
        let mut chrome = [2, 2, usize::from(row.is_none()), 1, 1];
        for (part, rows) in [(BLANKS, 1), (BLANKS, 1), (COUNT, 1), (BORDERS, 2), (FOOTER, 1), (TITLE, 1)] {
            if chrome.iter().sum::<usize>() < height { break; }
            chrome[part] = chrome[part].saturating_sub(rows);
        }
        let room = height.saturating_sub(chrome.iter().sum());
        let notice: Vec<String> = list.notice.lines().filter(|line| !line.trim().is_empty())
            .flat_map(|line| crate::paint::wrap_words(line, width))
            .take(NOTICE_ROWS.min(room.saturating_sub(1))).collect();
        let left = room - notice.len();
        if chrome[BORDERS] > 0 { push_border(&mut view.lines, &mut view.border_rows, width); }
        let mut more = false;
        let list_room = match row {
            Some(row) => {
                if chrome[TITLE] > 0 { view.lines.push(truncate_cells(&format!("{} · {} · {}",row.label,row.state,list.machine),width)); }
                let text = self.wrapped(&row.lines, width);
                let held = if left < 2 { 0 }
                    else { text.len().min(left - self.items.len().clamp(1, ACTION_ROWS).min(left - 1)) };
                let last = if held == 0 { 0 } else { text.len() - held };
                self.runtime_text.set((last, held));
                more = last > 0;
                view.lines.extend(text.iter().skip(self.runtime_scroll.min(last)).take(held)
                    .map(|line| truncate_cells(line, width)));
                left - held
            }
            None => {
                self.runtime_text.set((0, 0));
                if chrome[TITLE] > 0 { view.lines.push(truncate_cells(&format!("Runtimes on {}", list.machine), width)); }
                if chrome[COUNT] > 0 {
                    let mut counts: Vec<(&str, usize)> = Vec::new();
                    for row in &list.rows {
                        match counts.iter_mut().find(|(state, _)| *state == row.state.as_str()) {
                            Some((_, count)) => *count += 1,
                            None => counts.push((row.state.as_str(), 1)),
                        }
                    }
                    let counted = crate::paint::wrap_words(&counts.iter().map(|(state, count)| format!("{count} {}", state.to_lowercase()))
                        .collect::<Vec<_>>().join(" · "), width);
                    let more = counted.len().saturating_sub(1).min(left.saturating_sub(1));
                    view.lines.extend(counted.into_iter().take(1 + more).map(|line| truncate_cells(&line, width)));
                    left - more
                } else { left }
            }
        };
        view.lines.extend(notice.iter().map(|line| truncate_cells(line, width)));
        if chrome[BLANKS] > 0 { view.lines.push(String::new()); }
        if list_room > 0 && self.items.is_empty() {
            view.lines.push(truncate_cells(if row.is_some() { "  Nothing to do here" }
                else if list.busy { "  Reading…" } else { "  No runtimes" }, width));
        } else if list_room > 0 {
            self.push_list_items(&mut view.lines, &mut view.items, &mut view.header_rows, &mut view.col_width, width, list_room);
        }
        if chrome[BLANKS] > 1 { view.lines.push(String::new()); }
        if chrome[FOOTER] > 0 {
            view.lines.push(truncate_cells(match (row.is_some(), more) {
                (true, true) => "Enter select · PgUp/PgDn more · r read again · Esc back",
                (true, false) => "Enter select · r read again · Esc back",
                (false, _) => "F1 details · Enter open · r refresh · Esc back",
            }, width));
        }
        if chrome[BORDERS] > 0 { push_border(&mut view.lines, &mut view.border_rows, width); }
        view
    }

    fn runtimes_review_view(&self, width: usize, height: usize) -> OverlayView {
        let mut view = OverlayView::default();
        let (Some(list), Some(review)) = (&self.runtimes, self.review()) else { return view; };
        if height == 0 { return view; }
        let bordered = height >= 10;
        let height = if bordered { height - 2 } else { height };
        if bordered { push_border(&mut view.lines, &mut view.border_rows, width); }
        let title = crate::paint::wrap_words(&review.title, width);
        let title_rows = title.len().min(height.saturating_sub(1).max(1));
        view.lines.extend(title.into_iter().take(title_rows));
        if height <= title_rows { return view; }
        let notice: Vec<_> = list.notice.lines().flat_map(|line| crate::paint::wrap_words(line, width))
            .take(NOTICE_ROWS.min(height.saturating_sub(title_rows + 3))).collect();
        let mut text = Vec::new();
        if !review.reason.is_empty() { text.extend(crate::paint::wrap_words(&review.reason, width)); }
        let label_width = review.rows.iter().map(|(label, _)| crate::paint::cells(label)).max().unwrap_or(0).min(width / 3);
        for (label, value) in &review.rows {
            let prefix = label_width + 2;
            let column = width.saturating_sub(prefix);
            if crate::paint::cells(label) > label_width || width < label_width + 12
                || value.split_whitespace().any(|word| crate::paint::cells(word) > column) {
                text.extend(crate::paint::wrap_words(label, width));
                text.extend(wrap_paths(value, width));
            } else {
                for (index, line) in crate::paint::wrap_words(value, column).into_iter().enumerate() {
                    let label = if index == 0 { format!("{label}{}", " ".repeat(prefix - crate::paint::cells(label))) }
                        else { " ".repeat(prefix) };
                    text.push(format!("{label}{line}"));
                }
            }
        }
        for note in &review.notes { text.extend(crate::paint::wrap_words(note, width)); }
        if let Some(source) = &review.source_url { text.extend(wrap_paths(source, width)); }
        let actions = self.items.len().min(height.saturating_sub(title_rows + 1));
        let room = height.saturating_sub(title_rows + 1 + actions + notice.len());
        let more = text.len() > room;
        let held = room.saturating_sub(usize::from(more));
        let last = text.len().saturating_sub(held);
        self.runtime_text.set((last, held.max(1)));
        let at = self.runtime_scroll.min(last);
        view.lines.extend(text.iter().skip(at).take(held).map(|line| truncate_cells(line, width)));
        if more && room > 0 { view.lines.push(truncate_cells(&format!("({}/{})", if held == 0 { 0 } else { at + 1 }, text.len()), width)); }
        view.lines.extend(notice);
        self.push_list_items(&mut view.lines, &mut view.items, &mut view.header_rows, &mut view.col_width, width, actions);
        view.lines.push(truncate_cells(if more { "Enter select · PgUp/PgDn more · Esc back" } else { "Enter select · Esc back" }, width));
        if bordered { push_border(&mut view.lines, &mut view.border_rows, width); }
        view
    }
}
