use std::borrow::Cow;

use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_segmentation::UnicodeSegmentation;

use crate::paint::truncate_cells;
use crate::runtime_setup::{RuntimeSetupChoice, RuntimeSetupField, RuntimeSetupValue};

use super::{finite_decimal, safe};

const MAX_TOTAL_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub(super) struct ListDraft {
    label: String,
    hint: String,
    item: RuntimeSetupValue,
    choices: Vec<RuntimeSetupChoice>,
    items: Vec<String>,
    index: usize,
    min_items: usize,
    max_items: usize,
    max_bytes: usize,
    changed: bool,
}

fn spelling(value: &RuntimeSetupValue) -> Result<Cow<'_, str>, &'static str> {
    match value {
        RuntimeSetupValue::Text(value)
        | RuntimeSetupValue::Decimal(value)
        | RuntimeSetupValue::Choice(value) => Ok(Cow::Borrowed(value)),
        RuntimeSetupValue::Boolean(value) => Ok(Cow::Owned(value.to_string())),
        RuntimeSetupValue::Integer(value) => Ok(Cow::Owned(value.to_string())),
        RuntimeSetupValue::List(_) => Err("Nested native lists are unsupported"),
    }
}

impl ListDraft {
    pub(super) fn new(field: &RuntimeSetupField) -> Result<Self, &'static str> {
        let spec = field
            .list
            .as_ref()
            .ok_or("Native list metadata is missing")?;
        let RuntimeSetupValue::List(values) = &field.value else {
            return Err("Native list value is missing");
        };
        spelling(&spec.item)?;
        if matches!(spec.item, RuntimeSetupValue::Choice(_)) && field.choices.is_empty() {
            return Err("The native list choices are invalid");
        }
        let mut draft = Self {
            label: safe(&field.label),
            hint: safe(&field.hint),
            item: spec.item.clone(),
            choices: field.choices.clone(),
            items: Vec::with_capacity(values.len()),
            index: 0,
            min_items: spec.min_items,
            max_items: spec.max_items,
            max_bytes: field.max_bytes,
            changed: false,
        };
        for value in values {
            let text = spelling(value)?;
            draft.items.push(text.into_owned());
        }
        Ok(draft)
    }

    fn scalar_value(&self, text: &str) -> Result<RuntimeSetupValue, &'static str> {
        if text.len() > self.max_bytes || text.chars().any(char::is_control) {
            return Err("A native list item exceeds its byte limit or contains controls");
        }
        match &self.item {
            RuntimeSetupValue::Text(_) => Ok(RuntimeSetupValue::Text(text.into())),
            RuntimeSetupValue::Boolean(_) => text
                .parse()
                .map(RuntimeSetupValue::Boolean)
                .map_err(|_| "Choose true or false for each list item"),
            RuntimeSetupValue::Integer(_) => text
                .parse()
                .map(RuntimeSetupValue::Integer)
                .map_err(|_| "Enter a whole number for each list item"),
            RuntimeSetupValue::Decimal(_) if finite_decimal(text) => {
                Ok(RuntimeSetupValue::Decimal(text.into()))
            }
            RuntimeSetupValue::Decimal(_) => Err("Enter a finite JSON decimal for each list item"),
            RuntimeSetupValue::Choice(_)
                if self.choices.iter().any(|choice| choice.key == text) =>
            {
                Ok(RuntimeSetupValue::Choice(text.into()))
            }
            RuntimeSetupValue::Choice(_) => Err("Choose an offered native list option"),
            RuntimeSetupValue::List(_) => Err("Nested native lists are unsupported"),
        }
    }

    pub(super) fn values(&self) -> Result<Vec<RuntimeSetupValue>, &'static str> {
        if self.items.len() < self.min_items || self.items.len() > self.max_items {
            return Err("Native list item count is outside the offered range");
        }
        if self.items.iter().map(String::len).sum::<usize>() > MAX_TOTAL_BYTES {
            return Err("Native list exceeds the total input byte limit");
        }
        self.items
            .iter()
            .map(|text| self.scalar_value(text))
            .collect()
    }

    pub(super) fn handle(&mut self, key: KeyEvent) -> bool {
        if matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
            return true;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Insert => {
                let prototype = spelling(&self.item).expect("Validated scalar list prototype");
                let at = if self.items.is_empty() {
                    0
                } else {
                    self.index + 1
                };
                self.items.insert(at, prototype.into_owned());
                self.index = at;
                self.changed = true;
            }
            KeyCode::Delete if !self.items.is_empty() => {
                self.items.remove(self.index);
                self.index = self.index.min(self.items.len().saturating_sub(1));
                self.changed = true;
            }
            KeyCode::Up => self.index = self.index.saturating_sub(1),
            KeyCode::Down if !self.items.is_empty() => {
                self.index = (self.index + 1).min(self.items.len() - 1);
            }
            _ if self.items.is_empty() => {}
            KeyCode::Left | KeyCode::Right => match &self.item {
                RuntimeSetupValue::Boolean(_) => {
                    let value = if self.items[self.index] == "true" {
                        "false"
                    } else {
                        "true"
                    }
                    .into();
                    self.replace_current(value);
                }
                RuntimeSetupValue::Choice(_) => {
                    let at = self
                        .choices
                        .iter()
                        .position(|choice| choice.key == self.items[self.index])
                        .unwrap_or(0);
                    let next = if key.code == KeyCode::Left {
                        (at + self.choices.len() - 1) % self.choices.len()
                    } else {
                        (at + 1) % self.choices.len()
                    };
                    self.replace_current(self.choices[next].key.clone());
                }
                _ => {}
            },
            _ if matches!(
                self.item,
                RuntimeSetupValue::Text(_)
                    | RuntimeSetupValue::Integer(_)
                    | RuntimeSetupValue::Decimal(_)
            ) =>
            {
                match key.code {
                    KeyCode::Backspace => {
                        let value = &mut self.items[self.index];
                        if let Some((at, _)) = value.grapheme_indices(true).next_back() {
                            value.truncate(at);
                        }
                        self.changed = true;
                    }
                    KeyCode::Char('u') if ctrl => {
                        self.items[self.index].clear();
                        self.changed = true;
                    }
                    KeyCode::Char(ch)
                        if !ctrl
                            && !key.modifiers.contains(KeyModifiers::ALT)
                            && !ch.is_control() =>
                    {
                        let mut value = self.items[self.index].clone();
                        value.push(ch);
                        self.replace_current(value);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        false
    }

    fn replace_current(&mut self, value: String) {
        self.items[self.index] = value;
        self.changed = true;
    }

    pub(super) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub(super) fn summary(&self) -> String {
        format!(
            "{} item{}",
            self.items.len(),
            if self.items.len() == 1 { "" } else { "s" }
        )
    }

    pub(super) fn view_rows(&self, width: usize, height: usize) -> Vec<String> {
        if height == 0 {
            return Vec::new();
        }
        let title = format!(
            "{} · {} · {}..={} allowed",
            self.label,
            self.summary(),
            self.min_items,
            self.max_items
        );
        let mut rows = Vec::new();
        let context_rows = height.saturating_sub(2);
        if context_rows > 0 {
            rows.push(title);
        }
        if rows.len() < context_rows && !self.hint.is_empty() {
            rows.push(self.hint.clone());
        }
        if rows.len() < height {
            if self.items.is_empty() {
                rows.push("(empty; Insert adds an item)".into());
            } else {
                let available = height.saturating_sub(rows.len() + usize::from(height > 1));
                let start = self.index.saturating_sub(available.saturating_sub(1));
                for (index, value) in self.items.iter().enumerate().skip(start).take(available) {
                    let shown = if matches!(self.item, RuntimeSetupValue::Choice(_)) {
                        self.choices
                            .iter()
                            .find(|choice| choice.key == *value)
                            .map_or(value.as_str(), |choice| choice.label.as_str())
                    } else {
                        value
                    };
                    rows.push(format!(
                        "{}{}  {}",
                        if index == self.index { "› " } else { "  " },
                        index + 1,
                        shown
                    ));
                }
            }
        }
        if rows.len() < height {
            rows.push("Insert add · Delete remove · ↑↓ item · ←→ choice · Enter/Esc done".into());
        }
        rows.into_iter()
            .take(height)
            .map(|row| truncate_cells(&safe(&row), width))
            .collect()
    }
}

