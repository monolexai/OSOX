use super::{cache, Model};
use std::collections::{BTreeMap, BTreeSet};

pub fn available(models: &[Model]) -> (Vec<Model>, Vec<String>) {
    let mut warnings = BTreeSet::new();
    let mut usable = BTreeMap::new();
    let unreadable = ox_auth::list_stored().err();
    if let Some(error) = &unreadable {
        warnings.insert(format!("Stored credentials could not be listed: {error}"));
    }
    let available = models.iter().filter(|model| {
        let provider = model.provider.as_str();
        *usable.entry(provider).or_insert_with(|| match ox_auth::probe_for_request(provider) {
            Ok(auth) => auth.is_some(),
            Err(error) => {
                let said = error.to_string();
                if unreadable.is_none() {
                    warnings.insert(if said.starts_with(provider) { said } else { format!("{provider} sign-in was not used: {said}") });
                }
                false
            }
        })
    }).cloned().collect();
    (available, warnings.into_iter().collect())
}

pub fn stale(models: &[Model]) -> Vec<String> {
    let mut observations = BTreeMap::new();
    let mut warnings = BTreeSet::new();
    for model in models.iter().filter(|model| !model.catalog_unverified) {
        let provider = model.provider.as_str();
        if let Some(scope) = &model.catalog_scope {
            let current = observations.entry(provider).or_insert_with(||
                ox_auth::probe_auth_observation(provider).ok().flatten());
            if !current.as_ref().is_some_and(|current| scope.matches_auth(current)) {
                warnings.insert(format!("{provider} model cache has stale auth scope; run ox-runtime models-refresh {provider} to revalidate"));
            }
        }
    }
    warnings.into_iter().collect()
}

pub fn still_current(scope: &cache::Scope) -> bool {
    ox_auth::probe_auth_observation(&scope.provider).ok().flatten()
        .is_some_and(|current| scope.matches_auth(&current))
}
