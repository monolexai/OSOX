use super::{CompactionQueued, Transcript};
use serde_json::Value;

impl Transcript {
    pub fn track_submitted_draft(&mut self, id: String, item: CompactionQueued) {
        self.submitted_drafts.push((id, item));
    }

    pub fn retain_rejected_drafts(&mut self, items: impl IntoIterator<Item = CompactionQueued>) {
        self.rejected_drafts.extend(items);
        self.show_error("Draft retained; Alt+Up restores it without automatic resubmission");
    }

    pub fn take_rejected_drafts(&mut self) -> Vec<CompactionQueued> {
        std::mem::take(&mut self.rejected_drafts)
    }

    pub(super) fn settle_submitted_draft(&mut self, event: &Value) {
        if event["command"] != "submit_queued" { return; }
        let Some(id) = event["id"].as_str() else { return; };
        let Some(index) = self.submitted_drafts.iter().position(|(pending, _)| pending == id) else { return; };
        let (_, item) = self.submitted_drafts.remove(index);
        if event["success"] != true { self.retain_rejected_drafts([item]); }
    }
}

