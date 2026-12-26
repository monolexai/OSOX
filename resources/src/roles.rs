use crate::Config;
use ox_protocol::canonical::{
    agents::ToolPolicy,
    journal::{Event, Record},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Model,
    ReasoningEffort,
    Tools,
    Instructions,
}
pub fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}
fn unique_fields<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeSet<Field>, D::Error> {
    let fields = Vec::<Field>::deserialize(deserializer)?;
    let unique: BTreeSet<_> = fields.iter().copied().collect();
    Ok(unique)
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub reasoning_effort: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tools: Option<ToolPolicy>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub instructions: Option<String>,
}
impl Settings {
    fn value(&self, field: Field) -> serde_json::Value {
        match field {
            Field::Model => serde_json::json!(self.model),
            Field::ReasoningEffort => serde_json::json!(self.reasoning_effort),
            Field::Tools => serde_json::json!(self.tools),
            Field::Instructions => serde_json::json!(self.instructions),
        }
    }
    fn merge(&mut self, other: &Self) {
        if other.model.is_some() {
            self.model = other.model.clone();
        }
        if other.reasoning_effort.is_some() {
            self.reasoning_effort = other.reasoning_effort.clone();
        }
        if other.tools.is_some() {
            self.tools = other.tools.clone();
        }
        if other.instructions.is_some() {
            self.instructions = other.instructions.clone();
        }
    }
}
const FIELDS: [Field; 4] = [
    Field::Model,
    Field::ReasoningEffort,
    Field::Tools,
    Field::Instructions,
];
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Definition {
    pub id: String,
    pub defaults: Settings,
    #[serde(default, deserialize_with = "unique_fields")]
    pub locked_fields: BTreeSet<Field>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    BuiltIn,
    User,
    Project,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Parent,
    BuiltIn,
    User,
    Project,
    Explicit,
    AuthorityIntersection,
}
impl From<&Layer> for Origin {
    fn from(layer: &Layer) -> Self {
        match layer {
            Layer::BuiltIn => Self::BuiltIn,
            Layer::User => Self::User,
            Layer::Project => Self::Project,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub layer: Layer,
    pub source_key: String,
    pub content_digest: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Resolved {
    pub definition: Definition,
    pub sources: Vec<Source>,
    pub field_origins: BTreeMap<Field, Origin>,
    pub resolved_content_digest: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub role_id: String,
    pub catalog_revision: String,
    pub resolved_content_digest: String,
    pub expected_effective_settings_digest: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedRole {
    pub schema: u32,
    pub role_id: String,
    pub definition_schema: u32,
    pub catalog_revision: String,
    pub sources: Vec<Source>,
    pub resolved_content_digest: String,
    #[serde(deserialize_with = "unique_fields")]
    pub locked_fields: BTreeSet<Field>,
    pub field_origins: BTreeMap<Field, Origin>,
    pub effective_settings_digest: String,
}
pub fn digest<T: Serialize>(domain: &str, value: &T) -> Result<String, String> {
    Ok(Record::new(
        "ox-role".into(),
        1,
        None,
        Event::StateRecorded {
            name: domain.into(),
            value: serde_json::to_value(value).map_err(|e| e.to_string())?,
        },
    )?
    .digest)
}
#[derive(Clone, Debug, Serialize)]
pub struct Catalog {
    pub revision: String,
    pub roles: BTreeMap<String, Resolved>,
}
#[derive(Deserialize)]
struct Document {
    roles: Vec<Definition>,
}
impl Catalog {
    pub fn load(cwd: &Path, config: &Config) -> Result<Self, String> {
        let mut catalog = Self {
            revision: String::new(),
            roles: BTreeMap::new(),
        };
        catalog.layer(Layer::BuiltIn,"builtin",r#"{"schema":1,"roles":[{"id":"default","defaults":{}},{"id":"read_only","defaults":{"tools":"read_only"},"locked_fields":["tools"]}]}"#)?;
        let user = config.agent_dir.join("roles.json");
        if let Some(text) = crate::read(&user)? {
            catalog.layer(Layer::User, &user.to_string_lossy(), &text)?;
        }
        if crate::trust::decision(cwd, config)? {
            let project = cwd.join(".ox/roles.json");
            if let Some(text) = crate::read(&project)? {
                catalog.layer(Layer::Project, &project.to_string_lossy(), &text)?;
            }
        }
        catalog.revision = digest("ox.role-catalog.v1", &catalog.roles)?;
        Ok(catalog)
    }
    fn layer(&mut self, layer: Layer, key: &str, text: &str) -> Result<(), String> {
        let raw: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let document: Document = serde_json::from_value(raw).map_err(|e| e.to_string())?;
        for definition in document.roles {
            let source = Source {
                layer: layer.clone(),
                source_key: key.into(),
                content_digest: digest("ox.role-source.v1", &definition)?,
            };
            let row = self
                .roles
                .entry(definition.id.clone())
                .or_insert_with(|| Resolved {
                    definition: Definition {
                        id: definition.id.clone(),
                        defaults: Settings::default(),
                        locked_fields: BTreeSet::new(),
                    },
                    sources: Vec::new(),
                    field_origins: BTreeMap::new(),
                    resolved_content_digest: String::new(),
                });
            for field in FIELDS {
                if !definition.defaults.value(field).is_null() {
                    row.field_origins.insert(field, Origin::from(&layer));
                }
            }
            row.definition.defaults.merge(&definition.defaults);
            row.definition
                .locked_fields
                .extend(definition.locked_fields);
            row.sources.push(source);
            row.resolved_content_digest = digest(
                "ox.role-definition.v1",
                &(&row.definition, &row.sources, &row.field_origins),
            )?;
        }
        Ok(())
    }
    pub fn resolve(
        &self,
        id: &str,
        parent: &Settings,
        overrides: &Settings,
        ceiling: &ToolPolicy,
    ) -> Result<(Settings, AcceptedRole), String> {
        let row = self.roles.get(id).ok_or("unknown role ID")?;
        for field in &row.definition.locked_fields {
            if !overrides.value(*field).is_null()
                && overrides.value(*field) != row.definition.defaults.value(*field)
            {
                return Err("role locked override conflict".into());
            }
        }
        let mut settings = parent.clone();
        settings.merge(&row.definition.defaults);
        settings.merge(overrides);
        let mut field_origins: BTreeMap<_, _> = FIELDS
            .into_iter()
            .filter(|f| !parent.value(*f).is_null())
            .map(|f| (f, Origin::Parent))
            .collect();
        field_origins.extend(row.field_origins.clone());
        for field in FIELDS {
            if !overrides.value(field).is_null() {
                field_origins.insert(field, Origin::Explicit);
            }
        }
        if let (Some(parent), Some(model)) = (&parent.model, &settings.model) {
            if parent.split_once('/').map(|p| p.0) != model.split_once('/').map(|p| p.0) {
                return Err("role cannot change provider owner".into());
            }
        }
        let tools = settings
            .tools
            .clone()
            .unwrap_or(ToolPolicy::None)
            .intersect(ceiling)
            .intersect(
                &row.definition
                    .defaults
                    .tools
                    .clone()
                    .unwrap_or(ToolPolicy::Inherit),
            );
        if row.definition.locked_fields.contains(&Field::Tools)
            && Some(&tools) != row.definition.defaults.tools.as_ref()
        {
            return Err("role tools lock conflicts with authority ceiling".into());
        }
        if settings.tools.as_ref() != Some(&tools) {
            field_origins.insert(Field::Tools, Origin::AuthorityIntersection);
        }
        settings.tools = Some(tools);
        let accepted = AcceptedRole {
            schema: 1,
            role_id: id.into(),
            definition_schema: 1,
            catalog_revision: self.revision.clone(),
            sources: row.sources.clone(),
            resolved_content_digest: row.resolved_content_digest.clone(),
            locked_fields: row.definition.locked_fields.clone(),
            field_origins,
            effective_settings_digest: String::new(),
        };
        Ok((settings, accepted))
    }
}

