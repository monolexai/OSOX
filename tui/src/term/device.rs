use super::compose::{compose_work, display_row, divider_text, live_row, padded_tail};
use super::inline::{Inline, Prefs, Witness};
use super::scrollback::ScrollbackWriter;
use super::terminal_hold::TerminalHold;
use crate::paint::Transcript;
use crate::{selector::Overlay, slash::SlashPalette};
use lib_terminal_io::event;
use std::io::{self, IsTerminal, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Sticky,
    Scroll,
    Inline,
}

impl Mode {
    pub(super) fn configured() -> Self {
        match crate::settings::tui_mode().as_str() {
            "scroll" => Self::Scroll,
            "inline" => Self::Inline,
            _ => Self::Sticky,
        }
    }

    pub(super) fn is_normal_buffer(self) -> bool {
        matches!(self, Self::Scroll | Self::Inline)
    }
}

pub(super) enum Device {
    Sticky { held: bool, terminal_hold: Option<TerminalHold>, inset: usize, source: InsetSource },
    Scroll(Scroll),
    Inline(Inline),
}

pub(super) struct Scroll<W: Write = io::Stdout> {
    writer: ScrollbackWriter<W>,
    committed: usize,
    sequence: u64,
    view_seen: Option<u64>,
    held: bool,
    terminal_hold: Option<TerminalHold>,
    inset: usize,
    source: InsetSource,
    mouse: MouseHold,
    zone_rows: usize,
    content_frontier: super::compose::ContentFrontier,
    content_geometry: super::compose::ContentGeometry,
    content_gutter: usize,
    content_ids: Vec<super::compose::ContentRowId>,
    direct_active: bool,
}

#[derive(Default)]
pub(super) struct MouseHold {
    held: bool,
}

impl MouseHold {
    pub(super) fn set<W: Write>(&mut self, sink: &mut W, zones: bool) -> io::Result<()> {
        if self.held == zones {
            return Ok(());
        }
        if zones {
            super::terminal_hold::capture_mouse(sink)?;
        } else {
            lib_terminal_io::execute!(sink, event::DisableMouseCapture)?;
        }
        self.held = zones;
        Ok(())
    }

    fn release<W: Write>(&mut self, sink: &mut W) {
        let _ = self.set(sink, false);
        self.held = false;
    }

    pub(super) fn held(&self) -> bool {
        self.held
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InsetSource {
    Setting,
    Host,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DeviceInfo {
    pub scroll: bool,
    pub inline: bool,
    pub inset: usize,
    pub source: InsetSource,
}

fn host_inset() -> (usize, InsetSource) {
    if let Some(inset) = crate::settings::scroll_inset() {
        return (inset, InsetSource::Setting);
    }
    let inset = super::side_zone::host_block_inset_for(std::env::var("TERM_PROGRAM").ok().as_deref());
    if inset > 0 {
        (inset, InsetSource::Host)
    } else {
        (0, InsetSource::None)
    }
}

fn current_prefs() -> Prefs {
    Prefs {
        zones_visible: crate::settings::zones_reach() == "visible",
        hardware_cursor: crate::settings::show_hardware_cursor(),
    }
}

pub(crate) fn frame_line(info: DeviceInfo, view: super::Viewport) -> String {
    let device = if info.inline { "inline" } else if info.scroll { "scroll" } else { "sticky" };
    let source = match info.source {
        InsetSource::Setting => format!("setting scrollInset={}", info.inset),
        InsetSource::Host => "TERM_PROGRAM".to_string(),
        InsetSource::None => "none".to_string(),
    };
    format!("device={device} inset={} ({source}) {}", info.inset, view.describe())
}

pub(super) fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn hold_scroll_terminal() -> Result<TerminalHold, String> {
    TerminalHold::open(false).map_err(error)
}

fn release_scroll_terminal(hold: &mut Option<TerminalHold>) {
    if hold.is_some() {
        let mut stdout = io::stdout();
        let _ = lib_terminal_io::execute!(stdout, lib_terminal_io::cursor::Show);
        drop(hold.take());
    }
}

#[cfg(unix)]
fn controlling_terminal_present() -> bool {
    std::fs::File::open("/dev/tty").is_ok()
}

#[cfg(not(unix))]
fn controlling_terminal_present() -> bool {
    true
}

fn terminal_clipboard_admission(held: bool, output_terminal: bool, dumb: bool) -> Result<(), String> {
    if !held || !output_terminal {
        return Err("terminal clipboard requires an active terminal".into());
    }
    if dumb {
        return Err("terminal clipboard is unavailable for TERM=dumb".into());
    }
    Ok(())
}

impl Device {
    fn terminal_hold(&self) -> Option<&TerminalHold> {
        match self {
            Self::Sticky { terminal_hold, .. } => terminal_hold.as_ref(),
            Self::Scroll(scroll) => scroll.terminal_hold.as_ref(),
            Self::Inline(inline) => inline.terminal_hold.as_ref(),
        }
    }

    pub(super) fn ensure_output(&self) -> Result<(), String> {
        if self.terminal_hold().is_some_and(TerminalHold::output_failed) {
            Err(format!("{} cancellation failed; clipboard result uncertain", crate::clipboard::TERMINAL_OUTPUT_STOPPED))
        } else {
            Ok(())
        }
    }

    fn release_failed_output(&mut self) -> bool {
        if self.ensure_output().is_ok() { return false; }
        let hold = match self {
            Self::Sticky { held, terminal_hold, .. } => { *held = false; terminal_hold },
            Self::Scroll(scroll) => { scroll.held = false; &mut scroll.terminal_hold },
            Self::Inline(inline) => { inline.held = false; &mut inline.terminal_hold },
        };
        if let Some(hold) = hold { hold.restore_raw_without_output(); }
        true
    }

    pub(super) fn copy(&self, request: crate::clipboard::CopyRequest) -> Result<crate::clipboard::CopyOutcome, String> {
        self.ensure_output()?;
        match request {
            crate::clipboard::CopyRequest::Native => Ok(crate::clipboard::CopyOutcome::Native),
            crate::clipboard::CopyRequest::Terminal(copy) => self.send_terminal_copy(copy),
        }
    }

    fn send_terminal_copy(&self, copy: crate::clipboard::TerminalCopy) -> Result<crate::clipboard::CopyOutcome, String> {
        self.ensure_output()?;
        let held = match self {
            Self::Sticky { held, .. } => *held,
            Self::Scroll(scroll) => scroll.held,
            Self::Inline(inline) => inline.held,
        };
        terminal_clipboard_admission(held, io::stdout().is_terminal(),
            std::env::var_os("TERM").is_some_and(|term| term == "dumb"))?;
        let hold = self.terminal_hold().ok_or("terminal clipboard requires an owned terminal lease")?;
        #[cfg(unix)]
        {
            let fd = rustix::fs::open("/dev/tty",
                rustix::fs::OFlags::WRONLY | rustix::fs::OFlags::NONBLOCK
                    | rustix::fs::OFlags::NOCTTY | rustix::fs::OFlags::CLOEXEC,
                rustix::fs::Mode::empty()).map_err(|error| format!("terminal clipboard unavailable: {error}"))?;
            let mut output = std::fs::File::from(fd);
            match copy.send(&mut output, std::time::Duration::from_millis(250), || false) {
                Ok(outcome) => Ok(outcome),
                Err(error) => {
                    if error.state == crate::clipboard::CopyFailure::PartialUnterminated {
                        hold.poison_clipboard_output();
                        self.ensure_output()?;
                    }
                    Err(format!("terminal clipboard not confirmed: {error}"))
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (copy, hold);
            Err("terminal clipboard fallback is unavailable on this platform".into())
        }
    }

    pub(super) fn flush_terminal_copy(&self, transcript: &mut Transcript) -> Result<(), String> {
        self.ensure_output()?;
        if let Some(copy) = transcript.pending_terminal_copy.take() {
            match self.send_terminal_copy(copy) {
                Ok(_) => transcript.show_status(crate::clipboard::TERMINAL_SENT),
                Err(error) => {
                    self.ensure_output()?;
                    transcript.show_warning(&error);
                }
            }
        }
        Ok(())
    }

    pub(super) fn open(mode: Mode, committed: usize) -> Result<Self, String> {
        let (inset, source) = host_inset();
        match mode {
            Mode::Sticky => {
                let terminal_hold = Some(super::enter_alt()?);
                Ok(Self::Sticky { held: true, terminal_hold, inset, source })
            }
            Mode::Scroll => {
                if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                    return Err("scroll mode requires terminal input and output".into());
                }
                if !controlling_terminal_present() {
                    return Err("scroll mode requires a controlling terminal".into());
                }
                let hold = hold_scroll_terminal()?;
                let writer = ScrollbackWriter::new(io::stdout()).map_err(error)?;
                let scroll = Scroll {
                    writer,
                    committed,
                    sequence: 0,
                    view_seen: None,
                    held: true,
                    terminal_hold: Some(hold),
                    inset,
                    source,
                    mouse: MouseHold::default(),
                    zone_rows: 0,
                    content_frontier: Default::default(),
                    content_geometry: Default::default(),
                    content_gutter: 0,
                    content_ids: Vec::new(),
                    direct_active: false,
                };
                let mut device = Self::Scroll(scroll);
                if let Err(error) = device.apply_mouse_setting() {
                    device.rollback_acquisition();
                    return Err(error);
                }
                Ok(device)
            }
            Mode::Inline => {
                if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                    return Err("inline mode requires terminal input and output".into());
                }
                if !controlling_terminal_present() {
                    return Err("inline mode requires a controlling terminal".into());
                }
                let hold = hold_scroll_terminal()?;
                let (cols, rows) = super::terminal_size().map_err(error)?;
                let (shell_row, witness) = match lib_terminal_io::cursor::position() {
                    Ok((_, row)) => (Some(usize::from(row)), Witness::On),
                    Err(_) => (None, Witness::Off("the host did not answer a cursor report at open")),
                };
                let mut inline = Inline::open_on(
                    io::stdout(),
                    usize::from(cols),
                    usize::from(rows),
                    shell_row,
                    inset,
                    source,
                    committed,
                    witness,
                    current_prefs(),
                )
                .map_err(error)?;
                inline.terminal_hold = Some(hold);
                let mut device = Self::Inline(inline);
                if let Err(error) = device.apply_mouse_setting() {
                    device.rollback_acquisition();
                    return Err(error);
                }
                Ok(device)
            }
        }
    }

    pub(super) fn resize_now(&mut self) -> Result<(), String> {
        self.ensure_output()?;
        match self {
            Self::Sticky { .. } => Ok(()),
            Self::Scroll(scroll) => scroll.observe_resize_now(),
            Self::Inline(inline) => inline.resize_batch(),
        }
    }

    pub(super) fn take_witness_notice(&mut self) -> Option<&'static str> {
        match self {
            Self::Inline(inline) => inline.take_witness_notice(),
            _ => None,
        }
    }

    pub(super) fn mode_name(&self) -> &'static str {
        match self {
            Self::Sticky { .. } => "sticky",
            Self::Scroll(_) => "scroll",
            Self::Inline(_) => "inline",
        }
    }

    pub(super) fn resume_from_overlay(&mut self) -> Result<(), String> {
        self.ensure_output()?;
        match self {
            Self::Inline(inline) => {
                if inline.held { return Ok(()); }
                let hold = hold_scroll_terminal()?;
                let (cols, rows) = super::terminal_size().map_err(error)?;
                let pulled = match lib_terminal_io::cursor::position() {
                    Ok((_, row)) => usize::from(row),
                    Err(_) => {
                        inline.witness_off("the host did not answer a cursor report after an overlay");
                        usize::from(rows).saturating_sub(inline.model.height)
                    }
                };
                inline.resume(usize::from(cols), usize::from(rows), pulled).map_err(error)?;
                inline.terminal_hold = Some(hold);
                inline.held = true;
                inline.prefs = current_prefs();
                let result = inline.hold_mouse(crate::settings::scroll_mouse_zones());
                if result.is_err() { self.rollback_acquisition(); }
                result
            }
            _ => self.reacquire(),
        }
    }

    pub(super) fn viewport(&self, zones: super::side_zone::ZoneWidths) -> Result<super::Viewport, String> {
        self.ensure_output()?;
        let (cols, rows) = super::terminal_size().map_err(error)?;
        Ok(match self {
            Self::Sticky { inset, .. } => super::Viewport::sticky(cols, rows, zones, *inset),
            Self::Scroll(scroll) => super::Viewport::scroll(cols, rows, zones, scroll.inset),
            Self::Inline(inline) => super::Viewport::scroll(cols, rows, zones, inline.inset),
        })
    }

    pub(super) fn info(&self) -> DeviceInfo {
        match self {
            Self::Sticky { inset, source, .. } => {
                DeviceInfo { scroll: false, inline: false, inset: *inset, source: *source }
            }
            Self::Scroll(scroll) => {
                DeviceInfo { scroll: true, inline: false, inset: scroll.inset, source: scroll.source }
            }
            Self::Inline(inline) => {
                DeviceInfo { scroll: true, inline: true, inset: inline.inset, source: inline.source }
            }
        }
    }

    pub(super) fn is_scroll(&self) -> bool {
        matches!(self, Self::Scroll(_) | Self::Inline(_))
    }

    pub(super) fn owns_mouse(&self) -> bool {
        match self {
            Self::Sticky { .. } => true,
            Self::Scroll(scroll) => scroll.mouse.held(),
            Self::Inline(inline) => inline.mouse.held(),
        }
    }

    pub(super) fn top_row(&self) -> Option<u16> {
        match self {
            Self::Sticky { .. } => Some(0),
            Self::Scroll(scroll) => scroll
                .writer
                .live_top()
                .map(|row| u16::try_from(row).unwrap_or(u16::MAX)),
            Self::Inline(_) => Some(0),
        }
    }

    pub(super) fn apply_mouse_setting(&mut self) -> Result<(), String> {
        self.ensure_output()?;
        match self {
            Self::Sticky { .. } => Ok(()),
            Self::Scroll(scroll) => scroll.hold_mouse(crate::settings::scroll_mouse_zones()),
            Self::Inline(inline) => inline.hold_mouse(crate::settings::scroll_mouse_zones()),
        }
    }

    fn rollback_acquisition(&mut self) {
        match self {
            Self::Sticky { held, terminal_hold, .. } => {
                *held = false;
                drop(terminal_hold.take());
            }
            Self::Scroll(scroll) => {
                scroll.mouse.release(&mut io::stdout());
                scroll.held = false;
                drop(scroll.terminal_hold.take());
            }
            Self::Inline(inline) => {
                inline.mouse.release(&mut io::stdout());
                inline.held = false;
                drop(inline.terminal_hold.take());
            }
        }
    }

    pub(super) fn release(&mut self) {
        if self.release_failed_output() { return; }
        crate::program_status::shows(None);
        super::receipt::settle();
        match self {
            Self::Sticky { held, terminal_hold, .. } => {
                *held = false;
                drop(terminal_hold.take());
            }
            Self::Scroll(scroll) => {
                if std::mem::take(&mut scroll.held) {
                    scroll.mouse.release(&mut io::stdout());
                    let _ = scroll.writer.finish();
                    release_scroll_terminal(&mut scroll.terminal_hold);
                }
            }
            Self::Inline(inline) => {
                if std::mem::take(&mut inline.held) {
                    inline.mouse.release(&mut io::stdout());
                    let _ = inline.freeze_settled_rows();
                    let _ = inline.show_cursor();
                    release_scroll_terminal(&mut inline.terminal_hold);
                }
            }
        }
    }

    pub(super) fn reacquire(&mut self) -> Result<(), String> {
        self.ensure_output()?;
        match self {
            Self::Sticky { held, terminal_hold, .. } => {
                if *held { return Ok(()); }
                *terminal_hold = Some(super::enter_alt()?);
                *held = true;
                Ok(())
            }
            Self::Scroll(scroll) => {
                if scroll.held { return Ok(()); }
                let hold = hold_scroll_terminal()?;
                scroll.writer = ScrollbackWriter::new(io::stdout()).map_err(error)?;
                scroll.sequence = 0;
                scroll.terminal_hold = Some(hold);
                scroll.held = true;
                let result = scroll.hold_mouse(crate::settings::scroll_mouse_zones());
                if result.is_err() { self.rollback_acquisition(); }
                result
            }
            Self::Inline(inline) => {
                if inline.held { return Ok(()); }
                let hold = hold_scroll_terminal()?;
                let (cols, rows) = super::terminal_size().map_err(error)?;
                let shell_row = match lib_terminal_io::cursor::position() {
                    Ok((_, row)) => Some(usize::from(row)),
                    Err(_) => {
                        inline.witness_off("the host did not answer a cursor report after a child");
                        None
                    }
                };
                inline.reopen(usize::from(cols), usize::from(rows), shell_row).map_err(error)?;
                inline.terminal_hold = Some(hold);
                inline.held = true;
                let result = inline.hold_mouse(crate::settings::scroll_mouse_zones());
                if result.is_err() { self.rollback_acquisition(); }
                result
            }
        }
    }

    pub(super) fn hand_on(&mut self) -> Result<(), String> {
        self.ensure_output()?;
        match self {
            Self::Sticky { .. } => Ok(()),
            Self::Scroll(scroll) => scroll.hand_on(),
            Self::Inline(inline) => inline.hand_on(),
        }
    }

    pub(super) fn close(&mut self, transcript: &Transcript) -> i32 {
        if self.release_failed_output() { return 2; }
        match self {
            Self::Sticky { .. } => {
                self.release();
                super::print_exit_output(transcript);
                0
            }
            Self::Scroll(scroll) => {
                let _ = scroll.finish_content();
                self.release();
                if let Some(command) = crate::sessions::format_resume_command(
                    &transcript.session_id,
                    &transcript.session_file,
                    io::stdout().is_terminal(),
                ) {
                    let _ = writeln!(io::stdout(), "To resume this session: {command}");
                }
                0
            }
            Self::Inline(inline) => {
                if std::mem::take(&mut inline.held) {
                    inline.mouse.release(&mut io::stdout());
                    let _ = inline.close_region();
                    let _ = inline.show_cursor();
                    release_scroll_terminal(&mut inline.terminal_hold);
                }
                if let Some(command) = crate::sessions::format_resume_command(
                    &transcript.session_id,
                    &transcript.session_file,
                    io::stdout().is_terminal(),
                ) {
                    let _ = writeln!(io::stdout(), "To resume this session: {command}");
                }
                0
            }
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.release();
    }
}

impl<W: Write> Scroll<W> {
    fn adopt_view(&mut self, transcript: &Transcript) -> Result<(), String> {
        let generation = transcript.view_generation();
        if self.view_seen == Some(generation) {
            return Ok(());
        }
        if self.view_seen.is_some() {
            self.writer.resume_here().map_err(error)?;
            self.committed = 0;
            self.sequence = 0;
        }
        self.view_seen = Some(generation);
        Ok(())
    }

    pub(super) fn hand_on_with(&mut self, writer: ScrollbackWriter<W>) -> Result<(), String> {
        self.finish_content()?;
        self.writer.finish().map_err(error)?;
        self.writer = writer;
        self.committed = 0;
        self.sequence = 0;
        self.view_seen = None;
        self.content_frontier = Default::default();
        self.content_geometry = Default::default();
        self.content_ids.clear();
        self.direct_active = false;
        Ok(())
    }

    pub(super) fn observe_resize(&mut self, cols: u16, rows: u16) -> Result<(), String> {
        let overflowed = self.writer.height_overflow(usize::from(cols), usize::from(rows));
        for id in self.content_ids.iter().take(overflowed) { self.content_frontier.observe_emitted(id); }
        self.content_ids.clear();
        self.writer.observe_resize(usize::from(cols), usize::from(rows)).map_err(error)?;
        if self.mouse.held() || self.direct_active {
            self.writer
                .anchor_bottom(usize::from(cols), usize::from(rows))
                .map_err(error)?;
        }
        Ok(())
    }

    pub(super) fn zone_rows_painted(&self) -> usize {
        self.zone_rows
    }

    pub(super) fn content_geometry(&self) -> super::compose::ContentGeometry {
        self.content_geometry.clone()
    }

    fn finish_content(&mut self) -> Result<(), String> {
        let rows = self.content_frontier.finish_rows();
        if !rows.is_empty() {
            self.writer.commit(self.sequence, &rows, self.content_gutter).map_err(error)?;
            self.sequence = self.sequence.saturating_add(1);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_content(
        &mut self, view: super::Viewport, sides: &super::sides::Sides,
        transcript: &Transcript, draft: &str, cursor: usize, overlay: Option<&Overlay>,
        palette: Option<&SlashPalette>, max_visible: usize, chrome: &super::compose::FooterChrome,
        content: super::compose::ContentView<'_>, scroll: &mut usize,
    ) -> Result<(), String> {
        self.content_frontier.set_preview(matches!(content,super::compose::ContentView::TurnPreview(..)) || super::compose::is_work_model(content));
        if self.writer.live_top().is_none() {
            self.writer.clear_live().map_err(error)?;
            self.writer.anchor_bottom(usize::from(view.cols), usize::from(view.rows)).map_err(error)?;
        }
        self.direct_active = true;
        let region = view.live_region();
        let work = if super::compose::is_work_model(content) && overlay.is_none() && palette.is_none() {
            super::compose::ComposedWork { rows:vec![], height:0, caret:None, areas:Default::default() }
        } else { compose_work(view, transcript, draft, cursor, overlay, palette, max_visible, region, chrome) };
        let capacity = region.saturating_sub(work.height);
        let (mut start, mut live) = super::compose::content_window(content, capacity, view.main_width(), scroll);
        let projection = if *scroll == 0 && overlay.is_none() {
            match content {
                super::compose::ContentView::Conversation(chat, _) => {
                    let projection = super::compose::live_projection(chat, chat.live_turn_start(), view.main_width(), capacity);
                    projection.folded.then_some((chat, projection))
                }
                _ => None,
            }
        } else { None };
        let row_sources = projection.as_ref().map(|(chat, projection)| projection.source_rows(chat, view.main_width()));
        if let Some((_, projection)) = projection.as_ref() {
            start = row_sources.as_ref().and_then(|sources| sources.iter().flatten().min().copied()).unwrap_or(start);
            live.clone_from(&projection.rows);
        }
        let visible = live.len();
        let append = if *scroll == 0 && overlay.is_none() {
            self.content_frontier.append_rows(content, view.main_width(), start)
        } else { Vec::new() };
        if !append.is_empty() && overlay.is_none() {
            self.writer.commit(self.sequence, &append, usize::from(view.left_col())).map_err(error)?;
            self.sequence = self.sequence.saturating_add(1);
        }
        for row in &mut live { *row = crate::paint::truncate_cells(row, view.main_width()); }
        live.resize(capacity, String::new());
        let caret = if (matches!(content, super::compose::ContentView::Native(_)) && overlay.is_none())
            || (super::compose::is_work_model(content) && overlay.is_none() && palette.is_none()) {
            super::compose::content_caret(content, capacity, view.main_width())
                .map(|(row, col)| (row, col + usize::from(view.left_col())))
        } else { work.caret.map(|(row, col)| (capacity + row, col)) };
        live.extend(work.rows);
        self.content_geometry = super::compose::ContentGeometry { width:view.main_width(), top: 0, capacity, start, visible, row_sources:row_sources.clone(), line_sources: None,
            areas:crate::work::zone::Areas{
                board:(capacity+work.areas.board.0,work.areas.board.1),
                draft:(capacity+work.areas.draft.0,work.areas.draft.1),
                footer:(capacity+work.areas.footer.0,work.areas.footer.1),
            } };
        self.content_gutter = usize::from(view.left_col());
        self.content_ids = if self.content_frontier.previewing() {Vec::new()} else {projection.as_ref().map_or_else(
            || super::compose::content_row_ids(content, view.main_width(), start, capacity),
            |(chat, projection)| projection.row_ids(chat))};
        self.zone_rows = live.len();
        let divider = divider_text(sides);
        let display=super::compose::content_display_lines(content,&live,view.main_width(),start,
            row_sources.as_deref(),capacity);
        let live: Vec<_> = display.as_ref().unwrap_or(&live).iter().enumerate().map(|(y, main)|
            live_row(view, sides.row_at(super::sides::Side::Left, y, self.zone_rows), &divider,
                main, sides.row_at(super::sides::Side::Right, y, self.zone_rows))).collect();
        self.writer.redraw(&live, usize::from(view.cols), usize::from(view.rows), 0).map_err(error)?;
        match caret.filter(|_| view.cover().is_none()) {
            Some((row, col)) => self.writer.place_cursor(live.len().saturating_sub(1 + row), col).map_err(error)?,
            None => self.writer.park_cursor().map_err(error)?,
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint(
        &mut self,
        view: super::Viewport,
        sides: &super::sides::Sides,
        transcript: &Transcript,
        draft: &str,
        cursor: usize,
        overlay: Option<&Overlay>,
        palette: Option<&SlashPalette>,
        max_visible: usize,
        chrome: &super::compose::FooterChrome,
    ) -> Result<(), String> {
        self.adopt_view(transcript)?;
        self.content_frontier.set_preview(false);
        self.content_geometry=super::compose::ContentGeometry {width:view.main_width(),..Default::default()};
        self.direct_active = false;
        self.content_ids.clear();
        let (cols, rows) = (view.cols, view.rows);
        let width = view.main_width();
        let region = view.live_region();
        let work = compose_work(view, transcript, draft, cursor, overlay, palette, max_visible, region, chrome);
        let projection=super::compose::live_projection(transcript,self.committed,width,region.saturating_sub(work.height));
        let visible=projection.rows.len();let line_sources=projection.logical_lines();
        let tail=projection.rows;
        let need = if view.zones() == super::side_zone::ZoneWidths::default() {
            0
        } else {
            sides.rows().min(region)
        };
        let mut live = padded_tail(tail, need, work.height);
        let capacity=live.len();
        self.content_geometry=super::compose::ContentGeometry {width,top:0,capacity,start:0,visible,
            row_sources:None,line_sources:Some(line_sources),areas:crate::work::zone::Areas {
                board:(capacity+work.areas.board.0,work.areas.board.1),draft:(capacity+work.areas.draft.0,work.areas.draft.1),
                footer:(capacity+work.areas.footer.0,work.areas.footer.1),
            }};
        live.extend(work.rows.iter().cloned());
        self.zone_rows = live.len();
        let zone_rows = self.zone_rows;
        let divider = divider_text(sides);
        let live: Vec<String> = live
            .iter()
            .enumerate()
            .map(|(y, main)| live_row(view, sides.row_at(super::sides::Side::Left, y, zone_rows), &divider, main, sides.row_at(super::sides::Side::Right, y, zone_rows)))
            .collect();
        self.writer.redraw(&live, usize::from(cols), usize::from(rows), 0).map_err(error)?;
        match work.caret.filter(|_| view.cover().is_none()) {
            Some((row, col)) => self
                .writer
                .place_cursor(work.height - 1 - row, col)
                .map_err(error)?,
            None => self.writer.park_cursor().map_err(error)?,
        }
        Ok(())
    }

    pub(super) fn commit_if_settled(&mut self, view: super::Viewport, transcript: &mut Transcript) -> Result<bool, String> {
        if self.content_frontier.previewing() {
            if transcript.has_turn_outline() {return Ok(false);}
            self.content_frontier.set_preview(false);
        }
        self.adopt_view(transcript)?;
        if transcript.streaming || transcript.output_turn.is_some() {
            return Ok(false);
        }
        transcript.flush_deltas();
        let gutter = usize::from(view.left_col());
        let width = view.main_width();
        let total = transcript.task_settled_prefix();
        if total <= self.committed && transcript.work_notice().is_none() {
            return Ok(false);
        }
        let mut settled = transcript.work_settled_rows(width);
        if total <= self.committed {
            settled = settled.pop().into_iter().collect();
        }
        let mut rows: Vec<String> = (self.committed..total)
            .flat_map(|index| {
                transcript
                    .layout_line(index, width)
                    .into_iter()
                    .map(|row| display_row(&row, width))
                    .collect::<Vec<_>>()
            })
            .collect();
        let had_notice = !settled.is_empty();
        rows.extend(settled);
        self.writer.commit(self.sequence, &rows, gutter).map_err(error)?;
        self.sequence += 1;
        self.committed = total;
        if had_notice {
            transcript.show_status("");
        }
        Ok(true)
    }
}

impl Scroll<io::Stdout> {
    pub(super) fn observe_resize_now(&mut self) -> Result<(), String> {
        let (cols, rows) = super::terminal_size().map_err(error)?;
        self.observe_resize(cols, rows)
    }

    pub(super) fn hand_on(&mut self) -> Result<(), String> {
        self.finish_content()?;
        let writer = ScrollbackWriter::new(io::stdout()).map_err(error)?;
        self.hand_on_with(writer)?;
        if self.mouse.held() {
            let (cols, rows) = super::terminal_size().map_err(error)?;
            self.writer.anchor_bottom(usize::from(cols), usize::from(rows)).map_err(error)?;
        }
        Ok(())
    }

    fn hold_mouse(&mut self, zones: bool) -> Result<(), String> {
        let held = self.mouse.held();
        self.mouse.set(&mut io::stdout(), zones).map_err(error)?;
        if zones && !held {
            let (cols, rows) = super::terminal_size().map_err(error)?;
            self.writer.clear_live().map_err(error)?;
            self.writer
                .anchor_bottom(usize::from(cols), usize::from(rows))
                .map_err(error)?;
        }
        Ok(())
    }

}

