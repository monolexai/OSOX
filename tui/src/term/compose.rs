use super::is_bash_input;
use crate::paint::{truncate_cells, Transcript};
use crate::{selector::Overlay, slash::SlashPalette};
use lib_terminal_io::style::Color;
#[path = "turn_outline.rs"]
mod turn_outline;

#[derive(Clone, Copy)]
pub(super) enum ContentView<'a> {
    #[cfg(feature = "work-model")]
    WorkModel(&'a super::work_model_design::Canvas),
    Document(&'a [String]),
    Conversation(&'a Transcript, u64),
    TurnPreview(&'a Transcript),
    Native(&'a crate::native_surface::SurfaceFrame),
}

fn transcript_rows(transcript: &Transcript, width: usize, from: usize, count: usize) -> Vec<String> {
    let end = from + count;
    let first = transcript.line_at_row(from, width);
    let mut at = transcript.rows_before(first, width);
    let mut rows = Vec::with_capacity(count);
    'lines: for line in first..transcript.line_past_row(end, width) {
        for row in transcript.layout_line_shared(line, width).iter() {
            if at >= end {
                break 'lines;
            }
            if at >= from {
                rows.push(display_row(row, width));
            }
            at += 1;
        }
    }
    rows
}

pub(super) fn content_window(content: ContentView<'_>, capacity: usize, width: usize, scroll: &mut usize) -> (usize, Vec<String>) {
    match content {
        #[cfg(feature = "work-model")]
        ContentView::WorkModel(canvas) => (0, canvas.rows.iter().take(capacity).cloned().collect()),
        ContentView::Document(rows) => {
            let max = rows.len().saturating_sub(capacity);
            *scroll = (*scroll).min(max);
            let start = max.saturating_sub(*scroll);
            (start, rows.iter().skip(start).take(capacity).cloned().collect())
        }
        ContentView::Conversation(transcript, _) | ContentView::TurnPreview(transcript) => {
            let max = transcript.row_total(width).saturating_sub(capacity);
            *scroll = (*scroll).min(max);
            let start = max.saturating_sub(*scroll);
            (start, transcript_rows(transcript, width, start, capacity))
        }
        ContentView::Native(frame) => (0, frame.rows.iter().take(capacity).cloned().collect()),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct ContentGeometry {
    pub width: usize,
    pub areas: crate::work::zone::Areas,
    pub top: usize,
    pub capacity: usize,
    pub start: usize,
    pub visible: usize,
    pub row_sources: Option<std::sync::Arc<[Option<usize>]>>,
    pub line_sources: Option<std::sync::Arc<[Option<usize>]>>,
}

impl ContentGeometry {
    pub(super) fn source_row(&self, frame_row: usize) -> Option<usize> {
        if self.line_sources.is_some() { return None; }
        let row = frame_row.checked_sub(self.top).filter(|row| *row < self.visible)?;
        self.row_sources.as_ref().map_or_else(|| Some(self.start + row), |sources| sources.get(row).copied().flatten())
    }
}

pub(super) type ContentRowId = String;

fn row_id(transcript: &Transcript, line: usize, index: usize) -> ContentRowId {
    let (start, origin) = transcript.origin_at(line).unwrap_or((0, ""));
    format!("{origin}:{}:{index}", line - start)
}

fn conversation_rows(transcript: &Transcript, width: usize) -> Vec<(ContentRowId, String)> {
    let mut rows = Vec::new();
    for line in 0..transcript.lines().len() {
        for (index, row) in transcript.layout_line_shared(line, width).iter().enumerate() {
            rows.push((row_id(transcript, line, index), display_row(row, width)));
        }
    }
    rows
}

pub(super) fn content_row_ids(content: ContentView<'_>, width: usize, from: usize, count: usize) -> Vec<ContentRowId> {
    let transcript=match content {ContentView::Conversation(transcript,_)|ContentView::TurnPreview(transcript)=>transcript,_=>return Vec::new()};
    let end = from + count;
    let first = transcript.line_at_row(from, width);
    let mut at = transcript.rows_before(first, width);
    let mut ids = Vec::with_capacity(count);
    for line in first..transcript.line_past_row(end, width) {
        for index in 0..transcript.layout_line_shared(line, width).len() {
            if at >= from && at < end {
                ids.push(row_id(transcript, line, index));
            }
            at += 1;
        }
    }
    ids
}

pub(super) fn content_display_lines(content:ContentView<'_>,raw:&[String],width:usize,start:usize,
    row_sources:Option<&[Option<usize>]>,body:usize)->Option<Vec<String>> {
    let transcript=match content {ContentView::Conversation(chat,_)|ContentView::TurnPreview(chat)=>chat,_=>return None};
    if width==0||!transcript.has_turn_outline() {return None;}
    let mut selected=vec![false;raw.len()];let mut prefixes=vec![0;raw.len()];
    let total=transcript.row_total(width);
    for i in 0..body.min(raw.len()) {
        let source=match row_sources {Some(rows)=>rows.get(i).copied().flatten(),None=>Some(start+i)};
        let Some(source)=source.filter(|row|*row<total) else {continue;};
        let line=transcript.line_at_row(source,width);
        selected[i]=transcript.turn_line_outlined(line);
        let offset=source.saturating_sub(transcript.rows_before(line,width));
        prefixes[i]=transcript.layout_line_shared(line,width).get(offset).map_or(0,|row|row.prefix_cells);
    }
    turn_outline::decorate(raw,&selected,&prefixes,body,width)
}

#[derive(Default)]
pub(super) struct ContentFrontier {
    previous: Vec<(ContentRowId, String)>,
    stable: usize,
    mutable: Option<ContentRowId>,
    read: Option<(u64, usize)>,
    emitted: std::collections::HashSet<ContentRowId>,
    previewing: bool,
}

impl ContentFrontier {
    pub(super) fn set_preview(&mut self,preview:bool) {self.previewing=preview;}
    pub(super) fn previewing(&self)->bool {self.previewing}
    pub(super) fn observe_emitted(&mut self, id: &ContentRowId) {
        if self.previewing {return;}
        self.emitted.insert(id.clone());
    }

    pub(super) fn finish_rows(&mut self) -> Vec<String> {
        if self.previewing {return Vec::new();}
        let previous = std::mem::take(&mut self.previous);
        self.read = None;
        self.mutable=None;
        let stable=std::mem::take(&mut self.stable);
        previous.into_iter().take(stable).filter_map(|(id, text)| self.emitted.insert(id).then_some(text)).collect()
    }

    pub(super) fn append_rows(&mut self, content: ContentView<'_>, width: usize, before: usize) -> Vec<String> {
        if matches!(content,ContentView::TurnPreview(..)) {self.previewing=true;return Vec::new();}
        let ContentView::Conversation(transcript, stamp) = content else { return Vec::new() };
        self.previewing=false;
        let append = if self.read == Some((stamp, width)) {
            true
        } else {
            let next = conversation_rows(transcript, width);
            let append = !self.previous.is_empty() && next.starts_with(&self.previous[..self.stable])
                && self.mutable.as_ref().is_none_or(|id|next.get(self.stable).is_some_and(|(next,_)|next==id));
            self.stable=if transcript.task_settled_prefix()<transcript.lines().len() {
                transcript.rows_before(transcript.task_settled_prefix(),width).min(next.len())
            } else {next.len()};
            self.mutable=next.get(self.stable).map(|(id,_)|id.clone());
            self.previous = next;
            self.read = Some((stamp, width));
            append
        };
        let before=before.min(self.stable);
        let rows = if append {
            self.previous.iter().take(before).filter(|(id, _)| !self.emitted.contains(id)).map(|(_, text)| text.clone()).collect()
        } else { Vec::new() };
        self.emitted.extend(self.previous.iter().take(before).map(|(id, _)| id.clone()));
        rows
    }
}

pub(super) fn content_caret(content: ContentView<'_>, capacity: usize, width: usize) -> Option<(usize, usize)> {
    match content {
        #[cfg(feature = "work-model")]
        ContentView::WorkModel(canvas) => canvas.caret.filter(|(y,x)|*y<capacity&&*x<width),
        ContentView::Native(frame) => frame.cursor
            .map(|(x, y)| (usize::from(y), usize::from(x)))
            .filter(|(y, x)| *y < capacity.min(usize::from(frame.height)).min(frame.rows.len()) && *x < width.min(usize::from(frame.cols))),
        ContentView::Conversation(..) | ContentView::TurnPreview(..) | ContentView::Document(_) => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compose_paint_content(
    transcript: &Transcript, input: &str, cursor: usize, overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>, scroll: &mut usize, view: super::Viewport,
    max_visible: usize, chrome: &FooterChrome, content: ContentView<'_>, scrollbar: &str,
) -> PaintFrame {
    #[cfg(feature = "work-model")]
    if let ContentView::WorkModel(canvas) = content {
        if overlay.is_none() && palette.is_none() { return work_model_paint(canvas, view); }
    }
    let frame = compose_content(transcript, input, cursor, overlay, palette,
        scroll, view.main_width(), view.rows, max_visible, chrome, Some(content), scrollbar != "always");
    match content {
        ContentView::Native(native) => with_tty_scrollbar(frame, view, native, scrollbar),
        ContentView::Conversation(..) | ContentView::TurnPreview(..) => with_scrollbar(frame, view, scrollbar),
        ContentView::Document(_) => with_scrollbar(frame, view, "hidden"),
        #[cfg(feature = "work-model")]
        ContentView::WorkModel(_) => with_scrollbar(frame, view, "hidden"),
    }
}

fn with_tty_scrollbar(mut frame: PaintFrame, view: super::Viewport, native: &crate::native_surface::SurfaceFrame, mode: &str) -> PaintFrame {
    let history = native.scroll.history as usize;
    let shown = usize::from(native.height);
    let right_open = view.right_zone().width > 0;
    let visible = right_open || match mode {
        "always" => true,
        "hidden" => false,
        _ => history > 0,
    };
    let body = frame.body.min(shown);
    if !visible || view.cols <= 2 || body == 0 || crate::native_surface::alternate_screen(native.modes) {
        return frame;
    }
    if history == 0 {
        let len = if mode == "always" && !right_open { body } else { 0 };
        frame.scrollbar = Some(Scrollbar { top: 0, len, body });
        return frame;
    }
    let len = (body * shown / (history + shown)).clamp(1, body);
    let start = history.saturating_sub(native.scroll.offset as usize);
    let top = start * (body - len) / history;
    frame.scrollbar = Some(Scrollbar { top, len, body });
    frame
}

#[derive(Default)]
pub(super) struct FooterChrome {
    pub command: bool,
    pub folded: bool,
    pub source: Option<String>,
    pub right_folded: bool,
    pub hint: Option<String>,
    pub button: Option<ViewButton>,
    pub tty: bool,
    pub tty_unread: Option<String>,
    pub leader: String,
    pub placeholder: Option<String>,
    pub cwd: Option<String>,
    pub status: Option<crate::statusline::Snapshot>,
    pub selection: Option<String>,
    pub delivery_notice:Option<String>,
    pub draft_empty: bool,
    pub notes: (Vec<crate::composer_notes::Mark>, Option<String>),
}

pub(super) fn footer_cells(line: &str) -> String {
    if !crate::palette::colour_allowed() { return crate::paint::ansi_strip(line).into_owned(); }
    let base = crate::ui::text_style::prefix(crate::ui::text_style::Level::Tertiary,None,false);
    let restored = line.replace(crate::palette::RESET, &format!("{}{base}", crate::palette::RESET));
    format!("{base}{restored}{}", crate::palette::RESET)
}

pub(super) fn composer_cells(line: &str, width: usize) -> String {
    let fill = " ".repeat(width.saturating_sub(crate::paint::cells(line)));
    let row = crate::palette::tinted(&format!("{line}{fill}"), crate::theme::composer_background());
    format!("{}{row}{}", crate::palette::RESET, crate::palette::RESET)
}

pub(super) fn mark_row(text: &str, color: Color) -> String {
    let prefix = crate::work::draft::prefix();
    let Some(rest) = text.strip_prefix(&prefix) else { return text.to_owned() };
    if !crate::palette::colour_allowed() { return text.to_owned(); }
    let pad = " ".repeat(crate::settings::editor_pad());
    let mark = crate::work::draft::MARK.trim_end();
    format!(
        "{pad}{}{}{mark}{} {rest}",
        crate::color256::native_foreground(color),
        lib_terminal_io::style::SetAttribute(lib_terminal_io::style::Attribute::Bold),
        crate::palette::RESET
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ViewButton {
    pub label: &'static str,
    pub enabled: bool,
}

pub(super) const BUTTON_CHAT: &str = "Chat";
pub(super) const BUTTON_TTY: &str = "TTY";
pub(super) const BUTTON_CHAT_ONLY: &str = "Chat only";
pub(super) const BUTTON_TTY_ONLY: &str = "TTY only";
pub(super) const BUTTON_BUSY: &str = "…";
pub(super) const BUTTON_RESUME: &str = "Resume";

pub(super) const BUTTON_CELLS: usize = 14;

pub(super) const FOOTER_GAP: usize = 2;

pub(super) fn command_room(width: usize, chrome: &FooterChrome) -> usize {
    let width = width.saturating_sub(right_reopen_range(width, chrome).len());
    if chrome.button.is_some() { width.saturating_sub(BUTTON_CELLS) } else { width }
}

const RIGHT_REOPEN_MARK: &str = "  «";
pub(super) fn right_reopen_range(width: usize, chrome: &FooterChrome) -> std::ops::Range<usize> {
    let count = if chrome.command && chrome.right_folded { crate::paint::cells(RIGHT_REOPEN_MARK).min(width) } else { 0 };
    width.saturating_sub(count)..width
}

pub(super) fn view_button_width(width: usize, chrome: &FooterChrome) -> usize {
    width.saturating_sub(right_reopen_range(width, chrome).len())
}

const REOPEN_MARK: &str = "»  ";

pub(super) fn command_offset(width: usize, chrome: &FooterChrome) -> usize {
    if chrome.command && chrome.folded {
        let mark = source_face(width, chrome).map_or(crate::paint::cells(REOPEN_MARK),
            |face| crate::paint::cells(SOURCE_MARK) + crate::paint::cells(&face) + 2);
        mark.min(command_room(width, chrome))
    } else { 0 }
}

const SOURCE_MARK: &str = "» ";
const SOURCE_CELLS: usize = 24;

fn source_face(width: usize, chrome: &FooterChrome) -> Option<String> {
    let label = chrome.source.as_deref().filter(|_| chrome.command && chrome.folded)?;
    let face = truncate_cells(label, (command_room(width, chrome) / 3).min(SOURCE_CELLS));
    (crate::paint::cells(&face) >= 4).then_some(face)
}

fn reopen_cells(width: usize, chrome: &FooterChrome) -> String {
    let offset = command_offset(width, chrome);
    if offset == 0 { return String::new(); }
    let colour = crate::palette::colour_allowed();
    if let Some(face) = source_face(width, chrome).filter(|face| crate::paint::cells(SOURCE_MARK) + crate::paint::cells(face) + 2 == offset) {
        if !colour { return format!("{SOURCE_MARK}{face}  "); }
        return format!("{}{}  ", crate::palette::styled(SOURCE_MARK, crate::palette::Style::Accent),
            crate::palette::styled(&face, crate::palette::Style::Dim));
    }
    let face = truncate_cells(REOPEN_MARK, offset);
    if colour { crate::palette::styled(&face, crate::palette::Style::Accent) } else { face }
}

pub(super) fn hint_face(leader: &str, room: usize) -> Option<String> {
    let key = leader.strip_prefix("ctrl+").map_or_else(|| leader.to_owned(), |rest| format!("⌃{rest}"));
    if key.is_empty() { return None; }
    let keys = crate::paint::cells(&key);
    let label = if keys + 13 <= room { " for commands" }
        else if keys + 9 <= room { " commands" }
        else if keys <= room { "" }
        else { return None };
    Some(if crate::palette::colour_allowed() {
        format!("{}{label}", crate::palette::styled(&key, crate::palette::Style::Key))
    } else { format!("{key}{label}") })
}

pub(super) fn button_cells(button: ViewButton) -> String {
    let face = format!("[ {} ]", button.label);
    let pad = BUTTON_CELLS.saturating_sub(crate::paint::cells(&face));
    let painted = if !crate::palette::colour_allowed() { face }
        else if button.enabled { format!("[ {} ]", crate::palette::styled(button.label, crate::palette::Style::Key)) }
        else { crate::palette::styled(&face, crate::palette::Style::Dim) };
    format!("{}{painted}", " ".repeat(pad))
}

pub(super) fn button_hit(width: usize, col: usize) -> bool {
    width >= BUTTON_CELLS && col + BUTTON_CELLS >= width && col < width
}

pub(super) fn work_footer(
    transcript: &Transcript,
    width: usize,
    runtime_row: bool,
    chrome: &FooterChrome,
    parts: FooterParts,
) -> (crate::work::zone::Footer, Option<crate::work::zone::ContextGauge>) {
    use crate::work::{context::ContextUsage, zone::ContextGauge};

    let footer = footer_projection(transcript, width, runtime_row, chrome, parts, true);
    if chrome.tty || matches!(parts, FooterParts::FooterOnly)
        || crate::settings::workzone_separator() != crate::settings::WorkzoneSeparator::Context
    {
        return (footer, None);
    }
    let measurement = match &chrome.status {
        Some(status) => {
            status.context_tokens.zip(status.context_window).map(|(used, window)| (used, window, None))
        }
        None => transcript.context_measurement(),
    };
    let gauge = measurement.map(|(used, window, threshold)| ContextGauge {
        usage: ContextUsage { used, window, threshold },
        footer: footer_projection(transcript, width, runtime_row, chrome, parts, false),
    });
    (footer, gauge)
}

#[derive(Clone, Copy)]
pub(super) enum FooterParts { FooterOnly, Composer, WorkPane }

fn footer_projection(
    transcript: &Transcript,
    width: usize,
    runtime_row: bool,
    chrome: &FooterChrome,
    parts: FooterParts,
    include_context: bool,
) -> crate::work::zone::Footer {
    if width == 0 {
        return crate::work::zone::Footer { rows: vec![String::new()], ..Default::default() };
    }
    let room = command_room(width, chrome);
    let open = reopen_cells(width, chrome);
    let offset = command_offset(width, chrome);
    let inner = room.saturating_sub(offset);
    let live = if runtime_row { None } else { transcript.live_marker(inner) };
    let (left, left_yields) = if let Some(hint) = chrome.hint.as_ref() {
        (truncate_cells(hint, inner), false)
    } else if let Some(selection)=chrome.selection.as_ref().filter(|_|!chrome.tty) {
        (truncate_cells(selection,inner),false)
    } else if let Some(marker) = live {
        (truncate_cells(&marker, inner), false)
    } else if chrome.command && chrome.draft_empty {
        (hint_face(&chrome.leader, inner).unwrap_or_default(), true)
    } else {
        (String::new(), true)
    };
    let mode = crate::settings::status_line();
    let (left,left_yields)=if transcript.hide_tool_activity {
        (if left.is_empty(){"tools hidden".into()}else{format!("tools hidden · {left}")},false)
    } else {(left,left_yields)};
    let estimate = transcript.activity_estimate();
    let with_estimate = chrome.status.as_ref().map(|status| {
        let mut status = status.clone();
        if !include_context {
            status.context_tokens = None;
            status.context_window = None;
            status.context_remaining_percent = None;
        }
        status.estimate = estimate.clone();
        status
    });
    let (left, context) = if let Some(status) = &with_estimate {
        let gap = usize::from(!left.is_empty()) * FOOTER_GAP;
        let keep_left = !left_yields || crate::paint::cells(&left) + gap + status.full_width(mode) <= inner;
        let left = if keep_left { left } else { String::new() };
        let available = inner.saturating_sub(crate::paint::cells(&left) + usize::from(!left.is_empty()) * FOOTER_GAP);
        (left, status.render(available, mode))
    } else {
        let mut parts = if mode == crate::statusline::Mode::Off { vec![] } else {
            vec![match chrome.cwd.as_deref() {
                Some(cwd) => crate::paint::footer_at(std::path::Path::new(cwd), 0),
                None => transcript.footer_for(0),
            }]
        };
        if mode != crate::statusline::Mode::Off { parts.extend(transcript.context_parts(include_context)); }
        if let (Some(estimate), Some(line), true) = (&estimate, transcript.activity_line(), mode != crate::statusline::Mode::Off) {
            if matches!(estimate.tone, crate::statusline::EstimateTone::Attention | crate::statusline::EstimateTone::Interrupted) {
                parts.push(line.render());
            } else { parts.insert(0, line.render()); }
        }
        fit_context(left, left_yields, &parts, inner)
    };
    let gap = inner.saturating_sub(crate::paint::cells(&left) + crate::paint::cells(&context));
    let mut row = format!("{open}{left}{}{context}", " ".repeat(gap));
    let mut composer = matches!(parts,FooterParts::Composer).then(|| crate::work::zone::ComposerStatus {
        top: context.clone(),
        below: format!("{open}{left}"),
        band: format!("{open}{left}{}{context}",if !left.is_empty()&&!context.is_empty(){crate::glyphs::separator()}else{""}),
    });
    if let Some(button) = chrome.button {
        let fill = " ".repeat(room.saturating_sub(crate::paint::cells(&row)));
        row = format!("{row}{fill}{}", button_cells(button));
        if let Some(crate::work::zone::ComposerStatus { below, band, .. }) = &mut composer {
            *below=format!("{below}{}{}"," ".repeat(room.saturating_sub(crate::paint::cells(below))),button_cells(button));
            if !band.is_empty(){band.push_str(crate::glyphs::separator());}
            band.push_str(&button_cells(button));
        }
    }
    let reopen = right_reopen_range(width, chrome);
    if !reopen.is_empty() {
        let face = format!("{}«", " ".repeat(reopen.len().saturating_sub(1)));
        let face = crate::palette::styled(&face, crate::palette::Style::Accent);
        row = format!("{}{face}", truncate_cells(&row, reopen.start));
        if let Some(crate::work::zone::ComposerStatus { below, band, .. }) = &mut composer {
            let below_text = truncate_cells(below, reopen.start);
            *below = format!("{below_text}{}{face}", " ".repeat(reopen.start.saturating_sub(crate::paint::cells(&below_text))));
            if !band.is_empty() { band.push_str(crate::glyphs::separator()); }
            band.push('«');
        }
    }
    crate::work::zone::Footer { rows: vec![row], composer }
}

fn fit_context(left: String, left_yields: bool, parts: &[String], room: usize) -> (String, String) {
    let fits = |left: &str, context: &str| {
        let gap = if left.is_empty() || context.is_empty() { 0 } else { FOOTER_GAP };
        crate::paint::cells(left) + gap + crate::paint::cells(context) <= room
    };
    for from in 0..parts.len() {
        let context = parts[from..].join(" · ");
        if fits(&left, &context) { return (left, context); }
    }
    let last = parts.last().cloned().unwrap_or_default();
    if left_yields && fits("", &last) { return (String::new(), last); }
    if !left.is_empty() { return (truncate_cells(&left, room), String::new()); }
    (String::new(), tail_cut(&last, room))
}

fn tail_cut(text: &str, room: usize) -> String {
    let width = crate::paint::cells(text);
    if width <= room { return text.to_owned(); }
    if room == 0 { return String::new(); }
    format!("…{}", crate::paint::skip_cells(text, width - (room - 1)))
}

pub(super) fn zone_keys(keys: Vec<String>, sides: &super::sides::Sides, view: super::Viewport) -> Vec<String> {
    if view.zones() == super::side_zone::ZoneWidths::default() {
        return keys;
    }
    let rows = keys.len();
    let left_divider = divider_text_for(sides, super::sides::Side::Left);
    let right_divider = divider_text_for(sides, super::sides::Side::Right);
    let layout = format!("\u{0}layout:{}:{}:{}:{}:{}:{}\u{0}", view.left_col(), view.right_col(), view.right_zone().start, view.main_width(),
        view.left_zone().width, view.right_zone().width);
    keys.into_iter()
        .enumerate()
        .map(|(i, mut key)| {
            let left = sides.row_at(super::sides::Side::Left, i, rows);
            let right = sides.row_at(super::sides::Side::Right, i, rows);
            key.reserve(layout.len() + left.len() + left_divider.len() + right_divider.len() + right.len() + 3);
            key.push_str(&layout);
            key.push_str(left);
            key.push('\0');
            key.push_str(&left_divider);
            key.push('\0');
            key.push_str(&right_divider);
            key.push('\0');
            key.push_str(right);
            key
        })
        .collect()
}

pub(super) fn paint_keys(frame: &PaintFrame) -> Vec<String> {
    let depth = crate::color256::truecolor();
    let border = crate::color256::native_foreground(frame.border_color);
    let composer = format!("{border}{}", crate::palette::background(crate::theme::composer_background()));
    let footer = crate::ui::text_style::prefix(crate::ui::text_style::Level::Tertiary,None,false);
    frame
        .lines
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let text=frame.display_lines.as_ref().and_then(|rows|rows.get(i)).unwrap_or(text);
            let role = if frame.footer_rows.contains(&i) {
                'f'
            } else if frame.composer_rows.contains(&i) {
                'c'
            } else if frame.border_rows.contains(&i) {
                'b'
            } else {
                '-'
            };
            let background = frame
                .backgrounds
                .get(i)
                .copied()
                .flatten()
                .map_or(String::new(), |color| format!("{color:?}"));
            let chrome = match role { 'f' => &footer, 'c' => &composer, 'b' => &border, _ => "" };
            format!("{depth}\u{0}{role}\u{0}{background}\u{0}{chrome}\u{0}{text}")
        })
        .collect()
}

#[derive(Debug)]
pub(super) struct PaintFrame {
    pub(super) work_areas: crate::work::zone::Areas,
    pub(super) content_width: usize,
    pub(super) response_sources: Vec<Option<std::sync::Arc<str>>>,
    pub(super) lines: Vec<String>,
    pub(super) display_lines: Option<Vec<String>>,
    pub(super) backgrounds: Vec<Option<ox_output::Color>>,
    pub(super) soft_wraps: Vec<bool>,
    pub(super) prefix_cells: Vec<usize>,
    pub(super) source_suffixes: Vec<String>,
    pub(super) tabs: Vec<Vec<crate::ui::layout::TabCell>>,
    pub(super) source_maps: Vec<Option<crate::ui::mapped_text::RowMap>>,
    pub(super) input_row: Option<usize>,
    pub(super) input_col: Option<u16>,
    pub(super) border_rows: Vec<usize>,
    pub(super) border_color: Color,
    pub(super) composer_rows: Vec<usize>,
    pub(super) footer_rows: Vec<usize>,
    pub(super) scrollbar: Option<Scrollbar>,
    pub(super) body: usize,
    pub(super) overlay_hits: OverlayHits,
    total: usize,
    total_known: bool,
    line_sources: Option<std::sync::Arc<[Option<usize>]>>,
    start: usize,
}

#[cfg(feature = "work-model")]
fn work_model_paint(canvas:&super::work_model_design::Canvas,view:super::Viewport)->PaintFrame {
    let n=usize::from(view.rows);let mut lines=canvas.rows.clone();lines.resize(n,String::new());
    PaintFrame {work_areas:Default::default(),content_width:view.main_width(),response_sources:vec![None;n],
        lines,display_lines:None,backgrounds:vec![None;n],soft_wraps:vec![false;n],prefix_cells:vec![0;n],
        source_suffixes:vec![String::new();n],tabs:vec![vec![];n],source_maps:vec![None;n],
        input_row:canvas.caret.map(|(y,_)|y),input_col:canvas.caret.map(|(_,x)|x as u16),border_rows:vec![],
        border_color:Color::Reset,composer_rows:vec![],footer_rows:vec![],scrollbar:None,body:n,
        overlay_hits:Default::default(),total:n,total_known:false,line_sources:None,start:0}
}
#[cfg(feature = "work-model")]
pub(super) fn is_work_model(content:ContentView<'_>)->bool{matches!(content,ContentView::WorkModel(_))}
#[cfg(not(feature = "work-model"))]
pub(super) fn is_work_model(_content:ContentView<'_>)->bool{false}

fn wrap_preview_line(line: &str, width: usize) -> Vec<String> {
    if width == 0 { return Vec::new(); }
    if crate::paint::cells(line) <= width { return vec![line.to_owned()]; }
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while !rest.is_empty() {
        if crate::paint::cells(rest) <= width {
            out.push(rest.to_owned());
            break;
        }
        let cut = truncate_cells(rest, width);
        let split = if cut.len() < rest.len() {
            cut.rfind(char::is_whitespace)
                .filter(|at| *at > 0 && crate::paint::cells(&cut[..*at]) >= width / 2)
                .unwrap_or(cut.len())
        } else {
            cut.len()
        };
        let piece = rest[..split].trim_end();
        if piece.is_empty() { break; }
        out.push(piece.to_owned());
        rest = rest[split..].trim_start();
    }
    out
}

pub(super) fn passive_preview(frame:&mut PaintFrame, preview:&crate::ui_extensions::PassiveOverlay) {
    use crate::ui_extensions::{overlay_rect,Rect};
    use crate::palette::{styled, Style, RESET};
    if !preview.visible || frame.body<3 || frame.content_width<8 {return;}
    let width=frame.content_width.min(54);
    let raw:Vec<&str>=preview.text.lines().map(str::trim_end).filter(|line|!line.trim().is_empty()).take(12).collect();
    if raw.is_empty() {return;}
    let wrap_width = width.saturating_sub(4);
    let (header, body_source): (Option<&str>, &[&str]) = if raw.len() == 1 {
        (None, &raw[..])
    } else {
        (Some(raw[0]), &raw[1..])
    };
    let mut body: Vec<(String, Style)> = Vec::new();
    for line in body_source {
        let style = if line.starts_with("err ") {
            Style::Stopped
        } else if line.starts_with("Enter ") || line.starts_with("path ") || line.starts_with("provider ") || line.starts_with("id ") || line.starts_with("model ") || line.starts_with("tok ") {
            Style::Dim
        } else {
            Style::Normal
        };
        for piece in wrap_preview_line(line, wrap_width) {
            body.push((piece, style));
            if body.len() >= 6 { break; }
        }
        if body.len() >= 6 { break; }
    }
    if body.is_empty() { return; }
    let rect=overlay_rect(preview.placement,Rect{x:0,y:0,width:frame.content_width,height:frame.body},width,body.len()+2);
    if rect.width<6 || rect.height<3{return;}
    let inner=rect.width-2;
    let ascii=crate::glyphs::ascii();
    let (tl,tr,bl,br,h,v)=if ascii {("+","+","+","+","-","|")}else{("╭","╮","╰","╯","─","│")};
    let border = Style::OverlayBorder;
    let top = if let Some(header) = header {
        let title=truncate_cells(header, inner.saturating_sub(3));
        let title_cells=crate::paint::cells(&title);
        let fill_right=inner.saturating_sub(title_cells + 3);
        format!("{}{}{}{}{}",
            styled(&format!("{tl}{h} "), border),
            styled(&title, Style::Dim),
            styled(" ", border),
            styled(&h.repeat(fill_right), border),
            styled(tr, border))
    } else {
        styled(&format!("{tl}{}{tr}", h.repeat(inner)), border)
    };
    let mut rows=vec![top];
    for (line, style) in body.iter().take(rect.height-2) {
        let content=truncate_cells(line, inner.saturating_sub(2));
        let pad=inner.saturating_sub(crate::paint::cells(&content) + 1);
        rows.push(format!("{} {}{}{}",
            styled(v, border),
            styled(&content, *style),
            " ".repeat(pad),
            styled(v, border)));
    }
    rows.push(styled(&format!("{bl}{}{br}", h.repeat(inner)), border));
    for (index,row) in rows.into_iter().enumerate() {
        let y=rect.y+index;let Some(line)=frame.lines.get_mut(y) else {break;};
        let before=truncate_cells(line,rect.x);
        let padding=" ".repeat(rect.x.saturating_sub(crate::paint::cells(&before)));
        let after=crate::paint::skip_cells(line,rect.x+rect.width);
        *line=format!("{before}{padding}{row}{RESET}{after}");
        frame.response_sources[y]=None;frame.source_maps[y]=None;frame.tabs[y].clear();
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct OverlayHits {
    rows: Option<(usize, usize)>,
    items: Vec<(usize, usize)>,
    browser: Vec<crate::selector::browser::BrowserHit>,
}

impl OverlayHits {
    fn of(view: Option<&crate::selector::OverlayView>, work: &crate::work::View, top: usize) -> Self {
        let Some(view) = view else {
            return Self::default();
        };
        let shown = work.areas.footer.0;
        Self {
            rows: Some((top, top + shown)),
            items: view.items.iter().filter(|(line, _)| *line < shown).map(|(line, item)| (top + line, *item)).collect(),
            browser: view.browser_hits.iter().filter_map(|hit| {
                if hit.rect.y >= shown { return None; }
                let mut hit = hit.clone();
                hit.rect.height = hit.rect.height.min(shown - hit.rect.y);
                hit.rect.y += top;
                Some(hit)
            }).collect(),
        }
    }

    pub(super) fn item_at(&self, row: usize) -> Option<usize> {
        self.items.iter().find(|(at, _)| *at == row).map(|(_, item)| *item)
    }

    pub(super) fn browser_at(&self, col: usize, row: usize) -> Option<&crate::selector::browser::BrowserTarget> {
        self.browser.iter().rev().find(|hit| hit.rect.contains(col, row)).map(|hit| &hit.target)
    }

    pub(super) fn covers(&self, row: usize) -> bool {
        self.rows.is_some_and(|(first, past)| row >= first && row < past)
    }
}

impl PaintFrame {
    pub(super) fn display_line(&self,row:usize)->&str {
        self.display_lines.as_ref().unwrap_or(&self.lines).get(row).map_or("",String::as_str)
    }
    pub(super) fn geometry(&self) -> ContentGeometry {
        ContentGeometry { width:self.content_width, areas:self.work_areas, top: 0, capacity: self.body, start: self.start,
            visible: self.total.saturating_sub(self.start).min(self.body), row_sources: None,
            line_sources: self.line_sources.clone() }
    }

    pub(super) fn scroll_for_line(&self, transcript: &Transcript, line_index: usize) -> usize {
        let target = transcript.rows_before(line_index, self.content_width);
        let max_start = transcript.row_total(self.content_width).saturating_sub(self.body);
        max_start.saturating_sub(target.min(max_start))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scrollbar {
    pub(super) top: usize,
    pub(super) len: usize,
    pub(super) body: usize,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compose_paint(
    transcript: &Transcript,
    input: &str,
    cursor: usize,
    overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>,
    scroll: &mut usize,
    view: super::Viewport,
    max_visible: usize,
    chrome: &FooterChrome,
) -> PaintFrame {
    let mode = crate::settings::fullscreen_scrollbar();
    compose_paint_mode(
        transcript,
        input,
        cursor,
        overlay,
        palette,
        scroll,
        view,
        max_visible,
        &mode,
        chrome,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compose_paint_mode(
    transcript: &Transcript,
    input: &str,
    cursor: usize,
    overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>,
    scroll: &mut usize,
    view: super::Viewport,
    max_visible: usize,
    mode: &str,
    chrome: &FooterChrome,
) -> PaintFrame {
    let frame = compose_content(
        transcript,
        input,
        cursor,
        overlay,
        palette,
        scroll,
        view.main_width(),
        view.rows,
        max_visible,
        chrome,
        None,
        mode != "always",
    );
    with_scrollbar(frame, view, mode)
}

fn with_scrollbar(mut frame: PaintFrame, view: super::Viewport, mode: &str) -> PaintFrame {
    let right_open = view.right_zone().width > 0;
    if view.cols <= 2 || frame.body == 0 {
        return frame;
    }
    if !frame.total_known {
        if right_open {
            frame.scrollbar = Some(Scrollbar { top: 0, len: 0, body: frame.body });
        }
        return frame;
    }
    let visible = right_open || match mode {
        "always" => true,
        "hidden" => false,
        _ => frame.total > frame.body,
    };
    if !visible {
        return frame;
    }
    if frame.total <= frame.body {
        let len = if mode == "always" && !right_open { frame.body } else { 0 };
        frame.scrollbar = Some(Scrollbar { top: 0, len, body: frame.body });
        return frame;
    }
    let len = (frame.body.saturating_mul(frame.body) / frame.total).clamp(1, frame.body);
    let max_start = frame.total.saturating_sub(frame.body);
    let top = if max_start == 0 {
        0
    } else {
        frame.start.saturating_mul(frame.body - len) / max_start
    };
    frame.scrollbar = Some(Scrollbar {
        top,
        len,
        body: frame.body,
    });
    frame
}

#[allow(clippy::too_many_arguments)]
pub(super) struct WorkRectangle {
    pub view: crate::work::View,
    pub overlay: Option<crate::selector::OverlayView>,
}

pub(super) fn workzone_separator(width: usize) -> Option<String> {
    let glyph = crate::work::context::separator_glyph(width)?;
    let line = crate::palette::styled(&glyph.repeat(width), crate::palette::Style::Border);
    Some(format!("{}{line}{}", crate::palette::RESET, crate::palette::RESET))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn work_rectangle(
    transcript: &Transcript,
    draft: &str,
    cursor: usize,
    overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>,
    max_visible: usize,
    width: usize,
    budget: usize,
    chrome: &FooterChrome,
) -> WorkRectangle {
    let delivery=chrome.delivery_notice.as_ref().filter(|_|!chrome.tty&&overlay.is_none()&&budget>=3&&width>0);
    let budget=budget.saturating_sub(usize::from(delivery.is_some()));
    let runtime_row = crate::settings::runtime_row();
    let parts = if !chrome.tty && overlay.is_none() {FooterParts::Composer} else {FooterParts::FooterOnly};
    let (footer, gauge) = work_footer(transcript, width, runtime_row, chrome, parts);
    let overlay_budget = crate::work::zone::overlay_capacity(budget, footer.rows.len());
    let overlay_view = overlay.map(|item| item.painted_view(width, overlay_budget));
    let placeholder = if chrome.tty {
        Some(std::borrow::Cow::Owned(chrome.tty_unread.clone().unwrap_or_else(|| crate::help::raw_hint(&chrome.leader))))
    } else {
        chrome.placeholder.as_deref().map(std::borrow::Cow::Borrowed).or_else(|| transcript.draft_placeholder())
    };
    let mut view = transcript.work_view(
        &crate::work::Input {
            separator: workzone_separator(width),
            draft,
            cursor,
            placeholder: placeholder.as_deref(),
            palette: if overlay.is_some() { None } else { palette.map(|item| item.lines(width, max_visible)) },
            footer,
            context_gauge: gauge,
            overlay: overlay_view.as_ref().map(|view| view.lines.clone()),
            bordered: true,
            runtime_row,
            raw: chrome.tty && overlay.is_none(),
            marks: &chrome.notes.0,
            note: chrome.notes.1.as_deref(),
        },
        width,
        budget,
    );
    if let Some(notice)=delivery {
        let mut row=crate::work::zone::Row::default();
        for mut slot in crate::work::zone::slots(std::slice::from_mut(&mut row),width) {
            slot.set(&crate::palette::styled(notice,crate::palette::Style::Accent));
        }
        view.rows.insert(0,row);view.height+=1;
        if let Some(cursor)=view.cursor.as_mut(){cursor.row+=1;}
        for row in view.composer_rows.iter_mut().chain(view.footer_rows.iter_mut()){*row+=1;}
        for area in [&mut view.areas.board,&mut view.areas.draft,&mut view.areas.footer]{area.0+=1;}
    }
    WorkRectangle { view, overlay: overlay_view }
}

#[allow(clippy::too_many_arguments)]
fn compose_content(
    transcript: &Transcript,
    input: &str,
    cursor: usize,
    overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>,
    scroll: &mut usize,
    width: usize,
    rows: u16,
    max_visible: usize,
    chrome: &FooterChrome,
    content: Option<ContentView<'_>>,
    allow_cold_tail: bool,
) -> PaintFrame {
    let height = usize::from(rows.max(1));
    let WorkRectangle { view: work, overlay: overlay_view } =
        work_rectangle(transcript, input, cursor, overlay, palette, max_visible, width, height, chrome);
    let body = height.saturating_sub(work.height);
    let (body_transcript, rows_content) = match content {
        Some(ContentView::Conversation(conversation, _)|ContentView::TurnPreview(conversation)) => (Some(conversation), None),
        Some(other) => (None, Some(other)),
        None => (Some(transcript), None),
    };
    let cold_tail = body_transcript.filter(|transcript| allow_cold_tail && *scroll == 0
        && transcript.indexed_lines(width).is_none()).map(|transcript| {
        let mut tail = Vec::new();
        if body > 0 {
            for line in (0..transcript.lines().len()).rev() {
                let rows = transcript.layout_line_shared(line, width);
                tail.extend(rows.iter().rev().take(body - tail.len()).map(|row| (line, row.clone())));
                if tail.len() == body { break; }
            }
        }
        tail.reverse();
        tail
    });
    let row_count = if let Some(tail) = &cold_tail { tail.len() } else { match (rows_content, body_transcript) {
        (Some(ContentView::Document(rows)), _) => rows.len(),
        (Some(ContentView::Native(frame)), _) => frame.rows.len(),
        (_, Some(body)) => body.row_total(width),
        (_, None) => 0,
    }};
    let max_start = row_count.saturating_sub(body);
    if !matches!(content, Some(ContentView::Native(_))) && *scroll > max_start {
        *scroll = max_start;
    }
    let start = if matches!(content, Some(ContentView::Native(_))) { 0 } else { max_start.saturating_sub(*scroll) };
    let end = start + body;
    let mut frame = vec![String::new(); height];
    let mut soft_wraps = vec![false; height];
    let mut prefix_cells = vec![0; height];
    let mut backgrounds = vec![None; height];
    let mut source_suffixes = vec![String::new(); height];
    let mut tabs = vec![Vec::new(); height];
    let mut source_maps = vec![None; height];
    let mut response_sources = vec![None; height];
    let mut outlined=vec![false;height];
    if let Some(content) = rows_content {
        let rows: std::borrow::Cow<'_, [String]> = match content {
            ContentView::Native(native) => std::borrow::Cow::Borrowed(&native.rows[..native.rows.len().min(body)]),
            other => std::borrow::Cow::Owned(content_window(other, body, width, scroll).1),
        };
        for (index, row) in rows.iter().enumerate() {
            frame[index] = truncate_cells(row, width);
        }
        if let ContentView::Native(native) = content {
            for (index, soft) in native.soft_wraps.iter().take(rows.len()).enumerate() {
                soft_wraps[index] = *soft && index + 1 < rows.len();
            }
        }
    } else if let (Some(transcript), Some(tail)) = (body_transcript, cold_tail.as_ref()) {
        for (i, (line_index, line_row)) in tail.iter().enumerate() {
            outlined[i]=transcript.turn_line_outlined(*line_index);
            frame[i] = truncate_cells(&line_row.text, width);
            response_sources[i] = transcript.response_source_at(*line_index);
            soft_wraps[i] = line_row.soft && i + 1 < tail.len();
            prefix_cells[i] = line_row.prefix_cells;
            backgrounds[i] = line_row.background;
            source_suffixes[i] = line_row.source_suffix.clone();
            tabs[i] = line_row.tabs.clone();
            source_maps[i] = line_row.source_map.clone();
        }
    } else if let Some(transcript) = body_transcript {
        let first = transcript.line_at_row(start, width);
        let mut row = transcript.rows_before(first, width);
        'window: for line_index in first..transcript.line_past_row(end, width) {
            let rows = transcript.layout_line_shared(line_index, width);
            let skip = start.saturating_sub(row);
            row += skip.min(rows.len());
            for line_row in rows.iter().skip(skip) {
                if row >= end {
                    break 'window;
                }
                if let Some(i) = row.checked_sub(start) {
                    outlined[i]=transcript.turn_line_outlined(line_index);
                    frame[i] = truncate_cells(&line_row.text, width);
                    response_sources[i] = transcript.response_source_at(line_index);
                    soft_wraps[i] = line_row.soft && i + 1 < body;
                    prefix_cells[i] = line_row.prefix_cells;
                    backgrounds[i] = line_row.background;
                    source_suffixes[i] = line_row.source_suffix.clone();
                    tabs[i] = line_row.tabs.clone();
                    source_maps[i] = line_row.source_map.clone();
                }
                row += 1;
            }
        }
    }
    let top = body;
    for (index, row) in work.rows.iter().enumerate() {
        let at = top + index;
        if let Some(slot) = frame.get_mut(at) {
            *slot = row.text().to_string();
            tabs[at].clear();
            source_maps[at] = None;
            backgrounds[at] = None;
            soft_wraps[at] = false;
            source_suffixes[at].clear();
            prefix_cells[at] = 0;
            response_sources[at] = None;
        }
    }
    let mut input_row = work.cursor.map(|cursor| top + cursor.row);
    let mut input_col = work
        .cursor
        .map(|cursor| u16::try_from(cursor.col).unwrap_or(u16::MAX));
    let mut border_rows: Vec<usize> = Vec::new();
    let composer_rows: Vec<usize> = work.composer_rows.iter().map(|row| top + row).collect();
    let footer_rows: Vec<usize> = work.footer_rows.iter().map(|row| top + row).collect();
    if let Some(view) = overlay_view.as_ref() {
        border_rows = view
            .border_rows
            .iter()
            .map(|row| top + row)
            .filter(|row| *row < height.saturating_sub(footer_rows.len()))
            .collect();
        if let Some(row) = view.search_row.filter(|row| *row < work.areas.footer.0) {
            input_row = Some(top + row);
            input_col = view.search_col;
        }
    }
    if let Some(content @ ContentView::Native(_)) = content.filter(|_| overlay.is_none()) {
        let caret = content_caret(content, body, width);
        input_row = caret.map(|(y, _)| y);
        input_col = caret.map(|(_, x)| x as u16);
    }
    let display_lines=turn_outline::decorate(&frame,&outlined,&prefix_cells,body,width);
    PaintFrame {
        work_areas: crate::work::zone::Areas {
            board:(top+work.areas.board.0,work.areas.board.1),
            draft:(top+work.areas.draft.0,work.areas.draft.1),
            footer:(top+work.areas.footer.0,work.areas.footer.1),
        },
        content_width: width,
        response_sources,
        lines: frame,
        display_lines,
        soft_wraps,
        prefix_cells,
        backgrounds,
        source_suffixes,
        tabs,
        source_maps,
        input_row,
        input_col,
        border_rows,
        composer_rows,
        border_color: mark_color(input, &transcript.thinking),
        footer_rows,
        scrollbar: None,
        body,
        overlay_hits: OverlayHits::of(overlay_view.as_ref(), &work, top),
        total: row_count,
        total_known: cold_tail.is_none(),
        line_sources: cold_tail.as_ref().map(|tail| tail.iter().map(|(line, _)| Some(*line)).collect()),
        start,
    }
}

pub(super) fn mark_color(input: &str, thinking: &str) -> Color {
    let theme = crate::theme::current();
    let colour = if is_bash_input(input) {
        theme.bash_mode
    } else if matches!(thinking, "minimal" | "low" | "medium" | "high" | "xhigh" | "max") {
        theme.thinking(thinking)
    } else {
        crate::ui::text_style::ramp(Some(crate::theme::composer_background()),false).colors[0]
    };
    colour.terminal_color().unwrap_or(Color::Reset)
}

pub(super) struct ComposedWork {
    pub areas: crate::work::zone::Areas,
    pub rows: Vec<String>,
    pub height: usize,
    pub caret: Option<(usize, usize)>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn native_work_height(
    view: super::Viewport,
    transcript: &Transcript,
    draft: &str,
    cursor: usize,
    palette: Option<&SlashPalette>,
    max_visible: usize,
    budget: usize,
    chrome: &FooterChrome,
) -> usize {
    if chrome.tty {
        crate::work::zone::RawPlan::new(view.main_width(), budget, 1,
            crate::work::context::separator_glyph(view.main_width()).is_some()).height()
    } else {
        compose_work(view, transcript, draft, cursor, None, palette, max_visible, budget, chrome).height
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compose_work(
    view: super::Viewport,
    transcript: &Transcript,
    draft: &str,
    cursor: usize,
    overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>,
    max_visible: usize,
    budget: usize,
    chrome: &FooterChrome,
) -> ComposedWork {
    let gutter = usize::from(view.left_col());
    let width = view.main_width();
    let WorkRectangle { view: work, overlay: overlay_view } =
        work_rectangle(transcript, draft, cursor, overlay, palette, max_visible, width, budget, chrome);
    let mark = mark_color(draft, &transcript.thinking);
    let mut rows = Vec::with_capacity(work.rows.len());
    for (i, row) in work.rows.iter().enumerate() {
        let line = row.text();
        if work.composer_rows.contains(&i) {
            rows.push(composer_cells(&mark_row(line, mark), width));
        } else if work.footer_rows.contains(&i) {
            rows.push(footer_cells(line));
        } else {
            rows.push(line.to_string());
        }
    }
    let caret = work
        .cursor
        .map(|caret| (caret.row, caret.col + gutter))
        .or_else(|| {
            let view = overlay_view.as_ref()?;
            let row = view.search_row.filter(|row| *row < work.areas.footer.0)?;
            Some((row, usize::from(view.search_col?) + gutter))
        })
        .filter(|(row, _)| *row < work.height);
    ComposedWork { areas:work.areas, rows, height: work.height, caret }
}

pub(super) fn divider_text(sides: &super::sides::Sides) -> String {
    divider_text_for(sides, super::sides::Side::Left)
}

pub(super) fn divider_text_for(sides: &super::sides::Sides, side: super::sides::Side) -> String {
    sides
        .divider(side)
        .map_or_else(String::new, crate::palette::divider)
}

pub(super) fn live_row(
    view: super::Viewport,
    left: &str,
    divider: &str,
    main: &str,
    right: &str,
) -> String {
    use crate::paint::{cells, truncate_cells};
    if let Some(side) = view.cover() {
        return truncate_cells(match side {
            super::sides::Side::Left => left,
            super::sides::Side::Right => right,
        }, usize::from(view.cols));
    }
    let mut row = String::with_capacity(usize::from(view.cols) + main.len() + 16);
    let left_zone = view.left_zone();
    if left_zone.width > 0 {
        row.push_str(&" ".repeat(usize::from(left_zone.start)));
        let text = truncate_cells(left, usize::from(left_zone.width));
        row.push_str(&text);
        row.push_str(&" ".repeat(usize::from(left_zone.width).saturating_sub(cells(&text))));
        row.push_str(&truncate_cells(divider, 1));
    }
    row.push_str(&" ".repeat(usize::from(view.left_col()).saturating_sub(cells(&row))));
    let (marked, main) = crate::paint::prompt_mark_first(main);
    row.push_str(main);
    let right_zone = view.right_zone();
    if right_zone.width > 0 {
        row.push_str(&" ".repeat(usize::from(right_zone.start).saturating_sub(cells(&row))));
        row.push_str(&truncate_cells(right, usize::from(right_zone.width)));
    }
    if marked {
        let mut led = String::from(crate::paint::PROMPT_START);
        led.push_str(&row);
        return led;
    }
    row
}

pub(super) fn padded_tail(mut tail: Vec<String>, need: usize, work_height: usize) -> Vec<String> {
    let target = need.saturating_sub(work_height);
    while tail.len() < target {
        tail.insert(0, String::new());
    }
    tail
}

pub(super) struct LiveProjection {
    pub rows: Vec<String>,
    sources: Vec<Option<(usize, usize)>>,
    pub folded: bool,
}

impl LiveProjection {
    pub(super) fn logical_lines(&self)->std::sync::Arc<[Option<usize>]> {
        self.sources.iter().map(|source|source.map(|(line,_)|line)).collect()
    }
    pub(super) fn source_rows(&self, transcript: &Transcript, width: usize) -> std::sync::Arc<[Option<usize>]> {
        self.sources.iter().map(|source| source.map(|(line, row)| transcript.rows_before(line, width) + row)).collect()
    }
    pub(super) fn row_ids(&self, transcript: &Transcript) -> Vec<ContentRowId> {
        self.sources.iter().map(|source| source.map_or_else(|| "viewport:omitted-tools".into(),
            |(line, row)| row_id(transcript, line, row))).collect()
    }
}

pub(super) fn live_projection(transcript: &Transcript, committed: usize, width: usize, capacity: usize) -> LiveProjection {
    if capacity == 0 {
        return LiveProjection { rows: Vec::new(), sources: Vec::new(), folded: false };
    }
    let mut reverse = Vec::new();
    for index in (committed..transcript.lines().len()).rev() {
        let rows = transcript.layout_line_shared(index, width);
        reverse.extend(rows.iter().enumerate().rev().take(capacity.saturating_add(1) - reverse.len())
            .map(|(row_index, row)| (Some((index, row_index)), display_row(row, width))));
        if reverse.len() > capacity {
            break;
        }
    }
    reverse.reverse();
    if reverse.len() <= capacity {
        let (sources, rows) = reverse.into_iter().unzip();
        return LiveProjection { rows, sources, folded: false };
    }
    let ranges = transcript.live_tool_ranges(committed);
    if ranges.is_empty() {
        reverse.remove(0);
        let (sources, rows) = reverse.into_iter().unzip();
        return LiveProjection { rows, sources, folded: false };
    }

    let mut kept = Vec::new();
    let mut next_range = ranges.len();
    for index in (committed..transcript.lines().len()).rev() {
        while next_range > 0 && ranges[next_range - 1].0 > index { next_range -= 1; }
        if next_range > 0 && index < ranges[next_range - 1].1 { continue; }
        if kept.len() == capacity - 1 { break; }
        let rows = transcript.layout_line_shared(index, width);
        for (row_index, row) in rows.iter().enumerate().rev().take(capacity - 1 - kept.len()) {
            kept.push((index, row_index, display_row(row, width)));
        }
    }
    let mut omitted = 0;
    let mut running = 0;
    for &(start, end, active) in ranges.iter().rev() {
        let room = capacity - 1 - kept.len();
        let mut card = Vec::new();
        for index in start..end {
            let rows = transcript.layout_line_shared(index, width);
            card.extend(rows.iter().enumerate().take(room.saturating_add(1) - card.len())
                .map(|(row_index, row)| (index, row_index, display_row(row, width))));
            if card.len() > room { break; }
        }
        if card.len() <= room { kept.extend(card); }
        else { omitted += 1; running += usize::from(active); }
    }
    kept.sort_by_key(|(line, row, _)| (*line, *row));
    let (mut sources, mut shown): (Vec<_>, Vec<_>) = kept.into_iter()
        .map(|(line, row_index, row)| (Some((line, row_index)), row)).unzip();
    if omitted > 0 {
        let summary = if running == omitted { format!("{omitted} more running") }
            else if running > 0 { format!("{omitted} more tools ({running} running)") }
            else { format!("{omitted} more tools") };
        shown.push(crate::paint::truncate_cells(&summary, width));
        sources.push(None);
    }
    LiveProjection { rows: shown, sources, folded: omitted > 0 }
}

pub(super) fn display_row(row: &crate::ui::layout::Row, width: usize) -> String {
    row.display(width)
}

