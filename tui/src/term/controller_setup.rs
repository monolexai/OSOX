use super::*;
use crate::runtime_setup::*;

pub(super) fn command_role(name: &str) -> Option<Option<RuntimeSetupRole>> {
    Some(match name {
        "runtime" => None,
        "account" => Some(RuntimeSetupRole::AccountStatus),
        "login" => Some(RuntimeSetupRole::Authenticate),
        "logout" => Some(RuntimeSetupRole::SignOut),
        "providers" => Some(RuntimeSetupRole::Providers),
        "runtime-settings" => Some(RuntimeSetupRole::NativeConfiguration),
        "doctor" => Some(RuntimeSetupRole::Diagnostics),
        _ => return None,
    })
}
impl UiLoop {
    pub(super) fn root_native_setup_available(&self) -> bool {
        self.bound.is_none()
            && !self.client.is_unattached()
            && self.profile.has(ox_protocol::ui::Capability::Auth)
    }

    fn signs_in_here(&self) -> bool {
        self.bound.is_none()
            && (self.client.is_unattached()
                || self.profile.has(ox_protocol::ui::Capability::Auth))
    }

    pub(super) fn with_runtime_setup_commands(
        &self,
        mut items: Vec<slash::SlashItem>,
    ) -> Vec<slash::SlashItem> {
        let own = self.signs_in_here();
        if own {
            for item in slash::sign_in_items() {
                if !items.iter().any(|known| known.value == item.value) { items.push(item); }
            }
        }
        if self.terminals.runtime_setup().is_some() || self.root_native_setup_available() {
            for (name, description) in [
                (
                    "runtime",
                    "Choose a native runtime and set it up before a conversation",
                ),
                ("account", "Inspect the selected runtime account"),
                (
                    "login",
                    "Open the selected runtime's authentication methods",
                ),
                ("logout", "Review native account sign-out"),
                ("providers", "Inspect native provider routes"),
                ("runtime-settings", "Inspect native global settings"),
                ("doctor", "Inspect native runtime diagnostics"),
            ] {
                if own && matches!(name, "login" | "logout") { continue; }
                if let Some(item) = items.iter_mut().find(|item| item.value == name) {
                    item.label = format!("/{name}");
                    item.description = description.into();
                } else {
                    items.push(slash::SlashItem {
                        value: name.into(),
                        label: format!("/{name}"),
                        description: description.into(),
                    });
                }
            }
        }
        if self.terminals.runtime_manage().is_some() && !items.iter().any(|item| item.value == "runtimes") {
            items.push(slash::SlashItem {
                value: "runtimes".into(),
                label: "/runtimes".into(),
                description: "What can start on this machine, and what each runtime needs".into(),
            });
        }
        items
    }
    fn runtimes_command(&mut self, line: &str, editor: bool) -> bool {
        let Some(rest) = line.trim().strip_prefix("/runtimes") else {
            return false;
        };
        if rest.chars().next().is_some_and(|next| !next.is_whitespace()) {
            return false;
        }
        let at = Some(rest.trim()).filter(|key| !key.is_empty()).map(str::to_owned);
        self.open_runtimes(at);
        if editor {
            self.input.clear();
            self.history.reset_browse();
        }
        self.palette = None;
        true
    }
    pub(super) fn runtime_setup_command(&mut self, line: &str, editor: bool) -> bool {
        if self.runtimes_command(line, editor) {
            return true;
        }
        let Some(rest) = line.trim().strip_prefix('/') else {
            return false;
        };
        let (name, argument) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let Some(role) = command_role(name) else {
            return false;
        };
        if matches!(name, "login" | "logout") && self.signs_in_here() {
            return false;
        }
        let argument = argument.trim();
        let runtime = if argument.is_empty() {
            None
        } else if name == "runtime"
            && self.terminals.runtime_setup().is_some_and(|catalog| {
                catalog
                    .runtimes
                    .iter()
                    .any(|runtime| runtime.key == argument)
            })
        {
            Some(argument.to_owned())
        } else {
            None
        };
        let selected = self.bound.as_ref().map(|bound| bound.session.clone());
        let accepted = self.open_runtime_setup(RuntimeSetupRequest::Open {
            runtime,
            selected,
            role,
        });
        if accepted && editor {
            self.input.clear();
            self.history.reset_browse();
        }
        self.palette = None;
        true
    }
    pub(super) fn open_runtime_setup(&mut self, request: RuntimeSetupRequest) -> bool {
        self.runtimes_return = None;
        let requested_role = match &request {
            RuntimeSetupRequest::Open { role, .. } => *role,
            _ => None,
        };

        if self.root_native_setup_available() {
            let captured = self
                .native_setup
                .capture(&mut self.client, &self.runtime_bin);
            let native_open = matches!(
                &request,
                RuntimeSetupRequest::Open {
                    runtime: None,
                    selected: None,
                    ..
                }
            ) || self.native_setup.owns_request(&request);
            if native_open {
                let mut catalog = self.native_setup.catalog();
                if let Err(reason) = captured {
                    catalog.notice = reason;
                } else if let Err(reason) = self.native_setup.begin(request) {
                    catalog.notice = reason;
                } else {
                    catalog = self.native_setup.catalog();
                }
                self.setup_native = true;
                let mut overlay = Overlay::runtime_setup(catalog);
                overlay.focus_runtime_setup_role(requested_role);
                self.overlay = Some(overlay);
                self.menu_object = None;
                self.sides.focus(None);
                self.dirty = true;
                return true;
            }
        }
        let Some(mut catalog) = self.terminals.runtime_setup() else {
            self.transcript.show_warning(if self.bound.is_some() {
                "Native setup is unavailable for this selected runtime; its conversation remains usable"
            } else { "This product does not expose native runtime setup" });
            self.dirty = true;
            return false;
        };
        match self.terminals.begin_runtime_setup(request) {
            Ok(()) => {
                if let Some(current) = self.terminals.runtime_setup() {
                    catalog = current;
                }
            }
            Err(reason) => {
                catalog.panel = None;
                catalog.notice = reason;
            }
        }
        self.setup_native = false;
        let mut overlay = Overlay::runtime_setup(catalog);
        overlay.focus_runtime_setup_role(requested_role);
        self.overlay = Some(overlay);
        self.menu_object = None;
        self.sides.focus(None);
        self.dirty = true;
        true
    }
    pub(super) fn runtime_setup_request(
        &mut self,
        request: RuntimeSetupRequest,
    ) -> Result<(), String> {
        let native = self.setup_native;
        if native {
            if !matches!(request, RuntimeSetupRequest::Detach { .. }) {
                if let Err(reason) = self.native_setup.capture_for_request(
                    &request,
                    &mut self.client,
                    &self.runtime_bin,
                ) {
                    if let Some(overlay) = self.overlay.as_mut() {
                        overlay.runtime_setup_notice(&reason);
                    }
                    self.dirty = true;
                    return Ok(());
                }
            }
            let mut notice = None;
            match self.native_setup.begin(request) {
                Ok(Some(handoff)) => {
                    notice = self.run_native_setup_handoff(handoff)?;
                }
                Ok(None) => {}
                Err(reason) => notice = Some(reason),
            }
            if self.setup_native {
                if let Some(overlay) = self.overlay.as_mut() {
                    overlay.accept_runtime_setup(self.native_setup.catalog());
                    if let Some(notice) = notice {
                        overlay.runtime_setup_notice(&notice);
                    }
                }
            }
            self.dirty = true;
            return Ok(());
        }
        let mutation = matches!(request, RuntimeSetupRequest::Invoke { .. });
        let result = self.terminals.begin_runtime_setup(request);
        if let Some(overlay) = self.overlay.as_mut() {
            match result {
                Ok(()) => {
                    if mutation {
                        overlay.runtime_setup_submitted();
                    }
                    if let Some(catalog) = self.terminals.runtime_setup() {
                        overlay.accept_runtime_setup(catalog);
                    }
                }
                Err(reason) => overlay.runtime_setup_notice(&reason),
            }
        }
        self.dirty = true;
        Ok(())
    }
    fn run_native_setup_handoff(
        &mut self,
        handoff: crate::native_runtime_setup::NativeAuthHandoff,
    ) -> Result<Option<String>, String> {
        let result = handoff.run(|| self.device.release());
        let terminal_restored = result
            .as_ref()
            .err()
            .is_none_or(|error| error.terminal_restored);
        let restored = if terminal_restored {
            self.device.reacquire()
        } else {
            Ok(())
        };
        self.prev_frame.clear();
        let mut notice = None;
        let exit = match result {
            Ok(exit) => exit,
            Err(_) => {
                notice = Some(
                    "Native terminal result is unconfirmed; check its original operation"
                        .to_owned(),
                );
                crate::native_runtime_setup::NativeHandoffExit::Unknown
            }
        };
        self.native_setup.handoff_returned_for_client(
            &handoff,
            exit,
            &mut self.client,
            &self.runtime_bin,
        );
        self.dirty = true;
        if !terminal_restored || restored.is_err() {
            return Err("Native terminal ownership could not be restored".into());
        }
        Ok(notice)
    }
    pub(super) fn runtime_setup_secret(&mut self) {
        let submission = self
            .overlay
            .as_mut()
            .and_then(Overlay::take_runtime_setup_secret);
        let Some(submission) = submission else {
            return;
        };
        let result = self.terminals.begin_runtime_setup_secret(submission);
        if let Some(overlay) = self.overlay.as_mut() {
            match result {
                Ok(()) => {
                    overlay.runtime_setup_submitted();
                    if let Some(catalog) = self.terminals.runtime_setup() { overlay.accept_runtime_setup(catalog); }
                },
                Err(_) => overlay.runtime_setup_notice("Private input was not confirmed; check the original operation before entering a new value"),
            }
        }
        self.dirty = true;
    }
    pub(super) fn poll_runtime_setup(&mut self) -> Result<(), String> {
        if let Some(handoff) = self.native_setup.take_handoff() {
            let notice = self.run_native_setup_handoff(handoff)?;
            if self.setup_native {
                if let (Some(overlay), Some(notice)) = (self.overlay.as_mut(), notice) {
                    overlay.runtime_setup_notice(&notice);
                }
            }
        }
        if let Some(catalog) = self.native_setup.poll() {
            if self.setup_native {
                if let Some(overlay) = self.overlay.as_mut() {
                    self.dirty |= overlay.accept_runtime_setup(catalog);
                }
            }
        }
        if let Some(catalog) = self.terminals.poll_runtime_setup() {
            if !self.setup_native {
                if let Some(overlay) = self.overlay.as_mut() {
                    self.dirty |= overlay.accept_runtime_setup(catalog);
                }
            }
        }
        Ok(())
    }
    pub(super) fn detach_runtime_setup(&mut self, binding: Option<RuntimeSetupBinding>) {
        let request = RuntimeSetupRequest::Detach { binding };
        let native = self.setup_native;
        if native {
            let _ = self.native_setup.begin(request);
        } else {
            let _ = self.terminals.begin_runtime_setup(request);
        }
        self.setup_native = false;
    }
}

