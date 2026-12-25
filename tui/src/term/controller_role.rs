use super::*;
use crate::role_child::{Panel, Stage};
impl UiLoop {
    pub(super) fn take_role_handoff(&mut self) -> Option<Panel> {
        self.transcript.role_response_id = None;
        self.transcript.role_response = None;
        let mut panel = self.role_child.take()?;
        self.scroll = panel.saved_scroll;
        panel.detached = true;
        panel.applied = None;
        panel.dismissed = true;
        if matches!(panel.stage, Stage::Sending | Stage::Uncertain) {
            panel.stage = Stage::Uncertain;
            panel.notice = "Disconnected owner: original child admission remains uncertain. No replay; inspect with /agent role-pending".into();
        } else {
            panel.stage = Stage::Refused;
            panel.notice =
                "Disconnected owner: preview is invalid. No request was replayed.".into();
        }
        Some(panel)
    }
    pub(super) fn restore_role_handoff(&mut self, panel: Option<Panel>) {
        self.role_child = panel;
    }
    pub(super) fn open_role_child(&mut self, task: Option<String>) {
        if let Some(panel) = self.role_child.as_mut() {
            panel.dismissed = false;
            panel.notice = "Retained child request reopened; no new request was submitted".into();
            self.scroll = 0;
            self.dirty = true;
            return;
        }
        let Some(task) = task else {
            self.transcript
                .show_status("No retained child role request");
            self.dirty = true;
            return;
        };
        if self.owner_action_open() {
            self.role_child_held = Some(task);
            self.transcript
                .show_status("Child role request held · it opens when the current owner action closes");
            self.dirty = true;
            return;
        }
        let request_id = format!(
            "ui-role-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        self.role_child = Some(Panel::new(
            self.client.profile().clone(),
            task,
            request_id,
            self.scroll,
        ));
        self.scroll = 0;
        self.send_role_request(serde_json::json!({"operation":"role_catalog"}));
        self.dirty = true;
    }
    fn send_role_request(&mut self, request: serde_json::Value) {
        let Some(panel) = self.role_child.as_mut() else {
            return;
        };
        match self
            .client
            .send_tracked(ox_protocol::ui::Intent::Agent { request })
        {
            Ok(id) => {
                panel.pending = Some(id.clone());
                self.transcript.role_response_id = Some(id);
            }
            Err(failure) => {
                panel.pending = failure.request_id.clone();
                self.transcript.role_response_id = failure.request_id;
                if panel.pending.is_none() {
                    panel.stage = if panel.stage == Stage::Inspecting {
                        Stage::Receipt
                    } else {
                        Stage::Refused
                    };
                    panel.notice = format!("Request was not written: {}", failure.message);
                } else {
                    panel.fail(failure.message);
                }
            }
        }
        panel.deadline = Instant::now() + Duration::from_secs(30);
    }
    fn owner_action_open(&self) -> bool {
        self.management.is_some()
            || self.management_action_pending()
            || self.selection.is_some()
            || self.creating
            || self.resuming.is_some()
            || self.hold_active
    }

    pub(super) fn poll_role_child(&mut self) {
        if self.role_child_held.is_some() && !self.owner_action_open() {
            let task = self.role_child_held.take();
            self.open_role_child(task);
        }
        let Some(panel) = self.role_child.as_mut() else {
            return;
        };
        if panel.detached {
            return;
        }
        if let Some(response) = self.transcript.role_response.take() {
            if let Err(error) = panel.accept(&response) {
                panel.fail(error);
            }
            self.dirty = true;
        }
        if panel.pending.is_some()
            && Instant::now() >= panel.deadline
            && !matches!(panel.stage, Stage::Uncertain | Stage::Refused)
        {
            panel.fail(
                "Owner reply timed out; no automatic retry. Request identity retained.".into(),
            );
            self.dirty = true;
        }
    }
    pub(super) fn role_child_key(&mut self, key: KeyEvent) -> Result<Option<i32>, String> {
        let chrome = self.footer_chrome();
        let height = usize::from(self.view.rows);
        let work = compose::work_rectangle(
            &self.transcript,
            "",
            0,
            None,
            None,
            crate::settings::autocomplete_max_visible(),
            self.view.main_width(),
            height,
            &chrome,
        );
        let current_height = height.saturating_sub(work.view.height);
        let Some(panel) = self.role_child.as_mut() else {
            return Ok(None);
        };
        if panel.view_width.get() != self.view.main_width()
            || panel.view_height.get() != current_height
        {
            panel.invalidate_view();
        }
        let request = match key.code {
            KeyCode::Esc => {
                if matches!(panel.stage, Stage::Sending | Stage::Uncertain) {
                    panel.notice="Child admission outcome uncertain; request retained with no automatic retry".into();
                    self.transcript
                        .show_warning(&format!("{}: {}", panel.spawn["request_id"], panel.notice));
                    panel.dismissed = true;
                    self.scroll = panel.saved_scroll;
                } else {
                    self.scroll = panel.saved_scroll;
                    self.role_child = None;
                    self.transcript.role_response_id = None;
                    self.transcript.role_response = None;
                }
                None
            }
            KeyCode::Up => {
                panel.select(-1);
                None
            }
            KeyCode::Down => {
                panel.select(1);
                None
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                panel.page(key.code == KeyCode::PageDown);
                None
            }
            KeyCode::Char('r') => panel.inspect_request(),
            KeyCode::Enter => {
                if panel.stage == Stage::Choose {
                    panel.preview_request()
                } else {
                    panel.admission_request()
                }
            }
            _ => None,
        };
        if let Some(request) = request {
            self.send_role_request(request);
        }
        self.dirty = true;
        Ok(None)
    }
    pub(super) fn role_child_rows(&self, chrome: &compose::FooterChrome) -> Option<Vec<String>> {
        let panel = self.role_child.as_ref().filter(|p| !p.dismissed)?;
        let width = self.view.main_width();
        let height = usize::from(self.view.rows);
        let work = compose::work_rectangle(
            &self.transcript,
            "",
            0,
            None,
            None,
            crate::settings::autocomplete_max_visible(),
            width,
            height,
            chrome,
        );
        Some(panel.rows(width, height.saturating_sub(work.view.height)))
    }
}

