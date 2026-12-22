use crate::sidebar::model::{self, Mark, SessionId, Tree};
use std::collections::BTreeMap;

pub(crate) const BELL: &[u8] = b"\x07";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    Off,
    Toast,
    Terminal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Turned {
    pub(crate) session: SessionId,
    pub(crate) mark: Mark,
    pub(crate) title: String,
}

#[derive(Debug, Default)]
pub(crate) struct Notifier {
    seen: Option<BTreeMap<SessionId, Mark>>,
}

impl Notifier {
    pub(crate) fn observe(&mut self, tree: &Tree, on_screen: Option<&SessionId>) -> Vec<Turned> {
        let now: BTreeMap<SessionId, Mark> = placed(tree)
            .into_iter()
            .map(|id| {
                let mark = tree.session(&id).map_or(Mark::Unknown, |session| session.mark);
                (id, mark)
            })
            .collect();
        let Some(before) = self.seen.replace(now.clone()) else {
            return Vec::new();
        };
        let mut turned: Vec<Turned> = now
            .iter()
            .filter(|(id, _)| Some(*id) != on_screen)
            .filter(|(id, mark)| turns(before.get(*id).copied(), **mark))
            .map(|(id, mark)| Turned {
                session: id.clone(),
                mark: *mark,
                title: tree.session(id).map_or_else(|| id.native_id.clone(), model::title_of),
            })
            .collect();
        turned.sort_by_key(|turned| std::cmp::Reverse(model::attention_rank(turned.mark)));
        turned
    }
}

fn turns(before: Option<Mark>, now: Mark) -> bool {
    match now {
        Mark::Blocked => before != Some(Mark::Blocked),
        Mark::Ended | Mark::Interrupted => matches!(before, Some(Mark::Working | Mark::Blocked)),
        Mark::Working | Mark::Idle | Mark::This | Mark::Unknown | Mark::Gone => false,
    }
}

fn placed(tree: &Tree) -> Vec<SessionId> {
    let mut placed: Vec<SessionId> = Vec::new();
    let nodes = tree
        .groups
        .iter()
        .filter(|group| !group.archived)
        .flat_map(|group| group.nodes.iter().map(|node| &node.session));
    for id in nodes.chain(&tree.ungrouped) {
        if !placed.contains(id) {
            placed.push(id.clone());
        }
    }
    placed
}

pub(crate) fn event(mark: Mark) -> &'static str {
    match mark {
        Mark::Blocked => model::BLOCKED_WORDS,
        Mark::Interrupted => "was interrupted",
        _ => "finished",
    }
}

pub(crate) fn toast(turned: &[Turned], chord: Option<&str>) -> Option<String> {
    let first = turned.first()?;
    let who = if model::is_terminal(&first.session.provider) {
        "terminal"
    } else {
        first.session.provider.as_str()
    };
    let mut parts = vec![format!("{} {who} {}", first.mark.glyph(), event(first.mark))];
    if first.title != who {
        parts.push(first.title.clone());
    }
    if turned.len() > 1 {
        parts.push(format!("+{} more", turned.len() - 1));
    }
    parts.extend(chord.map(str::to_owned));
    Some(parts.join(" · "))
}

pub(crate) fn osc9(message: &str, inside_tmux: bool) -> Vec<u8> {
    let text: String = message
        .chars()
        .filter(|ch| !matches!(ch, '\u{1b}' | '\u{7}' | '\u{9c}'))
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let sequence = format!("\x1b]9;{text}\x1b\\").into_bytes();
    if !inside_tmux {
        return sequence;
    }
    let mut wrapped = b"\x1bPtmux;".to_vec();
    for byte in sequence {
        if byte == 0x1b {
            wrapped.push(0x1b);
        }
        wrapped.push(byte);
    }
    wrapped.extend_from_slice(b"\x1b\\");
    wrapped
}

pub(crate) fn emit(bytes: &[u8]) {
    use std::io::Write as _;
    if bytes.is_empty() {
        return;
    }
    let mut out = std::io::stdout();
    let _ = out.write_all(bytes).and_then(|()| out.flush());
}

