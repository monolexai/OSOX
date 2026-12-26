use ox_resources::roles::{AcceptedRole, Resolved, Selection};
use ox_protocol::role_child::RoleAppliedSource;
use ox_protocol::ui::{Capability, HostProfile};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct CatalogReply {
    roles: std::collections::BTreeMap<String, Resolved>,
}
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Preview {
    pub selection: Selection,
    pub accepted: AcceptedRole,
    pub model: Value,
    pub limits: Value,
    pub cwd: String,
    pub executor: String,
}
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Applied {
    role: AcceptedRole,
    applied_limits: Value,
    source: RoleAppliedSource,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Catalog,
    Choose,
    Previewing,
    Review,
    Sending,
    Receipt,
    Inspecting,
    Refused,
    Uncertain,
}
#[derive(Debug)]
pub(crate) struct Panel {
    pub owner: HostProfile,
    pub spawn: Value,
    pub stage: Stage,
    pub roles: Vec<String>,
    pub selected: usize,
    pub preview: Option<Preview>,
    pub receipt: Option<Value>,
    pub applied: Option<Applied>,
    pub notice: String,
    pub pending: Option<String>,
    pub deadline: std::time::Instant,
    pub scroll: usize,
    pub scroll_limit: std::cell::Cell<usize>,
    pub view_height: std::cell::Cell<usize>,
    pub view_width: std::cell::Cell<usize>,
    pub saved_scroll: usize,
    pub dismissed: bool,
    pub detached: bool,
}
impl Panel {
    pub fn new(
        owner: HostProfile,
        task: String,
        request_id: String,
        saved_scroll: usize,
    ) -> Self {
        Self {
            owner,
            spawn: json!({"operation":"spawn","request_id":request_id,"task":task}),
            stage: Stage::Catalog,
            roles: vec![],
            selected: 0,
            preview: None,
            receipt: None,
            applied: None,
            notice: "Loading owner role catalog".into(),
            pending: None,
            deadline: std::time::Instant::now(),
            scroll: 0,
            scroll_limit: std::cell::Cell::new(0),
            view_height: std::cell::Cell::new(0),
            view_width: std::cell::Cell::new(0),
            saved_scroll,
            dismissed: false,
            detached: false,
        }
    }
    pub fn select(&mut self, delta: isize) {
        if self.stage != Stage::Choose || self.roles.is_empty() {
            return;
        }
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.roles.len() - 1);
        self.scroll = 0;
    }
    pub fn preview_request(&mut self) -> Option<Value> {
        if self.stage != Stage::Choose {
            return None;
        }
        let role = self.roles.get(self.selected)?.clone();
        self.preview = None;
        self.stage = Stage::Previewing;
        self.scroll = 0;
        self.notice = "Resolving exact child request on owner".into();
        Some(json!({"operation":"role_preview","role_id":role,"spawn":self.spawn}))
    }
    pub fn admission_request(&mut self) -> Option<Value> {
        if self.stage != Stage::Review {
            return None;
        }
        let mut spawn = self.spawn.clone();
        spawn["role"] = serde_json::to_value(&self.preview.as_ref()?.selection).ok()?;
        self.stage = Stage::Sending;
        self.notice = "Child admission sent; awaiting owner receipt. Do not repeat.".into();
        self.scroll = 0;
        Some(spawn)
    }
    pub fn inspect_request(&mut self) -> Option<Value> {
        if self.stage != Stage::Receipt || self.detached {
            return None;
        }
        let child = self.receipt.as_ref()?["child_id"].as_str()?.to_owned();
        self.applied = None;
        self.stage = Stage::Inspecting;
        self.notice =
            "Inspecting exact child attempt; applied state is unknown until owner evidence arrives"
                .into();
        Some(json!({"operation":"wait","child_id":child,"timeout_ms":0}))
    }
    pub fn accept(&mut self, response: &Value) -> Result<(), String> {
        self.pending = None;
        if response["success"].as_bool() != Some(true) {
            self.notice = safe(
                response["error"]
                    .as_str()
                    .unwrap_or("Owner response lacks success"),
            );
            self.stage = if self.stage == Stage::Inspecting {
                Stage::Receipt
            } else if matches!(self.stage, Stage::Sending | Stage::Uncertain) {
                Stage::Uncertain
            } else {
                Stage::Refused
            };
            return Ok(());
        }
        let data = &response["data"];
        let data = if self.stage == Stage::Inspecting && data["timed_out"] == true {
            &data["child"]
        } else { data };
        match self.stage {
            Stage::Catalog => {
                let catalog: CatalogReply = serde_json::from_value(data.clone())
                    .map_err(|e| format!("Invalid owner role catalog: {e}"))?;
                self.roles = catalog.roles.into_keys().collect();
                self.stage = Stage::Choose;
                self.notice = if self.roles.is_empty() {
                    "Owner catalog contains no roles"
                } else {
                    "Choose role; Enter requests preview"
                }
                .into();
            }
            Stage::Previewing => {
                let preview: Preview = serde_json::from_value(data.clone())
                    .map_err(|e| format!("Invalid owner preview: {e}"))?;
                self.preview = Some(preview);
                self.invalidate_view();
                self.stage = Stage::Review;
                self.notice = "Preview only. Enter creates this child; Esc cancels.".into();
            }
            Stage::Sending | Stage::Uncertain => {
                self.receipt = Some(data.clone());
                self.stage = Stage::Receipt;
                self.notice="Owner accepted child. Applied role is not yet verified; inspect exact child attempt.".into();
            }
            Stage::Inspecting => {
                let mut receipt = self
                    .receipt
                    .as_ref()
                    .ok_or("Missing accepted child receipt")?.clone();
                if self.owner.has(Capability::RoleChildNativeEvidenceV1) {
                    receipt["native_admission"] = data["native_admission"].clone();
                    receipt["attempt_id"] = data["attempt_id"].clone();
                }
                let proof = &data["role"]["applied"];
                if proof.is_object() {
                    let applied: Applied = serde_json::from_value(proof.clone())
                        .map_err(|e| format!("Invalid applied evidence: {e}"))?;
                    self.notice = match &applied.source {
                        RoleAppliedSource::Journal(_) => "Owner reports applied role for this exact child attempt; bounded journal evidence shown",
                        RoleAppliedSource::Native(_) => "Owner reports worker binding before model work for this exact child attempt; provider acceptance is not implied",
                    }.into();
                    self.applied = Some(applied);
                } else if proof.is_null() || proof.as_str() == Some("read_child_attempt") {
                    self.notice =
                        "Applied role unknown: no current owner evidence supplied".into();
                }
                self.receipt = Some(receipt);
                self.stage = Stage::Receipt;
            }
            _ => return Ok(()),
        }
        self.scroll = 0;
        Ok(())
    }
    pub fn fail(&mut self, error: String) {
        if self.detached {
            self.applied = None;
        }
        self.stage = if self.stage == Stage::Inspecting {
            Stage::Receipt
        } else if matches!(self.stage, Stage::Sending | Stage::Uncertain) {
            Stage::Uncertain
        } else {
            Stage::Refused
        };
        self.notice = error;
    }
    pub fn invalidate_view(&self) {
        self.view_height.set(0);
        self.view_width.set(0);
    }
    pub fn page(&mut self, down: bool) {
        let step = self.view_height.get().saturating_sub(2).clamp(1, 5) as isize;
        self.scroll = self
            .scroll
            .min(self.scroll_limit.get())
            .saturating_add_signed(if down { step } else { -step })
            .min(self.scroll_limit.get());
    }
    pub fn rows(&self, width: usize, height: usize) -> Vec<String> {
        self.view_height.set(height);
        self.view_width.set(width);
        let mut lines = vec![
            format!("Owner {} / {}", self.owner.host.name, self.owner.session.id),
            format!(
                "Request {}",
                self.spawn["request_id"].as_str().unwrap_or("unknown")
            ),
            format!("Task: {}", self.spawn["task"].as_str().unwrap_or("")),
            self.notice.clone(),
        ];
        if self.stage == Stage::Choose {
            for (index, role) in self
                .roles
                .iter()
                .enumerate()
                .skip(self.selected.saturating_sub(2))
                .take(5)
            {
                lines.push(format!(
                    "{} {}",
                    if index == self.selected { ">" } else { " " },
                    role
                ));
            }
        }
        if let Some(p) = &self.preview {
            lines.extend([
                format!("Requested role: {}", p.selection.role_id),
                format!("Preview model: {}", p.model),
                format!("Preview limits: {}", p.limits),
                format!("Preview cwd: {} · executor {}", p.cwd, p.executor),
                format!("Catalog: {}", p.selection.catalog_revision),
                format!("Resolved digest: {}", p.selection.resolved_content_digest),
                format!(
                    "Effective digest: {}",
                    p.selection.expected_effective_settings_digest
                ),
                format!("Locked fields: {:?}", p.accepted.locked_fields),
                format!("Field origins: {:?}", p.accepted.field_origins),
            ]);
            for source in &p.accepted.sources {
                lines.push(format!(
                    "Source {:?}: {} · {}",
                    source.layer, source.source_key, source.content_digest
                ));
            }
        }
        if let Some(receipt) = &self.receipt {
            lines.extend([
                format!(
                    "Accepted child: {}",
                    receipt["child_id"].as_str().unwrap_or("unknown")
                ),
                format!(
                    "Attempt: {}",
                    receipt["attempt_id"].as_str().unwrap_or(if self.owner.has(Capability::RoleChildNativeEvidenceV1) { "not dispatched" } else { "unknown" })
                ),
                format!("Accepted model: {}", receipt["role"]["accepted_model"]),
                format!("Accepted limits: {}", receipt["role"]["accepted_limits"]),
                if self.applied.is_some() {
                    "Applied: owner-reported exact child attempt".into()
                } else {
                    "Applied: unverified · r inspect exact child attempt".into()
                },
            ]);
        }
        if let Some(applied) = &self.applied {
            lines.extend([
                format!(
                    "Applied limits: {}",
                    serde_json::to_value(&applied.applied_limits).unwrap_or(Value::Null)
                ),
                format!(
                    "Applied role digest: {}",
                    applied.role.effective_settings_digest
                ),
            ]);
            match &applied.source {
                RoleAppliedSource::Journal(source) => lines.extend([
                    format!("Applied journal: {}", source.journal),
                    format!("Record {} · {}", source.record_sequence, source.record_digest),
                    format!("Frontier {} · {}", source.frontier_sequence, source.frontier_digest),
                    format!("Journal bytes {} · read scope {}", source.journal_bytes, source.scope),
                ]),
                RoleAppliedSource::Native(source) => lines.extend([
                    "Applied stage: worker bound before model work".into(),
                    format!("Native session: {} · execution {}", source.session_id, source.execution_id),
                    format!("Admission {} · sequence {}", source.admission_id, source.admission_sequence),
                    format!("Native record {} · {}", source.record_sequence, source.record_digest),
                    "Provider acceptance: not established by this evidence".into(),
                ]),
            }
        }
        let lines: Vec<_> = lines
            .into_iter()
            .flat_map(|line| crate::paint::wrap_cols(&safe(&line), width.max(1)))
            .collect();
        let budget = height.saturating_sub(2);
        let limit = lines.len().saturating_sub(budget.max(1));
        self.scroll_limit.set(limit);
        let heading = if self.stage == Stage::Choose {
            format!(
                "Role {}/{}: {}",
                self.selected + usize::from(!self.roles.is_empty()),
                self.roles.len(),
                self.roles
                    .get(self.selected)
                    .map(String::as_str)
                    .unwrap_or("none")
            )
        } else {
            "Child role · current owner".into()
        };
        let mut out = vec![safe(&heading)];
        out.extend(lines.into_iter().skip(self.scroll.min(limit)).take(budget));
        out.push(
            if matches!(self.stage, Stage::Receipt | Stage::Inspecting) {
                "r applied · PgUp/PgDn · Esc"
            } else {
                "PgUp/PgDn ↑↓ Enter Esc"
            }
            .into(),
        );
        out.into_iter()
            .take(height)
            .map(|s| crate::paint::truncate_cells(&s, width))
            .collect()
    }
}
fn safe(text: &str) -> String {
    let mut chars = text.chars().filter(|c| !c.is_control());
    let mut out: String = chars.by_ref().take(4096).collect();
    if chars.next().is_some() {
        out.push_str(" … [truncated]");
    }
    out
}

