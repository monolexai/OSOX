use super::compose::{compose_work, display_row, divider_text, live_row};
use super::device::{error, InsetSource, MouseHold};
use super::screen::{self, Boundary, Owner, OwnedRow, PushSource, ScreenModel};
use crate::paint::Transcript;
use crate::{selector::Overlay, slash::SlashPalette};
use std::io::{self, Write};

const BEGIN_SYNC: &[u8] = b"\x1b[?2026h";
const END_SYNC: &[u8] = b"\x1b[?2026l";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Witness {
    On,
    Off(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Prefs {
    pub zones_visible: bool,
    pub hardware_cursor: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { zones_visible: true, hardware_cursor: true }
    }
}

pub(super) struct Inline<W: Write = io::Stdout> {
    out: W,
    pub(super) model: ScreenModel,
    settled: usize,
    notices: Vec<(usize, String)>,
    view_seen: Option<u64>,
    pub(super) held: bool,
    pub(super) terminal_hold: Option<super::terminal_hold::TerminalHold>,
    pub(super) inset: usize,
    pub(super) source: InsetSource,
    pub(super) mouse: MouseHold,
    pub(super) witness: Witness,
    pub(super) prefs: Prefs,
    pending_notice: Option<&'static str>,
    cursor_hidden: bool,
    zone_rows: usize,
    content_frontier: super::compose::ContentFrontier,
    content_geometry: super::compose::ContentGeometry,
    content_gutter: usize,
    content_ids: Vec<Option<super::compose::ContentRowId>>,
}

impl<W: Write> Inline<W> {
    pub(super) fn open_on(
        mut out: W,
        cols: usize,
        rows: usize,
        shell_row: Option<usize>,
        inset: usize,
        source: InsetSource,
        frozen_lines: usize,
        witness: Witness,
        prefs: Prefs,
    ) -> io::Result<Self> {
        let push = shell_row.map_or(rows, |row| row + 1).min(rows);
        take_screen(&mut out, rows, push)?;
        let model = ScreenModel {
            width: cols,
            height: rows,
            rows: vec![OwnedRow::blank(); rows],
            boundary: Boundary { line: frozen_lines, content_cells: 0 },
            push_log: Vec::new(),
            caret: None,
        };
        Ok(Inline {
            out,
            model,
            settled: frozen_lines,
            notices: Vec::new(),
            view_seen: None,
            held: true,
            terminal_hold: None,
            inset,
            source,
            mouse: MouseHold::default(),
            witness,
            prefs,
            pending_notice: match witness {
                Witness::Off(reason) => Some(reason),
                Witness::On => None,
            },
            cursor_hidden: false,
            zone_rows: 0,
            content_frontier: Default::default(),
            content_geometry: Default::default(),
            content_gutter: 0,
            content_ids: Vec::new(),
        })
    }

    pub(super) fn witness_off(&mut self, reason: &'static str) {
        if matches!(self.witness, Witness::On) {
            self.witness = Witness::Off(reason);
            self.pending_notice = Some(reason);
        }
    }

    pub(super) fn take_witness_notice(&mut self) -> Option<&'static str> {
        self.pending_notice.take()
    }

    pub(super) fn settled_lines(&self) -> usize {
        self.settled
    }

    fn adopt_view(&mut self, transcript: &Transcript) -> Result<(), String> {
        let generation = transcript.view_generation();
        if self.view_seen == Some(generation) {
            return Ok(());
        }
        if self.view_seen.is_some() {
            self.freeze_settled_rows()?;
            self.erase_all().map_err(error)?;
            self.model.boundary = Boundary::default();
            self.settled = 0;
            self.notices.clear();
        }
        self.view_seen = Some(generation);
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
        let width = view.main_width();
        let total = transcript.task_settled_prefix();
        if total == self.settled && transcript.work_notice().is_none() {
            return Ok(false);
        }
        let mut settled = transcript.work_settled_rows(width);
        if total == self.settled {
            settled = settled.pop().into_iter().collect();
        }
        self.settled = total;
        if !settled.is_empty() {
            self.notices.extend(settled.into_iter().map(|row| (total, row)));
            transcript.show_status("");
        }
        Ok(true)
    }

    fn history_rows(&self, view: super::Viewport, sides: &super::sides::Sides, transcript: &Transcript) -> Vec<OwnedRow> {
        let width = view.main_width();
        let left_col = usize::from(view.left_col());
        let reach_visible = self.prefs.zones_visible;
        let mut rows = Vec::new();
        let total = transcript.lines().len();
        let boundary = self.model.boundary;
        let mut notices = self.notices.iter().enumerate().peekable();
        for line in boundary.line.min(total)..=total {
            while let Some((index, (at, notice))) = notices.peek() {
                if *at > line {
                    break;
                }
                rows.push(OwnedRow { text: notice.clone(), plain: notice.clone(), owner: Owner::Notice { index: *index } });
                notices.next();
            }
            if line == total {
                break;
            }
            let laid = transcript.layout_line_shared(line, width);
            let mut consumed = 0usize;
            for row in laid.iter() {
                let content = crate::paint::cells(&row.text).saturating_sub(row.prefix_cells).max(1);
                let from = consumed;
                let to = consumed + content;
                consumed = to;
                if line == boundary.line && to <= boundary.content_cells {
                    continue;
                }
                let mut main = display_row(row, width);
                let mut from_cell = from;
                if line == boundary.line && from < boundary.content_cells {
                    let skip = row.prefix_cells + (boundary.content_cells - from);
                    let chrome = crate::paint::truncate_cells(&main, row.prefix_cells);
                    let rest = crate::paint::skip_cells(&main, skip);
                    main = format!("{chrome}{rest}");
                    from_cell = boundary.content_cells;
                }
                rows.push(OwnedRow {
                    text: main.clone(),
                    plain: main,
                    owner: Owner::History {
                        line,
                        from_cell,
                        to_cell: to,
                        prefix_cells: left_col + row.prefix_cells,
                        settled: line < self.settled,
                    },
                });
            }
        }
        let zone_rows = 0;
        let divider = divider_text(sides);
        for (y, row) in rows.iter_mut().enumerate() {
            let plain = plain_row(view, &row.plain);
            let text = if reach_visible {
                live_row(view, sides.row_at(super::sides::Side::Left, y, zone_rows), &divider, &row.plain, sides.row_at(super::sides::Side::Right, y, zone_rows))
            } else {
                plain.clone()
            };
            row.text = super::scrollback::strip_trailing_blank_cells(&text);
            row.plain = super::scrollback::strip_trailing_blank_cells(&plain);
        }
        rows
    }

    pub(super) fn zone_rows_painted(&self) -> usize {
        self.zone_rows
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
        self.content_ids.clear();
        let height = usize::from(view.rows);
        let cols = usize::from(view.cols);
        let work = compose_work(view, transcript, draft, cursor, overlay, palette, max_visible, height, chrome);
        let mut history = self.history_rows(view, sides, transcript);
        let fit = screen::fit(&history, work.rows.len(), height);
        if fit.scroll_through > 0 {
            let pushed: Vec<OwnedRow> = history.drain(..fit.scroll_through).collect();
            self.scroll_through(&pushed).map_err(error)?;
            let pieces = screen::pushed_pieces(&pushed, pushed.len(), 0, cols, PushSource::ScrollThrough);
            screen::advance_boundary(&mut self.model.boundary, &pieces);
            self.notices_after_push(&pieces);
            self.model.push_log.extend(pieces);
            if self.prefs.zones_visible {
                let left_col = usize::from(view.left_col());
                let divider = divider_text(sides);
                for (y, row) in history.iter_mut().enumerate() {
                    let main = row.plain.get(left_col..).unwrap_or("");
                    let text = live_row(view, sides.row_at(super::sides::Side::Left, y, 0), &divider, main, sides.row_at(super::sides::Side::Right, y, 0));
                    row.text = super::scrollback::strip_trailing_blank_cells(&text);
                }
            }
        }
        let band_first = history.len();
        self.content_geometry=super::compose::ContentGeometry {width:view.main_width(),top:0,capacity:band_first,start:0,visible:band_first,
            row_sources:None,line_sources:Some(history.iter().map(|row|match row.owner {Owner::History {line,..}=>Some(line),_=>None}).collect()),
            areas:crate::work::zone::Areas {
                board:(band_first+work.areas.board.0,work.areas.board.1),draft:(band_first+work.areas.draft.0,work.areas.draft.1),
                footer:(band_first+work.areas.footer.0,work.areas.footer.1),
            }};
        self.zone_rows = if self.prefs.zones_visible {
            (band_first + work.rows.len()).min(height)
        } else {
            work.rows.len()
        };
        let zone_rows = self.zone_rows;
        let divider = divider_text(sides);
        let mut rows: Vec<OwnedRow> = history;
        for (index, main) in work.rows.iter().enumerate() {
            let y = rows.len();
            let zone_row = if self.prefs.zones_visible { y } else { index };
            let text = live_row(view, sides.row_at(super::sides::Side::Left, zone_row, zone_rows), &divider, main, sides.row_at(super::sides::Side::Right, zone_row, zone_rows));
            rows.push(OwnedRow { text: text.clone(), plain: text, owner: Owner::Band { index } });
        }
        rows.truncate(height);
        while rows.len() < height {
            rows.push(OwnedRow::blank());
        }
        let caret = work.caret.and_then(|(row, col)| {
            let screen_row = band_first + row;
            (screen_row < height).then_some((screen_row, col))
        });
        self.write_frame(&rows, cols, height).map_err(error)?;
        match caret.filter(|_| view.cover().is_none()) {
            Some((row, col)) => self.place_cursor(row, col).map_err(error)?,
            None => self.park_cursor(band_first.min(height.saturating_sub(1))).map_err(error)?,
        }
        Ok(())
    }

    pub(super) fn content_geometry(&self) -> super::compose::ContentGeometry {
        self.content_geometry.clone()
    }

    fn finish_content(&mut self) -> io::Result<()> {
        let pending = self.content_frontier.finish_rows();
        let width = self.model.width.saturating_sub(self.content_gutter + 1);
        let rows: Vec<_> = pending.iter().enumerate().map(|(index, text)| {
            let plain = format!("{}{}", " ".repeat(self.content_gutter), crate::paint::truncate_cells(text, width));
            OwnedRow { text: plain.clone(), plain, owner: Owner::Band { index } }
        }).collect();
        if !rows.is_empty() { self.scroll_through(&rows)?; }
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
        let height = usize::from(view.rows);
        let work = if super::compose::is_work_model(content) && overlay.is_none() && palette.is_none() {
            super::compose::ComposedWork { rows:vec![], height:0, caret:None, areas:Default::default() }
        } else { compose_work(view, transcript, draft, cursor, overlay, palette, max_visible, height, chrome) };
        let capacity = height.saturating_sub(work.height);
        let (start, mut body) = super::compose::content_window(content, capacity, view.main_width(), scroll);
        let visible = body.len();
        let append = if *scroll == 0 && overlay.is_none() {
            self.content_frontier.append_rows(content, view.main_width(), start)
        } else { Vec::new() };
        if !append.is_empty() {
            let rows: Vec<_> = append.iter().enumerate().map(|(index, text)| {
                let plain = plain_row(view, &crate::paint::truncate_cells(text, view.main_width()));
                OwnedRow { text: plain.clone(), plain, owner: Owner::Band { index } }
            }).collect();
            self.scroll_through(&rows).map_err(error)?;
        }
        for row in &mut body { *row = crate::paint::truncate_cells(row, view.main_width()); }
        body.resize(capacity, String::new());
        let caret = if (matches!(content, super::compose::ContentView::Native(_)) && overlay.is_none())
            || (super::compose::is_work_model(content) && overlay.is_none() && palette.is_none()) {
            super::compose::content_caret(content, capacity, view.main_width())
                .map(|(row, col)| (row, col + usize::from(view.left_col())))
        } else { work.caret.map(|(row, col)| (capacity + row, col)) };
        body.extend(work.rows);
        self.content_geometry = super::compose::ContentGeometry { width:view.main_width(), top: 0, capacity, start, visible, row_sources: None, line_sources: None,
            areas:crate::work::zone::Areas{
                board:(capacity+work.areas.board.0,work.areas.board.1),
                draft:(capacity+work.areas.draft.0,work.areas.draft.1),
                footer:(capacity+work.areas.footer.0,work.areas.footer.1),
            } };
        self.content_gutter = usize::from(view.left_col());
        self.content_ids = if self.content_frontier.previewing() {Vec::new()} else {super::compose::content_row_ids(content, view.main_width(), start, capacity)
            .into_iter()
            .map(Some)
            .collect()};
        self.zone_rows = if self.prefs.zones_visible || super::compose::is_work_model(content) { height } else { work.height };
        let divider = divider_text(sides);
        let display=super::compose::content_display_lines(content,&body,view.main_width(),start,None,capacity);
        let rows: Vec<_> = body.iter().enumerate().map(|(y, main)| {
            let decorated=display.as_ref().and_then(|rows|rows.get(y)).unwrap_or(main);
            let zone_row = if self.prefs.zones_visible || super::compose::is_work_model(content) { Some(y) } else { y.checked_sub(capacity) };
            let text = if let Some(zone_row) = zone_row {
                live_row(view, sides.row_at(super::sides::Side::Left, zone_row, self.zone_rows),
                    &divider, decorated, sides.row_at(super::sides::Side::Right, zone_row, self.zone_rows))
            } else { plain_row(view, decorated) };
            OwnedRow { text, plain: plain_row(view, main), owner: Owner::Band { index: y } }
        }).collect();
        self.write_frame(&rows, usize::from(view.cols), height).map_err(error)?;
        match caret.filter(|_| view.cover().is_none()) {
            Some((row, col)) => self.place_cursor(row, col).map_err(error)?,
            None => self.park_cursor(0).map_err(error)?,
        }
        Ok(())
    }

    fn notices_after_push(&mut self, pieces: &[screen::Pushed]) {
        let gone = pieces.iter().filter(|piece| piece.line.is_none()).count();
        if gone > 0 {
            self.notices.drain(..gone.min(self.notices.len()));
        }
    }

    fn write_frame(&mut self, rows: &[OwnedRow], cols: usize, height: usize) -> io::Result<()> {
        let mut rows: Vec<OwnedRow> = rows.to_vec();
        for row in rows.iter_mut() {
            row.text = super::scrollback::strip_trailing_blank_cells(&row.text);
            row.plain = super::scrollback::strip_trailing_blank_cells(&row.plain);
        }
        let result = (|| {
            self.out.write_all(BEGIN_SYNC)?;
            for (y, row) in rows.iter().enumerate() {
                let unchanged = self.model.rows.get(y).is_some_and(|old| old.text == row.text) && self.model.width == cols && self.model.height == height;
                if unchanged {
                    continue;
                }
                write!(self.out, "\x1b[{};1H", y + 1)?;
                self.out.write_all(crate::program_status::led(&row.text).as_bytes())?;
                self.out.write_all(b"\x1b[K")?;
            }
            self.out.write_all(END_SYNC)?;
            self.out.flush()
        })();
        result?;
        self.model.rows = rows;
        self.model.width = cols;
        self.model.height = height;
        Ok(())
    }

    fn scroll_through(&mut self, rows: &[OwnedRow]) -> io::Result<()> {
        let height = self.model.height.max(1);
        let k = rows.len();
        let in_place = k < height
            && self.model.rows.len() >= k
            && rows.iter().zip(self.model.rows.iter()).all(|(row, held)| row.text == held.text && !matches!(held.owner, Owner::Blank));
        if in_place {
            let result = (|| {
                self.out.write_all(BEGIN_SYNC)?;
                for (y, row) in rows.iter().enumerate() {
                    if row.plain != row.text {
                        write!(self.out, "\x1b[{};1H", y + 1)?;
                        self.out.write_all(crate::program_status::led(&row.plain).as_bytes())?;
                        self.out.write_all(b"\x1b[K")?;
                    }
                }
                write!(self.out, "\x1b[{height};1H")?;
                for _ in 0..k {
                    self.out.write_all(b"\n")?;
                }
                self.out.write_all(END_SYNC)?;
                self.out.flush()
            })();
            result?;
            self.model.rows.drain(..k);
            while self.model.rows.len() < height {
                self.model.rows.push(OwnedRow::blank());
            }
            self.model.caret = None;
            return Ok(());
        }
        let result = (|| {
            self.out.write_all(b"\x1b[1;1H\x1b[J")?;
            for row in rows {
                self.out.write_all(crate::program_status::led(&row.plain).as_bytes())?;
                self.out.write_all(b"\r\n")?;
            }
            let scrolled = k.saturating_sub(height.saturating_sub(1));
            let remaining = k - scrolled;
            write!(self.out, "\x1b[{height};1H")?;
            for _ in 0..remaining {
                self.out.write_all(b"\n")?;
            }
            self.out.flush()
        })();
        result?;
        for row in self.model.rows.iter_mut() {
            *row = OwnedRow::blank();
        }
        self.model.caret = None;
        Ok(())
    }

    fn erase_all(&mut self) -> io::Result<()> {
        let result = (|| {
            self.out.write_all(b"\x1b[1;1H\x1b[J")?;
            self.out.flush()
        })();
        result?;
        for row in self.model.rows.iter_mut() {
            *row = OwnedRow::blank();
        }
        self.model.caret = None;
        Ok(())
    }

    fn place_cursor(&mut self, row: usize, col: usize) -> io::Result<()> {
        let show = self.prefs.hardware_cursor;
        let result = (|| {
            write!(self.out, "\x1b[{};{}H", row + 1, col + 1)?;
            if show && self.cursor_hidden {
                self.out.write_all(b"\x1b[?25h")?;
            } else if !show && !self.cursor_hidden {
                self.out.write_all(b"\x1b[?25l")?;
            }
            self.out.flush()
        })();
        result?;
        self.cursor_hidden = !show;
        self.model.caret = Some((row, col));
        Ok(())
    }

    fn park_cursor(&mut self, row: usize) -> io::Result<()> {
        let result = (|| {
            write!(self.out, "\x1b[{};1H", row + 1)?;
            if !self.cursor_hidden {
                self.out.write_all(b"\x1b[?25l")?;
            }
            self.out.flush()
        })();
        result?;
        self.cursor_hidden = true;
        self.model.caret = Some((row, 0));
        Ok(())
    }

    pub(super) fn observe_resize(&mut self, cols: usize, rows: usize, witness_row: Option<usize>) -> Result<(), String> {
        if cols == 0 || rows == 0 {
            return Err("inline resize geometry must be nonzero".into());
        }
        let texts: Vec<String> = self.model.rows.iter().map(|row| row.text.clone()).collect();
        let (caret_row, caret_col) = self.model.caret.unwrap_or((0, 0));
        let above = screen::rows_above_caret(&texts[..=caret_row.min(texts.len().saturating_sub(1))], caret_row, caret_col, 0, cols);
        let owned: Vec<String> = self.model.rows.iter().filter(|row| !matches!(row.owner, Owner::Blank)).map(|row| row.text.clone()).collect();
        let total = screen::rewrapped_total(&owned, 0, cols);
        let growth = rows.saturating_sub(self.model.height);
        let (pulled, overflowed) = match (self.witness, witness_row) {
            (Witness::On, Some(report)) => {
                let net = report as i64 - above as i64;
                match screen::resolve_witness(net, growth, total) {
                    Some(resolved) => resolved,
                    None => {
                        self.witness_off("the host reported a cursor row no rewrapping host produces");
                        (0, screen::overflow_without_witness(total, rows))
                    }
                }
            }
            _ => (0, screen::overflow_without_witness(total, rows)),
        };
        let result = (|| {
            if pulled > 0 {
                write!(self.out, "\x1b[{rows};1H")?;
                for _ in 0..pulled {
                    self.out.write_all(b"\n")?;
                }
            }
            self.out.write_all(b"\x1b[1;1H\x1b[J")?;
            self.out.flush()
        })();
        result.map_err(error)?;
        if overflowed > 0 {
            let mut remaining = overflowed;
            for (row, id) in self.model.rows.iter().zip(&self.content_ids) {
                if remaining == 0 { break; }
                if let Some(id) = id { self.content_frontier.observe_emitted(id); }
                remaining = remaining.saturating_sub(screen::rewrap_count(&row.text, 0, cols));
            }
            let pieces = screen::pushed_pieces(&self.model.rows, overflowed, 0, cols, PushSource::Overflow);
            screen::advance_boundary(&mut self.model.boundary, &pieces);
            self.notices_after_push(&pieces);
            self.model.push_log.extend(pieces);
        }
        self.model.width = cols;
        self.model.height = rows;
        self.model.rows = vec![OwnedRow::blank(); rows];
        self.model.caret = None;
        self.content_ids.clear();
        Ok(())
    }

    pub(super) fn freeze_settled_rows(&mut self) -> Result<(), String> {
        let settled: Vec<OwnedRow> = self.model.rows.iter().filter(|row| row.is_settled()).cloned().collect();
        let cols = self.model.width;
        if !settled.is_empty() {
            self.scroll_through(&settled).map_err(error)?;
            let pieces = screen::pushed_pieces(&settled, settled.len(), 0, cols, PushSource::ScrollThrough);
            screen::advance_boundary(&mut self.model.boundary, &pieces);
            self.notices_after_push(&pieces);
            self.model.push_log.extend(pieces);
        }
        self.settled = self.settled.max(self.model.boundary.line);
        self.erase_all().map_err(error)?;
        Ok(())
    }

    pub(super) fn hand_on(&mut self) -> Result<(), String> {
        self.finish_content().map_err(error)?;
        self.freeze_settled_rows()?;
        self.restart_for_next_session();
        Ok(())
    }

    pub(super) fn restart_for_next_session(&mut self) {
        self.model.boundary = Boundary::default();
        self.model.push_log.clear();
        self.model.rows = vec![OwnedRow::blank(); self.model.height];
        self.model.caret = None;
        self.settled = 0;
        self.notices.clear();
        self.view_seen = None;
        self.content_frontier = Default::default();
        self.content_geometry = Default::default();
        self.content_ids.clear();
    }

    pub(super) fn reopen(&mut self, cols: usize, rows: usize, shell_row: Option<usize>) -> io::Result<()> {
        let push = shell_row.map_or(rows, |row| row + 1).min(rows);
        self.take_again(cols, rows, push)
    }

    pub(super) fn resume(&mut self, cols: usize, rows: usize, pulled: usize) -> io::Result<()> {
        self.take_again(cols, rows, pulled.min(rows))
    }

    fn take_again(&mut self, cols: usize, rows: usize, push: usize) -> io::Result<()> {
        let result = take_screen(&mut self.out, rows, push);
        result?;
        self.model.width = cols;
        self.model.height = rows;
        self.model.rows = vec![OwnedRow::blank(); rows];
        self.model.caret = None;
        self.cursor_hidden = false;
        Ok(())
    }

    pub(super) fn close_region(&mut self) -> io::Result<()> {
        self.finish_content()?;
        let band_first = self
            .model
            .rows
            .iter()
            .position(|row| matches!(row.owner, Owner::Band { .. }))
            .unwrap_or_else(|| self.region_end_row());
        let result = (|| {
            write!(self.out, "\x1b[{};1H\x1b[J", band_first + 1)?;
            self.out.flush()
        })();
        result?;
        for row in self.model.rows.iter_mut().skip(band_first) {
            *row = OwnedRow::blank();
        }
        self.model.caret = None;
        Ok(())
    }

    pub(super) fn show_cursor(&mut self) -> io::Result<()> {
        if self.cursor_hidden {
            self.out.write_all(b"\x1b[?25h")?;
            self.out.flush()?;
            self.cursor_hidden = false;
        }
        Ok(())
    }

    pub(super) fn region_end_row(&self) -> usize {
        self.model.rows.iter().rposition(|row| !matches!(row.owner, Owner::Blank)).map_or(0, |row| row + 1)
    }

}

impl Inline<io::Stdout> {
    pub(super) fn resize_batch(&mut self) -> Result<(), String> {
        let wanted = crate::settings::resize_witness() != "off";
        for _ in 0..4 {
            let (c1, r1) = super::terminal_size().map_err(error)?;
            let report = match self.witness {
                Witness::On if wanted => match lib_terminal_io::cursor::position() {
                    Ok((_, row)) => Some(usize::from(row)),
                    Err(_) => {
                        self.witness_off("the host did not answer a cursor report");
                        None
                    }
                },
                _ => None,
            };
            let (c2, r2) = super::terminal_size().map_err(error)?;
            if (c1, r1) != (c2, r2) {
                continue;
            }
            return self.observe_resize(usize::from(c2), usize::from(r2), report);
        }
        let (cols, rows) = super::terminal_size().map_err(error)?;
        self.observe_resize(usize::from(cols), usize::from(rows), None)
    }

    pub(super) fn hold_mouse(&mut self, zones: bool) -> Result<(), String> {
        self.mouse.set(&mut io::stdout(), zones).map_err(error)
    }
}

fn take_screen<W: Write>(out: &mut W, rows: usize, push: usize) -> io::Result<()> {
    write!(out, "\x1b[{rows};1H")?;
    for _ in 0..push {
        out.write_all(b"\n")?;
    }
    out.write_all(b"\x1b[1;1H\x1b[J")?;
    out.flush()
}

fn plain_row(view: super::Viewport, main: &str) -> String {
    format!("{}{main}", " ".repeat(usize::from(view.left_col())))
}

