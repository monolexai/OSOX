use crate::error::Error;
use crate::models::ModelInfo;
use crate::types::Api;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

fn entry(provider: &str) -> Result<&'static ModelCatalog, Error> {
    embedded_catalog()?.provider(provider).ok_or_else(|| Error::Usage(format!("no catalog for {provider}")))
}

pub fn catalog_path(provider: &str) -> Result<&'static str, Error> {
    entry(provider).map(|_| "src/providers/offers.tsv")
}

pub fn catalog_source(provider: &str) -> Result<&'static str, Error> {
    static SOURCES: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    let catalog = embedded_catalog()?;
    let sources = SOURCES.get_or_init(|| catalog.providers.iter().map(|(id, group)| {
        let mut apis = BTreeMap::new();
        for model in group.models() {
            apis.entry(model.api.as_str()).or_insert_with(BTreeMap::new).insert(&model.id, model);
        }
        (id.clone(), serde_json::to_string(&apis).expect("serializable model metadata"))
    }).collect());
    sources.get(provider).map(String::as_str).ok_or_else(|| Error::Usage(format!("no catalog for {provider}")))
}

pub fn catalog_providers() -> Vec<&'static str> {
    super::get_builtin_providers()
}

pub fn catalog_json(provider: &str) -> Result<Value, Error> {
    serde_json::from_str(catalog_source(provider)?).map_err(|e| Error::Io(e.to_string()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelCatalog {
    provider: String,
    models: Vec<ModelInfo>,
}

impl ModelCatalog {
    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    pub fn models(&self) -> &[ModelInfo] {
        &self.models
    }

    pub fn model(&self, id: &str) -> Option<&ModelInfo> {
        self.models
            .binary_search_by(|model| model.id.as_str().cmp(id))
            .ok()
            .map(|index| &self.models[index])
    }

    pub fn models_for_api(&self, api: Api) -> impl Iterator<Item = &ModelInfo> {
        self.models.iter().filter(move |model| model.api == api)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedCatalog {
    providers: BTreeMap<String, ModelCatalog>,
    model_count: usize,
}

impl EmbeddedCatalog {
    pub fn provider_count(&self) -> usize {
        self.providers.len()
    }

    pub fn model_count(&self) -> usize {
        self.model_count
    }

    pub fn provider(&self, provider: &str) -> Option<&ModelCatalog> {
        self.providers.get(provider)
    }

    pub fn model(&self, provider: &str, id: &str) -> Option<&ModelInfo> {
        self.provider(provider)?.model(id)
    }

    pub fn models(&self) -> impl Iterator<Item = &ModelInfo> {
        self.providers
            .values()
            .flat_map(|catalog| catalog.models.iter())
    }
}

fn invalid(provider: &str, detail: impl std::fmt::Display) -> Error {
    Error::Io(format!("invalid model catalog {provider}: {detail}"))
}

pub fn parse_catalog_source(provider: &str, source: &str) -> Result<ModelCatalog, Error> {
    let root: Value =
        serde_json::from_str(source).map_err(|error| invalid(provider, error))?;
    let apis = root
        .as_object()
        .ok_or_else(|| invalid(provider, "root must be a nonempty API object"))?;
    let mut models = Vec::new();
    for (api_name, bucket) in apis {
        let rows = bucket
            .as_object()
            .ok_or_else(|| invalid(provider, format!("API {api_name} must be a nonempty object")))?;
        for (model_key, raw) in rows {
            let model: ModelInfo = serde_json::from_value(raw.clone()).map_err(|error| {
                invalid(provider, format!("model {model_key} has invalid schema: {error}"))
            })?;
            if model.provider != provider {
                return Err(invalid(
                    provider,
                    format!("model {model_key} declares provider {}", model.provider),
                ));
            }
            models.push(model);
        }
    }
    models.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(ModelCatalog {
        provider: provider.into(),
        models,
    })
}

pub fn embedded_catalog() -> Result<&'static EmbeddedCatalog, Error> {
    static EMBEDDED: OnceLock<EmbeddedCatalog> = OnceLock::new();
    Ok(EMBEDDED.get_or_init(|| {
        let mut providers = BTreeMap::new();
        let mut model_count = 0;
        for (provider, rows) in super::offline::inventory() {
            model_count += rows.len();
            providers.insert(provider.to_owned(), ModelCatalog {
                provider: provider.into(), models: rows.into_values().collect(),
            });
        }
        EmbeddedCatalog { providers, model_count }
    }))
}

pub fn catalog_models(provider: &str) -> Result<&'static [ModelInfo], Error> {
    entry(provider).map(ModelCatalog::models)
}

pub fn catalog_model(provider: &str, id: &str) -> Result<Option<ModelInfo>, Error> {
    if let Err(unknown) = entry(provider) {
        return crate::model_store::server::model(provider, id).map(Some).ok_or(unknown);
    }
    Ok(embedded_catalog()?.model(provider, id).cloned()
        .or_else(|| crate::model_store::cache::facts(provider, id))
        .or_else(|| super::offline::previous(provider, id)))
}

pub fn embedded_models(provider: Option<&str>) -> Result<Vec<&'static ModelInfo>, Error> {
    match provider {
        Some(provider) => Ok(catalog_models(provider)?.iter().collect()),
        None => Ok(embedded_catalog()?.models().collect()),
    }
}

pub fn find_embedded_model(
    provider: &str,
    id: &str,
) -> Result<Option<&'static ModelInfo>, Error> {
    entry(provider)?;
    Ok(embedded_catalog()?.model(provider, id))
}

pub fn catalog_models_for_api(
    provider: &str,
    api: Api,
) -> Result<Vec<&'static ModelInfo>, Error> {
    entry(provider)?;
    Ok(embedded_catalog()?
        .provider(provider)
        .expect("validated embedded provider")
        .models_for_api(api)
        .collect())
}

pub fn catalog_model_ids(provider: &str) -> Result<Vec<String>, Error> {
    Ok(catalog_models(provider)?
        .iter()
        .map(|model| model.id.clone())
        .collect())
}

