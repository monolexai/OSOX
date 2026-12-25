use super::compose::{compose_paint, composer_cells, divider_text_for, mark_row, paint_keys, zone_keys, FooterChrome, Scrollbar};
use super::{dirty_rows, invert_selection_line, CellPos};
use crate::paint::{cells, truncate_cells, Transcript};
use crate::{selector::Overlay, slash::SlashPalette};
use lib_terminal_io::cursor::{Hide, MoveTo, RestorePosition, SavePosition, Show};
use lib_terminal_io::queue;
use lib_terminal_io::style::Print;
use lib_terminal_io::terminal::{Clear, ClearType};
use lib_terminal_io::output::{BEGIN_SYNC, END_SYNC};
use std::io::Write;

fn split_zone_key(key: &str) -> (&str, Option<(&str, &str, &str, &str, &str)>) {
    let Some((main, rest)) = key.split_once("\u{0}layout:") else {
        return (key, None);
    };
    let mut parts = rest.splitn(5, '\0');
    match (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(layout), Some(left), Some(ldiv), Some(rdiv), Some(right)) => {
            (main, Some((layout, left, ldiv, rdiv, right)))
        }
        _ => (key, None),
    }
}

fn scrollbar_state(bar: Option<Scrollbar>, row: usize) -> Option<bool> {
    let bar = bar?;
    (row < bar.body).then_some(bar.len > 0 && row >= bar.top && row < bar.top + bar.len)
}

pub(super) fn color_row(text: &str, color: lib_terminal_io::style::Color) -> String {
    if !crate::palette::colour_allowed() { return text.to_owned(); }
    format!("{}{text}{}", crate::color256::native_foreground(color), crate::palette::RESET)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn draw_content(
    view: super::Viewport,
    sides: &super::sides::Sides,
    transcript: &Transcript,
    input: &str,
    overlay: Option<&Overlay>,
    palette: Option<&SlashPalette>,
    cursor: usize,
    show_cursor: bool,
    scroll: &mut usize,
    prev_frame: &mut Vec<String>,
    prev_size: &mut (u16, u16),
    prev_scrollbar: &mut Option<Scrollbar>,
    prev_rail: &mut bool,
    prev_soft_wraps: &mut Vec<bool>,
    prev_prefix_cells: &mut Vec<usize>,
    prev_source_suffixes: &mut Vec<String>,
    prev_tabs: &mut Vec<Vec<crate::ui::layout::TabCell>>,
    prev_source_maps: &mut Vec<Option<crate::ui::mapped_text::RowMap>>,
    prev_response_sources: &mut Vec<Option<std::sync::Arc<str>>>,
    prev_body: &mut usize,
    prev_keys: &mut Vec<String>,
    prev_footer_rows: &mut Vec<usize>,
    prev_overlay: &mut super::compose::OverlayHits,
    selection: Option<(CellPos, CellPos)>,
    chrome: &FooterChrome,
    content: Option<super::compose::ContentView<'_>>,
    preview: Option<&crate::ui_extensions::PassiveOverlay>,
    mut navigation: Option<&mut super::navigation_rail::Rail>,
    zone_basis: Option<&mut Option<ZoneBasis>>,
    out: &mut impl Write,
) -> Result<super::compose::ContentGeometry, String> {
    let (cols, rows) = (view.cols, view.rows);
    let max_visible = crate::settings::autocomplete_max_visible();
    let mut frame = if let Some(content) = content {
        super::compose::compose_paint_content(transcript, input, cursor, overlay, palette,
            scroll, view, max_visible, chrome, content, &crate::settings::fullscreen_scrollbar())
    } else { compose_paint(
        transcript,
        input,
        cursor,
        overlay,
        palette,
        scroll,
        view,
        max_visible,
        chrome,
    ) };
    if let Some(rail) = navigation.as_deref_mut() { rail.prepare(&mut frame, transcript, content); }
    if overlay.is_none() && palette.is_none() { if let Some(preview)=preview { super::compose::passive_preview(&mut frame,preview); } }
    let selection = super::selection::clip_to_body(selection, frame.body);
    prev_footer_rows.clone_from(&frame.footer_rows);
    prev_overlay.clone_from(&frame.overlay_hits);
    let mut full = prev_frame.is_empty()
        || *prev_size != (cols, rows);
    if crate::settings::clear_on_shrink() && !full {
        full = prev_frame
            .iter()
            .zip(frame.lines.iter())
            .any(|(old, new)| !old.is_empty() && new.is_empty());
    }
    let (keys, main_keys) = if zone_basis.is_some() {
        let main_keys = paint_keys(&frame);
        (zone_keys(main_keys.clone(), sides, view), Some(main_keys))
    } else {
        (zone_keys(paint_keys(&frame), sides, view), None)
    };
    let left_divider = divider_text_for(sides, super::sides::Side::Left);
    let right_divider = divider_text_for(sides, super::sides::Side::Right);
    let changed = if full {
        (0..frame.lines.len()).collect()
    } else {
        dirty_rows(prev_keys, &keys)
    };
    let covered = view.cover().is_some();
    let draw_rail = !covered && view.cols > 2 && navigation.as_deref().is_some_and(|rail| rail.visible());
    let clear_rail = *prev_rail && !draw_rail && view.right_zone().width == 0;
    let scrollbar_col = view.right_col();
    let scrollbar_rows = frame.scrollbar.map_or(0, |bar| bar.body)
        .max(prev_scrollbar.map_or(0, |bar| bar.body))
        .max(if clear_rail { usize::from(rows) } else { 0 })
        .min(usize::from(rows));
    let mut scrollbar_writes: Vec<(usize, Option<bool>)> = Vec::new();
    for row in 0..if covered { 0 } else { scrollbar_rows } {
        let old_layout = prev_keys.get(row).and_then(|k| split_zone_key(k).1.map(|(l, ..)| l));
        let new_layout = keys.get(row).and_then(|k| split_zone_key(k).1.map(|(l, ..)| l));
        let wiped = full || prev_keys.get(row).is_none() || old_layout != new_layout;
        let old_cell = scrollbar_state(*prev_scrollbar, row);
        let new_cell = scrollbar_state(frame.scrollbar, row);
        if let Some(thumb) = new_cell {
            if wiped || old_cell != new_cell {
                scrollbar_writes.push((row, Some(thumb)));
            }
        } else if (old_cell.is_some() || clear_rail) && !wiped && !draw_rail {
            scrollbar_writes.push((row, None));
        }
    }
    #[cfg(not(windows))]
    let out = &mut std::io::BufWriter::new(out);
    queue!(out, Print(BEGIN_SYNC), Print(crate::palette::RESET)).map_err(|error| error.to_string())?;
    if full {
        queue!(out, Clear(ClearType::All)).map_err(|error| error.to_string())?;
    }
    for &i in &changed {
        let raw = frame.display_line(i);
        let line = invert_selection_line(raw, i, selection);
        let (marked, line) = crate::paint::prompt_mark_first(&line);
        let row = u16::try_from(i).unwrap_or(u16::MAX);
        let (old_main, old_zones) = prev_keys.get(i).map_or(("", None), |k| split_zone_key(k));
        let (new_main, new_zones) = keys.get(i).map_or(("", None), |k| split_zone_key(k));
        let old_layout = old_zones.map(|(l, ..)| l);
        let new_layout = new_zones.map(|(l, ..)| l);
        let line_cleared = full || prev_keys.get(i).is_none() || old_layout != new_layout;
        let left_dirty = line_cleared || match (old_zones, new_zones) {
            (Some((_, ol, oldiv, _, _)), Some((_, nl, nldiv, _, _))) => ol != nl || oldiv != nldiv,
            _ => true,
        };
        let right_dirty = line_cleared || match (old_zones, new_zones) {
            (Some((_, _, _, ordiv, or)), Some((_, _, _, nrdiv, nr))) => or != nr || ordiv != nrdiv,
            _ => true,
        };
        let main_dirty = line_cleared || old_main != new_main;
        if line_cleared || (main_dirty && marked) {
            queue!(out, MoveTo(0, row)).map_err(|error| error.to_string())?;
            if line_cleared {
                queue!(out, Print(crate::palette::RESET), Clear(ClearType::CurrentLine))
                    .map_err(|error| error.to_string())?;
            }
            if marked {
                queue!(out, Print(crate::program_status::prompt_start())).map_err(|error| error.to_string())?;
            }
        }
        for (zone, side, dirty) in [
            (view.left_zone(), super::sides::Side::Left, left_dirty),
            (view.right_zone(), super::sides::Side::Right, right_dirty),
        ] {
            if zone.width == 0 || !dirty {
                continue;
            }
            let text = truncate_cells(sides.row_at(side, i, usize::from(rows)), usize::from(zone.width));
            if line_cleared {
                queue!(out, MoveTo(zone.start, row), Print(text)).map_err(|error| error.to_string())?;
            } else {
                let blanks = " ".repeat(usize::from(zone.width).saturating_sub(cells(&text)));
                queue!(out, MoveTo(zone.start, row), Print(crate::palette::RESET), Print(&text),
                    Print(crate::palette::RESET), Print(blanks)).map_err(|error| error.to_string())?;
            }
            if side == super::sides::Side::Left && !left_divider.is_empty() && !covered {
                queue!(out, MoveTo(zone.start + zone.width, row), Print(&left_divider))
                    .map_err(|error| error.to_string())?;
            }
            if side == super::sides::Side::Right && !right_divider.is_empty() && zone.start > 0 {
                queue!(out, MoveTo(zone.start - 1, row), Print(&right_divider))
                    .map_err(|error| error.to_string())?;
            }
        }
        if main_dirty && !covered {
            queue!(out, MoveTo(view.left_col(), row), Print(crate::palette::RESET))
                .map_err(|error| error.to_string())?;
            let pad = frame.content_width.saturating_sub(cells(raw));
            if frame.footer_rows.contains(&i) {
                queue!(out, Print(super::compose::footer_cells(&line))).map_err(|error| error.to_string())?;
                if !line_cleared && pad > 0 {
                    queue!(out, Print(" ".repeat(pad))).map_err(|error| error.to_string())?;
                }
            } else if frame.composer_rows.contains(&i) {
                queue!(out, Print(composer_cells(&mark_row(&line, frame.border_color), frame.content_width)))
                    .map_err(|error| error.to_string())?;
            } else if frame.border_rows.contains(&i) {
                queue!(out, Print(color_row(line, frame.border_color)))
                    .map_err(|error| error.to_string())?;
                if !line_cleared && pad > 0 {
                    queue!(out, Print(" ".repeat(pad))).map_err(|error| error.to_string())?;
                }
            } else {
                queue!(out, Print(line)).map_err(|error| error.to_string())?;
                if let Some(background) = frame.backgrounds.get(i).copied().flatten() {
                    let fill = crate::ui::markdown_output::background_fill(background, pad);
                    queue!(out, Print(fill)).map_err(|error| error.to_string())?;
                } else if !line_cleared && pad > 0 {
                    queue!(out, Print(crate::palette::RESET), Print(" ".repeat(pad)))
                        .map_err(|error| error.to_string())?;
                }
            }
        }
    }
    for (row, thumb) in scrollbar_writes {
        let cell = match thumb {
            Some(thumb) => crate::palette::scrollbar_cell(thumb),
            None => " ".to_owned(),
        };
        queue!(out, MoveTo(scrollbar_col, u16::try_from(row).unwrap_or(u16::MAX)), Print(cell))
            .map_err(|error| error.to_string())?;
    }
    if draw_rail {
        if let Some(rail) = navigation.as_deref() {
            for row in 0..usize::from(rows) {
                let text = if row < frame.body { rail.cell(row) } else { " ".into() };
                queue!(out, MoveTo(view.right_col(), row as u16), Print(text)).map_err(|error|error.to_string())?;
            }
        }
    }
    queue!(out, Print(crate::palette::RESET)).map_err(|error| error.to_string())?;
    if show_cursor && !covered {
        if let (Some(row), Some(col)) = (frame.input_row, frame.input_col) {
            let col = view.physical_col(usize::from(col));
            let row = u16::try_from(row)
                .unwrap_or(u16::MAX)
                .min(rows.saturating_sub(1));
            queue!(out, MoveTo(col, row)).map_err(|error| error.to_string())?;
            if crate::settings::show_hardware_cursor() {
                queue!(out, Show).map_err(|error| error.to_string())?;
            } else {
                queue!(out, Hide).map_err(|error| error.to_string())?;
            }
        } else {
            queue!(out, Hide).map_err(|error| error.to_string())?;
        }
    } else {
        queue!(out, Hide).map_err(|error| error.to_string())?;
    }
    if crate::settings::show_terminal_progress() {
        let seq = if transcript.has_status() || transcript.streaming {
            "\x1b]9;4;1;0\x07"
        } else {
            "\x1b]9;4;0\x07"
        };
        queue!(out, Print(seq)).map_err(|error| error.to_string())?;
    }
    queue!(out, Print(END_SYNC)).map_err(|error| error.to_string())?;
    out.flush().map_err(|error| error.to_string())?;
    let geometry = frame.geometry();
    *prev_frame = frame.lines;
    *prev_size = (cols, rows);
    *prev_scrollbar = frame.scrollbar;
    *prev_rail = draw_rail;
    *prev_soft_wraps = frame.soft_wraps;
    *prev_prefix_cells = frame.prefix_cells;
    *prev_source_suffixes = frame.source_suffixes;
    *prev_tabs = frame.tabs;
    *prev_source_maps = frame.source_maps;
    *prev_response_sources = frame.response_sources;
    *prev_body = frame.body;
    *prev_keys = keys;
    if let (Some(slot), Some(main_keys)) = (zone_basis, main_keys) {
        *slot = Some(ZoneBasis { main_keys });
    }
    Ok(geometry)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ZoneBasis {
    main_keys: Vec<String>,
}

impl ZoneBasis {
    pub(super) fn rows(&self) -> usize {
        self.main_keys.len()
    }
}

pub(super) fn draw_zone_cells(
    view: super::Viewport,
    sides: &super::sides::Sides,
    basis: &ZoneBasis,
    prev_keys: &mut Vec<String>,
    out: &mut impl Write,
) -> Result<(), String> {
    let keys = zone_keys(basis.main_keys.clone(), sides, view);
    let changed = dirty_rows(prev_keys, &keys);
    if changed.is_empty() {
        *prev_keys = keys;
        return Ok(());
    }
    let left_divider = divider_text_for(sides, super::sides::Side::Left);
    let right_divider = divider_text_for(sides, super::sides::Side::Right);
    #[cfg(not(windows))]
    let out = &mut std::io::BufWriter::new(out);
    queue!(out, Print(BEGIN_SYNC), SavePosition, Print(crate::palette::RESET)).map_err(|error| error.to_string())?;
    for i in changed {
        let row = u16::try_from(i).unwrap_or(u16::MAX);
        let old_zones = prev_keys.get(i).and_then(|k| split_zone_key(k).1);
        let new_zones = keys.get(i).and_then(|k| split_zone_key(k).1);
        let left_dirty = match (old_zones, new_zones) {
            (Some((olay, ol, oldiv, _, _)), Some((nlay, nl, nldiv, _, _))) => olay != nlay || ol != nl || oldiv != nldiv,
            _ => true,
        };
        let right_dirty = match (old_zones, new_zones) {
            (Some((olay, _, _, ordiv, or)), Some((nlay, _, _, nrdiv, nr))) => olay != nlay || or != nr || ordiv != nrdiv,
            _ => true,
        };
        for (zone, side, dirty) in [
            (view.left_zone(), super::sides::Side::Left, left_dirty),
            (view.right_zone(), super::sides::Side::Right, right_dirty),
        ] {
            if zone.width == 0 || !dirty {
                continue;
            }
            let text = truncate_cells(sides.row_at(side, i, usize::from(view.rows)), usize::from(zone.width));
            let blanks = " ".repeat(usize::from(zone.width).saturating_sub(cells(&text)));
            queue!(out, MoveTo(zone.start, row), Print(crate::palette::RESET), Print(&text),
                Print(crate::palette::RESET), Print(blanks)).map_err(|error| error.to_string())?;
            if side == super::sides::Side::Left && !left_divider.is_empty() && view.cover().is_none() {
                queue!(out, MoveTo(zone.start + zone.width, row), Print(&left_divider))
                    .map_err(|error| error.to_string())?;
            }
            if side == super::sides::Side::Right && !right_divider.is_empty() && zone.start > 0 {
                queue!(out, MoveTo(zone.start - 1, row), Print(&right_divider))
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    *prev_keys = keys;
    queue!(out, Print(crate::palette::RESET), RestorePosition, Print(END_SYNC)).map_err(|error| error.to_string())?;
    out.flush().map_err(|error| error.to_string())
}
