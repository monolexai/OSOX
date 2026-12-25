use super::model::SessionId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RuntimeKey {
    pub provider: String,
    pub flavor: String,
}

impl RuntimeKey {
    pub fn of(id: &SessionId) -> Self {
        if id.provider == "oxv1" && crate::live::is_oxv1_flavor(&id.flavor) {
            return Self { provider: "ox".to_owned(), flavor: "ox-cli".to_owned() };
        }
        Self { provider: id.provider.clone(), flavor: id.flavor.clone() }
    }

    pub fn label(&self) -> String {
        super::runtimes::Runtimes::default().label(self)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LiveView {
    pub order: Vec<RuntimeKey>,
    pub folded: Vec<RuntimeKey>,
    pub session_order: Vec<SessionId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveEdit {
    OrderRuntimes(Vec<RuntimeKey>),
    OrderSessions { runtime: RuntimeKey, order: Vec<SessionId> },
    Fold { runtime: RuntimeKey, folded: bool },
}

fn merge_order<T: Clone + Ord>(saved: &mut Vec<T>, order: &[T]) {
    let set: BTreeSet<_> = order.iter().collect();
    let mut next = order.iter();
    for old in saved.iter_mut() {
        if set.contains(old) { *old = next.next().expect("one value per matching slot").clone(); }
    }
    saved.extend(next.cloned());
}

fn unique<T: Ord>(values: &[T]) -> bool {
    values.iter().collect::<BTreeSet<_>>().len() == values.len()
}

impl LiveView {
    pub fn validate(&self) -> Result<(), String> {
        let good = unique(&self.order) && unique(&self.folded) && unique(&self.session_order);
        if good { Ok(()) } else { Err("Invalid Live runtime arrangement".into()) }
    }

    pub fn edit(&mut self, edit: &LiveEdit) -> Result<(), String> {
        let mut next = self.clone();
        match edit {
            LiveEdit::OrderRuntimes(order) => {
                if !unique(order) { return Err("Duplicate runtime in Live order".into()); }
                merge_order(&mut next.order, order);
            }
            LiveEdit::OrderSessions { order, .. } => {
                if !unique(order) {
                    return Err("Live sessions can move only within their runtime".into());
                }
                merge_order(&mut next.session_order, order);
            }
            LiveEdit::Fold { runtime, folded } => {
                next.folded.retain(|key| key != runtime);
                if *folded { next.folded.push(runtime.clone()); }
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub fn runtimes(&self, sessions: &[(&SessionId, RuntimeKey)]) -> Vec<RuntimeKey> {
        let mut keys = Vec::new();
        for (_, key) in sessions {
            if !keys.contains(key) { keys.push(key.clone()); }
        }
        let ranks: Vec<_> = keys.iter()
            .map(|key| self.order.iter().position(|saved| saved == key).unwrap_or(usize::MAX)).collect();
        lib_presentation::navigation::stable_order(&ranks).into_iter().map(|index| keys[index].clone()).collect()
    }

    pub fn sessions<'a>(&self, sessions: &[(&'a SessionId, RuntimeKey)], runtime: &RuntimeKey) -> Vec<&'a SessionId> {
        let ids: Vec<_> = sessions.iter().filter(|(_, key)| key == runtime).map(|(id, _)| *id).collect();
        let ranks: Vec<_> = ids.iter()
            .map(|id| self.session_order.iter().position(|saved| saved == *id).unwrap_or(usize::MAX)).collect();
        lib_presentation::navigation::stable_order(&ranks).into_iter().map(|index| ids[index]).collect()
    }
}

