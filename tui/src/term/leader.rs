use crate::keymap::{
    format_leader_label, format_tui_step, leader_literal_meta, legacy_to_canonical,
    resolve_tui_layers, Command, KeybindingsLayerInfo, UNBOUND,
};
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};
use lib_keybinding::{
    event_matches_step, project_mode_hints, ConcreteAtom, EvalContext,
    KeymapMachine, MachineDecision, NormalizedKeyEvent, PlatformId, ResolvedKeymap, SwallowReason,
};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Chord {
    #[cfg(feature = "work-model")]
    EditLayout,
    Fold,
    Focus,
    Source,
    New,
    Menu,
    Help,
    Native,
    Literal,
    Session(SessionStep),
    CopyMode,
    EditHistory,
    ReopenClosed,
    SplitRight,
    SplitDown,
    ResizeSidebar(isize),
    SendText(String),
    Command(usize),
    Cancel,
    Unknown(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionStep {
    Previous,
    Next,
    Number(u8),
    Last,
    Attention,
}

pub(crate) struct ChordDoc {
    pub(crate) keys: &'static str,
    pub(crate) what: &'static str,
}

pub(crate) const LEADER_WORD: &str = "leader";
pub(crate) const LITERAL_WORD: &str = "literal";

pub(crate) const CHORDS: &[ChordDoc] = &[
    ChordDoc { keys: "b", what: "fold or unfold the sidebar" },
    ChordDoc { keys: "w", what: "focus the sidebar" },
    ChordDoc { keys: "s", what: "the sidebar's machines: the current source" },
    ChordDoc { keys: "n", what: "New: start a terminal or a runtime" },
    ChordDoc { keys: "m", what: "the menu" },
    ChordDoc { keys: "?", what: "help" },
    ChordDoc { keys: "↑ p / ↓", what: "previous / next session" },
    ChordDoc { keys: "1-9", what: "session by number" },
    ChordDoc { keys: "← l", what: "the session on screen before" },
    ChordDoc { keys: "o Tab", what: "the next session that needs you" },
    ChordDoc { keys: "[", what: "copy mode over the TTY" },
    ChordDoc { keys: "e", what: "the TTY's history in $EDITOR" },
    ChordDoc { keys: "t", what: "reopen the last closed session" },
    ChordDoc { keys: "r", what: "split the terminal right" },
    ChordDoc { keys: "d", what: "split the terminal down" },
    ChordDoc { keys: "R", what: "resize sidebar mode (h/l, Esc exit)" },
    #[cfg(feature = "work-model")]
    ChordDoc { keys: "g", what: "edit the Work layout" },
    ChordDoc { keys: LITERAL_WORD, what: "send the leader key itself to the TTY" },
    ChordDoc { keys: LEADER_WORD, what: "TTY ⇄ Chat (the view button)" },
    ChordDoc { keys: "Esc", what: "cancel" },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Passthrough,
    Armed,
    Chord(Chord),
}

pub(crate) struct Leader {
    machine: KeymapMachine,
    commands: Vec<Command>,
    diagnostics: Vec<String>,
    layers: Vec<KeybindingsLayerInfo>,
    label: String,
    mark: String,
    byte: u8,
    literal_char: char,
    pointer_armed: bool,
    pointer_armed_ms: u64,
    epoch: Instant,
}

impl fmt::Debug for Leader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Leader")
            .field("label", &self.label)
            .field("armed", &self.armed())
            .finish()
    }
}

impl Default for Leader {
    fn default() -> Self {
        Self::from_layers(None, None, None, None)
    }
}

impl Leader {
    pub(crate) fn from_layers(
        explicit_detach: Option<&str>,
        legacy_keys_table: Option<&Value>,
        shared_path: Option<&PathBuf>,
        local_path: Option<&PathBuf>,
    ) -> Self {
        let (resolved, commands, diagnostics, layers) =
            resolve_tui_layers(explicit_detach, legacy_keys_table, shared_path, local_path);
        let label = format_leader_label(&resolved.leader);
        let (literal_char, byte, mark) = leader_literal_meta(&resolved.leader);
        Self {
            machine: KeymapMachine::new(resolved),
            commands,
            diagnostics,
            layers,
            label,
            mark,
            byte,
            literal_char,
            pointer_armed: false,
            pointer_armed_ms: 0,
            epoch: Instant::now(),
        }
    }

    pub(crate) fn resolved(&self) -> &ResolvedKeymap {
        self.machine.resolved()
    }

    pub(crate) fn layers(&self) -> &[KeybindingsLayerInfo] {
        &self.layers
    }

    pub(crate) fn key_diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub(crate) fn key_of(&self, action: &str) -> Option<String> {
        self.action_step_labels(action).into_iter().next()
    }

    pub(crate) fn action_on(&mut self, key: &str) -> Option<&'static str> {
        let leader = *crate::keymap::parse(&self.label)?.first()?;
        let pressed = *crate::keymap::parse(key)?.first()?;
        let now = Instant::now();
        self.cancel();
        let armed = matches!(self.press(KeyEvent::new(leader.0, leader.1), now), Verdict::Armed);
        let verdict = if armed { self.press(KeyEvent::new(pressed.0, pressed.1), now) } else { Verdict::Passthrough };
        self.cancel();
        let Verdict::Chord(chord) = verdict else { return None };
        crate::keymap::ACTIONS.iter().map(|(action, _)| *action).find(|action| {
            legacy_to_canonical(action).and_then(|(canonical, filter)| {
                let args = filter.map(|(name, value)| Map::from_iter([(name.to_owned(), Value::from(value))]));
                self.dispatch_to_chord(canonical, args.as_ref())
            }) == Some(chord.clone())
        })
    }

    fn action_step_labels(&self, legacy_action: &str) -> Vec<String> {
        let Some((canonical, arg_filter)) = legacy_to_canonical(legacy_action) else {
            return Vec::new();
        };
        let resolved = self.machine.resolved();
        let mut out = Vec::new();
        let mut digit_prefixes: Vec<String> = Vec::new();
        for binding in &resolved.bindings {
            if binding.mode.is_some() || binding.action != canonical {
                continue;
            }
            if let Some((ak, av)) = arg_filter {
                let matches = binding
                    .args
                    .as_ref()
                    .and_then(|m| m.get(ak))
                    .and_then(Value::as_str)
                    == Some(av);
                if !matches {
                    continue;
                }
            }
            let text = if binding.steps.len() == 2 && binding.steps[0] == resolved.leader {
                let step = &binding.steps[1];
                if canonical == "session.index" {
                    if let ConcreteAtom::Logical(k) = &step.atom {
                        if k.len() == 1 && matches!(k.as_bytes()[0], b'1'..=b'9') {
                            let base = format_tui_step(step);
                            let prefix = base.strip_suffix(k.as_str()).unwrap_or("").to_owned();
                            if !digit_prefixes.contains(&prefix) {
                                digit_prefixes.push(prefix.clone());
                                out.push(format!("{prefix}1-9"));
                            }
                            continue;
                        }
                    }
                }
                format_tui_step(step)
            } else {
                binding
                    .steps
                    .iter()
                    .map(format_tui_step)
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            if !out.contains(&text) {
                out.push(text);
            }
        }
        out
    }

    fn mode_entry_labels(&self, mode_id: &str) -> Vec<String> {
        let resolved = self.machine.resolved();
        let mut out = Vec::new();
        for binding in &resolved.bindings {
            if binding.mode.is_some() || binding.action != "mode.enter" {
                continue;
            }
            let matches = binding
                .args
                .as_ref()
                .and_then(|m| m.get("mode"))
                .and_then(Value::as_str)
                == Some(mode_id);
            if !matches {
                continue;
            }
            let text = if binding.steps.len() == 2 && binding.steps[0] == resolved.leader {
                format_tui_step(&binding.steps[1])
            } else {
                binding
                    .steps
                    .iter()
                    .map(format_tui_step)
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            if !out.contains(&text) {
                out.push(text);
            }
        }
        out
    }

    fn now_ms(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.epoch).as_millis() as u64
    }

    fn normalize_key(&self, key: KeyEvent, apply_jamo: bool) -> NormalizedKeyEvent {
        let mut key = if apply_jamo { chord_event(key) } else { key };
        let leader = &self.machine.resolved().leader;
        if leader.ctrl && !leader.alt && !leader.shift && !leader.super_key {
            if let ConcreteAtom::Logical(k) = &leader.atom {
                if k == "\\"
                    && key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('4')
                {
                    key.code = KeyCode::Char('\\');
                } else if k == "]"
                    && key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('5')
                {
                    key.code = KeyCode::Char(']');
                }
            }
        }
        NormalizedKeyEvent::from_terminal(key)
    }

    fn synthetic_leader_event(&self) -> NormalizedKeyEvent {
        let step = &self.machine.resolved().leader;
        let key = match &step.atom {
            ConcreteAtom::Logical(k) => match k.as_str() {
                "arrowup" => "ArrowUp".to_owned(),
                "arrowdown" => "ArrowDown".to_owned(),
                "arrowleft" => "ArrowLeft".to_owned(),
                "arrowright" => "ArrowRight".to_owned(),
                "enter" => "Enter".to_owned(),
                "escape" => "Escape".to_owned(),
                "tab" => "Tab".to_owned(),
                "space" => " ".to_owned(),
                other => other.to_owned(),
            },
            ConcreteAtom::Physical(_) => String::new(),
        };
        let code = match &step.atom {
            ConcreteAtom::Physical(c) => Some(c.clone()),
            _ => None,
        };
        NormalizedKeyEvent {
            key,
            code,
            ctrl: step.ctrl,
            alt: step.alt,
            shift: step.shift,
            super_key: step.super_key,
            repeat: false,
            is_composing: false,
        }
    }

    fn dispatch_to_chord(&self, action: &str, args: Option<&Map<String, Value>>) -> Option<Chord> {
        Some(match action {
            "view.toggle_tty_chat" => Chord::Native,
            "terminal.send_leader_literal" => Chord::Literal,
            "terminal.send_text" => {
                let text = args?.get("text")?.as_str()?;
                Chord::SendText(text.to_owned())
            }
            "sidebar.toggle_left" => Chord::Fold,
            "sidebar.focus_left" => Chord::Focus,
            "sidebar.focus_search" => Chord::Source,
            "session.new" => Chord::New,
            "palette.open" => Chord::Menu,
            "help.open_shortcuts" => Chord::Help,
            "session.prev" => Chord::Session(SessionStep::Previous),
            "session.next" => Chord::Session(SessionStep::Next),
            "session.index" => {
                let idx = args?.get("index")?.as_u64()? as u8;
                Chord::Session(SessionStep::Number(idx))
            }
            "session.last" => Chord::Session(SessionStep::Last),
            "session.next_attention" => Chord::Session(SessionStep::Attention),
            "terminal.copy_mode" => Chord::CopyMode,
            "terminal.edit_scrollback" => Chord::EditHistory,
            "session.reopen" => Chord::ReopenClosed,
            "pane.split" => {
                let dir = args
                    .and_then(|m| m.get("direction"))
                    .and_then(Value::as_str)
                    .unwrap_or("h");
                if dir == "v" {
                    Chord::SplitDown
                } else {
                    Chord::SplitRight
                }
            }
            "pane.resize" | "sidebar.resize" => {
                let dir = args
                    .and_then(|m| m.get("direction"))
                    .and_then(Value::as_str)
                    .unwrap_or("right");
                let step = args
                    .and_then(|m| m.get("step"))
                    .and_then(Value::as_i64)
                    .unwrap_or(2)
                    .clamp(1, 10) as isize;
                let delta = match dir {
                    "left" | "up" => -step,
                    _ => step,
                };
                Chord::ResizeSidebar(delta)
            }
            #[cfg(feature = "work-model")]
            "layout.edit_work" => Chord::EditLayout,
            "command.run" => {
                if let Some(index) = args.and_then(|m| m.get("index")).and_then(Value::as_u64) {
                    Chord::Command(index as usize)
                } else if let Some(cmd_str) = args.and_then(|m| m.get("command")).and_then(Value::as_str) {
                    let pos = self.commands.iter().position(|c| c.run == cmd_str)?;
                    Chord::Command(pos)
                } else {
                    return None;
                }
            }
            _ => return None,
        })
    }

    pub(crate) fn press(&mut self, key: KeyEvent, now: Instant) -> Verdict {
        let was_pointer = std::mem::take(&mut self.pointer_armed);
        let now_ms = if was_pointer {
            self.pointer_armed_ms
        } else {
            self.now_ms(now)
        };
        let engaged = self.machine.is_pending() || self.machine.active_mode().is_some();
        let typed = key;
        let normalized = self.normalize_key(key, engaged);
        let mut contexts = HashSet::new();
        contexts.insert("global".to_owned());
        contexts.insert("terminal".to_owned());
        let performable = |_: &str, _: Option<&Map<String, Value>>| true;
        let ctx = EvalContext {
            active_contexts: &contexts,
            is_performable: &performable,
        };
        match self.machine.feed(&normalized, now_ms, &ctx) {
            MachineDecision::Passthrough => Verdict::Passthrough,
            MachineDecision::Pending { .. } => Verdict::Armed,
            MachineDecision::Swallow { reason, .. } => match reason {
                SwallowReason::Cancel => Verdict::Chord(Chord::Cancel),
                SwallowReason::UnknownChord => Verdict::Chord(Chord::Unknown(name(typed))),
                SwallowReason::ModeExclusive
                | SwallowReason::ModeBlocked
                | SwallowReason::Ignore => Verdict::Armed,
            },
            MachineDecision::Dispatch { action, args, .. } => {
                if matches!(action.as_str(), "mode.enter" | "mode.exit" | "mode.exit_all") {
                    return Verdict::Armed;
                }
                match self.dispatch_to_chord(&action, args.as_ref()) {
                    Some(chord) => Verdict::Chord(chord),
                    None => Verdict::Chord(Chord::Cancel),
                }
            }
        }
    }

    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        if self.pointer_armed {
            return false;
        }
        let now_ms = self.now_ms(now);
        self.machine.expire(now_ms)
    }

    pub(crate) fn armed(&self) -> bool {
        self.machine.is_pending() || self.machine.active_mode().is_some()
    }

    pub(crate) fn active_mode_hint(&self) -> Option<String> {
        if self.machine.is_pending() {
            return None;
        }
        let mode = self.machine.active_mode()?;
        let hints = project_mode_hints(self.machine.resolved(), &mode.id, PlatformId::current());
        let keys = hints
            .iter()
            .take(4)
            .map(|h| h.key.as_str())
            .collect::<Vec<_>>()
            .join("/");
        let key_part = if keys.is_empty() { "h/l" } else { &keys };
        Some(format!(" {} · {key_part} resize · esc exit", mode.label))
    }

    pub(crate) fn arm_from_pointer(&mut self, now: Instant) {
        self.machine.reset();
        let now_ms = self.now_ms(now);
        let ev = self.synthetic_leader_event();
        let mut contexts = HashSet::new();
        contexts.insert("global".to_owned());
        contexts.insert("terminal".to_owned());
        let performable = |_: &str, _: Option<&Map<String, Value>>| true;
        let ctx = EvalContext {
            active_contexts: &contexts,
            is_performable: &performable,
        };
        let _ = self.machine.feed(&ev, now_ms, &ctx);
        self.pointer_armed = true;
        self.pointer_armed_ms = now_ms;
    }

    pub(crate) fn pointer_armed(&self) -> bool {
        self.pointer_armed && self.armed()
    }

    pub(crate) fn cancel(&mut self) {
        self.machine.reset();
        self.pointer_armed = false;
    }

    pub(crate) fn prefix_matches(&self, key: KeyEvent) -> bool {
        let ev = self.normalize_key(key, false);
        event_matches_step(&ev, &self.machine.resolved().leader)
    }

    pub(crate) fn spell(&self, keys: &str) -> String {
        keys.split(' ')
            .map(|word| match word {
                LEADER_WORD => self.label(),
                LITERAL_WORD => match self.literal_char {
                    '\\' => "\\ ₩",
                    _ => self.literal_str_fallback(),
                },
                word => word,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn literal_str_fallback(&self) -> &str {
        if let ConcreteAtom::Logical(k) = &self.machine.resolved().leader.atom {
            return k.as_str();
        }
        "\\"
    }

    pub(crate) fn chords(&self) -> Vec<(String, &'static str)> {
        CHORDS
            .iter()
            .map(|doc| (format!("{} {}", self.label(), self.row_keys(doc)), doc.what))
            .collect()
    }

    pub(crate) fn commands(&self) -> Vec<(String, String)> {
        self.commands
            .iter()
            .map(|command| {
                let place = match command.kind {
                    crate::keymap::CommandKind::Shell => "in the background",
                    crate::keymap::CommandKind::Pane => "in a new terminal",
                };
                (
                    format!("{} {}", self.label(), crate::keymap::spell(command.key)),
                    format!("{} ({place})", command.label()),
                )
            })
            .collect()
    }

    pub(crate) fn command(&self, index: usize) -> Option<&Command> {
        self.commands.get(index)
    }

    pub(crate) fn chord_keys(&self) -> String {
        CHORDS
            .iter()
            .map(|doc| self.row_keys(doc))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn row_keys(&self, doc: &ChordDoc) -> String {
        if doc.keys == "R" {
            let labels = self.mode_entry_labels("resize");
            return if labels.is_empty() {
                UNBOUND.to_owned()
            } else {
                labels.join(" ")
            };
        }
        let actions = crate::keymap::ROWS
            .iter()
            .find(|(keys, _)| *keys == doc.keys)
            .map(|(_, actions)| *actions);
        let Some(actions) = actions else {
            return self.spell(doc.keys);
        };
        actions
            .iter()
            .map(|action| {
                let labels = self.action_step_labels(action);
                if labels.is_empty() {
                    UNBOUND.to_owned()
                } else {
                    labels.join(" ")
                }
            })
            .collect::<Vec<_>>()
            .join(" / ")
    }

    pub(crate) fn remaining(&self, now: Instant) -> Option<Duration> {
        if self.pointer_armed {
            return None;
        }
        let now_ms = self.now_ms(now);
        self.machine.remaining_ms(now_ms).map(Duration::from_millis)
    }

    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    pub(crate) fn byte(&self) -> u8 {
        self.byte
    }

    pub(crate) fn literal(&self) -> char {
        self.literal_char
    }

    pub(crate) fn mark(&self) -> &str {
        &self.mark
    }
}

const KOREAN_2SET: [(char, char); 33] = [
    ('ㅂ', 'q'), ('ㅈ', 'w'), ('ㄷ', 'e'), ('ㄱ', 'r'), ('ㅅ', 't'),
    ('ㅛ', 'y'), ('ㅕ', 'u'), ('ㅑ', 'i'), ('ㅐ', 'o'), ('ㅔ', 'p'),
    ('ㅁ', 'a'), ('ㄴ', 's'), ('ㅇ', 'd'), ('ㄹ', 'f'), ('ㅎ', 'g'),
    ('ㅗ', 'h'), ('ㅓ', 'j'), ('ㅏ', 'k'), ('ㅣ', 'l'),
    ('ㅋ', 'z'), ('ㅌ', 'x'), ('ㅊ', 'c'), ('ㅍ', 'v'), ('ㅠ', 'b'),
    ('ㅜ', 'n'), ('ㅡ', 'm'),
    ('ㅃ', 'Q'), ('ㅉ', 'W'), ('ㄸ', 'E'), ('ㄲ', 'R'), ('ㅆ', 'T'),
    ('ㅒ', 'O'), ('ㅖ', 'P'),
];

pub(crate) fn chord_key(ch: char) -> char {
    match ch {
        '₩' | '￦' => '\\',
        _ => KOREAN_2SET
            .iter()
            .find(|(jamo, _)| *jamo == ch)
            .map_or(ch, |(_, key)| *key),
    }
}

pub(crate) fn chord_event(key: KeyEvent) -> KeyEvent {
    match key.code {
        KeyCode::Char(ch) => KeyEvent { code: KeyCode::Char(chord_key(ch)), ..key },
        _ => key,
    }
}

fn name(key: KeyEvent) -> String {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char(ch) if ctrl => format!("ctrl+{ch}"),
        KeyCode::Char(ch) => ch.to_string(),
        code => format!("{code:?}").to_lowercase(),
    }
}
