use super::*;
use super::sides::Side;
pub use crate::clipboard::CopyOutcome;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyMode {
    #[default]
    Document,
    Ox,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    #[default]
    None,
    Slice(super::sides::SliceId),
    Body,
    Draft,
    Work,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct DraftState {
    pub text: String,
    pub cursor: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BodyGeometry {
    pub left: u16,
    pub top: u16,
    pub cols: u16,
    pub rows: u16,
    pub revision: u64,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum MainHit {
    Body { row:usize,col:usize },
    Board { row:usize,col:usize },
    Draft { row:usize,col:usize },
    Footer { row:usize,col:usize },
}
pub(super) fn drain_resizes(
    pending: &mut std::collections::VecDeque<Event>,
    warning: impl FnMut(&io::Error),
) -> Result<(), String> {
    drain_resizes_with(pending, warning, event::poll, event::read)
}

fn drain_resizes_with(
    pending: &mut std::collections::VecDeque<Event>,
    mut warning: impl FnMut(&io::Error),
    mut poll: impl FnMut(Duration) -> io::Result<bool>,
    mut read: impl FnMut() -> io::Result<Event>,
) -> Result<(), String> {
    for _ in 0..256 {
        match poll(Duration::ZERO) {
            Ok(true) => match read() {
                Ok(Event::Resize(..)) => {}
                Ok(event) => pending.push_back(event),
                Err(error) if is_terminal_disconnect_io(&error) => return Ok(()),
                Err(error) if terminal_input_refused(&error) => warning(&error),
                Err(error) => return Err(error.to_string()),
            },
            Ok(false) => return Ok(()),
            Err(error) if is_terminal_disconnect_io(&error) => return Ok(()),
            Err(error) if terminal_input_refused(&error) => warning(&error),
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

pub enum Press {
    Key(KeyEvent),
    Redraw,
    Tick,
    Gone,
}

pub struct Frame {
    viewport: Option<super::Viewport>,
    editor: LineEditor,
    draft_cache:std::cell::OnceCell<String>,
    focus: Focus,
    body_mode: BodyMode,
    document: Vec<String>,
    target: String,
    geometry: Option<BodyGeometry>,
    layout_revision: u64,
    work_areas: crate::work::zone::Areas,
    document_map: Vec<usize>,
    content_start: usize,
    selection: super::selection::MouseSelect,
    selected_text: Option<String>,
    board_content: Option<(usize, Vec<String>)>,
    footer_hint: Option<String>,
    pub(super) device: device::Device,
    pub(super) transcript: Transcript,
    sides: super::sides::Sides,
    scroll: usize,
    pending: std::collections::VecDeque<Event>,
    prev_frame: Vec<String>,
    prev_size: (u16, u16),
    prev_scrollbar: Option<compose::Scrollbar>,
    prev_soft_wraps: Vec<bool>,
    prev_prefix_cells: Vec<usize>,
    prev_source_suffixes: Vec<String>,
    prev_tabs: Vec<Vec<crate::ui::layout::TabCell>>,
    prev_source_maps: Vec<Option<crate::ui::mapped_text::RowMap>>,
    prev_response_sources: Vec<Option<std::sync::Arc<str>>>,
    prev_body: usize,
    prev_keys: Vec<String>,
}

impl Frame {
    pub fn workspace(title: &str) -> Result<Self, String> {
        let mut frame = Self::open_for(device::Mode::Sticky, &[])?;
        frame.transcript.clear_session_view();
        frame.transcript.record([title.to_owned()]);
        frame.transcript.session_name = title.to_owned();
        frame.set_document(&[title.to_owned()]);
        Ok(frame)
    }

    pub fn viewport(&mut self) -> Result<super::Viewport, String> {
        if let Some(view) = self.viewport {
            return Ok(view);
        }
        let view = self.device.viewport(self.sides.widths())?;
        self.viewport = Some(view);
        Ok(view)
    }

    pub fn declare_side(&mut self, side: super::sides::Side, width: usize) {
        self.sides.declare(side, width);
        self.viewport = None;
        self.geometry = None;
    }

    pub fn open_slice(
        &mut self,
        side: super::sides::Side,
        height: usize,
    ) -> super::sides::SliceId {
        self.sides.open_slice(side, height)
    }

    pub fn resize_slice(&mut self, id: super::sides::SliceId, height: usize) {
        self.sides.resize_slice(id, height);
    }

    pub fn open_bottom_slice(&mut self, side: super::sides::Side, height: usize) -> super::sides::SliceId {
        self.sides.open_bottom_slice(side, height)
    }

    pub fn slice_geometry(&mut self, id: super::sides::SliceId) -> Result<Option<BodyGeometry>, String> {
        let view = self.viewport()?;
        Ok(self.sides.allocation(id, usize::from(view.rows)).and_then(|(side, top, height)| {
            let zone = match side { Side::Left => view.left_zone(), Side::Right => view.right_zone() };
            (zone.width > 0 && height > 0).then_some(BodyGeometry {
                left: zone.start, top: top as u16, cols: zone.width, rows: height as u16,
                revision: self.layout_revision,
            })
        }))
    }

    pub fn hit_slice(&mut self, col: u16, row: u16) -> Result<Option<(super::sides::SliceId, usize, usize)>, String> {
        let view = self.viewport()?;
        for side in [Side::Left, Side::Right] {
            let zone = match side { Side::Left => view.left_zone(), Side::Right => view.right_zone() };
            if zone.range().contains(&col) && row < view.rows {
                return Ok(self.sides.hit_at(side, usize::from(row), usize::from(col-zone.start), usize::from(view.rows))
                    .map(|hit| (hit.id, hit.row, hit.col)));
            }
        }
        Ok(None)
    }

    pub fn close_slice(&mut self, id: super::sides::SliceId) {
        self.sides.close_slice(id);
    }

    pub fn set_slice_rows(&mut self, id: super::sides::SliceId, rows: &[String]) {
        for (index, slot) in self.sides.slice_slots(id).iter_mut().enumerate() {
            slot.set(rows.get(index).map_or("", String::as_str));
        }
    }

    pub fn focus_slice(&mut self, id: Option<super::sides::SliceId>) {
        self.sides.focus(id);
        self.focus = self.sides.focused().map_or(Focus::None, Focus::Slice);
    }

    pub fn focus_draft(&mut self) {
        self.sides.focus(None);
        self.focus = Focus::Draft;
    }

    pub fn focus(&self) -> Focus { self.focus }

    pub fn focus_body(&mut self) {
        self.sides.focus(None);
        self.focus = Focus::Body;
    }

    pub fn focus_work(&mut self) {
        self.sides.focus(None);
        self.focus = Focus::Work;
    }

    pub fn body_mode(&self) -> BodyMode { self.body_mode }

    pub fn set_body_mode(&mut self, mode: BodyMode) -> Result<(), String> {
        if mode != self.body_mode {
            self.body_mode = mode;
            self.scroll = 0;
            self.prev_frame.clear();
            self.geometry = None;
        }
        Ok(())
    }

    pub fn select_target(&mut self, identity: &str) {
        self.target = identity.to_owned();
        self.board_content=None;
        self.selection.clear();
        self.selected_text=None;
        self.body_mode = BodyMode::Document;
        self.scroll = 0;
        self.transcript.clear_session_view();
        self.prev_frame.clear();
        self.geometry = None;
        self.focus_work();
    }

    pub fn set_document(&mut self, rows: &[String]) {
        self.document = rows.iter().take(4096).map(|row| crate::paint::safe_row(row)).collect();
        self.body_mode = BodyMode::Document;
        self.prev_frame.clear();
    }

    pub fn set_title(&mut self, title: &str) {
        self.transcript.session_name = title.to_owned();
    }

    pub fn body_geometry(&self) -> Option<BodyGeometry> { self.geometry }

    pub fn hit_main(&self,col:u16,row:u16)->Option<MainHit>{
        let body=self.geometry?;
        if col<body.left||col>=body.left+body.cols{return None;}
        let x=usize::from(col-body.left);let y=usize::from(row);
        for (kind,(start,height)) in [(0,self.work_areas.board),(1,self.work_areas.draft),(2,self.work_areas.footer)]{
            if y>=start&&y<start+height{
                return Some(match kind{0=>MainHit::Board{row:y-start,col:x},1=>MainHit::Draft{row:y-start,col:x},_=>MainHit::Footer{row:y-start,col:x}});
            }
        }
        (row>=body.top&&row<body.top+body.rows).then_some(MainHit::Body{row:usize::from(row-body.top),col:x})
    }

    pub fn document_line_at(&self,row:usize)->Option<usize>{
        (self.body_mode==BodyMode::Document).then(||self.document_map.get(self.content_start+row).copied()).flatten()
    }

    pub fn toggle_tool_output(&mut self) -> bool {
        if self.body_mode != BodyMode::Ox { return false; }
        self.transcript.toggle_tools_expanded();
        self.clear_selection();
        self.prev_frame.clear();
        true
    }

    pub fn place_draft_caret(&mut self,row:usize,col:usize)->Result<(),String>{
        let width=self.viewport()?.main_width();
        let layout=crate::work::draft::layout(self.editor.as_str(),width);
        let cap=self.work_areas.draft.1.max(1);
        let start=layout.window(cap,layout.caret(self.editor.cursor));
        let logical=(start+row.min(cap-1)).min(layout.len().saturating_sub(1));
        self.editor.cursor=layout.index_at(logical,col);
        self.focus_draft();Ok(())
    }

    pub fn copy_selection(&self)->Result<(),String>{
        self.copy_selection_outcome().map(|_| ())
    }

    pub fn copy_selection_outcome(&self)->Result<CopyOutcome,String>{
        let text=self.selected_text.as_deref().ok_or("Select visible body text first")?;
        self.copy_text(text)
    }

    fn copy_text(&self, text: &str) -> Result<CopyOutcome, String> {
        self.device.copy(crate::commands::write_clipboard(text)?)
    }

    pub(crate) fn copy_picker_text(&mut self, text: &str) {
        if let Err(error) = self.copy_text(text) {
            self.transcript.show_warning(&error);
        }
    }

    pub fn select_mouse(&mut self,event:lib_terminal_io::event::MouseEvent)->bool{
        use lib_terminal_io::event::{MouseEventKind as K,MouseButton as B};
        let Some(area)=self.geometry else{return false;};
        if area.rows==0||area.cols==0{return false;}
        if !self.selection.is_dragging()&&!matches!(self.hit_main(event.column,event.row),Some(MainHit::Body{..})){return false;}
        let row=event.row.saturating_sub(area.top).min(area.rows-1);
        let col=event.column.saturating_sub(area.left).min(area.cols-1);
        match event.kind{
            K::Down(B::Left)=>{self.selection.down(row,col,None);self.selected_text=None;},
            K::Drag(B::Left)=>self.selection.drag(row,col),
            K::Up(B::Left)=>{
                self.selection.up(row,col);
                self.selected_text=super::selection::selection_text_sources(&self.prev_frame,
                    &self.prev_soft_wraps,&self.prev_prefix_cells,&self.prev_source_suffixes,&self.prev_tabs,
                    &self.prev_source_maps, &[],
                    super::selection::clip_to_body(self.selection.bounds(),self.prev_body));
            },
            _=>return false,
        }
        true
    }

    pub fn clear_selection(&mut self){self.selection.clear();self.selected_text=None;}

    pub fn draft_state(&self) -> DraftState {
        DraftState { text: self.draft().into(), cursor: self.editor.submission_cursor() }
    }

    pub fn restore_draft(&mut self, draft: DraftState) {
        use unicode_segmentation::UnicodeSegmentation;
        self.editor.set(draft.text);
        self.draft_cache.take();
        let mut offset = 0;
        let mut boundary = 0;
        for grapheme in self.editor.as_str().graphemes(true) {
            offset += grapheme.chars().count();
            if offset > draft.cursor { break; }
            boundary = offset;
        }
        self.editor.cursor = boundary;
        self.geometry = None;
    }

    pub fn clear_draft(&mut self) { self.editor.clear();self.draft_cache.take(); self.geometry = None; }

    pub fn scroll_body(&mut self, delta: isize) {
        self.scroll = self.scroll.saturating_add_signed(delta);
    }

    pub fn scroll_position(&self) -> usize { self.scroll }
    pub fn restore_scroll(&mut self, position: usize) { self.scroll = position; }

    pub fn draft(&self) -> &str {
        self.draft_cache.get_or_init(||self.editor.submission_text()).as_str()
    }

    pub fn paste_draft(&mut self, text: &str) {
        if self.body_mode==BodyMode::Ox {self.editor.paste(text);}else{self.editor.insert_str(text);}
        self.draft_cache.take();
        self.geometry = None;
    }

    pub fn edit_draft(&mut self, key: KeyEvent) -> bool {
        self.geometry = None;
        let before=(self.editor.content_revision,self.editor.as_str().len());
        let handled=super::editor::edit_local_key(&mut self.editor, key);
        if before!=(self.editor.content_revision,self.editor.as_str().len()){self.draft_cache.take();}
        handled
    }

    pub fn set_footer_hint(&mut self, hint: String) {
        self.footer_hint = Some(hint);
    }

    pub fn notice(&mut self, text: &str) {
        self.transcript.show_status(text);
    }

    pub fn record(&mut self, rows: impl IntoIterator<Item = String>) {
        if self.body_mode == BodyMode::Document {
            self.document.extend(rows.into_iter().map(|row| crate::paint::safe_row(&row)));
            self.document.truncate(4096);
        } else { self.transcript.record(rows); }
    }

    pub fn apply_signal(&mut self, signal: ox_protocol::ui::Signal) {
        self.transcript.apply(signal);
    }

    pub fn set_board(&mut self, height: usize, rows: Vec<String>) {
        if self.board_content.as_ref().is_some_and(|(h,r)|*h==height&&r==&rows){return;}
        self.board_content=Some((height,rows.clone()));
        let mut board = crate::work::Board::new(height);
        board.set_rows(rows);
        self.transcript.set_board(Some(board));
        self.geometry = None;
    }

    pub fn clear_board(&mut self) {
        if self.board_content.take().is_none(){return;}
        self.transcript.set_board(None);
        self.geometry = None;
    }

    pub fn paint(&mut self) -> Result<(), String> {
        self.draw_view(None)
    }

    pub fn next_frame(&self) -> Option<Duration> {
        match (self.transcript.work_next_frame(), self.sides.next_frame()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn poll_event(&mut self, wait: Duration) -> Result<Option<Event>, String> {
        let (next, refused) = self.poll_surface_event(wait, event::poll, event::read)?;
        if refused {
            self.paint()?;
        }
        if matches!(next, Some(Event::Resize(..))) {
            drain_resizes(&mut self.pending, |error| report_terminal_input_refusal(&mut self.transcript, error))?;
            self.device.resize_now()?;
            self.viewport = None;
            self.geometry = None;
            self.prev_frame.clear();
        }
        Ok(next)
    }

    fn poll_surface_event(
        &mut self,
        wait: Duration,
        mut poll: impl FnMut(Duration) -> io::Result<bool>,
        mut read: impl FnMut() -> io::Result<Event>,
    ) -> Result<(Option<Event>, bool), String> {
        if let Some(event) = self.pending.pop_front() {
            return Ok((Some(event), false));
        }
        let result = match poll(wait) {
            Ok(false) => return Ok((None, false)),
            Ok(true) => read(),
            Err(error) => Err(error),
        };
        match result {
            Ok(event) => Ok((Some(event), false)),
            Err(error) if terminal_input_refused(&error) => {
                report_terminal_input_refusal(&mut self.transcript, &error);
                Ok((None, true))
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn open(masthead: &[&str]) -> Result<Self, String> {
        Self::open_for(device::Mode::configured(), masthead)
    }

    pub(super) fn open_for(mode: device::Mode, masthead: &[&str]) -> Result<Self, String> {
        crate::theme::probe_terminal_defaults();
        crate::glyphs::configure(false);
        let mut transcript = Transcript::default();
        transcript.load_look();
        if let Some(problem) = crate::theme::load() {
            transcript.show_error(&problem);
        }
        if let Some(problem) = crate::settings::terminal_settings().problem {
            transcript.show_error(&problem);
        }
        if crate::hotkeys::editorial_shell() && masthead == [super::controller::ENTRY_MASTHEAD] {
            let profile=crate::rpc::RuntimeClient::unattached(std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned()).profile().clone();
            crate::hotkeys::paint_header(&mut transcript,&profile);
        } else {
            let keys = (masthead == [super::controller::ENTRY_MASTHEAD]).then(crate::hotkeys::entry_keys).filter(|line| !line.is_empty());
            transcript.record(std::iter::once(crate::hotkeys::logo()).chain(masthead.iter().map(|line| (*line).to_owned())).chain(keys));
        }
        Ok(Self::from_device(device::Device::open(mode, 0)?, transcript))
    }

    pub(super) fn from_device(device: device::Device, transcript: Transcript) -> Self {
        Self {
            viewport: None,
            editor: LineEditor::default(),
            draft_cache:std::cell::OnceCell::new(),
            focus: Focus::None,
            body_mode: BodyMode::Ox,
            document: Vec::new(),
            target: String::new(),
            geometry: None,
            layout_revision: 0,
            work_areas: Default::default(),
            document_map: Vec::new(),
            content_start: 0,
            selection: Default::default(),
            selected_text: None,
            board_content: None,
            footer_hint: None,
            device,
            pending: std::collections::VecDeque::new(),
            transcript,
            sides: super::sides::Sides::default(),
            scroll: 0,
            prev_frame: Vec::new(),
            prev_size: (0, 0),
            prev_scrollbar: None,
            prev_soft_wraps: Vec::new(),
            prev_prefix_cells: Vec::new(),
            prev_source_suffixes: Vec::new(),
            prev_tabs: Vec::new(),
            prev_source_maps: Vec::new(),
            prev_response_sources: Vec::new(),
            prev_body: 0,
            prev_keys: Vec::new(),
        }
    }

    pub(crate) fn draw(&mut self, overlay: &Overlay) -> Result<(), String> {
        self.draw_view(Some(overlay))
    }

    fn draw_view(&mut self, overlay: Option<&Overlay>) -> Result<(), String> {
        self.device.flush_terminal_copy(&mut self.transcript)?;
        let view = self.viewport()?;
        if let Focus::Slice(id) = self.focus {
            if self.sides.focused() != Some(id) || self.slice_geometry(id)?.is_none() {
                self.focus_work();
            }
        }
        let chrome = compose::FooterChrome {
            hint: self.footer_hint.clone(),
            ..compose::FooterChrome::default()
        };
        let document = if self.body_mode == BodyMode::Document {
            self.document_map.clear();
            Some(self.document.iter().enumerate().flat_map(|(index,row)| {
                let rows = crate::paint::wrap_rows(row, view.main_width());
                let rows:Vec<String>=if rows.is_empty() { vec![String::new()] } else { rows.into_iter().map(|(text, _)| text).collect() };
                self.document_map.extend(std::iter::repeat_n(index,rows.len()));
                rows
            }).take(4096).collect::<Vec<_>>())
        } else { None };
        let content = document.as_deref().map(compose::ContentView::Document);
        let input = self.editor.as_str();
        if let device::Device::Scroll(scroll) = &mut self.device {
            if let Some(content) = content {
                scroll.paint_content(view, &self.sides, &self.transcript, input,
                    self.editor.cursor, overlay, None, crate::settings::autocomplete_max_visible(),
                    &chrome, content, &mut self.scroll)?;
                let geometry=scroll.content_geometry();
                if let Some(origin)=self.device.top_row(){self.remember_geometry(view,geometry,origin);}
                else{self.geometry=None;}
                return Ok(());
            }
            return scroll.paint(
                view,
                &self.sides,
                &self.transcript,
                self.editor.as_str(),
                self.editor.cursor,
                overlay,
                None,
                crate::settings::autocomplete_max_visible(),
                &chrome,
            );
        }
        if let device::Device::Inline(inline) = &mut self.device {
            if let Some(content) = content {
                inline.paint_content(view, &self.sides, &self.transcript, input,
                    self.editor.cursor, overlay, None, crate::settings::autocomplete_max_visible(),
                    &chrome, content, &mut self.scroll)?;
                let geometry=inline.content_geometry();self.remember_geometry(view,geometry,0);
                return Ok(());
            }
            return inline.paint(
                view,
                &self.sides,
                &self.transcript,
                self.editor.as_str(),
                self.editor.cursor,
                overlay,
                None,
                crate::settings::autocomplete_max_visible(),
                &chrome,
            );
        }
        let geometry = super::render::draw_content(
            view,
            &self.sides,
            &self.transcript,
            input,
            overlay,
            None,
            self.editor.cursor,
            self.focus == Focus::Draft || overlay.is_some(),
            &mut self.scroll,
            &mut self.prev_frame,
            &mut self.prev_size,
            &mut self.prev_scrollbar,
            &mut false,
            &mut self.prev_soft_wraps,
            &mut self.prev_prefix_cells,
            &mut self.prev_source_suffixes,
            &mut self.prev_tabs,
            &mut self.prev_source_maps,
            &mut self.prev_response_sources,
            &mut self.prev_body,
            &mut self.prev_keys,
            &mut Vec::new(),
            &mut super::compose::OverlayHits::default(),
            self.selection.bounds(),
            &chrome,
            content,
            None,
            None,
            None,
            &mut std::io::stdout(),
        )?;
        self.remember_geometry(view,geometry,0);
        Ok(())
    }

    fn remember_geometry(&mut self,view:super::Viewport,geometry:compose::ContentGeometry,origin:u16){
        let offset=usize::from(origin);
        self.work_areas=crate::work::zone::Areas{
            board:(offset+geometry.areas.board.0,geometry.areas.board.1),
            draft:(offset+geometry.areas.draft.0,geometry.areas.draft.1),
            footer:(offset+geometry.areas.footer.0,geometry.areas.footer.1),
        };
        self.content_start=geometry.start;
        let next = BodyGeometry {
            left: view.left_col(), top: origin.saturating_add(geometry.top as u16),
            cols: view.main_width().min(u16::MAX as usize) as u16,
            rows: geometry.capacity.min(u16::MAX as usize) as u16,
            revision: self.layout_revision,
        };
        if self.geometry.is_none_or(|old| (old.left,old.top,old.cols,old.rows)
            != (next.left,next.top,next.cols,next.rows)) {
            self.layout_revision = self.layout_revision.saturating_add(1);
        }
        self.geometry = Some(BodyGeometry { revision: self.layout_revision, ..next });
    }

    pub fn key(&mut self) -> Result<Press, String> {
        loop {
            if let Some(press) = self.read_press()? {
                return Ok(press);
            }
        }
    }

    fn read_press(&mut self) -> Result<Option<Press>, String> {
        Ok(match self.read_event()? {
            Press::Tick => None,
            press => Some(press),
        })
    }

    fn read_event(&mut self) -> Result<Press, String> {
        let event = match self.pending.pop_front() {
            Some(event) => Ok(event),
            None => event::read(),
        };
        self.press_from_event(event)
    }

    fn press_from_event(&mut self, event: io::Result<Event>) -> Result<Press, String> {
        match event {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => Ok(Press::Key(key)),
            Ok(Event::Resize(..)) => {
                drain_resizes(&mut self.pending, |error| report_terminal_input_refusal(&mut self.transcript, error))?;
                self.device.resize_now()?;
                self.viewport = None;
                if let Some(reason) = self.device.take_witness_notice() {
                    self.transcript
                        .show_status(&format!("resize witness off: {reason}"));
                }
                self.prev_frame.clear();
                Ok(Press::Redraw)
            }
            Ok(_) => Ok(Press::Tick),
            Err(error) if is_terminal_disconnect_io(&error) => Ok(Press::Gone),
            Err(error) if terminal_input_refused(&error) => {
                report_terminal_input_refusal(&mut self.transcript, &error);
                Ok(Press::Redraw)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub(super) fn into_device(self) -> device::Device {
        self.device
    }
}

