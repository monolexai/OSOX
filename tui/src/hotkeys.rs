use crate::paint::Transcript;
use crate::settings;
use ox_protocol::ui::{Capability, HostProfile};

const FIXED_INTERRUPT:&[&str]=&["escape"];
const FIXED_CLEAR:&[&str]=&["ctrl+c"];
const FIXED_EXIT:&[&str]=&["ctrl+d"];
const FIXED_SUSPEND:&[&str]=&["ctrl+z"];
const FIXED_SHORTCUTS:&[(&[&str],&str)]=&[
    (&["tab"],"Path completion / accept autocomplete"),
    (FIXED_INTERRUPT,"Cancel autocomplete / abort streaming"),
    (FIXED_CLEAR,"Clear editor (first) / exit (second)"),
    (FIXED_EXIT,"Exit (when editor is empty)"),
    (FIXED_SUSPEND,"Suspend to background"),
    (&["ctrl+v"],"Paste image or text from clipboard"),
];

#[allow(clippy::too_many_lines)]
pub fn dump(transcript: &mut Transcript, profile: &HostProfile) {
    use crate::{
        paint,
        palette::{self, Style},
        selector::presentation,
        status_style::Role,
    };
    let composer = crate::composer_keys::Resolved::configured(&settings::leader());
    let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut composer_rows = Vec::new();
    for definition in crate::composer_keys::DEFINITIONS {
        if crate::composer_keys::offered(definition, profile) {
            composer_rows.push((
                composer.display_action(definition.action),
                definition.description.to_owned(),
            ));
        }
    }
    composer_rows.push(("Right-click response".into(), "Inspect that response's source".into()));
    sections.push(("Composer".into(), composer_rows));

    let mut host_rows = Vec::new();
    for (keys, description) in FIXED_SHORTCUTS {
        if *keys == FIXED_SUSPEND && cfg!(windows) {
            continue;
        }
        host_rows.push((display_raw(keys), (*description).to_owned()));
    }
    host_rows.push(("?".into(), "What this host offers (on an empty prompt)".into()));
    host_rows.push(("/".into(), "Slash commands".into()));
    if profile.has(Capability::Bash) {
        host_rows.push(("!".into(), "Run bash command".into()));
        host_rows.push(("!!".into(), "Run bash command (excluded from context)".into()));
    }
    sections.push(("Host shortcuts".into(), host_rows));

    let leader = settings::leader();
    let leader_rows: Vec<(String, String)> = leader
        .chords()
        .into_iter()
        .map(|(keys, what)| (keys, sentence(what)))
        .collect();
    sections.push((
        format!("Leader: {}, then one key (preset: {})", leader.label(), leader.resolved().preset),
        leader_rows,
    ));

    let commands = leader.commands();
    if !commands.is_empty() {
        sections.push(("Custom commands".into(), commands));
    }

    let key_w = sections
        .iter()
        .flat_map(|(_, items)| items.iter().map(|(k, _)| paint::cells(k)))
        .max()
        .unwrap_or(10)
        .clamp(10, 26);
    let gap = crate::glyphs::pick(" │ ", " │ ", " | ");
    let coloured = palette::colour_allowed();
    let theme = crate::theme::current();
    let mut rows: Vec<String> = Vec::new();
    rows.push(if coloured {
        palette::styled_on("Keyboard Shortcuts", Style::Accent, None, true)
    } else {
        "Keyboard Shortcuts".into()
    });
    for (heading, items) in sections {
        rows.push(String::new());
        rows.push(presentation::section_heading(&heading, 78, coloured));
        let last_idx = items.len().saturating_sub(1);
        for (idx, (key, desc)) in items.into_iter().enumerate() {
            let rail = presentation::rail(true, idx == last_idx);
            let key_cell = presentation::pad_cell(&key, key_w);
            if coloured {
                rows.push(format!(
                    "  {}{}{}{}",
                    palette::styled(rail, Style::Border),
                    palette::styled_on(&key_cell, Style::Accent, None, true),
                    palette::styled(gap, Style::Border),
                    presentation::paint_description(&desc, None, false, &theme),
                ));
            } else {
                rows.push(format!("  {rail}{key_cell}{gap}{desc}"));
            }
        }
    }
    if !leader.key_diagnostics().is_empty() {
        rows.push(String::new());
        rows.push(presentation::section_heading("Settings keys: not kept", 78, coloured));
        for said in leader.key_diagnostics() {
            rows.push(if coloured {
                format!("  {}", palette::styled(said, Style::Status(Role::Attention)))
            } else {
                format!("  {said}")
            });
        }
    }
    let composer = crate::composer_keys::Resolved::configured(&leader);
    if !composer.diagnostics.is_empty() {
        rows.push(String::new());
        rows.push(presentation::section_heading("Settings keys: not kept (composer)", 78, coloured));
        for issue in &composer.diagnostics {
            rows.push(if coloured {
                format!("  {}", palette::styled(issue, Style::Status(Role::Attention)))
            } else {
                format!("  {issue}")
            });
        }
    }
    transcript.record(rows);
}

fn sentence(what: &str) -> String {
    let mut chars = what.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

pub fn paint_header(transcript: &mut Transcript, profile: &HostProfile) {
    if settings::quiet_startup() {
        return;
    }
    transcript.header_step = first_step(transcript, profile);
    let mut rows = header_lines(transcript.tools_expanded, profile, transcript.header_step);
    if transcript.editorial_startup { rows.extend(crate::editorial::summary(profile)); }
    transcript.replace_header(rows);
}

pub(crate) fn first_step(transcript: &Transcript, profile: &HostProfile) -> Option<&'static str> {
    (transcript.model.is_empty() && profile.has(Capability::Auth))
        .then_some(if transcript.models.is_empty() { "/login" } else { "/model" })
}

pub fn paint_model_scope(transcript: &mut Transcript) {
    if settings::quiet_startup() {
        return;
    }
    let Some(ids) = settings::enabled_models() else {
        return;
    };
    if ids.is_empty() {
        return;
    }
    let hint = crate::composer_keys::display_action(crate::composer_keys::Action::CycleModel);
    transcript.record([format!("Model scope: {} ({hint} to cycle)", ids.join(", "))]);
}

pub fn refresh_header(transcript: &mut Transcript, profile: &HostProfile) {
    if !transcript.has_header() {
        return;
    }
    transcript.header_step = first_step(transcript, profile);
    let mut rows = header_lines(transcript.tools_expanded, profile, transcript.header_step);
    if transcript.editorial_startup { rows.extend(crate::editorial::summary(profile)); }
    transcript.replace_header(rows);
}

static PRODUCT: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();

pub(crate) fn editorial_shell() -> bool {
    PRODUCT.get().is_none_or(|(name,_)|matches!(name.as_str(), "ox" | "oxv0" | "oxv1"))
}

pub(crate) fn name_product(name: &str, version: &str) {
    let _ = PRODUCT.set((name.to_owned(), version.to_owned()));
}

pub(crate) fn product_name() -> &'static str {
    PRODUCT.get().map_or("ox", |(name, _)| name.as_str())
}

#[must_use]
pub fn logo() -> String {
    logo_for(PRODUCT.get())
}

fn logo_for(product: Option<&(String, String)>) -> String {
    if let Some((name, version)) = product {
        return format!("{name} v{version}");
    }
    let version = env!("OPENCLIS_CARD_VERSION")
        .split('+')
        .next()
        .unwrap_or(env!("OPENCLIS_CARD_VERSION"));
    format!("ox v{version}")
}

#[must_use]
pub fn header_lines(expanded: bool, profile: &HostProfile, first: Option<&str>) -> Vec<String> {
    if crate::editorial::is_ox(profile) {
        return crate::editorial::header(profile, expanded, &guide_line(profile), first);
    }
    let logo = logo();
    let onboarding = "Ask OX to find a command in the docs or walk you through an extension.";
    if !profile.header.is_empty() {
        let mut lines = vec![logo];
        lines.extend(profile.header.iter().cloned());
        lines.push(guide_line(profile));
        return lines;
    }
    if expanded {
        let mut lines = vec![logo];
        lines.extend(expanded_hints());
        lines.push(String::new());
        lines.push(onboarding.into());
        lines
    } else {
        let more = if crate::composer_keys::display_action(crate::composer_keys::Action::ExpandTools)=="Unbound" {"Use /hotkeys for keyboard help.".into()}
        else if profile.has(Capability::Resources) {
            format!(
                "Use {} to expand the startup guide and inspect loaded resources.",
                crate::composer_keys::display_action(crate::composer_keys::Action::ExpandTools)
            )
        } else {
            format!("Use {} to expand the startup guide.", crate::composer_keys::display_action(crate::composer_keys::Action::ExpandTools))
        };
        vec![
            logo,
            compact_hints(profile),
            more,
            String::new(),
            onboarding.into(),
        ]
    }
}

fn guide_line(profile: &HostProfile) -> String {
    let mut parts = vec!["? help".to_owned(), "/ commands".to_owned()];
    if profile.has(Capability::Prompt) {
        parts.push(format!("{} interrupt", display_raw(FIXED_INTERRUPT)));
    }
    parts.push(format!(
        "{}/{} clear/exit",
        display_raw(FIXED_CLEAR),
        display_raw(FIXED_EXIT)
    ));
    parts.join(" · ")
}

fn session_hints(leader: &crate::term::leader::Leader) -> String {
    let key = |action: &str| leader.key_of(action).unwrap_or_default();
    let steps = format!("{}{}", key("previous_session"), key("next_session"));
    let keys: Vec<String> = [steps, key("session_number"), key("last_session"), key("open_notification_target")]
        .into_iter()
        .filter(|key| !key.is_empty())
        .collect();
    if keys.is_empty() {
        return String::new();
    }
    format!(" · {} sessions", keys.join(" "))
}

pub(crate) fn entry_keys() -> String {
    let leader = settings::leader();
    let mut parts = Vec::new();
    for (actions, what) in [
        (&["menu"][..], "menu"),
        (&["previous_session", "next_session"][..], "sessions"),
        (&["new"][..], "new"),
        (&["help"][..], "help"),
    ] {
        let keys: String = actions.iter().filter_map(|action| leader.key_of(action)).collect();
        if !keys.is_empty() {
            parts.push(format!("{} {keys} {what}", leader.label()));
        }
    }
    parts.join(" · ")
}

pub(crate) fn leader_hints(
    leader: &crate::term::leader::Leader,
    destination: Option<&str>,
    literal: Option<(char, &str)>,
    workspace: bool,
) -> String {
    leader_hint_layout(leader, destination, literal, workspace).0
}

pub(crate) fn leader_hint_layout(
    leader: &crate::term::leader::Leader,
    destination: Option<&str>,
    literal: Option<(char, &str)>,
    workspace: bool,
) -> (String, Vec<(std::ops::Range<usize>, crate::term::leader::Chord)>) {
    use crate::term::leader::Chord;
    if let Some(mode_hint) = leader.active_mode_hint() {
        let len = crate::paint::cells(&mode_hint);
        return (mode_hint, vec![(0..len, Chord::Cancel)]);
    }
    let mut hints = format!(" {} → next key", leader.label());
    let mut targets = vec![(0..crate::paint::cells(&hints), Chord::Cancel)];
    for (action, what, chord) in [
        ("focus_sidebar", "sidebar", Chord::Focus),
        ("toggle_sidebar", "fold", Chord::Fold),
        ("new", "new", Chord::New),
        ("menu", "menu", Chord::Menu),
        ("help", "help", Chord::Help),
    ] {
        if !workspace && matches!(chord, Chord::Focus | Chord::Fold) {
            continue;
        }
        if let Some(key) = leader.key_of(action) {
            hints.push_str(" · ");
            let start = crate::paint::cells(&hints);
            hints.push_str(&key);
            hints.push(' ');
            hints.push_str(what);
            targets.push((start..crate::paint::cells(&hints), chord));
        }
    }
    hints.push_str(" · ");
    let start = crate::paint::cells(&hints);
    hints.push_str("esc cancel");
    targets.push((start..crate::paint::cells(&hints), Chord::Cancel));
    if let Some(destination) = destination {
        hints.push_str(" · ");
        hints.push_str(leader.label());
        hints.push(' ');
        hints.push_str(destination);
    }
    if workspace {
        hints.push_str(&session_hints(leader));
    }
    if let Some((key, mark)) = literal {
        hints.push_str(" · ");
        hints.push(key);
        hints.push_str(" sends ");
        hints.push_str(mark);
    }
    (hints, targets)
}

fn compact_hints(profile: &HostProfile) -> String {
    let mut hints = vec![
        "? help".to_owned(),
        format!("{} interrupt", display_raw(FIXED_INTERRUPT)),
        format!("{}/{} clear/exit", display_raw(FIXED_CLEAR), display_raw(FIXED_EXIT)),
        "/ commands".into(),
    ];
    if profile.has(Capability::Bash) {
        hints.push("! bash".into());
    }
    hints.join(" · ")
}

fn expanded_hints() -> Vec<String> {
    let mut lines = vec![
        format!("{} to interrupt", display_raw(FIXED_INTERRUPT)),
        format!("{} to clear", display_raw(FIXED_CLEAR)),
        format!("{} twice to exit", display_raw(FIXED_CLEAR)),
        format!("{} to exit (empty)", display_raw(FIXED_EXIT)),
    ];
    if !cfg!(windows) {
        lines.push(format!("{} to suspend", display_raw(FIXED_SUSPEND)));
    }
    lines.push(format!(
        "{} to delete to end",
        crate::composer_keys::display_action(crate::composer_keys::Action::KillToEnd)
    ));
    lines.push(format!(
        "{} to cycle thinking level",
        crate::composer_keys::display_action(crate::composer_keys::Action::CycleThinking)
    ));
    lines.push(format!(
        "{}/{} to cycle models",
        crate::composer_keys::display_action(crate::composer_keys::Action::CycleModel),
        crate::composer_keys::display_action(crate::composer_keys::Action::PreviousModel)
    ));
    lines.push(format!("{} to select model", crate::composer_keys::display_action(crate::composer_keys::Action::OpenModelSelector)));
    lines.push(format!("{} to expand tools", crate::composer_keys::display_action(crate::composer_keys::Action::ExpandTools)));
    lines.push(format!(
        "{} to expand thinking",
        crate::composer_keys::display_action(crate::composer_keys::Action::ToggleThinking)
    ));
    lines.push(format!(
        "{} for external editor",
        crate::composer_keys::display_action(crate::composer_keys::Action::ExternalEditor)
    ));
    lines.push("/ for commands".into());
    lines.push("! to run bash".into());
    lines.push("!! to run bash (no context)".into());
    lines.push(format!(
        "{} to queue follow-up",
        crate::composer_keys::display_action(crate::composer_keys::Action::QueueFollowUp)
    ));
    lines.push(format!(
        "{} to edit all queued messages",
        crate::composer_keys::display_action(crate::composer_keys::Action::RestoreQueued)
    ));
    lines.retain(|line|!line.contains("Unbound"));
    lines
}

#[must_use]
pub fn thinking_cycle_hint() -> String {
    if crate::composer_keys::display_action(crate::composer_keys::Action::CycleThinking)=="Unbound" {return "Thinking shortcut is disabled".into();}
    format!(
        "{} cycles thinking levels in-session",
        crate::composer_keys::display_action(crate::composer_keys::Action::CycleThinking)
    )
}

pub(crate) fn chord(key: lib_terminal_io::event::KeyEvent) -> String {
    use lib_terminal_io::event::KeyModifiers;
    let mut parts = Vec::new();
    for (modifier, name) in [
        (KeyModifiers::CONTROL, "ctrl"),
        (KeyModifiers::ALT, "alt"),
        (KeyModifiers::SHIFT, "shift"),
    ] {
        if key.modifiers.contains(modifier) {
            parts.push(name.to_owned());
        }
    }
    parts.push(key_name(key.code));
    display_raw(&[parts.join("+").as_str()])
}

fn key_name(code: lib_terminal_io::event::KeyCode) -> String {
    use lib_terminal_io::event::KeyCode;
    match code {
        KeyCode::Char(' ') => "space".to_owned(),
        KeyCode::Char(char) => char.to_string(),
        KeyCode::F(number) => format!("f{number}"),
        KeyCode::Enter => "enter".to_owned(),
        KeyCode::Esc => "escape".to_owned(),
        KeyCode::Tab => "tab".to_owned(),
        KeyCode::BackTab => "shift+tab".to_owned(),
        KeyCode::Backspace => "backspace".to_owned(),
        KeyCode::Delete => "delete".to_owned(),
        KeyCode::Insert => "insert".to_owned(),
        KeyCode::Up => "up".to_owned(),
        KeyCode::Down => "down".to_owned(),
        KeyCode::Left => "left".to_owned(),
        KeyCode::Right => "right".to_owned(),
        KeyCode::Home => "home".to_owned(),
        KeyCode::End => "end".to_owned(),
        KeyCode::PageUp => "pageUp".to_owned(),
        KeyCode::PageDown => "pageDown".to_owned(),
        _ => "unknown".to_owned(),
    }
}

pub(crate) fn display_raw(keys: &[&str]) -> String {
    keys.iter()
        .map(|key| format_key(key))
        .collect::<Vec<_>>()
        .join("/")
}

fn format_key(key: &str) -> String {
    key.split('+')
        .map(|part| {
            let part = if cfg!(target_os = "macos") && part.eq_ignore_ascii_case("alt") {
                "option"
            } else {
                part
            };
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

