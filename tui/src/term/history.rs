use super::LineEditor;

#[derive(Default)]
pub(super) struct History {
    pub(super) entries: Vec<String>,
    pub(super) index: Option<usize>,
    pub(super) draft: String,
    pub(super) owned: std::collections::BTreeMap<usize, LineEditor>,
}

impl History {
    pub(super) fn push_owned(&mut self, text: &str, editor: &LineEditor) {
        self.push(text);
        let Some(index)=self.entries.len().checked_sub(1).filter(|index|self.entries[*index]==text) else {return;};
        if editor.submission_text().trim()==text && editor.has_owned_atoms() {
            self.owned.insert(index,editor.draft_copy());
        } else {self.owned.remove(&index);}
    }

    fn restore_entry(&self, index: usize, editor: &mut LineEditor) {
        if let Some(draft)=self.owned.get(&index).filter(|draft|draft.submission_text().trim()==self.entries[index]) {
            editor.restore_history_entry(draft);
        } else {editor.set(self.entries[index].clone());}
    }

    pub(super) fn push(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.entries.last().is_some_and(|last| last == text) {
            self.index = None;
            self.draft.clear();
            return;
        }
        self.entries.push(text.to_string());
        self.index = None;
        self.draft.clear();
    }

    pub(super) fn reset_browse(&mut self) {
        self.index = None;
        self.draft.clear();
    }

    pub(super) fn up(&mut self, editor: &mut LineEditor) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        match self.index {
            None => {
                self.draft = editor.save_history_draft();
                self.index = Some(self.entries.len() - 1);
            }
            Some(0) => return false,
            Some(i) => self.index = Some(i - 1),
        }
        if let Some(i) = self.index {
            self.restore_entry(i,editor);
            true
        } else {
            false
        }
    }

    pub(super) fn down(&mut self, editor: &mut LineEditor) -> bool {
        match self.index {
            None => false,
            Some(i) if i + 1 >= self.entries.len() => {
                self.index = None;
                editor.restore_history_draft(&self.draft);
                true
            }
            Some(i) => {
                self.index = Some(i + 1);
                self.restore_entry(i+1,editor);
                true
            }
        }
    }
}

