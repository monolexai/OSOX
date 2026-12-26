use std::io::{self, Write};

const BEGIN_SYNC: &[u8] = b"\x1b[?2026h";
const END_SYNC: &[u8] = b"\x1b[?2026l";

pub(super) struct ScrollbackWriter<W: Write> {
    output: W,
    live_rows: usize,
    next_sequence: u64,
    geometry: Option<(usize, usize)>,
    live_lines: Vec<String>,
    cursor_column: usize,
    cursor_up: usize,
    left_gutter: usize,
    top: Option<usize>,
    screen_rows: usize,
    cursor_hidden: bool,
}

impl<W: Write> ScrollbackWriter<W> {
    pub fn new(mut output: W) -> io::Result<Self> {
        output.write_all(b"\r\n")?;
        output.flush()?;
        Ok(Self { output, live_rows: 1, next_sequence: 0, geometry: None,
            live_lines: Vec::new(), cursor_column: 0, cursor_up: 0, left_gutter: 0, top: None, screen_rows: 0, cursor_hidden: false })
    }

    pub(super) fn resume_here(&mut self) -> io::Result<()> {
        let resumed = self
            .top
            .map(|top| top + self.live_rows.saturating_sub(1) - self.cursor_up.min(self.live_rows.saturating_sub(1)));
        let result = (|| {
            self.output.write_all(crate::palette::RESET.as_bytes())?;
            self.output.write_all(b"\r\x1b[J")?;
            self.output.flush()
        })();
        result?;
        self.top = resumed;
        self.live_rows = 1;
        self.next_sequence = 0;
        self.geometry = None;
        self.live_lines.clear();
        self.cursor_column = 0;
        self.cursor_up = 0;
        self.left_gutter = 0;
        Ok(())
    }

    pub(super) fn anchor_bottom(&mut self, columns: usize, height: usize) -> io::Result<()> {
        if columns == 0 || height == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "scrollback geometry must be nonzero"));
        }
        let result = (|| {
            write!(self.output, "\x1b[{height};1H")?;
            self.output.flush()
        })();
        result?;
        self.live_rows = 1;
        self.live_lines.clear();
        self.cursor_column = 0;
        self.cursor_up = 0;
        self.geometry = Some((columns, height));
        self.screen_rows = height;
        self.top = Some(height - 1);
        Ok(())
    }

    pub(super) fn live_top(&self) -> Option<usize> {
        self.top
    }

    pub(super) fn height_overflow(&self, columns: usize, height: usize) -> usize {
        let Some((old_columns, old_height)) = self.geometry else { return 0 };
        let Some(top) = self.top else { return 0 };
        if columns != old_columns || height >= old_height { return 0; }
        let caret = top + self.live_rows.saturating_sub(1 + self.cursor_up);
        caret.saturating_sub(height.saturating_sub(1)).saturating_sub(top).min(self.live_rows)
    }

    fn track_rows(&mut self, rows: usize) {
        let (Some(top), height) = (self.top, self.screen_rows) else {
            return;
        };
        let rows = rows.max(1);
        self.top = Some(if top + rows > height { height.saturating_sub(rows) } else { top });
    }

    fn track_advance(&mut self, advance: usize) {
        let (Some(top), height) = (self.top, self.screen_rows) else {
            return;
        };
        self.top = Some((top + advance).min(height.saturating_sub(1)));
    }

    pub(super) fn clear_live(&mut self) -> io::Result<()> {
        self.output.write_all(crate::palette::RESET.as_bytes())?;
        if self.cursor_up > 0 {
            write!(self.output, "\x1b[{}B", self.cursor_up)?;
            self.cursor_up = 0;
        }
        for row in 0..self.live_rows {
            self.output.write_all(b"\r\x1b[2K")?;
            if row + 1 < self.live_rows { self.output.write_all(b"\x1b[1A")?; }
        }
        self.live_rows = 1;
        self.live_lines.clear();
        self.cursor_column = 0;
        Ok(())
    }

    pub fn redraw(&mut self, rows: &[String], columns: usize, height: usize, left_gutter: usize) -> io::Result<()> {
        if columns == 0 || height == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "scrollback geometry must be nonzero"));
        }
        let rows: Vec<String> = rows.iter().map(|line| strip_trailing_blank_cells(line)).collect();
        let result = (|| {
            self.output.write_all(BEGIN_SYNC)?;
            self.clear_live()?;
            for (index, line) in rows.iter().enumerate() {
                if index > 0 { self.output.write_all(b"\r\n")?; }
                let (marked, text) = crate::paint::prompt_mark_first(line);
                if marked {
                    self.output.write_all(crate::program_status::prompt_start().as_bytes())?;
                }
                if left_gutter > 0 {
                    self.output.write_all(" ".repeat(left_gutter).as_bytes())?;
                }
                self.output.write_all(text.as_bytes())?;
            }
            self.live_rows = rows.len().max(1);
            self.live_lines = rows.clone();
            self.cursor_column = 0;
            self.cursor_up = 0;
            self.geometry = Some((columns, height));
            self.left_gutter = left_gutter;
            self.output.write_all(END_SYNC)?;
            self.output.flush()
        })();
        if result.is_ok() {
            self.screen_rows = height;
            self.track_rows(rows.len());
        }
        result
    }

    fn rows_above_caret(&self, columns: usize) -> usize {
        if self.live_lines.is_empty() {
            return 0;
        }
        let caret_index = self.live_lines.len() - 1 - self.cursor_up.min(self.live_lines.len() - 1);
        super::screen::rows_above_caret(
            &self.live_lines,
            caret_index,
            self.cursor_column.saturating_sub(self.left_gutter),
            self.left_gutter,
            columns,
        )
    }

    pub fn observe_resize(&mut self, columns: usize, height: usize) -> io::Result<()> {
        if columns == 0 || height == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "scrollback resize geometry must be nonzero"));
        }
        let above = self.rows_above_caret(columns);
        let result = (|| {
            if above > 0 {
                write!(self.output, "\x1b[{above}A")?;
            }
            self.output.write_all(crate::palette::RESET.as_bytes())?;
            self.output.write_all(b"\r\x1b[J")?;
            self.output.flush()
        })();
        result?;
        self.geometry = Some((columns, height));
        self.screen_rows = height;
        self.top = None;
        self.live_rows = 1;
        self.live_lines.clear();
        self.cursor_column = 0;
        self.cursor_up = 0;
        Ok(())
    }

    pub fn commit(&mut self, sequence: u64, logical_lines: &[String], left_gutter: usize) -> io::Result<bool> {
        if sequence < self.next_sequence { return Ok(false); }
        if sequence == u64::MAX {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "nonsequential scrollback block"));
        }
        let result = (|| {
            self.output.write_all(BEGIN_SYNC)?;
            self.clear_live()?;
            for line in logical_lines {
                let (marked, text) = crate::paint::prompt_mark_first(line);
                if marked {
                    self.output.write_all(crate::program_status::prompt_start().as_bytes())?;
                }
                if left_gutter > 0 {
                    self.output.write_all(" ".repeat(left_gutter).as_bytes())?;
                }
                self.output.write_all(text.as_bytes())?;
                self.output.write_all(b"\r\n")?;
            }
            self.output.write_all(END_SYNC)?;
            self.output.flush()
        })();
        result?;
        self.track_advance(logical_lines.len());
        self.next_sequence += 1;
        Ok(true)
    }

    pub fn finish(&mut self) -> io::Result<()> {
        self.clear_live().and_then(|()| {
            if self.cursor_hidden {
                self.output.write_all(b"\x1b[?25h")?;
                self.cursor_hidden = false;
            }
            self.output.flush()
        })
    }

    pub fn place_cursor(&mut self, rows_up: usize, column: usize) -> io::Result<()> {
        let result = (|| {
            if rows_up > self.cursor_up { write!(self.output, "\x1b[{}A", rows_up - self.cursor_up)?; }
            if rows_up < self.cursor_up { write!(self.output, "\x1b[{}B", self.cursor_up - rows_up)?; }
            self.output.write_all(b"\r")?;
            if column > 0 { write!(self.output, "\x1b[{column}C")?; }
            if self.cursor_hidden { self.output.write_all(b"\x1b[?25h")?; }
            self.output.flush()
        })();
        if result.is_ok() { self.cursor_column = column; self.cursor_up = rows_up; self.cursor_hidden = false; }
        result
    }

    pub fn park_cursor(&mut self) -> io::Result<()> {
        let rows_up = self.live_rows.saturating_sub(1);
        let result = (|| {
            if rows_up > self.cursor_up { write!(self.output, "\x1b[{}A", rows_up - self.cursor_up)?; }
            if rows_up < self.cursor_up { write!(self.output, "\x1b[{}B", self.cursor_up - rows_up)?; }
            self.output.write_all(b"\r")?;
            if !self.cursor_hidden { self.output.write_all(b"\x1b[?25l")?; }
            self.output.flush()
        })();
        if result.is_ok() { self.cursor_column = 0; self.cursor_up = rows_up; self.cursor_hidden = true; }
        result
    }
}

pub(super) fn strip_trailing_blank_cells(row: &str) -> String {
    let mut codes = Vec::new();
    let mut cursor = 0;
    while cursor < row.len() {
        if let Some(end) = crate::paint::sequence_end(row, cursor) {
            codes.push(cursor..end);
            cursor = end;
        } else {
            cursor += row[cursor..].chars().next().map_or(1, char::len_utf8);
        }
    }
    let mut end = row.len();
    while let Some(code) = codes.pop().filter(|code| code.end == end) {
        end = code.start;
    }
    let tail_codes = &row[end..];
    let body = &row[..end];
    let trimmed = body.trim_end_matches(' ');
    if trimmed.len() == body.len() || blank_cells_are_painted(trimmed) {
        return row.to_string();
    }
    format!("{trimmed}{tail_codes}")
}

fn blank_cells_are_painted(text: &str) -> bool {
    let mut style = crate::paint::SgrState::default();
    style.observe(text);
    style.paints_blank_cell()
}

