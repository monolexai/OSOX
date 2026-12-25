use super::*;
use crate::management::{RoleEntry, RolePreview, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RoleStage {
    Catalog,
    Prompt,
    Preview,
}
type RoleKey = (String, String);
const MAX_OWNER_WARNINGS: usize = 128;

pub(super) struct RoleFlow {
    target: Target,
    owner: String,
    generation: Option<String>,
    turn_id: Option<String>,
    catalog: Option<Vec<RoleEntry>>,
    catalog_scope: Option<String>,
    catalog_warnings: Vec<String>,
    selected: usize,
    role_id: Option<String>,
    prompt: String,
    stage: RoleStage,
    preview: Option<(RoleKey, RolePreview)>,
    preview_warnings: Vec<String>,
    pending: Option<(crate::sidebar::PendingToken, Query)>,
    painted: bool,
    scroll: usize,
    page_rows: usize,
    scroll_limit: usize,
}
impl RoleFlow {
    pub(super) fn pending_token(&self) -> Option<crate::sidebar::PendingToken> {
        self.pending.as_ref().map(|(token, _)| *token)
    }
    fn key(&self) -> Option<RoleKey> {
        self.role_id.clone().map(|role| (role, self.prompt.clone()))
    }
    fn current_preview(&self) -> Option<&RolePreview> {
        self.preview.as_ref().filter(|(key, _)| Some(key) == self.key().as_ref()).map(|(_, preview)| preview)
    }
    pub(super) fn invalidate_view(&mut self) {
        self.painted = false;
    }
    pub(super) fn paste(&mut self, text: &str) -> Result<(), String> {
        if self.stage != RoleStage::Prompt {
            return Err("Choose a role before typing the prompt".into());
        }
        if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
            return Err("Prompt contains unsupported control characters".into());
        }
        self.prompt.push_str(text);
        Ok(())
    }
    pub(super) fn rows(&mut self, notice: &str, width: usize, height: usize) -> Vec<String> {
        let mut lines = vec![
            format!("Target {} / {} / {} / {}", self.target.owner, self.target.provider, self.target.flavor, self.target.session_id),
            format!("Control owner: {} · generation {}", self.owner, self.generation.as_deref().unwrap_or("unknown")),
        ];
        match self.stage {
            RoleStage::Catalog => {
                lines.extend(self.catalog_scope.iter().map(|scope| format!("Scope: {scope}")));
                match &self.catalog {
                    None => lines.push("Reading the owner's role catalog…".into()),
                    Some(roles) if roles.is_empty() => lines.push("The owner offers no roles".into()),
                    Some(roles) => {
                        lines.push("Up/Down choose · Enter selects · Esc cancels (nothing sent)".into());
                        for (index, role) in roles.iter().enumerate() {
                            let mark = if index == self.selected { ">" } else { " " };
                            lines.push(match &role.description {
                                Some(description) => format!("{mark} {} — {description}", role.id),
                                None => format!("{mark} {}", role.id),
                            });
                            lines.extend(role.locked_fields.iter().map(|line| format!("    locked: {line}")));
                            lines.extend(role.defaults.iter().map(|line| format!("    default: {line}")));
                        }
                    }
                }
                lines.extend(self.catalog_warnings.iter().cloned());
            }
            RoleStage::Prompt => {
                lines.push(format!("Role: {}", self.role_id.as_deref().unwrap_or("none")));
                lines.push("Prompt · Enter previews · Shift+Enter newline · Esc back to roles".into());
                lines.extend(self.prompt.split('\n').map(|line| format!("│ {line}")));
                if self.pending.is_some() {
                    lines.push("Owner is resolving the preview…".into());
                }
            }
            RoleStage::Preview => {
                if let Some(preview) = self.current_preview() {
                    lines.push(format!("Role {} → accepted {} · operation {}", preview.role_id, preview.accepted_role_id, preview.operation));
                    lines.push(format!("Effective settings digest {}", preview.effective_settings_digest));
                    lines.extend(self.preview_warnings.iter().cloned());
                    lines.push("Settings the owner will apply:".into());
                    lines.extend(preview.settings.iter().map(|line| format!("  {line}")));
                    lines.push("Prompt:".into());
                    lines.extend(self.prompt.split('\n').map(|line| format!("│ {line}")));
                    lines.push("Enter sends once · Esc edits the prompt".into());
                } else {
                    lines.push("Preview is stale; Esc and preview again".into());
                }
            }
        }
        if !notice.is_empty() {
            lines.push(format!("Status: {notice}"));
        }
        let clean = |line: &str| line.replace('\t', "    ").chars().filter(|c| !c.is_control()).collect::<String>();
        let body: Vec<_> = lines.iter().flat_map(|line| crate::paint::wrap_cols(&clean(line), width.max(1))).collect();
        self.page_rows = if width == 0 { 0 } else { height.saturating_sub(2) };
        self.scroll_limit = body.len().saturating_sub(self.page_rows.max(1));
        self.scroll = self.scroll.min(self.scroll_limit);
        self.painted = self.stage == RoleStage::Preview && self.current_preview().is_some() && self.page_rows != 0;
        let mut out = vec![format!("New with role · {}/{} · PgUp/PgDn scroll", (self.scroll + 1).min(body.len()), body.len())];
        out.extend(body.into_iter().skip(self.scroll).take(self.page_rows));
        out.push("Esc back · Enter continue".into());
        out.into_iter().take(height).map(|line| crate::paint::truncate_cells(&line, width)).collect()
    }
}
fn owner_warning_lines(warnings: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = warnings.iter().take(MAX_OWNER_WARNINGS)
        .map(|warning| format!("Owner warning: {}", warning.chars().take(crate::management::MAX_PREVIEW).collect::<String>()))
        .collect();
    if warnings.len() > MAX_OWNER_WARNINGS {
        lines.push(format!("{} further owner warnings not shown", warnings.len() - MAX_OWNER_WARNINGS));
    }
    lines
}

impl UiLoop {
    pub(super) fn begin_role_new(&mut self) {
        let uncertain = self.management_uncertain.clone();
        let Some(panel) = self.management.as_mut() else { return };
        if panel.awaiting.is_some() {
            panel.center.notice = "Owner action awaiting receipt; do not repeat".into();
            return;
        }
        let Some(selected) = panel.center.task().cloned() else { return };
        let Some(task) = source_owned_task(panel, &selected.target).cloned() else {
            panel.center.notice = "New with role: unavailable — this row's owner does not offer roles".into();
            return;
        };
        if uncertain.iter().any(|(_, action)| action.target == task.target && action.action == ActionKind::New) {
            panel.center.notice = "Original action outcome remains unknown; exact request retained, do not repeat".into();
            return;
        }
        let query = Query::RoleCatalog { target: task.target.clone() };
        match self.source.begin_management_query(query.clone()) {
            Ok(token) => {
                panel.role = Some(RoleFlow {
                    target: task.target.clone(), owner: task.target.owner.clone(),
                    generation: task.generation.clone(), turn_id: task.turn_id.clone(),
                    catalog: None, catalog_scope: None, catalog_warnings: vec![], selected: 0, role_id: None, prompt: String::new(),
                    stage: RoleStage::Catalog, preview: None, preview_warnings: vec![], pending: Some((token, query)),
                    painted: false, scroll: 0, page_rows: 0, scroll_limit: 0,
                });
                panel.center.notice = "Reading the owner's role catalog".into();
            }
            Err(error) => panel.center.notice = format!("Role catalog not requested: {error}"),
        }
    }
    pub(super) fn role_completion(&mut self, token: crate::sidebar::PendingToken, result: &Result<Snapshot, String>) -> bool {
        let Some(panel) = self.management.as_mut() else { return false };
        let Some(flow) = panel.role.as_mut() else { return false };
        if flow.pending_token() != Some(token) { return false; }
        let (_, query) = flow.pending.take().expect("matching role request");
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => { panel.center.notice = format!("Owner refused: {}", crate::management::preview(error)); return true; }
        };
        match query {
            Query::RoleCatalog { .. } => match &snapshot.role_catalog {
                Some(roles) => {
                    flow.catalog = Some(roles.clone());
                    flow.catalog_scope = Some(snapshot.scope.chars().take(crate::management::MAX_PREVIEW).collect::<String>())
                        .filter(|scope| !scope.trim().is_empty());
                    flow.catalog_warnings = owner_warning_lines(&snapshot.warnings);
                    flow.selected = 0;
                    panel.center.notice.clear();
                }
                None => panel.center.notice = "Owner answered without a role catalog".into(),
            },
            Query::RolePreview { role_id, text, .. } => {
                if Some((role_id.clone(), text.clone())) != flow.key() || flow.stage != RoleStage::Prompt {
                    panel.center.notice = "Preview answered an earlier prompt or role; discarded".into();
                    return true;
                }
                match snapshot.role_preview.as_ref() {
                    Some(preview) => {
                        flow.preview = Some(((role_id, text), preview.clone()));
                        flow.preview_warnings = owner_warning_lines(&snapshot.warnings);
                        flow.stage = RoleStage::Preview;
                        flow.painted = false;
                        flow.scroll = 0;
                        panel.center.notice = "Review the owner's preview; Enter sends once".into();
                    }
                    None => panel.center.notice = "Owner answered without a role preview".into(),
                }
            }
            _ => panel.center.notice = "Role reply does not match the captured target; discarded".into(),
        }
        true
    }
    pub(super) fn role_key(&mut self, key: KeyEvent) {
        let Some(panel) = self.management.as_mut() else { return };
        let Some(flow) = panel.role.as_mut() else { return };
        match key.code {
            KeyCode::PageDown => { flow.scroll = flow.scroll.saturating_add(flow.page_rows).min(flow.scroll_limit); return; }
            KeyCode::PageUp => { flow.scroll = flow.scroll.saturating_sub(flow.page_rows); return; }
            _ => {}
        }
        match flow.stage {
            RoleStage::Catalog => match key.code {
                KeyCode::Esc => {
                    panel.role = None;
                    panel.center.notice = "New with role cancelled; nothing sent".into();
                }
                KeyCode::Up => flow.selected = flow.selected.saturating_sub(1),
                KeyCode::Down => {
                    let count = flow.catalog.as_ref().map_or(0, Vec::len);
                    flow.selected = (flow.selected + 1).min(count.saturating_sub(1));
                }
                KeyCode::Enter => {
                    if let Some(role) = flow.catalog.as_ref().and_then(|roles| roles.get(flow.selected)) {
                        flow.role_id = Some(role.id.clone());
                        flow.stage = RoleStage::Prompt;
                        flow.scroll = 0;
                    }
                }
                _ => {}
            },
            RoleStage::Prompt => match key.code {
                KeyCode::Esc => { flow.stage = RoleStage::Catalog; flow.scroll = 0; }
                KeyCode::Backspace => { flow.prompt.pop(); }
                KeyCode::Enter if key.modifiers.contains(lib_terminal_io::event::KeyModifiers::SHIFT) => {
                    if let Err(error) = flow.paste("\n") { panel.center.notice = error; }
                }
                KeyCode::Enter => {
                    if flow.pending.is_some() {
                        panel.center.notice = "Owner is resolving the preview".into();
                    } else if flow.current_preview().is_some() {
                        flow.stage = RoleStage::Preview;
                        flow.painted = false;
                        flow.scroll = 0;
                    } else if flow.prompt.trim().is_empty() {
                        panel.center.notice = "Enter a prompt before previewing".into();
                    } else {
                        let Some(role_id) = flow.role_id.clone() else { return };
                        let query = Query::RolePreview {
                            target: flow.target.clone(), role_id,
                            operation: crate::management::role_admission::OPERATION_NEW.into(),
                            text: flow.prompt.clone(),
                        };
                        match self.source.begin_management_query(query.clone()) {
                            Ok(token) => { flow.pending = Some((token, query)); panel.center.notice = "Owner is resolving the preview".into(); }
                            Err(error) => panel.center.notice = format!("Preview not requested: {error}"),
                        }
                    }
                }
                KeyCode::Char(ch) if key.modifiers.is_empty() || key.modifiers == lib_terminal_io::event::KeyModifiers::SHIFT => {
                    if let Err(error) = flow.paste(&ch.to_string()) { panel.center.notice = error; }
                }
                _ => {}
            },
            RoleStage::Preview => match key.code {
                KeyCode::Esc => { flow.stage = RoleStage::Prompt; flow.scroll = 0; }
                KeyCode::Enter => self.submit_role_new(),
                _ => {}
            },
        }
    }
    fn submit_role_new(&mut self) {
        let Some(panel) = self.management.as_mut() else { return };
        let Some(flow) = panel.role.as_ref() else { return };
        let Some(preview) = flow.current_preview().cloned() else {
            panel.center.notice = "No current preview for this role and prompt; nothing sent".into();
            return;
        };
        if !flow.painted {
            panel.center.notice = "Make room to display the preview before confirming; nothing sent".into();
            return;
        }
        if panel.awaiting.is_some() {
            panel.center.notice = "Owner action awaiting receipt; do not repeat".into();
            return;
        }
        let current = source_owned_task(panel, &flow.target);
        if !current.is_some_and(|task| task.generation == flow.generation && task.turn_id == flow.turn_id) {
            panel.center.notice = "Owner, generation or role capability changed; preview retained, nothing sent".into();
            return;
        }
        let serial = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let action = crate::management::Action {
            request_id: format!("ui-{}-{serial}-role", std::process::id()),
            target: flow.target.clone(),
            action: ActionKind::New,
            expected_generation: flow.generation.clone(),
            expected_turn_id: flow.turn_id.clone(),
            target_operation_id: None,
            continuation: None,
            attention: None,
            text: Some(flow.prompt.clone()),
            role: Some(preview.admission()),
        };
        match self.source.begin_management_action(action.clone()) {
            Ok(token) => {
                panel.role = None;
                panel.action_route = Some(ActionRoute::Source { owner: action.target.owner.clone() });
                panel.awaiting = Some((ActionToken::Source(token), action));
                panel.center.notice = "Role admission admitted; awaiting exact owner receipt, outcome not yet confirmed".into();
            }
            Err(error) => panel.center.notice = format!("Role admission not admitted: {error}; preview retained"),
        }
    }
}
