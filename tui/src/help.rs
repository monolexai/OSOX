use crate::selector::Item;
use ox_protocol::ui::{Capability, HostProfile};

pub(crate) fn unattached_placeholder() -> &'static str {
    if crate::editorial::language() == "ko" {
        "세션 없음 · 사이드바에서 대화를 선택하세요"
    } else {
        "no session · pick a sidebar row"
    }
}

pub(crate) const STORED_PLACEHOLDER: &str = "Message · Enter resumes and sends";

pub(crate) const ENDED_PLACEHOLDER: &str = "exited · nothing here reads a prompt";

pub(crate) fn raw_hint(leader: &str) -> String {
    format!("TTY · keys go to the terminal · {leader} w sidebar · [ Chat ] or {leader} {leader} for the Chat")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Reader,
    Host,
}

pub(crate) fn kind_of(profile: &HostProfile) -> Kind {
    if profile.has(Capability::Prompt) {
        Kind::Host
    } else {
        Kind::Reader
    }
}

pub(crate) fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Reader => "reader",
        Kind::Host => "host",
    }
}

pub(crate) fn host_label(profile: &HostProfile) -> String {
    let kind = kind_of(profile);
    match (profile.host.name.as_str(), profile.host.generation.as_str()) {
        ("ox-runtime", "v0") => match kind {
            Kind::Host => "OX".to_owned(),
            Kind::Reader => "OX · reader".to_owned(),
        },
        ("oxv1-client", "v1") => match kind {
            Kind::Host => "OXnet".to_owned(),
            Kind::Reader => "OXnet · reader".to_owned(),
        },
        (name, _) if name.trim().is_empty() => kind_name(kind).to_owned(),
        _ => format!("{} · {}", profile.host.name, kind_name(kind)),
    }
}

fn row(value: &str, label: &str, description: &str) -> Item {
    Item {
        value: value.to_owned(),
        label: label.to_owned(),
        description: description.to_owned(),
        ..Item::default()
    }
}

fn section(label: &str) -> Item {
    row("", label, "")
}

const OX_COMMANDS: &[(&str, &str)] = &[
    ("/help", "this list"),
    ("/roots", "sessions sidebar — the groups and sessions of this machine"),
    ("/tasks", "task management — observe roots and descendants"),
    ("/watch", "watch the root the sidebar is on"),
    ("/new-root", "another ox or terminal — the chooser"),
    ("/hotkeys", "every key"),
    ("/settings", "Appearance, themes and other preferences"),
    ("/notes", "notes on the draft as you type — /notes on, /notes off"),
    ("/changelog", "what this ox changed"),
    ("/quit", if cfg!(unix) {
        "leave — the root keeps running"
    } else {
        "leave — the owned runtime stops; saved history remains"
    }),
];

fn ox_row(value: &str) -> Item {
    let description = OX_COMMANDS
        .iter()
        .find(|(name, _)| *name == value)
        .map_or("", |(_, description)| *description);
    row(value, value, description)
}

pub(crate) fn menu_items() -> Vec<Item> {
    vec![
        ox_row("/settings"),
        ox_row("/tasks"),
        ox_row("/hotkeys"),
        ox_row("/help"),
        ox_row("/changelog"),
        ox_row("/quit"),
    ]
}

pub(crate) fn items(profile: &HostProfile, leader: &crate::term::leader::Leader) -> Vec<Item> {
    let mut items = Vec::new();
    let prompt = profile.has(Capability::Prompt);

    items.push(section(&format!("this host — {}", host_label(profile))));
    let first = crate::slash::first_items(profile);
    for command in &first {
        let name = format!("/{}", command.value);
        items.push(row(&name, &name, &command.description));
    }
    items.push(if prompt {
        row("", &crate::composer_keys::display_action(crate::composer_keys::Action::Submit), "send from the composer")
    } else {
        row("", &crate::composer_keys::display_action(crate::composer_keys::Action::Submit), "composer is read-only on this host")
    });
    for command in &profile.commands {
        if first.iter().any(|item| item.value == command.name) { continue; }
        if matches!(command.name.as_str(), "agent" | "agents") && profile.agent_operations.is_some() { continue; }
        if crate::slash::runtime_contract_capability(&command.name).is_some_and(|capability| !profile.has(capability)) {
            continue;
        }
        items.push(row(
            &format!("/{}", command.name),
            &format!("/{}", command.name),
            &command.description,
        ));
    }
    for command in crate::slash::agent_command_items(profile) {
        let name = format!("/{}", command.value);
        items.push(row(&name, &name, &command.description));
    }
    for command in crate::slash::runtime_contract_items(profile) {
        if !profile.commands.iter().any(|host| host.name == command.value) {
            let name = format!("/{}", command.value);
            items.push(row(&name, &name, &command.description));
        }
    }

    items.push(section("ox"));
    items.push(ox_row("/help"));
    items.push(ox_row("/roots"));
    items.push(ox_row("/tasks"));
    items.push(ox_row("/watch"));
    items.push(ox_row("/new-root"));
    items.push(ox_row("/hotkeys"));
    items.push(ox_row("/settings"));
    items.push(ox_row("/notes"));
    items.push(ox_row("/quit"));

    items.push(section("keys"));
    if prompt {
        items.push(row("", "Esc", "interrupt"));
    }
    items.push(row("", "Ctrl+C / Ctrl+D", "clear / exit"));
    items.push(row("", &crate::composer_keys::display_action(crate::composer_keys::Action::ExpandTools), "expand tools"));
    items.push(row("", "Ctrl+Alt+N", "toggle right panel (also « / » below); arrows select, Enter reveals, E expands, Esc returns"));
    items.push(row("", &format!("{} / {}",
        crate::composer_keys::display_action(crate::composer_keys::Action::ScrollPageUp),
        crate::composer_keys::display_action(crate::composer_keys::Action::ScrollPageDown)), "scroll"));
    for (keys, what) in leader.chords() {
        items.push(row("", &keys, what));
    }
    for (keys, what) in leader.commands() {
        items.push(row("", &keys, &what));
    }
    items.push(row(
        "",
        "⏎ · ←→ · ⇧←→ · / · m",
        "sidebar row: open · fold · move · find · menu · N New terminal here",
    ));
    items.push(row("", "?", "this help (on an empty prompt)"));
    items
}

