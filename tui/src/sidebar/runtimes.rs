use super::live::RuntimeKey;
use super::model::{is_terminal, provider_mark};
use crate::terminal_source::RuntimeDisplay;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Runtimes {
    served: Vec<RuntimeDisplay>,
}

impl Runtimes {
    pub(crate) fn new(served: Vec<RuntimeDisplay>) -> Self {
        Self { served }
    }

    fn all(&self) -> impl Iterator<Item = &RuntimeDisplay> {
        self.served.iter()
    }

    pub(crate) fn by_id(&self, id: &str) -> Option<&RuntimeDisplay> {
        self.all().find(|runtime| runtime.id == id)
    }

    pub(crate) fn of(&self, provider: &str, flavor: &str) -> Option<&RuntimeDisplay> {
        self.all().find(|runtime| runtime.id == provider && runtime.flavors.iter().any(|spelling| spelling == flavor))
            .or_else(|| self.by_id(provider))
    }

    pub(crate) fn label(&self, key: &RuntimeKey) -> String {
        if key.provider == "oxv1" && crate::live::is_oxv1_flavor(&key.flavor) {
            return "OXnet".to_owned();
        }
        if key.provider == "ox" {
            if key.flavor == "ox-cli" {
                let label = self.of(&key.provider, &key.flavor).map(|runtime| runtime.label.as_str());
                if matches!(label, None | Some("OX v0")) {
                    return "OX".to_owned();
                }
            }
        }
        self.of(&key.provider, &key.flavor).map_or_else(|| key.flavor.replace('-', " "), |runtime| runtime.label.clone())
    }

    pub(crate) fn heading<'a>(&self, key: &RuntimeKey, live: impl IntoIterator<Item = &'a RuntimeKey>) -> String {
        let label = self.label(key);
        let shared = live.into_iter().any(|other| other != key && self.label(other) == label);
        if !shared {
            return label;
        }
        let own = key.flavor.strip_prefix(&format!("{}-", key.provider)).unwrap_or(&key.flavor).replace('-', " ");
        format!("{label} · {own}")
    }

    pub(crate) fn mark(&self, provider: &str) -> String {
        match self.by_id(provider) {
            Some(runtime) if !is_terminal(provider) => runtime.mark.clone(),
            _ => provider_mark(provider),
        }
    }

    pub(crate) fn chip(&self, provider: &str) -> Option<u8> {
        self.by_id(provider).map(|runtime| runtime.chip)
    }

    pub(crate) fn knows(&self, id: &str) -> bool {
        self.by_id(id).is_some()
    }

    pub(crate) fn named(&self, word: &str) -> Option<&RuntimeDisplay> {
        let word = word.trim();
        let lowered = word.to_ascii_lowercase();
        self.by_id(&lowered)
            .or_else(|| self.all().find(|runtime| runtime.label.eq_ignore_ascii_case(word)))
            .or_else(|| self.all().find(|runtime| runtime.aliases.iter().any(|alias| *alias == lowered)))
    }

    pub(crate) fn listed(&self) -> Vec<&RuntimeDisplay> {
        let mut seen = std::collections::BTreeSet::new();
        self.all().filter(|runtime| seen.insert(runtime.id.as_str())).collect()
    }
}

