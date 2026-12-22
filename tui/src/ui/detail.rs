use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use std::cell::{Cell, RefCell};

#[derive(Debug)]
pub(crate) struct Detail {
    pub markdown: bool,
    pub heading: String,
    source: std::sync::Arc<str>,
    history: Vec<std::sync::Arc<str>>,
    selected: usize,
    offset: Cell<usize>,
    max_offset: Cell<usize>,
    pub status: String,
    rows: RefCell<Option<Rows>>,
    reader: bool,
    find: Option<String>,
}

#[derive(Debug)]
struct Rows {
    width: usize,
    lines: Vec<String>,
    starts: Vec<usize>,
}

impl Detail {
    pub fn with_history(source: std::sync::Arc<str>, mut history: Vec<std::sync::Arc<str>>) -> Self {
        let selected = history.iter().position(|entry| std::sync::Arc::ptr_eq(entry, &source)).unwrap_or_else(|| {
            history.push(std::sync::Arc::clone(&source));
            history.len() - 1
        });
        Self { markdown: false, heading:"Response source / tool result · Ctrl+X copy · Esc close".into(), source, history, selected, offset: Cell::new(0), max_offset: Cell::new(0), status: String::new(), rows: RefCell::new(None), reader: false, find: None }
    }

    pub(crate) fn reader(heading: String, source: &str) -> Self {
        let mut detail = Self::with_history(source.into(), Vec::new());
        detail.heading = heading;
        detail.reader = true;
        detail
    }

    pub(crate) fn replace_text(&mut self, source: String) {
        self.source = source.into();
        self.history[0] = self.source.clone();
        self.status.clear();
        *self.rows.get_mut() = None;
    }

    pub fn view(&self, width: usize, height: usize) -> crate::selector::OverlayView {
        let capacity = height.saturating_sub(4);
        let mut cached = self.rows.borrow_mut();
        if cached.as_ref().is_none_or(|previous| previous.width != width) {
            let mut starts = Vec::new();
            let lines = if self.reader {
                let mut rows = Vec::new();
                for line in self.source.split('\n') {
                    starts.push(rows.len());
                    rows.extend(crate::paint::wrap_cols(line, width.max(1)));
                }
                rows
            } else if self.markdown {
                crate::editorial::render(&self.source).iter().flat_map(|line| crate::paint::wrap_cols(line, width.max(1))).collect()
            } else { crate::paint::wrap_cols(&self.source, width.max(1)) };
            if let Some(previous) = cached.as_ref().filter(|previous| !previous.starts.is_empty()) {
                let offset = self.offset.get();
                let index = previous.starts.partition_point(|start| *start <= offset).saturating_sub(1);
                let first = starts[index];
                let end = starts.get(index + 1).copied().unwrap_or(lines.len());
                self.offset.set((first + offset.saturating_sub(previous.starts[index]))
                    .min(end.saturating_sub(1)));
            }
            *cached = Some(Rows { width, lines, starts });
        }
        let rows = &cached.as_ref().unwrap().lines;
        let max_offset = rows.len().saturating_sub(capacity.max(1));
        self.max_offset.set(max_offset);
        let start = self.offset.get().min(max_offset);
        if self.reader { self.offset.set(start); }
        let mut lines = vec![self.heading.clone(),
            if let Some(find) = &self.find { format!("Find: {find}") }
            else if self.reader { "Esc back · Ctrl+Shift+F find · Ctrl+X copy".into() }
            else if self.markdown { "↑/↓ scroll · PgUp/PgDn page".into() }
            else {format!("Item {}/{} · Left/Right previous/next", self.selected + 1, self.history.len())}];
        lines.extend(rows.iter().skip(start).take(capacity).cloned());
        lines.push(format!("{}–{} / {} {}", start + 1, (start + capacity).min(rows.len()), rows.len(), self.status));
        lines.truncate(height);
        crate::selector::OverlayView { lines, ..Default::default() }
    }

    pub fn handle(&mut self, key: KeyEvent) -> crate::selector::OverlayAction {
        use crate::selector::OverlayAction;
        if self.reader && matches!(key.code, KeyCode::Char('f' | 'F'))
            && key.modifiers == (KeyModifiers::CONTROL | KeyModifiers::SHIFT) {
            self.find = Some(String::new());
            return OverlayAction::Redraw;
        }
        if let Some(find) = self.find.as_mut() {
            let next = match key.code {
                KeyCode::Esc => { self.find = None; return OverlayAction::Redraw; }
                KeyCode::Enter => true,
                KeyCode::Backspace => { find.pop(); false }
                KeyCode::Char(ch) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                    find.push(ch);
                    false
                }
                _ => return OverlayAction::Redraw,
            };
            if !find.is_empty() {
                let query = find.to_lowercase();
                if let Some(rows) = self.rows.borrow().as_ref() {
                    let mut matches = self.source.split('\n').zip(&rows.starts)
                        .filter(|(line, _)| line.to_lowercase().contains(&query))
                        .map(|(_, row)| *row);
                    if let Some(first) = matches.next() {
                        let current = self.offset.get();
                        let found = if next && first <= current {
                            matches.find(|row| *row > current).unwrap_or(first)
                        } else { first };
                        self.offset.set(found.min(self.max_offset.get()));
                    }
                }
            }
            return OverlayAction::Redraw;
        }
        let offset = self.offset.get().min(self.max_offset.get());
        match key.code {
            KeyCode::Esc => return OverlayAction::Cancel,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return OverlayAction::Cancel,
            KeyCode::Char('x') if key.modifiers.contains(KeyModifiers::CONTROL) => return OverlayAction::Copy { text: Some(self.source.to_string()) },
            KeyCode::Left if !self.reader => self.select(self.selected.saturating_sub(1)),
            KeyCode::Right if !self.reader => self.select((self.selected + 1).min(self.history.len() - 1)),
            KeyCode::Up => self.offset.set(offset.saturating_sub(1)),
            KeyCode::Down => self.offset.set(offset.saturating_add(1)),
            KeyCode::PageUp => self.offset.set(offset.saturating_sub(10)),
            KeyCode::PageDown => self.offset.set(offset.saturating_add(10)),
            KeyCode::Home => self.offset.set(0),
            KeyCode::End if self.reader => self.offset.set(self.max_offset.get()),
            _ => {}
        }
        self.offset.set(self.offset.get().min(self.max_offset.get()));
        OverlayAction::Redraw
    }

    fn select(&mut self, index: usize) {
        if index == self.selected { return; }
        self.selected = index;
        self.source = std::sync::Arc::clone(&self.history[index]);
        self.offset.set(0);
        self.max_offset.set(0);
        self.status.clear();
        *self.rows.get_mut() = None;
    }
}

