use super::*;

impl UiLoop {
    pub(super) fn follow_turn(&mut self) -> Option<i32> {
        let Some(label) = crate::follow::wanted() else {
            self.follow_said = None;
            return None;
        };
        if self.follow_said.as_deref() != Some(label.as_str()) {
            self.transcript.show_status(&crate::follow::notice(&label));
            self.follow_said = Some(label);
            self.dirty = true;
        }
        if !crate::follow::due(self.outer_focus, self.last_input.elapsed()) || self.follow_blocker().is_some() {
            return None;
        }
        self.shutdown_ui_extensions();
        self.device.release();
        Some(crate::follow::EXIT_CODE)
    }

    pub(super) fn follow_blocker(&self) -> Option<&'static str> {
        if self.configured_mode.is_normal_buffer() {
            return Some("a normal-buffer view");
        }
        if self.client.owns_fresh_stdio() {
            return Some("a view that owns its runtime's stdio");
        }
        if !self.input.is_empty() || self.drafts.holds_text() || !self.memo_drafts.is_empty()
            || !self.management_drafts.is_empty() || !self.management_form_drafts.is_empty() {
            return Some("a draft");
        }
        if self.hold_active || !self.held_input.is_empty() || !self.ready.is_empty() || !self.pending.is_empty()
            || self.terminal_input.pending() {
            return Some("input not yet handled");
        }
        if self.transcript.streaming || self.owes_a_response()
            || self.bound.as_ref().is_some_and(|bound| bound.submitted.is_some()) {
            return Some("a reply or a receipt still owed");
        }
        if self.selection.is_some() || self.pending_bind.is_some() || self.resuming.is_some() || self.creating
            || !self.making.is_empty() || self.create_context_pending.is_some() || !self.source_actions.is_empty()
            || self.change_reading.is_some() || self.workspace_sources.switching() || self.turn_selection.busy() {
            return Some("an operation under way");
        }
        if self.management_action_pending() || self.management_pending.is_some() || !self.management_uncertain.is_empty()
            || !self.closing_effects.is_empty() || self.frontend.pending.is_some() || self.frontend.prepared.is_some()
            || self.frontend.pairing.is_some() {
            return Some("an action waiting for its answer");
        }
        if self.overlay.is_some() || self.palette.is_some() || self.workzone_picker.is_some()
            || self.composer_picker.is_some() || self.plan_review.is_some() || self.side_question.is_some()
            || self.card_picker.is_some() || self.packs_manager.is_some() || self.section_memo_edit.is_some()
            || self.role_child.is_some() || self.management.is_some() || self.create_review.is_some()
            || self.create_chooser.is_some() || self.offer_step.is_some() || self.new_session.is_some() {
            return Some("a dialog or menu open");
        }
        if self.tty.busy() || self.select.is_dragging() || self.select_clear_at.is_some() {
            return Some("a terminal action under way");
        }
        None
    }
}

