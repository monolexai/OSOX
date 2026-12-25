use unicode_segmentation::UnicodeSegmentation;
use lib_terminal_io::event::{KeyCode, KeyEvent, KeyModifiers};

pub(super) fn edit_local_key(input: &mut LineEditor, key: KeyEvent) -> bool {
    match (key.modifiers, key.code) {
        (KeyModifiers::CONTROL, KeyCode::Char('a') | KeyCode::Home) => input.home(),
        (KeyModifiers::CONTROL, KeyCode::Char('e') | KeyCode::End) => input.end(),
        (KeyModifiers::CONTROL, KeyCode::Char('b')) => input.left(),
        (KeyModifiers::CONTROL, KeyCode::Char('f')) => input.right(),
        (KeyModifiers::CONTROL, KeyCode::Left) => input.word_left(),
        (KeyModifiers::CONTROL, KeyCode::Right) => input.word_right(),
        (KeyModifiers::CONTROL, KeyCode::Char('u')) => input.delete_to_start(),
        (KeyModifiers::CONTROL, KeyCode::Char('k')) => input.delete_to_end(),
        (KeyModifiers::CONTROL, KeyCode::Char('w')) => input.delete_word(),
        (KeyModifiers::CONTROL, KeyCode::Char('j')) => input.insert('\n'),
        (KeyModifiers::SHIFT, KeyCode::Enter) => input.insert('\n'),
        (KeyModifiers::NONE, KeyCode::Left) => input.left(),
        (KeyModifiers::NONE, KeyCode::Right) => input.right(),
        (KeyModifiers::NONE, KeyCode::Backspace) => input.backspace(),
        (KeyModifiers::NONE, KeyCode::Delete) => input.delete(),
        (KeyModifiers::ALT, KeyCode::Left | KeyCode::Char('b')) => input.word_left(),
        (KeyModifiers::ALT, KeyCode::Right | KeyCode::Char('f')) => input.word_right(),
        (KeyModifiers::ALT, KeyCode::Backspace) => input.delete_word(),
        (KeyModifiers::ALT, KeyCode::Delete | KeyCode::Char('d')) => input.delete_word_forward(),
        (modifiers, KeyCode::Char(ch)) if modifiers.is_empty() || modifiers == KeyModifiers::SHIFT => input.insert(ch),
        _ => return false,
    }
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LastAction {
    #[default]
    None,
    Kill,
    Yank,
    TypeWord,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum JumpDir {
    #[default]
    Forward,
    Backward,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct KillRing {
    entries: Vec<String>,
}

impl KillRing {
    fn push(&mut self, text: String, prepend: bool, accumulate: bool) {
        if text.is_empty() {
            return;
        }
        if accumulate {
            if let Some(last) = self.entries.last_mut() {
                if prepend {
                    *last = format!("{text}{last}");
                } else {
                    last.push_str(&text);
                }
                return;
            }
        }
        self.entries.push(text);
        if self.entries.len() > 60 {
            self.entries.remove(0);
        }
    }

    fn peek(&self) -> Option<&str> {
        self.entries.last().map(String::as_str)
    }

    fn rotate(&mut self) {
        if self.entries.len() > 1 {
            let last = self.entries.pop().expect("len > 1");
            self.entries.insert(0, last);
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Atom {
    start:usize,
    end:usize,
    payload:std::sync::Arc<str>,
    image:bool,
    reference:Option<ReferenceKind>,
}

static NOTE_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn next_note_revision() -> u64 {
    NOTE_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

#[derive(Clone, Debug)]
pub(super) struct Notes {
    base: u64,
    edits: Vec<(u64, usize, usize, usize)>,
    pub(super) marks: Vec<crate::composer_notes::Mark>,
    pub(super) note: Option<String>,
    pub(super) own: bool,
    heard: bool,
}

impl Default for Notes {
    fn default() -> Self {
        Self { base: next_note_revision(), edits: Vec::new(), marks: Vec::new(), note: None, own: false, heard: false }
    }
}

impl Notes {
    pub(super) fn revision(&self) -> u64 {
        self.edits.last().map_or(self.base, |edit| edit.0)
    }

    pub(super) fn heard(&mut self) {
        self.heard = true;
    }

    fn edited(&mut self, start: usize, end: usize, inserted: usize) {
        let revision = next_note_revision();
        if self.heard { self.edits.push((revision, start, end, inserted)); } else { self.base = revision; }
        self.marks.retain_mut(|mark| {
            if mark.end <= start { return true; }
            if mark.start < end { return false; }
            mark.start = mark.start - (end - start) + inserted;
            mark.end = mark.end - (end - start) + inserted;
            true
        });
        if !self.marks.iter().any(|mark| mark.on) { self.note = None; }
        self.own = true;
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn map(&self, rev: u64, start: usize, end: usize) -> Option<(usize, usize)> {
        let from = if rev == self.base { 0 } else { self.edits.iter().position(|edit| edit.0 == rev)? + 1 };
        self.edits[from..].iter().try_fold((start, end), |(start, end), &(_, at, to, inserted)| {
            if end <= at { Some((start, end)) }
            else if start >= to { Some((start - (to - at) + inserted, end - (to - at) + inserted)) }
            else { None }
        })
    }

    fn settle(&mut self, rev: u64) {
        if let Some(at) = self.edits.iter().position(|edit| edit.0 == rev) {
            self.base = rev;
            self.edits.drain(..=at);
        }
    }
}

#[derive(Clone, Debug)]
struct HistoryDraft {
    text: String,
    cursor: usize,
    atoms: Vec<Atom>,
    atom_serial: u64,
    submitted: String,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum ReferenceKind {Skill,Model}

#[derive(Clone, Debug, Default)]
pub(super) struct LineEditor {
    pub(super) text: String,
    pub(super) cursor: usize,
    kill: KillRing,
    pub(super) last: LastAction,
    pub(super) yank_len: usize,
    atoms: Vec<Atom>,
    atom_serial:u64,
    history_draft: Option<HistoryDraft>,
    undo: Vec<(String, usize, Vec<Atom>)>,
    redo: Vec<(String, usize, Vec<Atom>)>,
    pub(super) jump: Option<JumpDir>,
    pub(super) preferred_visual_col: Option<usize>,
    pub(super) content_revision: u64,
    pub(super) notes: Notes,
    pastes: Vec<(u64, usize)>,
}

impl PartialEq for LineEditor {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.cursor == other.cursor && self.kill == other.kill
            && self.last == other.last && self.yank_len == other.yank_len && self.undo == other.undo
            && self.redo == other.redo && self.atoms==other.atoms
            && self.jump == other.jump && self.preferred_visual_col == other.preferred_visual_col
    }
}

impl Eq for LineEditor {}

impl LineEditor {
    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    pub(super) fn submission_text(&self)->String {
        let mut prefix=String::new();
        for kind in [ReferenceKind::Model,ReferenceKind::Skill] {
            for atom in self.atoms.iter().filter(|atom|atom.reference==Some(kind)) {prefix.push_str(&atom.payload);prefix.push(' ');}
        }
        if prefix.is_empty(){return self.expanded_range(0,self.text.chars().count());}
        let mut body=String::new();let mut at=0;
        for atom in &self.atoms {
            body.push_str(&self.text[self.byte_at(at)..self.byte_at(atom.start)]);
            if atom.reference.is_none(){body.push_str(&atom.payload);}
            at=atom.end;
        }
        body.push_str(&self.text[self.byte_at(at)..]);prefix.push_str(body.trim_start());prefix
    }

    pub(super) fn submission_cursor(&self)->usize {
        self.expanded_range(0,self.cursor).chars().count()
    }

    pub(super) fn draft_copy(&self)->Self {
        Self{text:self.text.clone(),cursor:self.cursor,atoms:self.atoms.clone(),atom_serial:self.atom_serial,..Self::default()}
    }

    pub(super) fn restore_draft(&mut self,mut draft:Self) {
        draft.content_revision=self.content_revision.wrapping_add(1);
        *self=draft;
        self.notes.reset();
    }

    pub(super) fn on_note(&self)->bool {
        self.notes.marks.iter().any(|mark|mark.start<=self.cursor&&self.cursor<=mark.end)
    }

    pub(super) fn note_at_caret(&self)->Option<&str> {
        self.notes.marks.iter().any(|mark|mark.on&&mark.start<=self.cursor&&self.cursor<=mark.end)
            .then_some(self.notes.note.as_deref()).flatten()
    }

    pub(super) fn take_note_view(&mut self,view:&crate::composer_notes::View) {
        let length=self.text.chars().count();
        let marks:Vec<_>=view.marks.iter().filter_map(|mark|self.notes.map(view.rev,mark.start,mark.end)
            .filter(|(_,end)|*end<=length).map(|(start,end)|crate::composer_notes::Mark{start,end,on:mark.on})).collect();
        self.notes.note=view.note.clone().filter(|_|marks.iter().any(|mark|mark.on));
        self.notes.marks=marks;
        self.notes.settle(view.rev);
    }

    pub(super) fn apply_note_write(&mut self,rev:u64,write:&crate::composer_notes::Write)->bool {
        let Some((start,end))=self.notes.map(rev,write.start,write.end).filter(|(_,end)|*end<=self.text.chars().count()) else {return false;};
        let caret=self.cursor;let inserted=write.text.chars().count();
        self.push_undo();
        let after=self.replace_chars(start,end,&write.text);
        self.cursor=match write.cursor {
            Some(at)=>start+at.min(inserted),
            None if caret<=start=>caret,
            None if caret>=end=>caret-(end-start)+inserted,
            None=>after,
        };
        self.notes.own=false;
        self.last=LastAction::None;self.yank_len=0;self.preferred_visual_col=None;
        true
    }

    pub(super) fn save_history_draft(&mut self) -> String {
        let submitted=self.submission_text();
        self.history_draft=Some(HistoryDraft {text:self.text.clone(),cursor:self.cursor,
            atoms:self.atoms.clone(),atom_serial:self.atom_serial,submitted:submitted.clone()});
        submitted
    }

    pub(super) fn restore_history_draft(&mut self, submitted: &str) {
        let Some(draft)=self.history_draft.take().filter(|draft|draft.submitted==submitted) else {
            self.set(submitted.to_owned());return;
        };
        self.set(draft.text);
        self.cursor=draft.cursor;
        self.atoms=draft.atoms;
        self.atom_serial=self.atom_serial.max(draft.atom_serial);
    }

    pub(super) fn has_owned_atoms(&self)->bool { !self.atoms.is_empty() }

    pub(super) fn restore_history_entry(&mut self, draft: &Self) {
        self.set(draft.text.clone());
        self.cursor=draft.cursor;
        self.atoms=draft.atoms.clone();
        self.atom_serial=self.atom_serial.max(draft.atom_serial);
    }

    pub(super) fn paste(&mut self,text:&str) {
        let text=crate::work::draft::normalize(text);
        let lines=text.lines().count();
        if let Some(at)=self.atoms.iter().find(|atom|!atom.image&&atom.reference.is_none()&&atom.payload.as_ref()==text.as_ref()).map(|atom|atom.start) {
            self.expand_atom_at(at);return;
        }
        if lines>=3||text.chars().count()>240 {
            self.atom_serial=self.atom_serial.wrapping_add(1);
            self.insert_atom(&format!("[Paste #{} · {lines} lines]",self.atom_serial),&text);
        } else {self.insert_str(&text);}
    }

    pub(super) fn expect_paste(&mut self,id:u64) {self.pastes.push((id,self.cursor));}

    pub(super) fn expects_paste(&self,id:u64)->bool {self.pastes.iter().any(|paste|paste.0==id)}

    pub(super) fn take_paste(&mut self,id:u64)->Option<usize> {
        let index=self.pastes.iter().position(|paste|paste.0==id)?;
        Some(self.pastes.remove(index).1)
    }

    pub(super) fn paste_landed(&mut self,id:u64,at:usize,grown:usize) {
        for paste in self.pastes.iter_mut().filter(|paste|paste.0>id&&paste.1==at) {paste.1+=grown;}
    }

    pub(super) fn forget_pastes(&mut self) {self.pastes.clear();}

    pub(super) fn insert_atom(&mut self,label:&str,payload:&str) {
        self.snap_cursor(true);
        let start=self.cursor;
        self.insert_str(label);
        if self.cursor>start {
            self.atoms.push(Atom{start,end:self.cursor,payload:std::sync::Arc::from(payload),image:false,reference:None});
            self.atoms.sort_by_key(|atom|atom.start);
        }
    }

    pub(super) fn insert_image(&mut self,reference:&str) {
        let old_cursor=self.cursor;let old_len=self.text.chars().count();
        let at=self.atoms.iter().filter(|atom|atom.image).last().map_or(0,|atom|
            atom.end+usize::from(self.text.chars().nth(atom.end)==Some(' ')));
        let number=self.atoms.iter().filter(|atom|atom.image).count()+1;
        self.push_undo();
        let end=self.replace_chars(at,at,&format!("[Image #{number}] "));
        self.atoms.push(Atom{start:at,end:end-1,payload:std::sync::Arc::from(reference),image:true,reference:None});
        self.atoms.sort_by_key(|atom|atom.start);
        self.cursor=old_cursor+if old_cursor>=at {self.text.chars().count()-old_len}else{0};
        self.last=LastAction::None;self.yank_len=0;self.preferred_visual_col=None;
    }

    pub(super) fn expand_atom_at(&mut self,index:usize)->bool {
        let Some(atom)=self.atoms.iter().find(|atom|index>=atom.start&&index<atom.end).cloned() else{return false;};
        self.push_undo();
        self.cursor=self.replace_chars(atom.start,atom.end,&atom.payload);
        self.last=LastAction::None;self.yank_len=0;self.preferred_visual_col=None;
        true
    }

    fn reference_prefix_end(&self)->usize {
        let chars:Vec<_>=self.text.chars().collect();let mut at=0;
        while at<chars.len() {
            if chars[at].is_whitespace(){at+=1;continue;}
            if let Some(atom)=self.atoms.iter().find(|atom|atom.start==at&&(atom.image||atom.reference.is_some())) {at=atom.end;}
            else {break;}
        }
        at
    }

    pub(super) fn reference_query(&self)->Option<(usize,ReferenceKind,String)> {
        let start=self.reference_prefix_end();if start>self.cursor{return None;}
        let text=&self.text[self.byte_at(start)..self.byte_at(self.cursor)];
        let (kind,query)=if let Some(query)=text.strip_prefix('$') {(ReferenceKind::Skill,query)}
            else if let Some(query)=text.strip_prefix('^'){(ReferenceKind::Model,query)}else{return None;};
        (!query.chars().any(char::is_whitespace)).then(||(start,kind,query.to_owned()))
    }

    pub(super) fn insert_reference(&mut self,kind:ReferenceKind,label:&str,grammar:&str)->bool {
        let Some((start,current,_))=self.reference_query() else{return false;};
        if current!=kind{return false;}
        self.push_undo();self.cursor=self.replace_chars(start,self.cursor,"");
        let old:Vec<_>=self.atoms.iter().filter(|atom|atom.reference==Some(kind)).map(|atom|(atom.start,atom.end)).collect();
        for (start,end) in old.into_iter().rev(){self.replace_chars(start,end,"");}
        let at=self.reference_prefix_end();let end=self.replace_chars(at,at,&format!("{label} "));
        self.atoms.push(Atom{start:at,end:end-1,payload:std::sync::Arc::from(grammar),image:false,reference:Some(kind)});
        self.atoms.sort_by_key(|atom|atom.start);self.cursor=end;
        self.last=LastAction::None;self.yank_len=0;self.preferred_visual_col=None;true
    }

    fn expanded_range(&self,start:usize,end:usize)->String {
        let mut text=String::new();let mut at=start;
        for atom in self.atoms.iter().filter(|atom|atom.start>=start&&atom.end<=end) {
            text.push_str(&self.text[self.byte_at(at)..self.byte_at(atom.start)]);
            text.push_str(&atom.payload);at=atom.end;
        }
        text.push_str(&self.text[self.byte_at(at)..self.byte_at(end)]);text
    }

    fn atomic_range(&self,mut start:usize,mut end:usize)->(usize,usize) {
        for atom in &self.atoms {
            if start==end&&start>atom.start&&start<atom.end {return (atom.end,atom.end);}
            if start<atom.end&&end>atom.start {start=start.min(atom.start);end=end.max(atom.end);}
        }
        (start,end)
    }

    fn replace_chars(&mut self,start:usize,end:usize,text:&str)->usize {
        let (start,end)=self.atomic_range(start,end);
        let inserted=text.chars().count();let removed=end-start;
        self.text.replace_range(self.byte_at(start)..self.byte_at(end),text);
        self.atoms.retain_mut(|atom| {
            if atom.start<end&&atom.end>start {return false;}
            if atom.start>=end {atom.start=atom.start-removed+inserted;atom.end=atom.end-removed+inserted;}
            true
        });
        self.notes.edited(start,end,inserted);
        for (_,at) in &mut self.pastes {
            if *at>=end&&*at>start {*at=*at-removed+inserted;} else if *at>start {*at=start;}
        }
        let mut cursor=start+inserted;
        self.renumber_images(&mut cursor);cursor
    }

    fn renumber_images(&mut self,cursor:&mut usize) {
        let mut number=0;
        for index in 0..self.atoms.len() {
            if !self.atoms[index].image {continue;}
            number+=1;
            let (start,end)=(self.atoms[index].start,self.atoms[index].end);
            let label=format!("[Image #{number}]");let old=end-start;let new=label.chars().count();
            if self.text[self.byte_at(start)..self.byte_at(end)]==label {continue;}
            self.text.replace_range(self.byte_at(start)..self.byte_at(end),&label);
            self.notes.edited(start,end,new);
            self.atoms[index].end=start+new;
            for atom in self.atoms.iter_mut().skip(index+1) {atom.start=atom.start-old+new;atom.end=atom.end-old+new;}
            if *cursor>=end {*cursor=*cursor-old+new;}else if *cursor>start {*cursor=start+new;}
        }
    }

    pub(super) fn snap_cursor(&mut self,forward:bool) {
        if let Some(atom)=self.atoms.iter().find(|atom|self.cursor>atom.start&&self.cursor<atom.end) {
            self.cursor=if forward {atom.end}else{atom.start};
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.content_revision = self.content_revision.wrapping_add(1);
        self.notes.reset();
        self.pastes.clear();
        self.text.clear();
        self.atoms.clear();
        self.cursor = 0;
        self.last = LastAction::None;
        self.yank_len = 0;
        self.undo.clear();
        self.redo.clear();
        self.jump = None;
        self.preferred_visual_col = None;
    }

    pub(super) fn set(&mut self, text: String) {
        self.redo.clear();
        self.content_revision = self.content_revision.wrapping_add(1);
        self.notes.reset();
        let text = crate::work::draft::normalize(&text).into_owned();
        self.cursor = text.chars().count();
        self.text = text;
        self.atoms.clear();
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
        self.assert_clean();
    }

    fn assert_clean(&self) {
        debug_assert!(
            !self
                .text
                .chars()
                .any(|ch| ch == '\r' || (ch.is_control() && ch != '\n' && ch != '\t')),
            "draft kept a control character"
        );
    }

    pub(super) fn insert(&mut self, ch: char) {
        let ch = if ch == '\r' { '\n' } else { ch };
        if ch.is_control() && ch != '\n' && ch != '\t' {
            return;
        }
        if ch.is_whitespace() || self.last != LastAction::TypeWord {
            self.push_undo();
        }
        self.cursor=self.replace_chars(self.cursor,self.cursor,&ch.to_string());
        self.last = LastAction::TypeWord;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn insert_str(&mut self, text: &str) {
        let text = crate::work::draft::normalize(text);
        if text.is_empty() {
            return;
        }
        self.push_undo();
        self.cursor=self.replace_chars(self.cursor,self.cursor,&text);
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
        self.assert_clean();
    }

    pub(super) fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.push_undo();
        self.cursor=self.replace_chars(self.previous_grapheme(),self.cursor,"");
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn delete(&mut self) {
        if self.cursor >= self.text.chars().count() {
            return;
        }
        self.push_undo();
        self.cursor=self.replace_chars(self.cursor,self.next_grapheme(),"");
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn left(&mut self) {
        self.cursor = self.previous_grapheme();
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn right(&mut self) {
        let len = self.text.chars().count();
        if self.cursor < len {
            self.cursor = self.next_grapheme();
        }
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn home(&mut self) {
        self.cursor = logical_line_range(&self.text, self.cursor).0;
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn end(&mut self) {
        self.cursor = logical_line_range(&self.text, self.cursor).1;
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn word_left(&mut self) {
        self.cursor = word_left_index(&self.text, self.cursor);
        self.snap_cursor(false);
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn word_right(&mut self) {
        self.cursor = word_right_index(&self.text, self.cursor);
        self.snap_cursor(true);
        self.last = LastAction::None;
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    pub(super) fn delete_to_start(&mut self) {
        let (start, _) = logical_line_range(&self.text, self.cursor);
        if self.cursor > start {
            self.kill_range(start, self.cursor, true);
        } else if start > 0 {
            self.kill_range(start - 1, start, true);
        }
    }

    pub(super) fn delete_to_end(&mut self) {
        let (_, end) = logical_line_range(&self.text, self.cursor);
        let len = self.text.chars().count();
        if self.cursor < end {
            self.kill_range(self.cursor, end, false);
        } else if end < len {
            self.kill_range(end, end + 1, false);
        }
    }

    pub(super) fn delete_word(&mut self) {
        let (start, _) = logical_line_range(&self.text, self.cursor);
        if self.cursor == start && start > 0 {
            self.kill_range(start - 1, start, true);
            return;
        }
        let end = self.cursor;
        let from = word_left_index(&self.text, end);
        self.kill_range(from, end, true);
    }

    pub(super) fn delete_word_forward(&mut self) {
        let (_, end) = logical_line_range(&self.text, self.cursor);
        let len = self.text.chars().count();
        if self.cursor == end && end < len {
            self.kill_range(end, end + 1, false);
            return;
        }
        let start = self.cursor;
        let to = word_right_index(&self.text, start);
        self.kill_range(start, to, false);
    }

    pub(super) fn char_before_cursor(&self) -> Option<char> {
        if self.cursor == 0 {
            return None;
        }
        self.text.chars().nth(self.cursor - 1)
    }

    pub(super) fn yank(&mut self) {
        let Some(text) = self.kill.peek().map(str::to_string) else {
            return;
        };
        self.push_undo();
        self.preferred_visual_col = None;
        self.insert_killed(&text);
    }

    pub(super) fn yank_pop(&mut self) {
        if self.last != LastAction::Yank || self.kill.len() <= 1 {
            return;
        }
        self.push_undo();
        let start = self.cursor.saturating_sub(self.yank_len);
        self.cursor=self.replace_chars(start,self.cursor,"");
        self.kill.rotate();
        if let Some(text) = self.kill.peek().map(str::to_string) {
            self.insert_killed(&text);
        }
    }

    fn insert_killed(&mut self, text: &str) {
        let n = text.chars().count();
        self.cursor=self.replace_chars(self.cursor,self.cursor,text);
        self.yank_len = n;
        self.last = LastAction::Yank;
    }

    fn kill_range(&mut self, start: usize, end: usize, prepend: bool) {
        if start >= end {
            return;
        }
        self.push_undo();
        let (start,end)=self.atomic_range(start,end);
        let killed=self.expanded_range(start,end);
        self.kill
            .push(killed, prepend, self.last == LastAction::Kill);
        self.last = LastAction::Kill;
        self.cursor=self.replace_chars(start,end,"");
        self.yank_len = 0;
        self.preferred_visual_col = None;
    }

    fn push_undo(&mut self) {
        self.redo.clear();
        self.content_revision = self.content_revision.wrapping_add(1);
        self.undo.push((self.text.clone(), self.cursor,self.atoms.clone()));
        if self.undo.len()>60 {self.undo.remove(0);}
    }

    pub(super) fn undo(&mut self) {
        let Some((text, cursor,atoms)) = self.undo.pop() else {
            return;
        };
        self.redo.push((self.text.clone(),self.cursor,self.atoms.clone()));
        if self.redo.len()>60 {self.redo.remove(0);}
        self.content_revision = self.content_revision.wrapping_add(1);
        self.notes.reset();
        self.text = text;
        self.atoms=atoms;
        self.cursor = cursor;
        self.last = LastAction::None;
        self.yank_len = 0;
        self.jump = None;
        self.preferred_visual_col = None;
    }

    pub(super) fn redo(&mut self) {
        let Some((text,cursor,atoms))=self.redo.pop() else{return;};
        self.undo.push((self.text.clone(),self.cursor,self.atoms.clone()));
        self.content_revision=self.content_revision.wrapping_add(1);
        self.notes.reset();
        self.text=text;self.atoms=atoms;self.cursor=cursor;self.last=LastAction::None;
        self.yank_len=0;self.jump=None;self.preferred_visual_col=None;
    }

    pub(super) fn begin_jump(&mut self, dir: JumpDir) {
        if self.jump == Some(dir) {
            self.jump = None;
            return;
        }
        self.jump = Some(dir);
    }

    pub(super) fn jump_to(&mut self, ch: char, dir: JumpDir) {
        let chars: Vec<char> = self.text.chars().collect();
        match dir {
            JumpDir::Forward => {
                let start = self.cursor.saturating_add(1);
                if start < chars.len() {
                    if let Some(off) = chars[start..].iter().position(|&c| c == ch) {
                        self.cursor = start + off;
                    }
                }
            }
            JumpDir::Backward => {
                if self.cursor > 0 {
                    if let Some(i) = chars[..self.cursor].iter().rposition(|&c| c == ch) {
                        self.cursor = i;
                    }
                }
            }
        }
        self.snap_cursor(dir==JumpDir::Forward);
        self.last = LastAction::None;
        self.yank_len = 0;
        self.jump = None;
        self.preferred_visual_col = None;
    }

    fn byte_at(&self, chars: usize) -> usize {
        self.text.chars().take(chars).map(char::len_utf8).sum()
    }

    pub(super) fn before_cursor(&self) -> String {
        self.text.chars().take(self.cursor).collect()
    }

    fn previous_grapheme(&self) -> usize {
        if let Some(atom)=self.atoms.iter().find(|atom|self.cursor>atom.start&&self.cursor<=atom.end) {return atom.start;}
        let at = self.byte_at(self.cursor);
        let start = self
            .text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .take_while(|index| *index < at)
            .last()
            .unwrap_or(0);
        self.text[..start].chars().count()
    }

    fn next_grapheme(&self) -> usize {
        if let Some(atom)=self.atoms.iter().find(|atom|self.cursor>=atom.start&&self.cursor<atom.end) {return atom.end;}
        let at = self.byte_at(self.cursor);
        let end = self
            .text
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .find(|index| *index > at)
            .unwrap_or(self.text.len());
        self.text[..end].chars().count()
    }

    pub(super) fn replace_before(&mut self, new_before: String) {
        self.content_revision = self.content_revision.wrapping_add(1);
        let new_before = crate::work::draft::normalize(&new_before).into_owned();
        let common=self.text.chars().take(self.cursor).zip(new_before.chars()).take_while(|(a,b)|a==b).count();
        let suffix:String=new_before.chars().skip(common).collect();
        self.cursor=self.replace_chars(common,self.cursor,&suffix);
        self.last = LastAction::None;
        self.yank_len = 0;
        self.assert_clean();
    }
}

pub(super) fn logical_line_range(text: &str, cursor: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let cur = cursor.min(chars.len());
    let mut start = cur;
    while start > 0 && chars[start - 1] != '\n' {
        start -= 1;
    }
    let mut end = cur;
    while end < chars.len() && chars[end] != '\n' {
        end += 1;
    }
    (start, end)
}

fn word_left_index(text: &str, cursor: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut i = cursor.min(chars.len());
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !chars[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

fn word_right_index(text: &str, cursor: usize) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut i = cursor.min(chars.len());
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    while i < chars.len() && !chars[i].is_whitespace() {
        i += 1;
    }
    i
}

pub(super) fn edit_in_file(text: &str, run: impl FnOnce(&std::path::Path) -> Result<(), String>) -> Result<(), String> {
    let path = history_file(text)?;
    let result = run(&path);
    let _ = std::fs::remove_file(&path);
    result
}

pub(super) fn run_editor(path: &std::path::Path) -> Result<(), String> {
    let status = super::editor_process(&super::external_editor_command(), path)?
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("external editor failed".into())
    }
}

fn history_file(text: &str) -> Result<std::path::PathBuf, String> {
    use std::io::Write as _;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let mut attempt: u64 = 0;
    loop {
        let path = std::env::temp_dir().join(format!("ox-history-{}-{stamp}-{attempt}.txt", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(text.as_bytes()) {
                    let _ = std::fs::remove_file(&path);
                    return Err(error.to_string());
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
        attempt = attempt.wrapping_add(1);
    }
}

