use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use lib_keybinding::{
    action_slot_id, empty_document, parse_document_str, resolve_keymap, ActionSpec, BindingEntry,
    ConcreteAtom, ConcreteStep, KeybindingDocumentV1, KeybindingPrefs, ModeEntry, PlatformId,
    ResolveOptions, ResolvedKeymap, RuleTarget, StampedValue, SurfaceId, CORE_ACTIONS,
    DEFAULT_LEADER, DEFAULT_LEADER_TIMEOUT_MS, KEYBINDING_SCHEMA_V1,
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) type Combo = (KeyCode, KeyModifiers);

pub(crate) const ACTIONS: &[(&str, &[&str])] = &[
    ("toggle_sidebar", &["b"]),
    ("focus_sidebar", &["w"]),
    ("focus_machines", &["s"]),
    ("new", &["n"]),
    ("menu", &["m"]),
    ("help", &["?"]),
    ("previous_session", &["up", "p"]),
    ("next_session", &["down"]),
    ("session_number", &["1-9"]),
    ("last_session", &["left", "l"]),
    ("open_notification_target", &["o", "tab"]),
    ("copy_mode", &["["]),
    ("edit_scrollback", &["e"]),
    ("reopen_closed", &["t"]),
    ("split_right", &["r"]),
    ("split_down", &["d"]),
    #[cfg(feature = "work-model")]
    ("edit_layout", &["g"]),
];

pub(crate) const ROWS: &[(&str, &[&str])] = &[
    ("b", &["toggle_sidebar"]),
    ("w", &["focus_sidebar"]),
    ("s", &["focus_machines"]),
    ("n", &["new"]),
    ("m", &["menu"]),
    ("?", &["help"]),
    ("↑ p / ↓", &["previous_session", "next_session"]),
    ("1-9", &["session_number"]),
    ("← l", &["last_session"]),
    ("o Tab", &["open_notification_target"]),
    ("[", &["copy_mode"]),
    ("e", &["edit_scrollback"]),
    ("t", &["reopen_closed"]),
    ("r", &["split_right"]),
    ("d", &["split_down"]),
    #[cfg(feature = "work-model")]
    ("g", &["edit_layout"]),
];

pub(crate) fn combo(key: KeyEvent) -> Combo {
    let modifiers = key.modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
    match key.code {
        KeyCode::Char(ch) => {
            let ch = if modifiers.contains(KeyModifiers::CONTROL) { ch.to_ascii_lowercase() } else { ch };
            (KeyCode::Char(ch), modifiers - KeyModifiers::SHIFT)
        }
        KeyCode::BackTab => (KeyCode::BackTab, KeyModifiers::NONE),
        code => (code, modifiers),
    }
}

pub(crate) fn parse(text: &str) -> Option<Vec<Combo>> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (modifiers, key) = if text == "+" {
        ("", "+")
    } else {
        match text.rsplit_once('+') {
            Some((mods, "")) => (mods.strip_suffix('+')?, "+"),
            Some((mods, key)) => (mods, key),
            None => ("", text),
        }
    };
    let mut held = KeyModifiers::NONE;
    for word in modifiers.split('+').filter(|word| !word.is_empty()) {
        held |= match word.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => KeyModifiers::CONTROL,
            "alt" | "option" | "meta" => KeyModifiers::ALT,
            "shift" => KeyModifiers::SHIFT,
            _ => return None,
        };
    }
    if key == "1-9" {
        return Some(('1'..='9').map(|digit| combo(KeyEvent::new(KeyCode::Char(digit), held))).collect());
    }
    let code = match key.to_ascii_lowercase().as_str() {
        "up" | "↑" => KeyCode::Up,
        "down" | "↓" => KeyCode::Down,
        "left" | "←" => KeyCode::Left,
        "right" | "→" => KeyCode::Right,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "enter" | "return" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "space" => KeyCode::Char(' '),
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        name => {
            if let Some(number @ 1..=12) = name.strip_prefix('f').and_then(|number| number.parse::<u8>().ok()) {
                KeyCode::F(number)
            } else {
                let mut chars = key.chars();
                let ch = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                if held.contains(KeyModifiers::SHIFT) && ch.is_ascii_lowercase() {
                    KeyCode::Char(ch.to_ascii_uppercase())
                } else {
                    KeyCode::Char(ch)
                }
            }
        }
    };
    let code = if code == KeyCode::Tab && held.contains(KeyModifiers::SHIFT) { KeyCode::BackTab } else { code };
    Some(vec![combo(KeyEvent::new(code, held))])
}

pub(crate) fn spell(key: Combo) -> String {
    let (code, modifiers) = key;
    let mut parts: Vec<String> = Vec::new();
    for (modifier, name) in [
        (KeyModifiers::CONTROL, "ctrl"),
        (KeyModifiers::ALT, "alt"),
        (KeyModifiers::SHIFT, "shift"),
    ] {
        if modifiers.contains(modifier) {
            parts.push(name.to_owned());
        }
    }
    parts.push(match code {
        KeyCode::Up => "↑".to_owned(),
        KeyCode::Down => "↓".to_owned(),
        KeyCode::Left => "←".to_owned(),
        KeyCode::Right => "→".to_owned(),
        KeyCode::Tab => "Tab".to_owned(),
        KeyCode::BackTab => "shift+Tab".to_owned(),
        KeyCode::Enter => "Enter".to_owned(),
        KeyCode::Esc => "Esc".to_owned(),
        KeyCode::Char(' ') => "Space".to_owned(),
        KeyCode::Char(ch) => ch.to_string(),
        KeyCode::Backspace => "Backspace".to_owned(),
        KeyCode::Delete => "Delete".to_owned(),
        KeyCode::Insert => "Insert".to_owned(),
        KeyCode::Home => "Home".to_owned(),
        KeyCode::End => "End".to_owned(),
        KeyCode::PageUp => "PgUp".to_owned(),
        KeyCode::PageDown => "PgDn".to_owned(),
        KeyCode::F(number) => format!("F{number}"),
        other => format!("{other:?}"),
    });
    parts.join("+")
}

pub(crate) const UNBOUND: &str = "unbound";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandKind {
    Shell,
    Pane,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Command {
    pub(crate) key: Combo,
    pub(crate) run: String,
    pub(crate) kind: CommandKind,
    pub(crate) description: Option<String>,
}

impl Command {
    pub(crate) fn label(&self) -> &str {
        self.description.as_deref().unwrap_or(&self.run)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Keys {
    bound: Vec<(Combo, &'static str)>,
    configured: Vec<&'static str>,
    commands: Vec<Command>,
    diagnostics: Vec<String>,
}

impl Keys {
    pub(crate) fn resolve(table: Option<&Value>, reserved: impl Fn(Combo) -> bool) -> Self {
        let mut keys = Self::default();
        let Some(table) = table else {
            return keys;
        };
        let Some(table) = table.as_object() else {
            keys.diagnostics.push("keys: not a table of action names; the defaults stand".to_owned());
            return keys;
        };
        for name in table.keys() {
            if name != "command" && name != "composer" && !ACTIONS.iter().any(|(action, _)| action == name)
                && crate::composer_keys::setting_action(name).is_none() {
                let known: Vec<&str> = ACTIONS.iter().map(|(action, _)| *action).collect();
                keys.diagnostics.push(format!("keys.{name}: no such action ({})", known.join(", ")));
            }
        }
        for (action, _) in ACTIONS {
            let Some(value) = table.get(*action) else {
                continue;
            };
            keys.configured.push(action);
            let texts: Vec<&str> = match value {
                Value::String(text) if text.trim().is_empty() => Vec::new(),
                Value::String(text) => vec![text.as_str()],
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                _ => {
                    keys.diagnostics.push(format!("keys.{action}: a key or a list of keys; it is unbound"));
                    continue;
                }
            };
            for text in texts {
                let Some(combos) = parse(text) else {
                    keys.diagnostics.push(format!("keys.{action} = {text:?}: no key this painter reads"));
                    continue;
                };
                for combo in combos {
                    let esc = combo.0 == KeyCode::Esc;
                    let interrupt = combo.1 == KeyModifiers::CONTROL && matches!(combo.0, KeyCode::Char('c' | 'd'));
                    if esc || interrupt || reserved(combo) {
                        keys.diagnostics.push(format!("keys.{action} = {:?}: the leader's own key; not taken", spell(combo)));
                        continue;
                    }
                    if let Some((_, first)) = keys.bound.iter().find(|(bound, _)| *bound == combo) {
                        keys.diagnostics.push(format!("{}: kept {first}, disabled {action}", spell(combo)));
                        continue;
                    }
                    keys.bound.push((combo, action));
                }
            }
        }
        if let Some(list) = table.get("command") {
            keys.read_commands(list, &reserved);
        }
        keys
    }

    fn read_commands(&mut self, list: &Value, reserved: &impl Fn(Combo) -> bool) {
        let Some(list) = list.as_array() else {
            self.diagnostics.push("keys.command: a list of commands; none is kept".to_owned());
            return;
        };
        let mut from: Vec<usize> = Vec::new();
        for (index, entry) in list.iter().enumerate() {
            let field = format!("keys.command[{index}]");
            let Some(entry) = entry.as_object() else {
                self.diagnostics.push(format!("{field}: not a command; not kept"));
                continue;
            };
            let command = entry.get("command").and_then(Value::as_str).map_or("", str::trim);
            if command.is_empty() {
                self.diagnostics.push(format!("{field}.command: nothing to run; not kept"));
                continue;
            }
            let kind = match entry.get("type").and_then(Value::as_str).unwrap_or("shell") {
                "shell" => CommandKind::Shell,
                "pane" | "popup" => CommandKind::Pane,
                "plugin_action" => {
                    self.diagnostics.push(format!("{field}.type: this painter has no plugins; not kept"));
                    continue;
                }
                other => {
                    self.diagnostics.push(format!("{field}.type = {other:?}: shell, pane or popup; not kept"));
                    continue;
                }
            };
            let Some(text) = entry.get("key").and_then(Value::as_str) else {
                self.diagnostics.push(format!("{field}.key: no key; not kept"));
                continue;
            };
            let Some(combo) = parse(text).filter(|combos| combos.len() == 1).map(|combos| combos[0]) else {
                self.diagnostics.push(format!("{field}.key = {text:?}: no key this painter reads"));
                continue;
            };
            let esc = combo.0 == KeyCode::Esc;
            let interrupt = combo.1 == KeyModifiers::CONTROL && matches!(combo.0, KeyCode::Char('c' | 'd'));
            if esc || interrupt || reserved(combo) {
                self.diagnostics.push(format!("{field}.key = {:?}: the leader's own key; not taken", spell(combo)));
                continue;
            }
            if let Some((_, first)) = self.bound.iter().find(|(bound, _)| *bound == combo) {
                self.diagnostics.push(format!("{}: kept {first}, disabled {field}.key", spell(combo)));
                continue;
            }
            if let Some(first) = self.commands.iter().position(|kept| kept.key == combo) {
                self.diagnostics.push(format!("{}: kept keys.command[{}], disabled {field}.key", spell(combo), from[first]));
                continue;
            }
            let description = entry.get("description").and_then(Value::as_str).map(str::trim).filter(|said| !said.is_empty());
            self.commands.push(Command { key: combo, run: command.to_owned(), kind, description: description.map(str::to_owned) });
            from.push(index);
        }
    }

    pub(crate) fn configured(&self, action: &str) -> bool {
        self.configured.contains(&action)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct KeybindingsLayerInfo {
    pub layer: String,
    pub path: String,
    pub present: bool,
    pub entry_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct KeybindingsReport {
    pub schema: String,
    pub leader: String,
    pub preset: String,
    pub binding_count: usize,
    pub mode_count: usize,
    pub command_count: usize,
    pub layers: Vec<KeybindingsLayerInfo>,
    pub diagnostics: Vec<String>,
}

pub(crate) fn legacy_to_canonical(action: &str) -> Option<(&'static str, Option<(&'static str, &'static str)>)> {
    Some(match action {
        "toggle_sidebar" => ("sidebar.toggle_left", None),
        "focus_sidebar" => ("sidebar.focus_left", None),
        "focus_machines" => ("sidebar.focus_search", None),
        "new" => ("session.new", None),
        "menu" => ("palette.open", None),
        "help" => ("help.open_shortcuts", None),
        "previous_session" => ("session.prev", None),
        "next_session" => ("session.next", None),
        "session_number" => ("session.index", None),
        "last_session" => ("session.last", None),
        "open_notification_target" => ("session.next_attention", None),
        "copy_mode" => ("terminal.copy_mode", None),
        "edit_scrollback" => ("terminal.edit_scrollback", None),
        "reopen_closed" => ("session.reopen", None),
        "split_right" => ("pane.split", Some(("direction", "h"))),
        "split_down" => ("pane.split", Some(("direction", "v"))),
        "edit_layout" => ("layout.edit_work", None),
        _ => return None,
    })
}

fn make_tui_entry(
    action: &str,
    key: &str,
    slot: usize,
    args: Option<Map<String, Value>>,
    when: Option<&str>,
) -> (String, BindingEntry) {
    let target = RuleTarget {
        surface: Some("tui".to_owned()),
        platform: None,
        when: when.map(str::to_owned),
    };
    let id = action_slot_id(action, Some(&target), slot);
    let entry = BindingEntry {
        id: id.clone(),
        key: key.to_owned(),
        action: action.to_owned(),
        args,
        target: Some(target),
        updated_at_ms: None,
        actor: None,
        deleted: None,
        extra: BTreeMap::new(),
    };
    (id, entry)
}

fn kv_args(pairs: &[(&str, Value)]) -> Option<Map<String, Value>> {
    let mut map = Map::new();
    for (k, v) in pairs {
        map.insert((*k).to_owned(), v.clone());
    }
    Some(map)
}

pub(crate) fn tui_default_document() -> KeybindingDocumentV1 {
    let mut entries = BTreeMap::new();
    let rows: Vec<(String, BindingEntry)> = vec![
        make_tui_entry("view.toggle_tty_chat", "<leader>><leader>", 0, None, None),
        make_tui_entry("terminal.send_leader_literal", "<leader>>literal", 0, None, None),
        make_tui_entry("sidebar.toggle_left", "<leader>>b", 0, None, None),
        make_tui_entry("sidebar.focus_left", "<leader>>w", 0, None, None),
        make_tui_entry("sidebar.focus_search", "<leader>>s", 0, None, None),
        make_tui_entry("session.new", "<leader>>n", 0, None, None),
        make_tui_entry("palette.open", "<leader>>m", 0, None, None),
        make_tui_entry("help.open_shortcuts", "<leader>>?", 0, None, None),
        make_tui_entry("session.prev", "<leader>>arrowup", 0, None, None),
        make_tui_entry("session.prev", "<leader>>p", 1, None, None),
        make_tui_entry("session.next", "<leader>>arrowdown", 0, None, None),
        make_tui_entry("session.index", "<leader>>1-9", 0, None, None),
        make_tui_entry("session.last", "<leader>>arrowleft", 0, None, None),
        make_tui_entry("session.last", "<leader>>l", 1, None, None),
        make_tui_entry("session.next_attention", "<leader>>o", 0, None, None),
        make_tui_entry("session.next_attention", "<leader>>tab", 1, None, None),
        make_tui_entry("terminal.copy_mode", "<leader>>[", 0, None, None),
        make_tui_entry("terminal.edit_scrollback", "<leader>>e", 0, None, None),
        make_tui_entry("session.reopen", "<leader>>t", 0, None, None),
        make_tui_entry("pane.split", "<leader>>r", 0, kv_args(&[("direction", Value::String("h".to_owned()))]), None),
        make_tui_entry("pane.split", "<leader>>d", 1, kv_args(&[("direction", Value::String("v".to_owned()))]), None),
        #[cfg(feature = "work-model")]
        make_tui_entry("layout.edit_work", "<leader>>g", 0, None, None),
        make_tui_entry("mode.enter", "<leader>>R", 0, kv_args(&[("mode", Value::String("resize".to_owned()))]), None),
        make_tui_entry("pane.resize", "resize/h", 0, kv_args(&[("direction", Value::String("left".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/arrowleft", 1, kv_args(&[("direction", Value::String("left".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/l", 2, kv_args(&[("direction", Value::String("right".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/arrowright", 3, kv_args(&[("direction", Value::String("right".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/k", 4, kv_args(&[("direction", Value::String("up".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/arrowup", 5, kv_args(&[("direction", Value::String("up".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/j", 6, kv_args(&[("direction", Value::String("down".to_owned())), ("step", Value::from(2))]), None),
        make_tui_entry("pane.resize", "resize/arrowdown", 7, kv_args(&[("direction", Value::String("down".to_owned())), ("step", Value::from(2))]), None),
    ];
    for (id, entry) in rows {
        entries.insert(id, entry);
    }
    let mut modes = BTreeMap::new();
    modes.insert(
        "resize".to_owned(),
        ModeEntry {
            id: "resize".to_owned(),
            exclusive: true,
            one_shot: None,
            timeout_ms: Some(0),
            exit_keys: Some(vec!["escape".to_owned(), "enter".to_owned()]),
            label: Some("RESIZE".to_owned()),
            updated_at_ms: None,
            actor: None,
            deleted: None,
            extra: BTreeMap::new(),
        },
    );
    KeybindingDocumentV1 {
        schema: KEYBINDING_SCHEMA_V1.to_owned(),
        prefs: Some(KeybindingPrefs {
            leader: Some(StampedValue::plain(DEFAULT_LEADER.to_owned())),
            leader_timeout_ms: Some(StampedValue::plain(DEFAULT_LEADER_TIMEOUT_MS)),
            preset: Some(StampedValue::plain("monolex".to_owned())),
            extra: BTreeMap::new(),
        }),
        modes: Some(modes),
        entries,
        extra: BTreeMap::new(),
    }
}

pub(crate) fn legacy_combo_to_trigger_step(combo: Combo) -> String {
    let (code, modifiers) = combo;
    let mut parts: Vec<String> = Vec::new();
    if modifiers.contains(KeyModifiers::CONTROL) {
        parts.push("ctrl".to_owned());
    }
    if modifiers.contains(KeyModifiers::ALT) {
        parts.push("alt".to_owned());
    }
    if modifiers.contains(KeyModifiers::SHIFT) {
        parts.push("shift".to_owned());
    }
    let key = match code {
        KeyCode::Up => "arrowup".to_owned(),
        KeyCode::Down => "arrowdown".to_owned(),
        KeyCode::Left => "arrowleft".to_owned(),
        KeyCode::Right => "arrowright".to_owned(),
        KeyCode::Tab => "tab".to_owned(),
        KeyCode::BackTab => {
            if !modifiers.contains(KeyModifiers::SHIFT) {
                parts.push("shift".to_owned());
            }
            "tab".to_owned()
        }
        KeyCode::Enter => "enter".to_owned(),
        KeyCode::Esc => "escape".to_owned(),
        KeyCode::Char(' ') => "space".to_owned(),
        KeyCode::Char('+') => "plus".to_owned(),
        KeyCode::Char(ch) => ch.to_string(),
        KeyCode::Backspace => "backspace".to_owned(),
        KeyCode::Delete => "delete".to_owned(),
        KeyCode::Insert => "insert".to_owned(),
        KeyCode::Home => "home".to_owned(),
        KeyCode::End => "end".to_owned(),
        KeyCode::PageUp => "pageup".to_owned(),
        KeyCode::PageDown => "pagedown".to_owned(),
        KeyCode::F(n) => format!("f{n}"),
        other => format!("{other:?}").to_ascii_lowercase(),
    };
    parts.push(key);
    parts.join("+")
}

pub(crate) fn legacy_detach_to_leader(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("ctrl-]") || trimmed.eq_ignore_ascii_case("ctrl+]") {
        return "ctrl+]".to_owned();
    }
    if trimmed.eq_ignore_ascii_case("ctrl-\\") || trimmed.eq_ignore_ascii_case("ctrl+\\") {
        return "ctrl+\\".to_owned();
    }
    if let Some(rest) = trimmed.strip_prefix("ctrl-").or_else(|| trimmed.strip_prefix("Ctrl-")) {
        return format!("ctrl+{rest}");
    }
    trimmed.to_owned()
}

pub(crate) fn compile_legacy_settings_doc(
    explicit_detach: Option<&str>,
    table: Option<&Value>,
    reserved: impl Fn(Combo) -> bool,
) -> (KeybindingDocumentV1, Vec<Command>, Vec<String>) {
    let mut doc = empty_document();
    if let Some(detach) = explicit_detach {
        let leader = legacy_detach_to_leader(detach);
        if !leader.is_empty() {
            let preset = match leader.as_str() {
                "ctrl+\\" => "monolex",
                "ctrl+]" => "bracket",
                "ctrl+b" => "tmux",
                _ => "custom",
            };
            doc.prefs = Some(KeybindingPrefs {
                leader: Some(StampedValue {
                    value: leader,
                    updated_at_ms: None,
                    actor: Some("legacy".to_owned()),
                    extra: BTreeMap::new(),
                }),
                leader_timeout_ms: None,
                preset: Some(StampedValue {
                    value: preset.to_owned(),
                    updated_at_ms: None,
                    actor: Some("legacy".to_owned()),
                    extra: BTreeMap::new(),
                }),
                extra: BTreeMap::new(),
            });
        }
    }

    let keys = Keys::resolve(table, reserved);
    let defaults = tui_default_document();

    for (legacy_action, _) in ACTIONS {
        if !keys.configured(legacy_action) {
            continue;
        }
        let Some((canonical, arg_filter)) = legacy_to_canonical(legacy_action) else {
            continue;
        };
        for default_entry in defaults.entries.values() {
            if default_entry.action != canonical {
                continue;
            }
            if let Some((ak, av)) = arg_filter {
                let matches_arg = default_entry
                    .args
                    .as_ref()
                    .and_then(|m| m.get(ak))
                    .and_then(Value::as_str)
                    == Some(av);
                if !matches_arg {
                    continue;
                }
            }
            let unbind_id = format!("legacy-unbind:{}", default_entry.id);
            doc.entries.insert(
                unbind_id.clone(),
                BindingEntry {
                    id: unbind_id,
                    key: default_entry.key.clone(),
                    action: "unbind".to_owned(),
                    args: None,
                    target: default_entry.target.clone(),
                    updated_at_ms: None,
                    actor: Some("legacy".to_owned()),
                    deleted: None,
                    extra: BTreeMap::new(),
                },
            );
        }

        let bound_combos: Vec<Combo> = keys
            .bound
            .iter()
            .filter(|(_, act)| act == legacy_action)
            .map(|(c, _)| *c)
            .collect();
        let mut slot = 0usize;
        let mut emitted_digit_mods: Vec<KeyModifiers> = Vec::new();
        for c in bound_combos {
            let trigger_step = if *legacy_action == "session_number" && matches!(c.0, KeyCode::Char('1'..='9')) {
                if emitted_digit_mods.contains(&c.1) {
                    continue;
                }
                emitted_digit_mods.push(c.1);
                let prefix = legacy_combo_to_trigger_step((KeyCode::Char('1'), c.1));
                prefix.strip_suffix('1').map_or_else(|| "1-9".to_owned(), |p| format!("{p}1-9"))
            } else {
                legacy_combo_to_trigger_step(c)
            };
            let id = format!("legacy:{legacy_action}:{slot}");
            slot += 1;
            let args = arg_filter.and_then(|(ak, av)| kv_args(&[(ak, Value::String(av.to_owned()))]));
            doc.entries.insert(
                id.clone(),
                BindingEntry {
                    id,
                    key: format!("<leader>>{trigger_step}"),
                    action: canonical.to_owned(),
                    args,
                    target: Some(RuleTarget {
                        surface: Some("tui".to_owned()),
                        platform: None,
                        when: None,
                    }),
                    updated_at_ms: None,
                    actor: Some("legacy".to_owned()),
                    deleted: None,
                    extra: BTreeMap::new(),
                },
            );
        }
    }

    for (index, cmd) in keys.commands.iter().enumerate() {
        let step = legacy_combo_to_trigger_step(cmd.key);
        let id = format!("legacy-command:{index}");
        let kind_str = match cmd.kind {
            CommandKind::Shell => "shell",
            CommandKind::Pane => "pane",
        };
        let mut args = Map::new();
        args.insert("index".to_owned(), Value::from(index as u64));
        args.insert("type".to_owned(), Value::String(kind_str.to_owned()));
        args.insert("command".to_owned(), Value::String(cmd.run.clone()));
        if let Some(desc) = &cmd.description {
            args.insert("description".to_owned(), Value::String(desc.clone()));
        }
        doc.entries.insert(
            id.clone(),
            BindingEntry {
                id,
                key: format!("<leader>>{step}"),
                action: "command.run".to_owned(),
                args: Some(args),
                target: Some(RuleTarget {
                    surface: Some("tui".to_owned()),
                    platform: None,
                    when: None,
                }),
                updated_at_ms: None,
                actor: Some("legacy".to_owned()),
                deleted: None,
                extra: BTreeMap::new(),
            },
        );
    }

    (doc, keys.commands, keys.diagnostics)
}

pub(crate) fn read_keybinding_file(path: &Path) -> (Option<KeybindingDocumentV1>, Vec<String>) {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return (None, Vec::new()),
        Err(err) => {
            return (
                None,
                vec![format!("{}: unreadable ({err})", path.display())],
            );
        }
    };
    if raw.trim().is_empty() {
        return (None, Vec::new());
    }
    if let Err(err) = serde_json::from_str::<Value>(&raw) {
        return (
            None,
            vec![format!("{}: invalid JSON ({err})", path.display())],
        );
    }
    (Some(parse_document_str(&raw)), Vec::new())
}

pub(crate) fn merge_local_docs(
    legacy_doc: KeybindingDocumentV1,
    file_doc: Option<KeybindingDocumentV1>,
) -> KeybindingDocumentV1 {
    let Some(file_doc) = file_doc else {
        return legacy_doc;
    };
    let mut merged = legacy_doc;
    if let Some(file_prefs) = file_doc.prefs {
        let mut prefs = merged.prefs.unwrap_or_default();
        if file_prefs.leader.is_some() {
            prefs.leader = file_prefs.leader;
        }
        if file_prefs.leader_timeout_ms.is_some() {
            prefs.leader_timeout_ms = file_prefs.leader_timeout_ms;
        }
        if file_prefs.preset.is_some() {
            prefs.preset = file_prefs.preset;
        }
        merged.prefs = Some(prefs);
    }
    if let Some(file_modes) = file_doc.modes {
        let modes = merged.modes.get_or_insert_with(BTreeMap::new);
        for (id, mode) in file_modes {
            modes.insert(id, mode);
        }
    }
    for (id, entry) in file_doc.entries {
        merged.entries.insert(id, entry);
    }
    merged
}

pub(crate) fn collect_commands_from_resolved(
    resolved: &ResolvedKeymap,
    legacy_commands: Vec<Command>,
) -> Vec<Command> {
    let mut out = legacy_commands;
    for binding in &resolved.bindings {
        if binding.action != "command.run" {
            continue;
        }
        let Some(args) = binding.args.as_ref() else {
            continue;
        };
        if args.get("index").and_then(Value::as_u64).is_some() {
            continue;
        }
        let run = args
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if run.is_empty() {
            continue;
        }
        let kind = match args.get("type").and_then(Value::as_str).unwrap_or("shell") {
            "pane" | "popup" => CommandKind::Pane,
            _ => CommandKind::Shell,
        };
        let description = args
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let key_combo = binding
            .steps
            .last()
            .and_then(concrete_step_to_combo)
            .unwrap_or((KeyCode::Char('?'), KeyModifiers::NONE));
        out.push(Command {
            key: key_combo,
            run: run.to_owned(),
            kind,
            description,
        });
    }
    out
}

pub(crate) fn concrete_step_to_combo(step: &ConcreteStep) -> Option<Combo> {
    let mut modifiers = KeyModifiers::NONE;
    if step.ctrl {
        modifiers |= KeyModifiers::CONTROL;
    }
    if step.alt {
        modifiers |= KeyModifiers::ALT;
    }
    if step.shift {
        modifiers |= KeyModifiers::SHIFT;
    }
    let code = match &step.atom {
        ConcreteAtom::Logical(k) => match k.as_str() {
            "arrowup" => KeyCode::Up,
            "arrowdown" => KeyCode::Down,
            "arrowleft" => KeyCode::Left,
            "arrowright" => KeyCode::Right,
            "tab" => {
                if step.shift {
                    modifiers.remove(KeyModifiers::SHIFT);
                    KeyCode::BackTab
                } else {
                    KeyCode::Tab
                }
            }
            "enter" => KeyCode::Enter,
            "escape" => KeyCode::Esc,
            "space" => KeyCode::Char(' '),
            "backspace" => KeyCode::Backspace,
            "delete" => KeyCode::Delete,
            "insert" => KeyCode::Insert,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" => KeyCode::PageUp,
            "pagedown" => KeyCode::PageDown,
            other => {
                if let Some(n) = other.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                    KeyCode::F(n)
                } else {
                    let mut chars = other.chars();
                    let ch = chars.next()?;
                    if chars.next().is_some() {
                        return None;
                    }
                    KeyCode::Char(ch)
                }
            }
        },
        ConcreteAtom::Physical(_) => return None,
    };
    Some((code, modifiers))
}

pub(crate) fn format_tui_step(step: &ConcreteStep) -> String {
    let mut parts: Vec<String> = Vec::new();
    if step.ctrl {
        parts.push("ctrl".to_owned());
    }
    if step.alt {
        parts.push("alt".to_owned());
    }
    if step.shift {
        parts.push("shift".to_owned());
    }
    if step.super_key {
        parts.push("super".to_owned());
    }
    let key = match &step.atom {
        ConcreteAtom::Physical(code) => format!("[{code}]"),
        ConcreteAtom::Logical(k) => match k.as_str() {
            "arrowup" => "↑".to_owned(),
            "arrowdown" => "↓".to_owned(),
            "arrowleft" => "←".to_owned(),
            "arrowright" => "→".to_owned(),
            "tab" => "Tab".to_owned(),
            "enter" => "Enter".to_owned(),
            "escape" => "Esc".to_owned(),
            "space" => "Space".to_owned(),
            "backspace" => "Backspace".to_owned(),
            "delete" => "Delete".to_owned(),
            "insert" => "Insert".to_owned(),
            "home" => "Home".to_owned(),
            "end" => "End".to_owned(),
            "pageup" => "PgUp".to_owned(),
            "pagedown" => "PgDn".to_owned(),
            other => {
                if let Some(n) = other.strip_prefix('f').and_then(|s| s.parse::<u8>().ok()) {
                    format!("F{n}")
                } else {
                    other.to_owned()
                }
            }
        },
    };
    parts.push(key);
    parts.join("+")
}

pub(crate) fn format_leader_label(step: &ConcreteStep) -> String {
    let mut parts: Vec<String> = Vec::new();
    if step.ctrl {
        parts.push("ctrl".to_owned());
    }
    if step.alt {
        parts.push("alt".to_owned());
    }
    if step.shift {
        parts.push("shift".to_owned());
    }
    if step.super_key {
        parts.push("super".to_owned());
    }
    let key = match &step.atom {
        ConcreteAtom::Logical(k) => k.clone(),
        ConcreteAtom::Physical(code) => format!("[{code}]"),
    };
    parts.push(key);
    parts.join("+")
}

pub(crate) fn leader_literal_meta(step: &ConcreteStep) -> (char, u8, String) {
    if let ConcreteAtom::Logical(k) = &step.atom {
        let mut chars = k.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            let lower = ch.to_ascii_lowercase();
            let byte = match lower {
                '\\' => 0x1c,
                ']' => 0x1d,
                'a'..='z' => (lower as u8) - b'a' + 1,
                _ => 0x1c,
            };
            let mark = match lower {
                '\\' => "^\\".to_owned(),
                ']' => "^]".to_owned(),
                'a'..='z' => format!("^{}", lower.to_ascii_uppercase()),
                other => format!("^{other}"),
            };
            return (lower, byte, mark);
        }
    }
    ('\\', 0x1c, "^\\".to_owned())
}

pub(crate) fn resolve_tui_layers(
    explicit_detach: Option<&str>,
    legacy_keys_table: Option<&Value>,
    shared_path: Option<&PathBuf>,
    local_path: Option<&PathBuf>,
) -> (ResolvedKeymap, Vec<Command>, Vec<String>, Vec<KeybindingsLayerInfo>) {
    let defaults = tui_default_document();
    let (shared_doc, mut diagnostics) = match shared_path {
        Some(path) => read_keybinding_file(path),
        None => (None, Vec::new()),
    };
    let (local_file_doc, local_file_diags) = match local_path {
        Some(path) => read_keybinding_file(path),
        None => (None, Vec::new()),
    };
    diagnostics.extend(local_file_diags);

    let effective_leader_raw = local_file_doc
        .as_ref()
        .and_then(|d| d.prefs.as_ref())
        .and_then(|p| p.leader.as_ref())
        .map(|s| s.value.clone())
        .or_else(|| explicit_detach.map(legacy_detach_to_leader))
        .or_else(|| {
            shared_doc
                .as_ref()
                .and_then(|d| d.prefs.as_ref())
                .and_then(|p| p.leader.as_ref())
                .map(|s| s.value.clone())
        })
        .unwrap_or_else(|| DEFAULT_LEADER.to_owned());

    let reserved_leader_combo = parse(&effective_leader_raw)
        .and_then(|list| list.into_iter().next())
        .unwrap_or((KeyCode::Char('\\'), KeyModifiers::CONTROL));
    let reserved_literal = match reserved_leader_combo.0 {
        KeyCode::Char(ch) => Some(ch),
        _ => None,
    };

    let (legacy_doc, legacy_commands, legacy_diags) = compile_legacy_settings_doc(
        explicit_detach,
        legacy_keys_table,
        |c| {
            c == reserved_leader_combo
                || (reserved_leader_combo == (KeyCode::Char('\\'), KeyModifiers::CONTROL)
                    && c == (KeyCode::Char('4'), KeyModifiers::CONTROL))
                || (reserved_leader_combo == (KeyCode::Char(']'), KeyModifiers::CONTROL)
                    && c == (KeyCode::Char('5'), KeyModifiers::CONTROL))
                || reserved_literal.is_some_and(|lit| c == (KeyCode::Char(lit), KeyModifiers::NONE))
        },
    );
    diagnostics.extend(legacy_diags);

    let local_file_entries = local_file_doc.as_ref().map_or(0, |d| d.entries.len());
    let shared_entries = shared_doc.as_ref().map_or(0, |d| d.entries.len());
    let legacy_entries = legacy_doc.entries.len();

    let merged_local = merge_local_docs(legacy_doc, local_file_doc);
    let has_local = merged_local.prefs.is_some()
        || merged_local.modes.as_ref().is_some_and(|m| !m.is_empty())
        || !merged_local.entries.is_empty();

    let mut catalog: Vec<ActionSpec> = CORE_ACTIONS.to_vec();
    catalog.push(ActionSpec {
        id: "layout.edit_work",
        domain: "layout",
        title: "Edit Work layout",
        short_label: Some("layout"),
        surfaces: &[SurfaceId::Tui],
        local_only: false,
        repeatable: None,
        default_when: "global",
    });
    catalog.push(ActionSpec {
        id: "session.reopen",
        domain: "session",
        title: "Reopen the last closed session",
        short_label: Some("reopen"),
        surfaces: &[SurfaceId::Tui],
        local_only: false,
        repeatable: None,
        default_when: "global",
    });

    let resolved = resolve_keymap(ResolveOptions {
        surface: SurfaceId::Tui,
        platform: PlatformId::current(),
        defaults: &defaults,
        shared: shared_doc.as_ref(),
        local: has_local.then_some(&merged_local),
        catalog: Some(&catalog),
    });

    for diag in &resolved.diagnostics {
        diagnostics.push(diag.message.clone());
    }

    let commands = collect_commands_from_resolved(&resolved, legacy_commands);

    let mut layers = vec![KeybindingsLayerInfo {
        layer: "defaults".to_owned(),
        path: "built-in".to_owned(),
        present: true,
        entry_count: defaults.entries.len(),
    }];
    if let Some(path) = shared_path {
        layers.push(KeybindingsLayerInfo {
            layer: "shared".to_owned(),
            path: path.display().to_string(),
            present: path.exists(),
            entry_count: shared_entries,
        });
    }
    if let Some(path) = local_path {
        layers.push(KeybindingsLayerInfo {
            layer: "local".to_owned(),
            path: path.display().to_string(),
            present: path.exists(),
            entry_count: local_file_entries,
        });
    }
    layers.push(KeybindingsLayerInfo {
        layer: "legacy-settings".to_owned(),
        path: "settings.json".to_owned(),
        present: legacy_keys_table.is_some() || explicit_detach.is_some(),
        entry_count: legacy_entries,
    });

    (resolved, commands, diagnostics, layers)
}

