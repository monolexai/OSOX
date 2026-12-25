use crate::paint::Transcript;
use crate::term::controller::ZoneEvent;
use crate::term::sides::{Side, Sides, SliceId};
use crate::term::ZONE_MAX;
use crate::work::Board;
use ox_protocol::ui::{
    Intent, Signal, SurfaceEventKind, SurfacePlace,
};
use std::collections::BTreeMap;

const SURFACE_ROWS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostSlice {
    id: SliceId,
    side: Side,
}

#[derive(Debug, Default)]
pub(crate) struct HostSurfaces {
    slices: BTreeMap<String, HostSlice>,
    board: Option<String>,
}

impl HostSurfaces {
    pub(crate) fn owner(&self, id: SliceId) -> Option<&str> {
        self.slices
            .iter()
            .find(|(_, slice)| slice.id == id)
            .map(|(surface, _)| surface.as_str())
    }
}

pub(crate) fn surface_event(surface: String, event: &ZoneEvent) -> Intent {
    let (kind, row, col, key, delta) = match event {
        ZoneEvent::Click(hit) | ZoneEvent::Mark { hit, .. } | ZoneEvent::Context(hit) => {
            (SurfaceEventKind::Click, hit.row, hit.col, None, None)
        }
        ZoneEvent::Scroll { delta, .. } => (SurfaceEventKind::Scroll, 0, 0, None, Some(*delta)),
        ZoneEvent::Key { key, .. } => (
            SurfaceEventKind::Key,
            0,
            0,
            Some(crate::hotkeys::chord(*key)),
            None,
        ),
    };
    Intent::SurfaceEvent {
        surface,
        kind,
        row,
        col,
        key,
        delta,
    }
}

pub(crate) struct Surfaces<'a> {
    pub(crate) table: &'a mut HostSurfaces,
    pub(crate) sides: &'a mut Sides,
}

impl Surfaces<'_> {
    pub(crate) fn apply(&mut self, signal: &Signal, transcript: &mut Transcript) {
        match signal {
            Signal::SurfaceOpen {
                surface,
                place,
                width,
                height,
            } => {
                if let Some(place) = place {
                    self.open(transcript, surface, *place, *width, *height);
                }
            }
            Signal::SurfaceRows { surface, rows } => {
                self.rows(transcript, surface, rows);
            }
            Signal::SurfaceClose { surface } => {
                self.close(transcript, surface);
            }
            _ => {}
        }
    }

    pub(crate) fn clear(&mut self, transcript: &mut Transcript) {
        for surface in self.table.slices.keys().cloned().collect::<Vec<_>>() {
            self.close(transcript, &surface);
        }
        if let Some(surface) = self.table.board.clone() {
            self.close(transcript, &surface);
        }
    }

    fn open(
        &mut self,
        transcript: &mut Transcript,
        surface: &str,
        place: SurfacePlace,
        width: Option<usize>,
        height: Option<usize>,
    ) {
        self.close(transcript, surface);
        let rows = height.unwrap_or(SURFACE_ROWS).max(1);
        let side = match place {
            SurfacePlace::Left => Side::Left,
            SurfacePlace::Right => Side::Right,
            SurfacePlace::Board => {
                transcript.set_board(Some(Board::new(rows)));
                self.table.board = Some(surface.to_owned());
                return;
            }
        };
        let cells = width.unwrap_or(ZONE_MAX).clamp(1, ZONE_MAX);
        if self.declared(side) < cells {
            self.sides.declare(side, cells);
        }
        let id = self.sides.open_slice(side, rows);
        self.table
            .slices
            .insert(surface.to_owned(), HostSlice { id, side });
    }

    fn rows(&mut self, transcript: &mut Transcript, surface: &str, rows: &[String]) {
        if let Some(slice) = self.table.slices.get(surface) {
            for (y, slot) in self.sides.slice_slots(slice.id).iter_mut().enumerate() {
                slot.set(rows.get(y).map_or("", String::as_str));
            }
        } else if self.table.board.as_deref() == Some(surface) {
            if let Some(mut board) = transcript.board().cloned() {
                board.set_rows(rows.to_vec());
                transcript.set_board(Some(board));
            }
        }
    }

    fn close(&mut self, transcript: &mut Transcript, surface: &str) {
        if let Some(slice) = self.table.slices.remove(surface) {
            self.sides.close_slice(slice.id);
            if self.sides.slices(slice.side) == 0 {
                self.sides.declare(slice.side, 0);
            }
        }
        if self.table.board.as_deref() == Some(surface) {
            self.table.board = None;
            transcript.set_board(None);
        }
    }

    fn declared(&self, side: Side) -> usize {
        let widths = self.sides.widths();
        match side {
            Side::Left => widths.left,
            Side::Right => widths.right,
        }
    }
}

