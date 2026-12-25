use crate::plugins::Catalog;
use ox_protocol::ui::{AgentOperation, Capability, History, HostProfile};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Command,
    Argument,
    Path,
    Reference,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashItem {
    pub value: String,
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlashPalette {
    items: Vec<SlashItem>,
    index: usize,
    prefix: String,
    kind: Kind,
}

const BUILTIN: &[(&str, &str, &str, Option<Capability>)] = &[
    ("settings", "Open settings menu", "", None),
    ("help", "What this host offers: commands and keys", "", None),
    ("model", "Choose a model; - goes back to the one before", "<provider/model>", Some(Capability::Model)),
    ("delegate-models", "Grant native model control for this session; controller changes revoke it", "", Some(Capability::NativeModelDelegationV1)),
    ("tree", "Navigate session tree (switch branches)", "", Some(Capability::Tree)),
    ("thinking", "Set thinking level", "<level>", Some(Capability::Thinking)),
    ("plan", "Review the plan document, refine or approve", "", Some(Capability::PlanReviewV1)),
    ("btw", "Ask outside the conversation; reopen the side answer", "[question]", Some(Capability::SideQuestionV1)),
    ("prediction", "Opt in or out of an extra next-message request", "on|off", Some(Capability::PredictionV1)),
    ("cache-warm", "Set paid cache refresh for this conversation", "off|active|<minutes>m", Some(Capability::CacheWarming)),
    ("loop", "Continue the current task within explicit limits", "count|duration [--while|--until command] | stop | status", Some(Capability::LoopControlV1)),
    ("lsp", "Show, start or stop the language servers in your settings", "[start <server> | stop <server>]", Some(Capability::LanguageServerControlV1)),
    ("queue-editor", "Restore or reopen separate queued messages", "", Some(Capability::Queue)),
    ("fold", "Expand or collapse one retained card", "", None),
    ("turn", "Select a loaded human turn for copy or exact owner rewind", "[number|clear|copy|rewind]", None),
    ("retry", "Retry a settled failed turn", "", Some(Capability::ManualRetryV1)),
    ("scoped-models", "Enable/disable models for Ctrl+P cycling", "", Some(Capability::Model)),
    ("agents", "List native child agents", "", Some(Capability::Approval)),
    ("agent role-pending", "Inspect retained child role request without submitting", "", None),
    ("agent spawn-role", "Choose and preview a child role on this owner", "TASK", Some(Capability::RoleChildSpawnV1)),
    ("agent", "Spawn, send, wait, cancel, close or resume a child", "<operation> <arguments>", Some(Capability::Approval)),
    ("admissions", "List durable admissions for this session", "[--after ID] [--limit 1..128]", Some(Capability::DurableAdmissionV1)),
    ("admission", "Inspect one admission receipt", "<id>", Some(Capability::DurableAdmissionV1)),
    ("recover", "Inspect, explicitly resume or cancel an admission", "<id> [resume|cancel]", Some(Capability::DurableAdmissionV1)),
    ("approve", "Allow the tool call that waits for your permission", "[request-id]", Some(Capability::Approval)),
    ("deny", "Refuse the tool call that waits for your permission", "[request-id]", Some(Capability::Approval)),
    (
        "export",
        "Save as HTML by default or choose a .jsonl path. A .md path produces Markdown for journaled roots and HTML for other sessions.",
        "",
        Some(Capability::Export),
    ),
    (
        "import",
        "Open a JSONL transcript and continue the conversation",
        "",
        Some(Capability::Sessions),
    ),
    ("share", "Share session as a GitHub gist anyone with its address can read", "", Some(Capability::Export)),
    ("copy", "Copy last agent message to clipboard", "", None),
    ("name", "Set session display name", "", Some(Capability::Sessions)),
    ("session", "Show session info and stats", "", Some(Capability::Sessions)),
    ("changelog", "Show changelog entries", "", None),
    ("news", "Read OX guides and updates", "[article|dismiss]", None),
    ("hotkeys", "Show all keyboard shortcuts", "", None),
    ("hide-tools", "Show or hide tool activity", "[on|off]", None),
    ("notes", "Notes on the draft as you type", "<on|off>", None),
    (
        "fork",
        "Fork from a previous user message and inherit the parent cache by default",
        "[--no-share-cache]",
        Some(Capability::Fork),
    ),
    (
        "clone",
        "Copy this session up to the selected point",
        "",
        Some(Capability::Fork),
    ),
    (
        "trust",
        "Remember whether to trust this project when you reopen it",
        "",
        Some(Capability::Trust),
    ),
    ("login", "Sign in to a company, or to a model server of your own", "[company]", Some(Capability::Auth)),
    ("logout", "Remove a saved sign-in", "[company]", Some(Capability::Auth)),
    ("account-policy", "Show or change active session account policy; pin the current account", "[follow|pin]", Some(Capability::AuthDispatchPolicyV1)),
    ("auth-dispatch", "Show or change active session authentication timing", "[capture|send]", Some(Capability::AuthDispatchPolicyV1)),
    ("new", "Start a new session", "", Some(Capability::Sessions)),
    ("rewind", "Rewind turn and restore modified files", "[turn]", Some(Capability::Tree)),
    ("compact", "Manually compact the session context", "", Some(Capability::Compact)),
    ("resume", "Resume a different session", "", Some(Capability::Sessions)),
    (
        "reload",
        "Refresh shortcuts, extensions, skills, prompts, themes and workspace context from disk",
        "",
        Some(Capability::Resources),
    ),
    (
        "roots",
        "Show living ox roots in the declared side zone (Enter attach · w watch · x stop)",
        "",
        None,
    ),
    ("tasks", "Task management — roots, descendants and bounded details", "", None),
    ("watch", "Watch the root the roots panel is on", "", None),
    ("new-root", "Another ox or terminal — the chooser", "", None),
    ("menu", "The painter's menu", "", None),
    ("debug", "Write a debug log of rendered lines", "", None),
    ("quit", "Quit ox", "", None),
    ("detail", "Inspect and copy the latest completed response source", "", None),
];

#[must_use]
pub fn builtin(name: &str) -> Option<Option<Capability>> {
    BUILTIN
        .iter()
        .find(|(builtin, ..)| *builtin == name)
        .map(|(_, _, _, capability)| *capability)
}

pub(crate) fn runtime_contract_capability(name: &str) -> Option<Capability> {
    match builtin(name).flatten()? {
        capability @ (Capability::DurableAdmissionV1 | Capability::AuthDispatchPolicyV1) => Some(capability),
        _ => None,
    }
}

pub(crate) fn runtime_contract_items(profile: &HostProfile) -> Vec<SlashItem> {
    BUILTIN.iter()
        .filter(|(name, _, _, capability)| {
            runtime_contract_capability(name).is_some() && offers(profile, name, *capability)
        })
        .map(|(name, description, hint, _)| command_item(name, description, hint))
        .collect()
}

pub(crate) fn sign_in_items() -> impl Iterator<Item = SlashItem> {
    BUILTIN.iter().filter(|(name, ..)| matches!(*name, "login" | "logout"))
        .map(|(name, description, hint, _)| command_item(name, description, hint))
}

pub(crate) fn first_items(profile: &HostProfile) -> Vec<SlashItem> {
    ["login", "model", "thinking", "new", "resume", "compact"].into_iter()
        .filter_map(|wanted| BUILTIN.iter().find(|(name, ..)| *name == wanted))
        .filter(|(name, _, _, capability)| offers(profile, name, *capability))
        .map(|(name, description, hint, _)| command_item(name, description, hint))
        .collect()
}

pub(crate) fn agent_operations_description(profile: &HostProfile) -> Option<String> {
    let operations = profile.agent_operations.as_ref()?;
    let mut names: Vec<_> = operations.iter().copied()
        .filter(|operation| !matches!(operation, AgentOperation::Unknown | AgentOperation::RoleCatalog | AgentOperation::RolePreview))
        .map(AgentOperation::name).collect();
    names.sort_unstable();
    Some(if names.is_empty() { "No agent operations offered by this host".into() }
        else { format!("Offered agent operations: {}", names.join(", ")) })
}

fn agent_command_offered(profile: &HostProfile, name: &str) -> bool {
    if name == "delegate-models" { return profile.has(Capability::NativeModelDelegationV1); }
    let Some(operations) = &profile.agent_operations else { return true; };
    match name {
        "agents" => operations.contains(&AgentOperation::List),
        "agent" => operations.iter().any(|operation| !matches!(operation, AgentOperation::Unknown | AgentOperation::RoleCatalog | AgentOperation::RolePreview)),
        "agent spawn-role" => [AgentOperation::RoleCatalog, AgentOperation::RolePreview, AgentOperation::Spawn].iter().all(|op| operations.contains(op)),
        _ => true,
    }
}

pub(crate) fn agent_command_items(profile: &HostProfile) -> Vec<SlashItem> {
    if profile.agent_operations.is_none() { return Vec::new(); }
    BUILTIN.iter().filter(|(name, _, _, cap)| matches!(*name, "agent" | "agents") && offers(profile, name, *cap))
        .map(|(name, desc, hint, _)| command_item(name, if *name == "agent" { "" } else { desc }, hint))
        .map(|mut item| { if item.value == "agent" { item.description = agent_operations_description(profile).unwrap_or_default(); } item })
        .collect()
}

#[must_use]
pub fn needs_journal(name: &str) -> bool {
    matches!(name, "resume" | "import")
}

#[must_use]
pub fn offers(profile: &HostProfile, name: &str, capability: Option<Capability>) -> bool {
    (name != "news" || crate::editorial::is_ox(profile))
        && capability.is_none_or(|needed| profile.has(needed))
        && agent_command_offered(profile, name)
        && (!needs_journal(name) || matches!(profile.history, History::JournalFile { .. })
            || (name == "resume" && crate::session_commands::native_picker(profile))
            || (name == "import" && crate::session_commands::native_archive(profile)))
}

const DEFAULT_THINKING: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

#[must_use]
pub fn command_items(catalog: &Catalog, profile: &HostProfile) -> Vec<SlashItem> {
    let mut items: Vec<SlashItem> = BUILTIN
        .iter()
        .filter(|(name, _, _, capability)| offers(profile, name, *capability))
        .map(|(name, desc, hint, _)| command_item(name, desc, hint))
        .map(|mut item| { if item.value == "agent" { if let Some(description) = agent_operations_description(profile) { item.description = description; } } item })
        .collect();
    if profile.has(Capability::Resources) {
        for prompt in &catalog.prompts {
            if !agent_command_offered(profile, &prompt.name) { continue; }
            if runtime_contract_capability(&prompt.name).is_some_and(|capability| !profile.has(capability)) {
                continue;
            }
            if items.iter().any(|item| item.value == prompt.name) {
                continue;
            }
            items.push(command_item(&prompt.name, "prompt template", ""));
        }
        if crate::settings::skill_commands() {
            for skill in &catalog.skills {
                let name = format!("skill:{}", skill.name);
                if items.iter().any(|item| item.value == name) {
                    continue;
                }
                items.push(command_item(&name, "skill", ""));
            }
        }
    }
    for command in &profile.commands {
        if !agent_command_offered(profile, &command.name) { continue; }
        if runtime_contract_capability(&command.name).is_some_and(|capability| !profile.has(capability)) {
            continue;
        }
        if items.iter().any(|item| item.value == command.name) {
            continue;
        }
        items.push(SlashItem {
            value: command.name.clone(),
            label: format!("/{}", command.name),
            description: command.description.clone(),
        });
    }
    items
}

#[must_use]
pub fn suggestions_in(
    input: &str,
    commands: &[SlashItem],
    models: &[(String, String)],
    thinking_levels: &[String],
    cwd: &Path,
) -> Option<SlashPalette> {
    suggestions_in_with_login(input, commands, models, thinking_levels, cwd, &[])
}

pub(crate) fn suggestions_in_with_login(
    input: &str,
    commands: &[SlashItem],
    models: &[(String, String)],
    thinking_levels: &[String],
    cwd: &Path,
    login_providers: &[crate::login::LoginRow],
) -> Option<SlashPalette> {
    if let Some(at) = extract_at_prefix(input) {
        return file_palette(at, cwd);
    }
    if !input.starts_with('/') {
        return None;
    }
    let rest = &input[1..];
    match rest.split_once(' ') {
        None => {
            if builtin(rest).is_some() && !commands.iter().any(|item| item.value == rest) {
                return None;
            }
            let filtered = command_filter(commands, rest);
            if filtered.is_empty() {
                return None;
            }
            Some(SlashPalette {
                items: filtered,
                index: 0,
                prefix: input.to_string(),
                kind: Kind::Command,
            })
        }
        Some((name, argument)) => {
            if runtime_contract_capability(name).is_some()
                && !commands.iter().any(|command| command.value == name)
            {
                return None;
            }
            argument_palette(name, argument, models, thinking_levels, login_providers)
        }
    }
}

impl SlashPalette {
    pub(crate) fn reference_choices(before:&str,query:&str,choices:&[SlashItem])->Option<Self> {
        let items=fuzzy_filter(choices,query);
        (!items.is_empty()).then(||Self{items,index:0,prefix:before.into(),kind:Kind::Reference})
    }
    pub(crate) fn reference_choice(&self,before:&str)->Option<&SlashItem> {
        (self.kind==Kind::Reference&&self.prefix==before).then(||self.selected()).flatten()
    }
    #[must_use]
    pub fn owner_choices(query: &str, choices: &[SlashItem]) -> Option<Self> {
        let items = fuzzy_filter(choices, query);
        (!items.is_empty()).then(|| Self { items, index: 0, prefix: query.to_string(), kind: Kind::Argument })
    }

    #[must_use]
    pub fn selected(&self) -> Option<&SlashItem> {
        self.items.get(self.index)
    }

    pub fn move_sel(&mut self, delta: i32) {
        let len = self.items.len();
        if len == 0 {
            self.index = 0;
            return;
        }
        let cur = i32::try_from(self.index).unwrap_or(0) + delta;
        let wrapped = cur.rem_euclid(i32::try_from(len).unwrap_or(1));
        self.index = usize::try_from(wrapped).unwrap_or(0);
    }

    #[must_use]
    pub fn apply_to(&self, input: &str) -> String {
        let Some(item) = self.selected() else {
            return input.to_string();
        };
        match self.kind {
            Kind::Reference=>input.to_owned(),
            Kind::Command => format!("/{} ", item.value),
            Kind::Argument | Kind::Path => {
                if self.kind == Kind::Path && extract_at_prefix(input) != Some(self.prefix.as_str()) {
                    return input.to_string();
                }
                let suffix = if self.kind == Kind::Path && item.label.ends_with('/') {
                    ""
                } else if self.kind == Kind::Path {
                    " "
                } else {
                    ""
                };
                if input.ends_with(&self.prefix) {
                    format!(
                        "{}{}{suffix}",
                        &input[..input.len() - self.prefix.len()],
                        item.value
                    )
                } else {
                    format!("{input}{}{suffix}", item.value)
                }
            }
        }
    }

    #[must_use]
    pub fn submit_on_enter(&self, input: &str) -> bool {
        self.kind == Kind::Command
            || (self.kind == Kind::Argument && self.apply_to(input) == input)
    }

    #[must_use]
    pub fn lines(&self, width: usize, max_visible: usize) -> Vec<String> {
        use crate::{
            paint,
            palette::{self, Style},
            selector::presentation,
            status_style::Role,
            ui::text_style::{self, Level},
        };
        if self.items.is_empty() || width == 0 {
            return Vec::new();
        }
        let visible = max_visible.max(1);
        let len = self.items.len();
        let start = if len <= visible {
            0
        } else {
            let half = visible / 2;
            let mut start = self.index.saturating_sub(half);
            if start + visible > len {
                start = len - visible;
            }
            start
        };
        let slice: Vec<(usize, String, String, String)> = self
            .items
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
            .map(|(i, item)| {
                let (primary, arg, desc) = split_palette_item(self.kind, item);
                (i, primary, arg, desc)
            })
            .collect();
        let gap = presentation::table_gap(width);
        let gap_w = paint::cells(gap);
        let max_primary = slice
            .iter()
            .map(|(_, primary, _, _)| paint::cells(primary))
            .max()
            .unwrap_or(0);
        let has_desc = slice.iter().any(|(_, _, _, d)| !d.is_empty());
        let any_arg = slice.iter().any(|(_, _, a, _)| !a.is_empty());
        let primary_cap = if has_desc || any_arg {
            (width / 3).clamp(10, 26).min(width.saturating_sub(2))
        } else {
            width.saturating_sub(2)
        };
        let col1_w = max_primary.clamp(8.min(primary_cap), primary_cap);
        let max_arg = slice
            .iter()
            .map(|(_, _, a, _)| paint::cells(a))
            .max()
            .unwrap_or(0);
        let col2_w = if width >= 58 && any_arg {
            let arg_cap = (width / 5).clamp(8, 16);
            let chosen = max_arg.min(arg_cap);
            if 2 + col1_w + gap_w + chosen + gap_w + 16 <= width {
                chosen
            } else {
                0
            }
        } else {
            0
        };
        let col3_w = width.saturating_sub(
            2 + col1_w + if col2_w > 0 { gap_w + col2_w } else { 0 } + gap_w,
        );
        let coloured = palette::colour_allowed();
        let theme = crate::theme::current();
        let mut out = Vec::with_capacity(slice.len() + 1);
        for (i, primary, arg, desc) in slice {
            let selected = i == self.index;
            let mark = presentation::marker(selected, false);
            let bg = selected.then_some(theme.selected_bg);
            let col1 = if has_desc || any_arg {
                presentation::pad_cell(&primary, col1_w)
            } else {
                presentation::fit_cell(&primary, width.saturating_sub(2))
            };
            let right_plain = if col2_w == 0 && !arg.is_empty() && !desc.is_empty() {
                format!("{arg} — {desc}")
            } else if col2_w == 0 && !arg.is_empty() {
                arg.clone()
            } else {
                desc.clone()
            };
            if !coloured {
                let mut line = format!("{mark}{col1}");
                if col2_w > 0 {
                    line.push_str(gap);
                    line.push_str(&presentation::pad_cell(&arg, col2_w));
                }
                if (has_desc || (col2_w == 0 && any_arg)) && col3_w > 0 && !right_plain.is_empty() {
                    line.push_str(gap);
                    line.push_str(&presentation::fit_cell(&right_plain, col3_w));
                }
                out.push(paint::truncate_cells(&line, width));
                continue;
            }
            let mark_s = if selected {
                palette::styled_on(mark, Style::Accent, bg, true)
            } else {
                text_style::paint(mark, Level::Primary, bg, false, false)
            };
            let col1_s = match self.kind {
                Kind::Command => palette::styled_on(&col1, Style::Accent, bg, selected),
                Kind::Argument => presentation::paint_value(&col1, bg, selected, true, &theme),
                Kind::Path if primary.ends_with('/') => {
                    palette::styled_on(&col1, Style::Accent, bg, selected)
                }
                _ => text_style::paint(&col1, Level::Primary, bg, selected, selected),
            };
            let mut line = format!("{mark_s}{col1_s}");
            let mut used = paint::cells(mark) + paint::cells(&col1);
            if col2_w > 0 {
                let arg_cell = presentation::pad_cell(&arg, col2_w);
                line.push_str(&palette::styled_on(gap, Style::Border, bg, false));
                line.push_str(&palette::styled_on(
                    &arg_cell,
                    Style::Status(Role::Attention),
                    bg,
                    selected,
                ));
                used += gap_w + col2_w;
            }
            if (has_desc || (col2_w == 0 && any_arg)) && col3_w > 0 && !right_plain.is_empty() {
                let desc_cell = presentation::fit_cell(&right_plain, col3_w);
                let desc_w = paint::cells(&desc_cell);
                line.push_str(&palette::styled_on(gap, Style::Border, bg, false));
                let desc_s = if self.kind == Kind::Argument {
                    presentation::paint_value(&desc_cell, bg, selected, false, &theme)
                } else {
                    presentation::paint_description(&desc_cell, bg, selected, &theme)
                };
                line.push_str(&desc_s);
                used += gap_w + desc_w;
            }
            if selected && width > used {
                line.push_str(&text_style::paint(
                    &" ".repeat(width - used),
                    Level::Primary,
                    bg,
                    true,
                    false,
                ));
            }
            out.push(line);
        }
        if len > visible {
            let pos = format!("  ({}/{len})", self.index + 1);
            let keys = match self.kind {
                Kind::Command => "↑↓ move · Tab complete · Enter run · Esc close",
                Kind::Path | Kind::Reference => "↑↓ move · Tab insert · Esc close",
                Kind::Argument => "↑↓ move · Tab complete · Enter apply · Esc close",
            };
            let footer = if paint::cells(&pos) + 2 + paint::cells(keys) <= width {
                if coloured {
                    format!(
                        "{}  {}",
                        palette::styled(&pos, Style::Metadata),
                        presentation::hint(keys),
                    )
                } else {
                    format!("{pos}  {keys}")
                }
            } else if coloured {
                palette::styled(&paint::truncate_cells(&pos, width), Style::Metadata)
            } else {
                paint::truncate_cells(&pos, width)
            };
            out.push(footer);
        }
        out
    }
}

fn is_arg_hint(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && (t.starts_with('<')
            || t.starts_with('[')
            || t.contains('|')
            || t.chars()
                .all(|ch| ch.is_ascii_uppercase() || ch == '_' || ch == '-'))
}

fn split_palette_item(kind: Kind, item: &SlashItem) -> (String, String, String) {
    if kind != Kind::Command {
        return (item.label.clone(), String::new(), item.description.clone());
    }
    let canonical = format!("/{}", item.value);
    let (primary, mut arg) = if let Some(rest) = item.label.strip_prefix(&canonical) {
        if rest.starts_with(' ') {
            (canonical, rest.trim().to_owned())
        } else {
            (item.label.clone(), String::new())
        }
    } else if item.label.starts_with('/') {
        (item.label.clone(), String::new())
    } else {
        (format!("/{}", item.label), String::new())
    };
    let desc = if arg.is_empty() {
        if let Some((left, right)) = item.description.split_once(" — ") {
            if is_arg_hint(left) {
                arg = left.trim().to_owned();
                right.trim().to_owned()
            } else {
                item.description.clone()
            }
        } else if is_arg_hint(&item.description) {
            arg = item.description.trim().to_owned();
            String::new()
        } else {
            item.description.clone()
        }
    } else {
        item.description.clone()
    };
    (primary, arg, desc)
}

fn extract_at_prefix(text: &str) -> Option<&str> {
    crate::attachment_token::prefix(text)
}

fn file_palette(at_prefix: &str, cwd: &Path) -> Option<SlashPalette> {
    file_palette_with_fd(at_prefix, cwd, true)
}

fn file_palette_with_fd(at_prefix: &str, cwd: &Path, use_fd: bool) -> Option<SlashPalette> {
    let (raw, no_ignore) = crate::attachment_token::query(at_prefix)?;
    let raw = if cfg!(windows) { raw.replace('\\', "/") } else { raw };
    let explicit_directory = Path::new(&raw).is_absolute() || raw.starts_with('~')
        || raw.split('/').any(|part| matches!(part, "." | ".."));
    if use_fd && !explicit_directory {
        if let Some(items) = fd_file_items(&raw, cwd, no_ignore) {
            return (!items.is_empty()).then(|| SlashPalette {
                items,
                index: 0,
                prefix: at_prefix.to_string(),
                kind: Kind::Path,
            });
        }
    }
    let items = directory_file_items(&raw, cwd, no_ignore)?;
    (!items.is_empty()).then(|| SlashPalette {
        items,
        index: 0,
        prefix: at_prefix.to_string(),
        kind: Kind::Path,
    })
}

fn directory_file_items(raw: &str, cwd: &Path, no_ignore: bool) -> Option<Vec<SlashItem>> {
    let (search_dir, search_prefix, display_dir) = path_search(raw, cwd)?;
    let entries = std::fs::read_dir(&search_dir).ok()?;
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue; };
        if name == ".git" || !name.to_ascii_lowercase().starts_with(&search_prefix.to_ascii_lowercase()) {
            continue;
        }
        let is_dir = entry.path().is_dir();
        let relative = format!("{display_dir}{name}");
        items.push(file_item(&relative, is_dir, no_ignore));
        if items.len() >= 80 { break; }
    }
    items.sort_by(|a, b| {
        let a_dir = a.label.ends_with('/');
        let b_dir = b.label.ends_with('/');
        b_dir.cmp(&a_dir).then_with(|| a.label.cmp(&b.label))
    });
    Some(items)
}

fn file_item(path: &str, is_dir: bool, no_ignore: bool) -> SlashItem {
    let name = path.rsplit('/').next().unwrap_or(path);
    let completion = if is_dir { format!("{path}/") } else { path.to_owned() };
    let mut value = crate::attachment_token::encode(&completion, no_ignore);
    if is_dir && value.ends_with('"') { value.pop(); }
    SlashItem {
        value,
        label: if is_dir { format!("{name}/") } else { name.to_owned() },
        description: String::new(),
    }
}

fn fd_file_items(query: &str, cwd: &Path, no_ignore: bool) -> Option<Vec<SlashItem>> {
    let shallow = fd_walk(cwd, query, Some(1), no_ignore)?;
    let deep = fd_walk(cwd, query, None, no_ignore).unwrap_or_default();
    Some(ranked_file_items(shallow.into_iter().chain(deep), query, no_ignore))
}

fn ranked_file_items(entries: impl IntoIterator<Item = (String, bool)>, query: &str, no_ignore: bool) -> Vec<SlashItem> {
    let mut seen = std::collections::HashSet::new();
    let mut scored: Vec<(i32, usize, usize, String, bool)> = entries
        .into_iter()
        .filter(|(path, _)| seen.insert(path.clone()))
        .filter_map(|(path, is_dir)| {
            let score = score_entry(&path, query, is_dir);
            if score <= 0 { return None; }
            let depth = path.split('/').filter(|part| !part.is_empty()).count();
            Some((score, depth, path.len(), path, is_dir))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    scored.truncate(20);
    scored.into_iter().map(|(_, _, _, path, is_dir)| file_item(&path, is_dir, no_ignore)).collect()
}


fn fd_walk(cwd: &Path, query: &str, max_depth: Option<u32>, no_ignore: bool) -> Option<Vec<(String, bool)>> {
    let mut cmd = Command::new("fd");
    cmd.args([
        "--base-directory",
        cwd.to_str()?,
        "--max-results",
        "100",
        "--print0",
        "--strip-cwd-prefix",
        "--type",
        "f",
        "--type",
        "d",
        "--hidden",
        "--exclude",
        ".git",
        "--exclude",
        ".git/*",
        "--exclude",
        ".git/**",
    ])
    .current_dir(cwd)
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    if no_ignore {
        cmd.arg("--no-ignore");
    }
    if let Some(depth) = max_depth {
        cmd.args(["--max-depth", &depth.to_string()]);
    }
    if query.contains('/') {
        cmd.arg("--full-path");
    }
    if !query.is_empty() {
        cmd.arg("--").arg(fd_path_query(query));
    }
    let mut child = cmd.stdout(Stdio::piped()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut bytes);
        let _ = sender.send(bytes);
    });
    let budget = std::time::Duration::from_millis(if max_depth.is_some() { 250 } else { 400 });
    let Ok(bytes) = receiver.recv_timeout(budget) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    if !child.wait().ok()?.success() {
        return None;
    }
    Some(fd_entries(&bytes, cwd))
}

fn fd_entries(stdout: &[u8], cwd: &Path) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for bytes in stdout.split(|byte| *byte == 0) {
        let Ok(line) = std::str::from_utf8(bytes) else { continue; };
        let display = if cfg!(windows) { line.replace('\\', "/") } else { line.to_owned() };
        let display = display.strip_prefix("./")
            .filter(|relative| !relative.starts_with('/') && Path::new(relative).is_relative())
            .unwrap_or(&display);
        let trimmed = display.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == ".git" || trimmed.starts_with(".git/") || trimmed.contains("/.git/")
        {
            continue;
        }
        let is_dir = display.ends_with('/') || cwd.join(trimmed).is_dir();
        out.push((trimmed.to_string(), is_dir));
    }
    out
}

fn fd_path_query(query: &str) -> String {
    let normalized = if cfg!(windows) { query.replace('\\', "/") } else { query.to_owned() };
    if !normalized.contains('/') {
        return escape_regex(&normalized);
    }
    let trailing = normalized.ends_with('/');
    let trimmed = normalized.trim_matches('/');
    if trimmed.is_empty() {
        return normalized;
    }
    let mut pattern = trimmed
        .split('/')
        .filter(|part| !part.is_empty())
        .map(escape_regex)
        .collect::<Vec<_>>()
        .join("[\\\\/]");
    if trailing {
        pattern.push_str("[\\\\/]");
    }
    pattern
}

fn escape_regex(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if matches!(
            ch,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn score_entry(file_path: &str, query: &str, is_directory: bool) -> i32 {
    let file_name = file_path.rsplit('/').next().unwrap_or(file_path);
    let lower_name = file_name.to_ascii_lowercase();
    let lower_query = query.to_ascii_lowercase();
    let mut score = if lower_name == lower_query {
        100
    } else if lower_name.starts_with(&lower_query) {
        80
    } else if lower_name.contains(&lower_query) {
        50
    } else if file_path.to_ascii_lowercase().contains(&lower_query) {
        30
    } else {
        0
    };
    if is_directory && score > 0 {
        score += 10;
    }
    score
}

fn path_search(raw: &str, cwd: &Path) -> Option<(PathBuf, String, String)> {
    let resolve = |path: &str| -> Option<PathBuf> {
        if let Some(relative) = path.strip_prefix("~/") {
            Some(crate::home::directory()?.join(relative))
        } else if path == "~" {
            crate::home::directory()
        } else {
            Some(cwd.join(path))
        }
    };
    if raw.is_empty() || raw.ends_with('/') {
        let dir = resolve(raw)?;
        dir.is_dir().then(|| (dir, String::new(), raw.to_string()))
    } else if let Some((dir, file)) = raw.rsplit_once('/') {
        let display_dir = format!("{dir}/");
        let search = resolve(&display_dir)?;
        search
            .is_dir()
            .then(|| (search, file.to_string(), display_dir))
    } else {
        Some((cwd.to_path_buf(), raw.to_string(), String::new()))
    }
}

#[must_use]
pub fn login_completion_items(providers: &[crate::login::LoginRow]) -> Vec<SlashItem> {
    use std::collections::BTreeMap;
    struct Acc {
        name: String,
        kinds: Vec<String>,
    }
    let mut by_id: BTreeMap<String, Acc> = BTreeMap::new();
    for crate::login::LoginRow { id, name, kind, .. } in providers {
        let entry = by_id.entry(id.clone()).or_insert(Acc {
            name: name.clone(),
            kinds: Vec::new(),
        });
        if !entry.kinds.iter().any(|existing| existing == kind) {
            entry.kinds.push(kind.clone());
        }
    }
    let mut items: Vec<(String, SlashItem)> = by_id
        .into_iter()
        .map(|(id, mut acc)| {
            acc.kinds.sort_by_key(|kind| if kind == "oauth" { 0 } else { 1 });
            let types: Vec<&str> = acc
                .kinds
                .iter()
                .map(|kind| crate::login::auth_type_label(kind))
                .collect();
            let types = types.join("/");
            let description = if acc.name == id {
                types
            } else {
                format!("{} · {types}", acc.name)
            };
            (
                acc.name,
                SlashItem {
                    value: id.clone(),
                    label: id,
                    description,
                },
            )
        })
        .collect();
    items.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    items.into_iter().map(|(_, item)| item).collect()
}

#[must_use]
pub fn model_search_text(provider: &str, id: &str, name: Option<&str>) -> String {
    let name = name.map(|value| format!(" {value}")).unwrap_or_default();
    format!("{id} {provider} {provider}/{id} {provider} {id}{name}")
}

#[must_use]
pub fn model_selector_search_text(provider: &str, id: &str, name: Option<&str>) -> String {
    let name = name.map(|value| format!(" {value}")).unwrap_or_default();
    format!("{provider} {provider}/{id} {provider} {id}{name}")
}

fn model_argument_palette(models: &[(String, String)], argument: &str) -> Option<SlashPalette> {
    let items: Vec<SlashItem> = models
        .iter()
        .map(|(provider, id)| SlashItem {
            value: format!("{provider}/{id}"),
            label: id.clone(),
            description: provider.clone(),
        })
        .collect();
    let filtered = fuzzy_filter_by(&items, argument, |item| {
        let (provider, id) = item.value.split_once('/').unwrap_or((&item.description, &item.label));
        model_search_text(provider, id, None)
    });
    if filtered.is_empty() {
        return None;
    }
    Some(SlashPalette {
        items: filtered,
        index: 0,
        prefix: argument.to_string(),
        kind: Kind::Argument,
    })
}

#[must_use]
pub(crate) fn fuzzy_query_score(query: &str, text: &str) -> Option<i32> {
    let tokens: Vec<String> = query
        .trim()
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return Some(0);
    }
    let mut total = 0;
    for token in &tokens {
        total += fuzzy_score(token, text)?;
    }
    Some(total)
}

fn argument_palette(
    name: &str,
    argument: &str,
    models: &[(String, String)],
    thinking_levels: &[String],
    login_providers: &[crate::login::LoginRow],
) -> Option<SlashPalette> {
    let items: Vec<SlashItem> = match name {
        "login" => login_completion_items(login_providers),
        "account-policy" => [("follow", "Follow the auth owner's selection"), ("pin", "Pin the selected provider's current account")]
            .into_iter().map(|(value, description)| SlashItem { value: value.into(), label: value.into(), description: description.into() }).collect(),
        "auth-dispatch" => [("capture", "Use the account captured during request preparation"), ("send", "Recheck the captured account before each provider send")]
            .into_iter().map(|(value, description)| SlashItem { value: value.into(), label: value.into(), description: description.into() }).collect(),
        "thinking" => {
            let levels = if thinking_levels.is_empty() {
                DEFAULT_THINKING
                    .iter()
                    .map(|level| (*level).to_string())
                    .collect()
            } else {
                thinking_levels.to_vec()
            };
            levels
                .into_iter()
                .map(|level| SlashItem {
                    value: level.clone(),
                    label: level,
                    description: String::new(),
                })
                .collect()
        }
        "model" => {
            if models.is_empty() || argument.trim() == "-" {
                return None;
            }
            return model_argument_palette(models, argument);
        }
        _ => return None,
    };
    if name == "login" && items.is_empty() {
        return None;
    }
    let filtered = fuzzy_filter(&items, argument);
    if filtered.is_empty() {
        return None;
    }
    Some(SlashPalette {
        items: filtered,
        index: 0,
        prefix: argument.to_string(),
        kind: Kind::Argument,
    })
}

fn command_item(name: &str, desc: &str, hint: &str) -> SlashItem {
    let description = if hint.is_empty() {
        desc.to_string()
    } else if desc.is_empty() {
        hint.to_string()
    } else {
        format!("{hint} — {desc}")
    };
    SlashItem {
        value: name.to_string(),
        label: name.to_string(),
        description,
    }
}

fn fuzzy_filter(items: &[SlashItem], query: &str) -> Vec<SlashItem> {
    fuzzy_filter_by(items, query, |item| {
        format!("{} {} {}", item.value, item.label, item.description)
    })
}

fn command_filter(items: &[SlashItem], query: &str) -> Vec<SlashItem> {
    let literal_skill = query.to_ascii_lowercase().starts_with("skill");
    if literal_skill { return fuzzy_filter_by(items, query, |item| item.value.clone()); }
    let mut matches = fuzzy_filter_by(items, query, |item| {
        if let Some(name) = item.value.strip_prefix("skill:") {
            return name.to_owned();
        }
        item.value.clone()
    });
    let matched: std::collections::HashSet<String> = matches.iter().map(|item| item.value.clone()).collect();
    matches.extend(fuzzy_filter_by(items, query, |item| item.value.clone()).into_iter().filter(|item| !matched.contains(&item.value)));
    matches
}

fn fuzzy_filter_by(
    items: &[SlashItem],
    query: &str,
    haystack: impl Fn(&SlashItem) -> String,
) -> Vec<SlashItem> {
    let tokens: Vec<String> = query
        .trim()
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return items.to_vec();
    }
    let mut scored: Vec<(i32, &SlashItem)> = Vec::new();
    for item in items {
        let text = haystack(item);
        let mut total = 0;
        let mut ok = true;
        for token in &tokens {
            if let Some(score) = fuzzy_score(token, &text) {
                total += score;
            } else {
                ok = false;
                break;
            }
        }
        if ok {
            scored.push((total, item));
        }
    }
    scored.sort_by(|(a_score, a_item), (b_score, b_item)| {
        a_score
            .cmp(b_score)
            .then_with(|| a_item.value.cmp(&b_item.value))
    });
    scored.into_iter().map(|(_, item)| item.clone()).collect()
}

pub(crate) fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    let query: Vec<char> = query.chars().collect();
    let text_lower: Vec<char> = text.to_ascii_lowercase().chars().collect();
    if query.is_empty() {
        return Some(0);
    }
    if query.len() > text_lower.len() {
        return None;
    }
    let mut query_index = 0;
    let mut score = 0_i32;
    let mut last_match = -1_i32;
    let mut consecutive = 0_i32;
    for (i, ch) in text_lower.iter().enumerate() {
        if query_index >= query.len() {
            break;
        }
        if *ch != query[query_index] {
            continue;
        }
        let at = i32::try_from(i).unwrap_or(i32::MAX);
        if last_match == at - 1 {
            consecutive += 1;
            score -= consecutive * 5;
        } else {
            consecutive = 0;
            if last_match >= 0 {
                score += (at - last_match - 1) * 2;
            }
        }
        let boundary = i == 0
            || matches!(
                text_lower.get(i.saturating_sub(1)),
                Some(' ' | '-' | '_' | '.' | '/' | ':')
            );
        if boundary {
            score -= 10;
        }
        score += at / 10;
        last_match = at;
        query_index += 1;
    }
    if query_index < query.len() {
        return None;
    }
    if query.iter().collect::<String>() == text_lower.iter().collect::<String>() {
        score -= 100;
    }
    Some(score)
}

