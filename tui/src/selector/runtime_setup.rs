use super::*;
use crate::runtime_setup::*;
use unicode_segmentation::UnicodeSegmentation;
#[path = "runtime_setup_list.rs"]
mod lists;
use lists::ListDraft;

#[derive(Clone, Debug)]
struct PublicEdit {
    binding: RuntimeSetupBinding,
    revision: String,
    action: String,
    label: String,
    scope: String,
    fields: Vec<RuntimeSetupField>,
    values: Vec<String>,
    intents: Vec<PublicIntent>,
    index: usize,
    submitted: bool,
    private: Option<PrivateSpec>,
    shape: RuntimeSetupInput,
    lists: HashMap<usize, ListDraft>,
    list_open: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PublicIntent {
    Keep,
    Set,
    Unset,
}
#[derive(Clone, Debug)]
struct PrivateSpec {
    hint: String,
    max_bytes: usize,
}
#[derive(Debug)]
struct PrivateEdit {
    binding: RuntimeSetupBinding,
    revision: String,
    action: String,
    label: String,
    scope: String,
    hint: String,
    value: SecretBuffer,
    values: Vec<RuntimeSetupFieldValue>,
    compound: bool,
    shape: RuntimeSetupInput,
}
#[derive(Debug)]
enum Edit {
    Public(PublicEdit),
    Private(PrivateEdit),
}

pub(super) struct State {
    catalog: RuntimeSetupCatalog,
    edit: Option<Edit>,
    draft: Option<PublicEdit>,
    submission: Option<RuntimeSetupSecretSubmission>,
    wanted_role: Option<RuntimeSetupRole>,
    querying_operation: Option<String>,
}
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeSetupState")
            .field("catalog", &self.catalog)
            .field("edit", &self.edit)
            .field("draft", &self.draft)
            .field("private_submission", &self.submission.is_some())
            .finish()
    }
}
fn safe(value: &str) -> String {
    value
        .chars()
        .filter(|ch| !ch.is_control())
        .take(4096)
        .collect()
}
fn shown(value: &RuntimeSetupValue) -> String {
    match value {
        RuntimeSetupValue::Text(value)
        | RuntimeSetupValue::Choice(value)
        | RuntimeSetupValue::Decimal(value) => value.clone(),
        RuntimeSetupValue::Boolean(value) => value.to_string(),
        RuntimeSetupValue::Integer(value) => value.to_string(),
        RuntimeSetupValue::List(values) => format!("{} items · F3 edit", values.len()),
    }
}
fn valid_fields(fields: &[RuntimeSetupField]) -> bool {
    !fields.is_empty()
        && fields.iter().all(|field| {
            !matches!(field.value, RuntimeSetupValue::Choice(_)) || !field.choices.is_empty()
        })
}
fn finite_decimal(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.trim() == value
        && value
            .parse::<serde_json::Number>()
            .ok()
            .and_then(|number| number.as_f64())
            .is_some_and(f64::is_finite)
}
fn public_values(edit: &PublicEdit) -> Result<Vec<RuntimeSetupFieldValue>, &'static str> {
    let mut values = Vec::new();
    for (index, (field, value)) in edit.fields.iter().zip(&edit.values).enumerate() {
        match edit.intents[index] {
            PublicIntent::Keep => continue,
            PublicIntent::Unset => {
                values.push(RuntimeSetupFieldValue {
                    field: field.key.clone(),
                    value: None,
                });
                continue;
            }
            PublicIntent::Set => {}
        }
        let value = match &field.value {
            RuntimeSetupValue::Text(_) => RuntimeSetupValue::Text(value.clone()),
            RuntimeSetupValue::Choice(_) => RuntimeSetupValue::Choice(value.clone()),
            RuntimeSetupValue::Boolean(_) => {
                RuntimeSetupValue::Boolean(value.parse().map_err(|_| "Choose true or false")?)
            }
            RuntimeSetupValue::Integer(_) => RuntimeSetupValue::Integer(
                value
                    .parse()
                    .map_err(|_| "Enter a whole number within the native range")?,
            ),
            RuntimeSetupValue::Decimal(_) if finite_decimal(value) => {
                RuntimeSetupValue::Decimal(value.clone())
            }
            RuntimeSetupValue::Decimal(_) => {
                return Err("Enter a finite decimal number in JSON notation")
            }
            RuntimeSetupValue::List(_) => {
                let Some(list) = edit.lists.get(&index) else {
                    continue;
                };
                RuntimeSetupValue::List(list.values()?)
            }
        };
        values.push(RuntimeSetupFieldValue {
            field: field.key.clone(),
            value: Some(value),
        });
    }
    Ok(values)
}

impl Overlay {
    pub(crate) fn runtime_setup(catalog: RuntimeSetupCatalog) -> Self {
        let mut overlay = Self::new("Runtime setup", Kind::RuntimeSetup, Vec::new(), "");
        overlay.menu_values = true;
        overlay.runtime_setup = Some(State {
            catalog,
            edit: None,
            draft: None,
            submission: None,
            wanted_role: None,
            querying_operation: None,
        });
        overlay.rebuild_runtime_setup();
        overlay
    }
    pub(crate) fn focus_runtime_setup_role(&mut self, role: Option<RuntimeSetupRole>) {
        if let Some(state) = self.runtime_setup.as_mut() {
            state.wanted_role = role;
        }
        self.rebuild_runtime_setup();
    }
    pub(crate) fn accept_runtime_setup(&mut self, catalog: RuntimeSetupCatalog) -> bool {
        if self.kind != Kind::RuntimeSetup {
            return false;
        }
        let Some(state) = self.runtime_setup.as_mut() else {
            return false;
        };
        if state.catalog == catalog {
            return false;
        }
        let same_private_target = state
            .catalog
            .panel
            .as_ref()
            .zip(catalog.panel.as_ref())
            .is_some_and(|(old, new)| {
                old.binding == new.binding
                    && old.revision == new.revision
                    && new.protected_input
                    && old.actions == new.actions
            });
        if !same_private_target && matches!(state.edit, Some(Edit::Private(_))) {
            state.edit = None;
        }
        let receipt = catalog
            .operation
            .as_ref()
            .filter(|operation| state.querying_operation.as_deref() == Some(operation.id.as_str()))
            .cloned();
        if receipt.is_some() {
            state.querying_operation = None;
        }
        let same_selection_target = match (&state.catalog.panel, &catalog.panel) {
            (None, None) => true,
            (Some(old), Some(new)) => old.binding == new.binding && old.runtime == new.runtime,
            _ => false,
        };
        let wanted = state.wanted_role.is_some();
        state.catalog = catalog;
        let selected = self
            .items
            .get(self.index)
            .filter(|_| same_selection_target)
            .map(|item| item.value.clone());
        self.index = 0;
        self.rebuild_runtime_setup();
        let focused_role = wanted
            && self
                .runtime_setup
                .as_ref()
                .is_some_and(|state| state.wanted_role.is_none());
        if !focused_role {
            if let Some(at) =
                selected.and_then(|key| self.items.iter().position(|item| item.value == key))
            {
                self.index = at;
            }
        }
        if let Some(operation) = receipt {
            self.open_runtime_setup_operation(&operation);
        }
        true
    }
    fn open_runtime_setup_operation(&mut self, operation: &RuntimeSetupOperation) {
        let text = format!("# {}\n\n{}\n\n{}\n\nOriginal operation receipt. Checking this receipt never repeats its native action.\n",
            safe(&operation.label), safe(&operation.state), safe(&operation.detail));
        self.detail = Self::detail_history(text.into(), Vec::new()).detail;
    }
    pub(crate) fn runtime_setup_notice(&mut self, notice: &str) {
        if let Some(state) = self.runtime_setup.as_mut() {
            state.catalog.notice = safe(notice);
        }
    }
    pub(crate) fn runtime_setup_binding(&self) -> Option<RuntimeSetupBinding> {
        self.runtime_setup
            .as_ref()?
            .catalog
            .panel
            .as_ref()
            .map(|panel| panel.binding.clone())
    }
    pub(crate) fn take_runtime_setup_secret(&mut self) -> Option<RuntimeSetupSecretSubmission> {
        self.runtime_setup.as_mut()?.submission.take()
    }
    pub(crate) fn runtime_setup_submitted(&mut self) {
        if let Some(state) = self.runtime_setup.as_mut() {
            state.catalog.busy = true;
        }
        self.rebuild_runtime_setup();
    }
    pub(crate) fn runtime_setup_paste(&mut self, text: &str) {
        let Some(state) = self.runtime_setup.as_mut() else {
            return;
        };
        match state.edit.as_mut() {
            Some(Edit::Private(edit)) => {
                if !edit.value.insert(text) {
                    state.catalog.notice =
                        "Input is too long or contains unsupported controls".into();
                }
            }
            Some(Edit::Public(edit)) if !edit.submitted => {
                if let Some(field) = edit.fields.get(edit.index) {
                    if matches!(
                        field.value,
                        RuntimeSetupValue::Text(_)
                            | RuntimeSetupValue::Integer(_)
                            | RuntimeSetupValue::Decimal(_)
                    ) {
                        if edit.values[edit.index].len().saturating_add(text.len())
                            <= field.max_bytes
                            && !text.chars().any(char::is_control)
                        {
                            edit.values[edit.index].push_str(text);
                            edit.intents[edit.index] = PublicIntent::Set;
                        } else {
                            state.catalog.notice =
                                "Input is too long or contains unsupported controls".into();
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fn rebuild_runtime_setup(&mut self) {
        let Some(state) = self.runtime_setup.as_ref() else {
            return;
        };
        self.items = if let Some(panel) = &state.catalog.panel {
            let mut items = panel
                .actions
                .iter()
                .map(|action| Item {
                    value: format!("action:{}", action.key),
                    label: safe(&action.label),
                    description: if let Some(reason) = &action.unavailable_reason {
                        safe(reason)
                    } else if let RuntimeSetupInput::Unsupported { reason } = &action.input {
                        safe(reason)
                    } else if matches!(action.input, RuntimeSetupInput::Secret { .. })
                        && !panel.protected_input
                    {
                        "Protected input unavailable; use an offered native surface".into()
                    } else if state.catalog.busy || panel.busy {
                        "Busy".into()
                    } else {
                        String::new()
                    },
                    help: format!(
                        "{}\n{}\n{}",
                        safe(&action.label),
                        action
                            .unavailable_reason
                            .as_deref()
                            .map(safe)
                            .unwrap_or_default(),
                        safe(&action.help)
                    ),
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            for section in &panel.sections {
                items.push(Item {
                    value: format!("section:{}", section.key),
                    label: safe(&section.label),
                    description: "Inspect…".into(),
                    help: "Read all native observations in this section".into(),
                    ..Default::default()
                });
            }
            if !panel.rows.is_empty() {
                items.push(Item {
                    value: "observed".into(),
                    label: "Inspect observed state".into(),
                    description: "All rows…".into(),
                    help: "Read all safe native state rows and their details".into(),
                    ..Default::default()
                });
            }
            if let Some(operation) = &panel.operation {
                items.push(Item {
                    value: "operation".into(),
                    label: "Check original operation".into(),
                    description: safe(&operation.state),
                    help: safe(&operation.detail),
                    ..Default::default()
                });
            }
            items
        } else {
            state
                .catalog
                .runtimes
                .iter()
                .map(|runtime| Item {
                    value: format!("runtime:{}", runtime.key),
                    label: safe(&runtime.label),
                    description: runtime
                        .unavailable_reason
                        .as_deref()
                        .map(safe)
                        .unwrap_or_else(|| safe(&runtime.state)),
                    help: safe(&runtime.help),
                    ..Default::default()
                })
                .collect()
        };
        for operation in &state.catalog.recent_operations {
            self.items.push(Item {
                value: format!("recent:{}", operation.id),
                label: format!("Recent · {}", safe(&operation.label)),
                description: safe(&operation.state),
                help: safe(&operation.detail),
                ..Default::default()
            });
        }
        if state.catalog.recent_cursor.is_some() {
            self.items.push(Item {
                value: "older-operations".into(),
                label: "Older setup operations…".into(),
                help: "Read the next bounded page of original setup receipts".into(),
                ..Default::default()
            });
        }
        if let Some(operation) = &state.catalog.operation {
            self.items.push(Item {
                value: "receipt".into(),
                label: "Inspect queried operation".into(),
                description: safe(&operation.state),
                help: safe(&operation.detail),
                ..Default::default()
            });
        }
        self.source = self.items.clone();
        self.index = self.index.min(self.items.len().saturating_sub(1));
        let focus = state.wanted_role.and_then(|role| {
            state.catalog.panel.as_ref().and_then(|panel| {
                panel
                    .sections
                    .iter()
                    .find(|section| section.role == Some(role))
                    .map(|section| format!("section:{}", section.key))
                    .or_else(|| {
                        panel
                            .actions
                            .iter()
                            .find(|action| action.role == role)
                            .map(|action| format!("action:{}", action.key))
                    })
            })
        });
        if let Some(at) = focus.and_then(|key| self.items.iter().position(|item| item.value == key))
        {
            self.index = at;
            if let Some(state) = self.runtime_setup.as_mut() {
                state.wanted_role = None;
            }
        }
    }
    pub(super) fn handle_runtime_setup(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let escape = key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c'));
        let Some(state) = self.runtime_setup.as_mut() else {
            return OverlayAction::Cancel;
        };
        if escape {
            if let Some(Edit::Public(edit)) = state.edit.as_mut() {
                if edit.list_open {
                    edit.list_open = false;
                    return OverlayAction::Redraw;
                }
            }
            if let Some(edit) = state.edit.take() {
                if let Edit::Public(edit) = edit {
                    state.draft = Some(edit);
                }
                return OverlayAction::Redraw;
            }
            return OverlayAction::Cancel;
        }
        if state.edit.is_some() {
            return self.handle_runtime_setup_edit(key);
        }
        if key.code == KeyCode::Up || (ctrl && key.code == KeyCode::Char('p')) {
            self.move_sel(-1);
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Down {
            self.move_sel(1);
            return OverlayAction::Redraw;
        }
        let state = self.runtime_setup.as_mut().expect("setup state");
        if key.code == KeyCode::Char('r') && !ctrl {
            return OverlayAction::RuntimeSetup(RuntimeSetupRequest::Refresh {
                binding: state
                    .catalog
                    .panel
                    .as_ref()
                    .map(|panel| panel.binding.clone()),
            });
        }
        if key.code != KeyCode::Enter {
            return OverlayAction::Redraw;
        }
        let Some(item) = self.items.get(self.index) else {
            return OverlayAction::Redraw;
        };
        if let Some(id) = item.value.strip_prefix("recent:") {
            if let Some(operation) = state
                .catalog
                .recent_operations
                .iter()
                .find(|operation| operation.id == id)
            {
                let id = operation.id.clone();
                state.querying_operation = Some(id.clone());
                return OverlayAction::RuntimeSetup(RuntimeSetupRequest::QueryOperation { id });
            }
            return OverlayAction::Redraw;
        }
        if item.value == "older-operations" {
            return state
                .catalog
                .recent_cursor
                .as_ref()
                .map(|cursor| {
                    OverlayAction::RuntimeSetup(RuntimeSetupRequest::MoreOperations {
                        cursor: cursor.clone(),
                    })
                })
                .unwrap_or(OverlayAction::Redraw);
        }
        if item.value == "receipt" {
            if let Some(operation) = state.catalog.operation.clone() {
                self.open_runtime_setup_operation(&operation);
            }
            return OverlayAction::Redraw;
        }
        let Some(panel) = &state.catalog.panel else {
            let Some(key) = item.value.strip_prefix("runtime:") else {
                return OverlayAction::Redraw;
            };
            let Some(_) = state
                .catalog
                .runtimes
                .iter()
                .find(|runtime| runtime.key == key)
            else {
                return OverlayAction::Redraw;
            };
            state.querying_operation = None;
            return OverlayAction::RuntimeSetup(RuntimeSetupRequest::Open {
                runtime: Some(key.into()),
                selected: None,
                role: None,
            });
        };
        if item.value == "observed" || item.value.starts_with("section:") {
            let (label, rows) = if item.value == "observed" {
                ("Observed state", panel.rows.as_slice())
            } else if let Some(section) = item
                .value
                .strip_prefix("section:")
                .and_then(|key| panel.sections.iter().find(|section| section.key == key))
            {
                (section.label.as_str(), section.rows.as_slice())
            } else {
                return OverlayAction::Redraw;
            };
            let mut text = format!("# {}\n\n{}\n\n", safe(label), safe(&panel.scope));
            for row in rows {
                text.push_str(&format!(
                    "{}\n{}\n{}\n\n",
                    safe(&row.label),
                    safe(&row.state),
                    safe(&row.help)
                ));
            }
            if rows.is_empty() {
                text.push_str("No native observations were supplied.\n");
            }
            self.detail = Self::detail_history(text.into(), Vec::new()).detail;
            return OverlayAction::Redraw;
        }
        if item.value == "operation" {
            state.querying_operation = panel
                .operation
                .as_ref()
                .map(|operation| operation.id.clone());
            return panel
                .operation
                .as_ref()
                .map(|operation| {
                    OverlayAction::RuntimeSetup(RuntimeSetupRequest::QueryOperation {
                        id: operation.id.clone(),
                    })
                })
                .unwrap_or(OverlayAction::Redraw);
        }
        let Some(action) = item
            .value
            .strip_prefix("action:")
            .and_then(|key| panel.actions.iter().find(|action| action.key == key))
        else {
            return OverlayAction::Redraw;
        };
        match &action.input {
            RuntimeSetupInput::None => OverlayAction::RuntimeSetup(RuntimeSetupRequest::Invoke {
                binding: panel.binding.clone(),
                revision: panel.revision.clone(),
                action: action.key.clone(),
                values: vec![],
            }),
            RuntimeSetupInput::Unsupported { reason } => {
                state.catalog.notice = reason.clone();
                OverlayAction::Redraw
            }
            RuntimeSetupInput::Secret { hint, max_bytes } => {
                if !panel.protected_input {
                    state.catalog.notice =
                        "Protected input unavailable; use an offered native surface".into();
                    return OverlayAction::Redraw;
                }
                state.edit = Some(Edit::Private(PrivateEdit {
                    binding: panel.binding.clone(),
                    revision: panel.revision.clone(),
                    action: action.key.clone(),
                    label: safe(&action.label),
                    scope: safe(&panel.scope),
                    hint: safe(hint),
                    value: SecretBuffer::new(*max_bytes),
                    values: vec![],
                    compound: false,
                    shape: action.input.clone(),
                }));
                OverlayAction::Redraw
            }
            RuntimeSetupInput::Fields { fields } | RuntimeSetupInput::Compound { fields, .. } => {
                if !valid_fields(fields) {
                    state.catalog.notice =
                        "This native form is unsupported; use an offered native editor".into();
                    return OverlayAction::Redraw;
                }
                let mut edit = PublicEdit {
                    binding: panel.binding.clone(),
                    revision: panel.revision.clone(),
                    action: action.key.clone(),
                    label: safe(&action.label),
                    scope: safe(&panel.scope),
                    fields: fields.clone(),
                    values: fields.iter().map(|field| shown(&field.value)).collect(),
                    intents: fields
                        .iter()
                        .map(|field| match field.mode {
                            RuntimeSetupFieldMode::Argument => PublicIntent::Set,
                            RuntimeSetupFieldMode::Patch { .. } => PublicIntent::Keep,
                        })
                        .collect(),
                    index: 0,
                    submitted: false,
                    shape: action.input.clone(),
                    lists: fields
                        .iter()
                        .enumerate()
                        .filter_map(|(index, field)| {
                            ListDraft::new(field).ok().map(|draft| (index, draft))
                        })
                        .collect(),
                    list_open: false,
                    private: match &action.input {
                        RuntimeSetupInput::Compound {
                            hint, max_bytes, ..
                        } => Some(PrivateSpec {
                            hint: safe(hint),
                            max_bytes: *max_bytes,
                        }),
                        _ => None,
                    },
                };
                if edit.private.is_some() && !panel.protected_input {
                    state.catalog.notice =
                        "Protected key entry is unavailable; public save preserves the stored key"
                            .into();
                }
                if let Some(draft) = state
                    .draft
                    .as_ref()
                    .filter(|draft| draft.binding == edit.binding && draft.action == edit.action)
                {
                    for (index, field) in edit.fields.iter().enumerate() {
                        if let Some(old) = draft.fields.iter().position(|old| {
                            old.key == field.key
                                && std::mem::discriminant(&old.value)
                                    == std::mem::discriminant(&field.value)
                        }) {
                            let compatible = field.list == draft.fields[old].list
                                && field.choices == draft.fields[old].choices
                                && field.max_bytes == draft.fields[old].max_bytes;
                            let intent =
                                match (field.mode, draft.fields[old].mode, draft.intents[old]) {
                                    (RuntimeSetupFieldMode::Argument, _, PublicIntent::Set)
                                        if compatible =>
                                    {
                                        PublicIntent::Set
                                    }
                                    (RuntimeSetupFieldMode::Argument, _, _) => continue,
                                    (
                                        RuntimeSetupFieldMode::Patch {
                                            allow_unset: false, ..
                                        },
                                        _,
                                        PublicIntent::Unset,
                                    ) => PublicIntent::Keep,
                                    (
                                        RuntimeSetupFieldMode::Patch { .. },
                                        RuntimeSetupFieldMode::Patch { .. },
                                        intent,
                                    ) if compatible => intent,
                                    _ => PublicIntent::Keep,
                                };
                            if intent == PublicIntent::Keep {
                                continue;
                            }
                            if compatible {
                                if let Some(list) = draft.lists.get(&old) {
                                    edit.lists.insert(index, list.clone());
                                    edit.intents[index] = intent;
                                    continue;
                                }
                            }
                            let value = &draft.values[old];
                            if value.len() <= field.max_bytes
                                && (!matches!(field.value, RuntimeSetupValue::Choice(_))
                                    || field.choices.iter().any(|choice| &choice.key == value))
                            {
                                edit.values[index] = value.clone();
                                edit.intents[index] = intent;
                            }
                        }
                    }
                    state.catalog.notice =
                        "Public draft restored; review the current native fields".into();
                }
                state.edit = Some(Edit::Public(edit));
                OverlayAction::Redraw
            }
        }
    }
    fn handle_runtime_setup_edit(&mut self, key: KeyEvent) -> OverlayAction {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let Some(state) = self.runtime_setup.as_mut() else {
            return OverlayAction::Redraw;
        };
        if let Some(Edit::Public(edit)) = state.edit.as_mut() {
            if edit.list_open {
                if let Some(list) = edit.lists.get_mut(&edit.index) {
                    if list.handle(key) {
                        edit.list_open = false;
                    }
                    if list.take_changed() {
                        edit.intents[edit.index] = PublicIntent::Set;
                    }
                } else {
                    edit.list_open = false;
                }
                return OverlayAction::Redraw;
            }
            if key.code == KeyCode::F(3) && !edit.submitted {
                if edit.lists.contains_key(&edit.index) {
                    edit.list_open = true;
                }
                return OverlayAction::Redraw;
            }
        }
        let current_panel = state.catalog.panel.as_ref();
        let current = match state.edit.as_ref() {
            Some(Edit::Public(edit)) => current_panel.is_some_and(|panel| {
                panel.binding == edit.binding
                    && panel.revision == edit.revision
                    && panel.actions.iter().any(|action| {
                        action.key == edit.action && action.input == edit.shape
                    })
            }),
            Some(Edit::Private(edit)) => current_panel.is_some_and(|panel| {
                panel.binding == edit.binding
                    && panel.revision == edit.revision
                    && panel.protected_input
                    && panel.actions.iter().any(|action| {
                        action.key == edit.action && action.input == edit.shape
                    })
            }),
            None => false,
        };
        if !current && matches!(state.edit, Some(Edit::Private(_))) {
            state.edit = None;
            state.catalog.notice =
                "Private input was erased because its target or capability changed".into();
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::F(5) {
            if let Some(operation) = current_panel.and_then(|panel| panel.operation.as_ref()) {
                state.querying_operation = Some(operation.id.clone());
                return OverlayAction::RuntimeSetup(RuntimeSetupRequest::QueryOperation {
                    id: operation.id.clone(),
                });
            }
            return OverlayAction::Redraw;
        }
        if key.code == KeyCode::Enter {
            if !current {
                state.catalog.notice =
                    "Native settings changed; Esc keeps your public draft for review".into();
                return OverlayAction::Redraw;
            }
            match state.edit.as_mut() {
                Some(Edit::Public(edit)) if !edit.submitted => {
                    match public_values(edit) {
                        Ok(values) => {
                            if let Some(private) = edit.private.clone().filter(|_| {
                                current_panel.is_some_and(|panel| panel.protected_input)
                            }) {
                                state.draft = Some(edit.clone());
                                state.edit = Some(Edit::Private(PrivateEdit {
                                    binding: edit.binding.clone(),
                                    revision: edit.revision.clone(),
                                    action: edit.action.clone(),
                                    label: edit.label.clone(),
                                    scope: edit.scope.clone(),
                                    hint: private.hint,
                                    value: SecretBuffer::new(private.max_bytes),
                                    values,
                                    compound: true,
                                    shape: edit.shape.clone(),
                                }));
                                return OverlayAction::Redraw;
                            }
                            edit.submitted = true;
                            state.draft = Some(edit.clone());
                            return OverlayAction::RuntimeSetup(RuntimeSetupRequest::Invoke {
                                binding: edit.binding.clone(),
                                revision: edit.revision.clone(),
                                action: edit.action.clone(),
                                values,
                            });
                        }
                        Err(reason) => state.catalog.notice = reason.into(),
                    }
                }
                Some(Edit::Private(edit)) if edit.value.is_empty() => {
                    if edit.compound {
                        let request = RuntimeSetupRequest::Invoke {
                            binding: edit.binding.clone(),
                            revision: edit.revision.clone(),
                            action: edit.action.clone(),
                            values: edit.values.clone(),
                        };
                        state.edit = None;
                        return OverlayAction::RuntimeSetup(request);
                    }
                    state.edit = None;
                    state.catalog.notice = "No stored value changed".into();
                }
                Some(Edit::Private(_)) => {
                    let Some(Edit::Private(edit)) = state.edit.take() else {
                        unreachable!()
                    };
                    state.submission = Some(RuntimeSetupSecretSubmission {
                        binding: edit.binding,
                        revision: edit.revision,
                        action: edit.action,
                        values: edit.values,
                        secret: edit.value,
                    });
                    return OverlayAction::RuntimeSetupSubmitSecret;
                }
                _ => {}
            }
            return OverlayAction::Redraw;
        }
        match state.edit.as_mut() {
            Some(Edit::Private(edit)) => match key.code {
                KeyCode::Backspace => {
                    edit.value.backspace();
                }
                KeyCode::Char('u') if ctrl => edit.value.clear(),
                KeyCode::Char(ch)
                    if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !ch.is_control() =>
                {
                    edit.value.insert(ch.encode_utf8(&mut [0; 4]));
                }
                _ => {}
            },
            Some(Edit::Public(edit)) if !edit.submitted => {
                let count = edit.fields.len();
                match key.code {
                    KeyCode::Tab | KeyCode::Down => edit.index = (edit.index + 1) % count,
                    KeyCode::BackTab | KeyCode::Up => edit.index = (edit.index + count - 1) % count,
                    KeyCode::F(2)
                        if matches!(
                            edit.fields[edit.index].mode,
                            RuntimeSetupFieldMode::Patch { .. }
                        ) =>
                    {
                        edit.intents[edit.index] = if edit.intents[edit.index] == PublicIntent::Set
                        {
                            PublicIntent::Keep
                        } else {
                            PublicIntent::Set
                        };
                    }
                    KeyCode::Char('d') if ctrl => {
                        edit.intents[edit.index] = PublicIntent::Unset;
                    }
                    _ => {
                        let field = &edit.fields[edit.index];
                        let value = &mut edit.values[edit.index];
                        match &field.value {
                            RuntimeSetupValue::Boolean(_)
                                if matches!(
                                    key.code,
                                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                                ) =>
                            {
                                *value = if value == "true" { "false" } else { "true" }.into();
                                edit.intents[edit.index] = PublicIntent::Set;
                            }
                            RuntimeSetupValue::Choice(_)
                                if matches!(key.code, KeyCode::Left | KeyCode::Right) =>
                            {
                                let index = field
                                    .choices
                                    .iter()
                                    .position(|choice| &choice.key == value)
                                    .unwrap_or(0);
                                let next = if key.code == KeyCode::Left {
                                    (index + field.choices.len() - 1) % field.choices.len()
                                } else {
                                    (index + 1) % field.choices.len()
                                };
                                *value = field.choices[next].key.clone();
                                edit.intents[edit.index] = PublicIntent::Set;
                            }
                            RuntimeSetupValue::Text(_)
                            | RuntimeSetupValue::Integer(_)
                            | RuntimeSetupValue::Decimal(_) => match key.code {
                                KeyCode::Backspace => {
                                    if let Some((at, _)) = value.grapheme_indices(true).next_back()
                                    {
                                        value.truncate(at);
                                    }
                                    edit.intents[edit.index] = PublicIntent::Set;
                                }
                                KeyCode::Char('u') if ctrl => {
                                    value.clear();
                                    edit.intents[edit.index] = PublicIntent::Set;
                                }
                                KeyCode::Char(ch)
                                    if !ctrl
                                        && !key.modifiers.contains(KeyModifiers::ALT)
                                        && !ch.is_control()
                                        && value.len() + ch.len_utf8() <= field.max_bytes =>
                                {
                                    value.push(ch);
                                    edit.intents[edit.index] = PublicIntent::Set;
                                }
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        OverlayAction::Redraw
    }
    pub(super) fn runtime_setup_view(&self, width: usize, height: usize) -> OverlayView {
        let width = width.max(1);
        let mut view = OverlayView::default();
        if height == 0 {
            return view;
        }
        let Some(state) = self.runtime_setup.as_ref() else {
            return view;
        };
        let mut push = |text: &str| view.lines.push(truncate_cells(&safe(text), width));
        if let Some(edit) = &state.edit {
            match edit {
                Edit::Private(edit) => {
                    for context in [&edit.label, &edit.scope, &edit.hint, &state.catalog.notice]
                        .into_iter()
                        .filter(|line| !line.is_empty())
                        .take(height.saturating_sub(2))
                    {
                        push(context);
                    }
                    push(&format!("Input  {}", edit.value.masked()));
                    if height > 1 {
                        push(if edit.compound {
                            "Enter save · blank keeps key · Esc erase"
                        } else {
                            "Enter save · Ctrl+U clear · Esc erase"
                        });
                    }
                }
                Edit::Public(edit) => {
                    let context_rows = [&edit.label, &edit.scope, &state.catalog.notice]
                        .into_iter()
                        .filter(|line| !line.is_empty())
                        .take(height.saturating_sub(2));
                    let context_count = context_rows.clone().count();
                    for context in context_rows {
                        push(context);
                    }
                    if edit.list_open {
                        if let Some(list) = edit.lists.get(&edit.index) {
                            for row in list.view_rows(width, height.saturating_sub(context_count)) {
                                push(&row);
                            }
                        }
                        return view;
                    }
                    let visible = height.saturating_sub(context_count + usize::from(height > 1));
                    let (start, end) = visible_range(edit.index, edit.fields.len(), visible);
                    for (index, field) in edit.fields.iter().enumerate().take(end).skip(start) {
                        let value = if matches!(field.value, RuntimeSetupValue::Choice(_)) {
                            field
                                .choices
                                .iter()
                                .find(|choice| choice.key == edit.values[index])
                                .map_or(edit.values[index].clone(), |choice| choice.label.clone())
                        } else if matches!(field.value, RuntimeSetupValue::List(_)) {
                            edit.lists
                                .get(&index)
                                .map_or("List unavailable".into(), ListDraft::summary)
                        } else {
                            edit.values[index].clone()
                        };
                        let label = format!(
                            "{}{}  ",
                            if index == edit.index { "› " } else { "  " },
                            field.label
                        );
                        let room = width.saturating_sub(cells(&label));
                        let shown = match (field.mode, edit.intents[index]) {
                            (RuntimeSetupFieldMode::Argument, _) => input_tail(&value, room),
                            (RuntimeSetupFieldMode::Patch { present, .. }, PublicIntent::Keep) => {
                                if present {
                                    let current = match &field.value {
                                        RuntimeSetupValue::Choice(key) => field
                                            .choices
                                            .iter()
                                            .find(|choice| &choice.key == key)
                                            .map_or_else(
                                                || shown(&field.value),
                                                |choice| choice.label.clone(),
                                            ),
                                        _ => shown(&field.value),
                                    };
                                    format!(
                                        "Keep current · {}",
                                        input_tail(
                                            &current,
                                            room.saturating_sub(cells("Keep current · "))
                                        )
                                    )
                                } else {
                                    "Keep not set".into()
                                }
                            }
                            (_, PublicIntent::Set) => format!(
                                "Set · {}",
                                input_tail(&value, room.saturating_sub(cells("Set · ")))
                            ),
                            (_, PublicIntent::Unset) => "Unset".into(),
                        };
                        push(&format!("{label}{shown}"));
                    }
                    if height > 1 {
                        push(if edit.submitted {
                            "Submitted · F5 checks original · Esc keeps draft"
                        } else if matches!(
                            edit.fields.get(edit.index).map(|field| field.mode),
                            Some(RuntimeSetupFieldMode::Patch {
                                allow_unset: true,
                                ..
                            })
                        ) {
                            if edit.private.is_some() {
                                "Tab field · F2 keep/set · Ctrl+D unset · Enter key step · Esc keeps draft"
                            } else {
                                "Tab field · F2 keep/set · Ctrl+D unset · Enter save · Esc keeps draft"
                            }
                        } else if matches!(
                            edit.fields.get(edit.index).map(|field| field.mode),
                            Some(RuntimeSetupFieldMode::Patch { .. })
                        ) {
                            if edit.private.is_some() {
                                "Tab field · F2 keep/set · F3 list · Enter key step · Esc keeps draft"
                            } else {
                                "Tab field · F2 keep/set · F3 list · Enter save · Esc keeps draft"
                            }
                        } else if edit.private.is_some() {
                            "Tab field · ←→ choice · Enter key step · Esc keeps draft"
                        } else {
                            "Tab field · ←→ choice · F3 list · Enter save · Esc keeps draft"
                        });
                    }
                }
            }
            return view;
        }
        let mut context = Vec::new();
        if let Some(panel) = &state.catalog.panel {
            context.extend([
                panel.label.clone(),
                panel.scope.clone(),
                panel.notice.clone(),
                state.catalog.notice.clone(),
            ]);
            let info_budget = height.saturating_sub(7).min(4);
            for row in panel.rows.iter().take(info_budget) {
                context.push(format!("{}  {}", row.label, row.state));
            }
            if let Some(operation) = &panel.operation {
                context.push(format!("{}  {}", operation.label, operation.state));
            }
        } else {
            context.extend([
                "Runtime setup".into(),
                state.catalog.scope.clone(),
                state.catalog.notice.clone(),
            ]);
        }
        for line in context
            .iter()
            .filter(|line| !line.is_empty())
            .take(height.saturating_sub(2))
        {
            push(line);
        }
        let available = height.saturating_sub(view.lines.len() + usize::from(height > 1));
        self.push_list_items(&mut view.lines, &mut view.items, &mut view.header_rows, &mut view.col_width, width, available);
        if height > 1 {
            view.lines.push(truncate_cells(
                "Enter open · F1 details · r refresh · Esc leave running",
                width,
            ));
        }
        view
    }
}

