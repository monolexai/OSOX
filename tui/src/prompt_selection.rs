use canonical_core::{controls::{Control, Input, Invocation, Role}, session_control::{Binding, Snapshot}};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub control_id: String,
    pub role: Role,
    pub native_profile: Option<String>,
    pub descriptor_revision: String,
    pub argument: String,
    pub label: String,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub binding: Binding,
    pub settings: Vec<Setting>,
}

impl Selection {
    pub fn validate(&self) -> Result<(), String> {
        for setting in &self.settings {
            if setting.model.as_ref().is_some_and(|m|m.chars().any(char::is_control))
                || [&setting.control_id, &setting.argument, &setting.label].iter()
                    .any(|text| text.chars().any(|c| c.is_control() || crate::terminal_source::hidden(c))) {
                return Err("Invalid desired model setting".into());
            }
        }
        Ok(())
    }

    pub fn matches_target(&self, observed: &Binding) -> bool {
        let mut target = self.binding.clone();
        target.connection_epoch = observed.connection_epoch;
        target == *observed
    }

    fn control<'a>(&self, snapshot: &'a Snapshot, setting: &Setting) -> Result<&'a Control, String> {
        self.validate()?;
        if !self.matches_target(&snapshot.binding) {
            return Err("The selected model needs a fresh observation of this same Chat".into());
        }
        let control = snapshot.parts.catalog.value.as_ref().and_then(|catalog| catalog.control(&setting.control_id))
            .ok_or("The selected model control is no longer available")?;
        let descriptor = snapshot.descriptor(&control.id).ok_or("Model control semantics are unavailable")?;
        if control.role != setting.role || descriptor.capability.native_profile != setting.native_profile
            || !matches!(control.input, Input::Choice { .. } | Input::Text { .. }) {
            return Err("The model control changed; choose the model again".into());
        }
        Ok(control)
    }

    pub fn resolve(&self, snapshot: &Snapshot, setting: &Setting) -> Result<Invocation, String> {
        let control=self.control(snapshot,setting)?;
        Ok(control.invocation(setting.argument.clone()))
    }

    pub fn observed(&self, snapshot: &Snapshot, setting: &Setting) -> bool {
        self.control(snapshot,setting).ok().is_some_and(|control| match &control.input {
                Input::Choice { current, .. } => current.as_deref() == Some(setting.argument.as_str()),
                Input::Text { initial, .. } => initial == &setting.argument,
                _ => false,
            })
    }

    pub fn label(&self) -> String {
        self.settings.iter().map(|setting| setting.label.as_str()).collect::<Vec<_>>().join(" · ")
    }

    pub fn bytes(&self) -> usize { serde_json::to_vec(self).map_or(usize::MAX, |bytes| bytes.len()) }
    pub fn model_key(&self)->Option<String>{
        let model=self.settings.iter().find(|s|s.role==Role::Model)?;
        Some(format!("{}\u{1f}{}",model.control_id,model.model.as_deref()?))
    }
}

impl Setting {
    pub fn from_control(snapshot: &Snapshot, control: &Control, argument: String, label: String) -> Self {
        Self { control_id: control.id.clone(), role: control.role,
            native_profile: snapshot.descriptor(&control.id).and_then(|descriptor| descriptor.capability.native_profile.clone()),
            descriptor_revision: snapshot.descriptor(&control.id).map(|d|d.capability.descriptor_revision.clone()).unwrap_or_default(),
            model:(control.role==Role::Model).then(||argument.clone()),argument, label }
    }
}
