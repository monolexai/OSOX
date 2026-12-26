use super::side_zone::{ZoneWidths, ZONE_WIDEST};
use crate::work::zone::{slots, Row, Slot};
use std::time::Duration;

pub(crate) const SLICE_MAX: usize = 64;
pub(crate) const CADENCE_MIN: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SliceId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ZoneHit {
    pub id: SliceId,
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChromeHit {
    pub side: Side,
    pub col: usize,
}

#[derive(Debug)]
struct Slice {
    id: SliceId,
    side: Side,
    rows: Vec<Row>,
    cadence: Option<Duration>,
    bottom: bool,
    width_request: Option<usize>,
}

#[derive(Debug, Default)]
struct Zone {
    width: usize,
    legacy_width: usize,
    slices: Vec<Slice>,
    chrome: Option<Row>,
}

impl Zone {
    fn reconcile_width(&mut self) {
        self.width = self.slices.iter().filter_map(|slice| slice.width_request)
            .fold(self.legacy_width, usize::max);
    }
    fn rows(&self) -> usize {
        self.slices.iter().map(|slice| slice.rows.len()).sum()
    }

    fn rows_with_chrome(&self) -> usize {
        self.rows() + usize::from(self.chrome.is_some())
    }

    fn row(&self, y: usize) -> &str {
        let mut start = 0;
        for slice in &self.slices {
            let end = start + slice.rows.len();
            if y < end {
                return slice.rows[y - start].text();
            }
            start = end;
        }
        ""
    }
}

#[derive(Debug, Default)]
pub(crate) struct Sides {
    left: Zone,
    right: Zone,
    next_id: u64,
    focused: Option<SliceId>,
    generation: u64,
    cover: Option<(Side, usize)>,
}

impl Sides {
    pub(crate) fn widths(&self) -> ZoneWidths {
        ZoneWidths { left: self.left.width, right: self.right.width, cover: self.cover.map(|(side, _)| side) }
    }

    pub(crate) fn set_cover(&mut self, cover: Option<(Side, usize)>) {
        if self.cover != cover {
            self.cover = cover;
            self.generation += 1;
        }
    }

    fn drawn_width(&self, side: Side) -> usize {
        self.cover.filter(|(covering, _)| *covering == side).map_or(self.zone(side).width, |(_, cols)| cols)
    }

    pub(crate) fn focused_on(&self, side: Side) -> bool {
        self.focused.is_some_and(|id| self.zone(side).slices.iter().any(|slice| slice.id == id))
    }

    pub(crate) fn rows(&self) -> usize {
        self.left.rows_with_chrome().max(self.right.rows_with_chrome())
    }

    pub(crate) fn slices(&self, side: Side) -> usize {
        self.zone(side).slices.len()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn next_frame(&self) -> Option<Duration> {
        [&self.left, &self.right]
            .iter()
            .flat_map(|zone| zone.slices.iter())
            .filter_map(|slice| slice.cadence)
            .min()
    }

    pub(crate) fn animate(&mut self, id: SliceId, cadence: Option<Duration>) {
        if let Some(slice) = self.slice_mut(id) {
            slice.cadence = cadence.map(|cadence| cadence.max(CADENCE_MIN));
            self.generation += 1;
        }
    }

    pub(crate) fn row_at(&self, side: Side, y: usize, rows: usize) -> &str {
        let zone = self.zone(side);
        if rows == 0 {
            return zone.row(y);
        }
        if let Some(chrome) = zone.chrome.as_ref() {
            if rows > 0 && y + 1 == rows {
                return chrome.text();
            }
        }
        for slice in &zone.slices {
            if let Some((_, top, height)) = self.allocation(slice.id, rows) {
                if y >= top && y < top + height {
                    return slice.rows[y - top].text();
                }
            }
        }
        ""
    }

    pub(crate) fn allocation(&self, id: SliceId, rows: usize) -> Option<(Side, usize, usize)> {
        for side in [Side::Left, Side::Right] {
            let zone = self.zone(side);
            let usable = rows.saturating_sub(usize::from(zone.chrome.is_some()));
            let bottom_rows: usize = zone.slices.iter().filter(|s| s.bottom).map(|s| s.rows.len()).sum();
            let top_limit = usable.saturating_sub(bottom_rows);
            let mut top = 0;
            let mut bottom = top_limit;
            for slice in &zone.slices {
                let (start, limit) = if slice.bottom { (bottom, usable) } else { (top, top_limit) };
                let height = slice.rows.len().min(limit.saturating_sub(start));
                if slice.id == id { return Some((side, start, height)); }
                if slice.bottom { bottom += height; } else { top += height; }
            }
        }
        None
    }

    pub(crate) fn hit_at(&self, side: Side, row: usize, col: usize, rows: usize) -> Option<ZoneHit> {
        for slice in &self.zone(side).slices {
            let (_, top, height) = self.allocation(slice.id, rows)?;
            if row >= top && row < top + height {
                return Some(ZoneHit { id: slice.id, row: row - top, col });
            }
        }
        None
    }

    pub(crate) fn set_chrome(&mut self, side: Side, text: Option<&str>) {
        let width = self.drawn_width(side);
        let zone = self.zone_mut(side);
        match text {
            Some(text) => {
                let mut row = zone.chrome.take().unwrap_or_default();
                slots(std::slice::from_mut(&mut row), width)[0].set(text);
                zone.chrome = Some(row);
            }
            None => zone.chrome = None,
        }
        self.generation += 1;
    }

    pub(crate) fn chrome_hit(&self, side: Side, row: usize, col: usize, rows: usize) -> Option<ChromeHit> {
        let zone = self.zone(side);
        (zone.chrome.is_some() && rows > 0 && row + 1 == rows)
            .then_some(ChromeHit { side, col })
    }

    pub(crate) fn hit(&self, side: Side, row: usize, col: usize) -> Option<ZoneHit> {
        let mut start = 0;
        for slice in &self.zone(side).slices {
            let end = start + slice.rows.len();
            if row < end {
                return Some(ZoneHit { id: slice.id, row: row - start, col });
            }
            start = end;
        }
        None
    }

    pub(crate) fn focus(&mut self, id: Option<SliceId>) {
        let next = id.filter(|id| self.holds(*id));
        if next != self.focused {
            self.focused = next;
            self.generation += 1;
        }
    }

    pub(crate) fn focused(&self) -> Option<SliceId> {
        self.focused
    }

    pub(crate) fn declare(&mut self, side: Side, width: usize) {
        let zone = self.zone_mut(side);
        zone.legacy_width = width.min(ZONE_WIDEST);
        if zone.legacy_width == 0 {
            zone.slices.retain(|slice| slice.width_request.is_some());
            zone.chrome = None;
        }
        zone.reconcile_width();
        self.drop_lost_focus();
        self.generation += 1;
    }

    pub(crate) fn open_slice(&mut self, side: Side, height: usize) -> SliceId {
        self.next_id += 1;
        let id = SliceId(self.next_id);
        self.zone_mut(side).slices.push(Slice { id, side, rows: vec![Row::default(); height.min(SLICE_MAX)], cadence: None, bottom: false, width_request: None });
        self.generation += 1;
        id
    }

    pub(crate) fn open_owned_slice(&mut self, side: Side, width: usize, height: usize) -> SliceId {
        self.next_id += 1;
        let id = SliceId(self.next_id);
        let zone = self.zone_mut(side);
        zone.slices.push(Slice {id,side,rows:vec![Row::default();height.min(SLICE_MAX)],cadence:None,bottom:false,
            width_request:Some(width.clamp(1, ZONE_WIDEST))});
        zone.reconcile_width(); self.generation += 1; id
    }

    pub(crate) fn resize_owned_width(&mut self, id: SliceId, width: usize) {
        for zone in [&mut self.left, &mut self.right] {
            if let Some(slice) = zone.slices.iter_mut().find(|slice|slice.id==id && slice.width_request.is_some()) {
                slice.width_request=Some(width.clamp(1, ZONE_WIDEST));
                zone.reconcile_width(); self.generation += 1; return;
            }
        }
    }

    pub(crate) fn open_bottom_slice(&mut self, side: Side, height: usize) -> SliceId {
        let id = self.open_slice(side, height);
        if let Some(slice) = self.slice_mut(id) { slice.bottom = true; }
        id
    }

    pub(crate) fn resize_slice(&mut self, id: SliceId, height: usize) {
        let Some(slice) = self.slice_mut(id) else {
            return;
        };
        slice.rows.resize(height.min(SLICE_MAX), Row::default());
        self.generation += 1;
    }

    pub(crate) fn divider(&self, side: Side) -> Option<crate::palette::Style> {
        let zone = self.zone(side);
        if zone.width == 0 {
            return None;
        }
        let focused = self
            .focused
            .is_some_and(|id| zone.slices.iter().any(|slice| slice.id == id));
        Some(if focused {
            crate::palette::Style::BorderAccent
        } else {
            crate::palette::Style::Border
        })
    }

    pub(crate) fn close_slice(&mut self, id: SliceId) {
        for zone in [&mut self.left, &mut self.right] {
            zone.slices.retain(|slice| slice.id != id);
            zone.reconcile_width();
        }
        self.drop_lost_focus();
        self.generation += 1;
    }

    pub(crate) fn slice_slots(&mut self, id: SliceId) -> Vec<Slot<'_>> {
        let width_left = self.drawn_width(Side::Left);
        let width_right = self.drawn_width(Side::Right);
        let generation = &mut self.generation;
        for zone in [&mut self.left, &mut self.right] {
            if let Some(slice) = zone.slices.iter_mut().find(|slice| slice.id == id) {
                *generation += 1;
                let width = match slice.side { Side::Left => width_left, Side::Right => width_right };
                return slots(&mut slice.rows, width);
            }
        }
        Vec::new()
    }

    fn slice_mut(&mut self, id: SliceId) -> Option<&mut Slice> {
        self.left.slices.iter_mut().chain(self.right.slices.iter_mut()).find(|slice| slice.id == id)
    }

    fn holds(&self, id: SliceId) -> bool {
        self.left.slices.iter().chain(self.right.slices.iter()).any(|slice| slice.id == id)
    }

    fn drop_lost_focus(&mut self) {
        if self.focused.is_some_and(|id| !self.holds(id)) {
            self.focused = None;
        }
    }

    fn zone(&self, side: Side) -> &Zone {
        match side { Side::Left => &self.left, Side::Right => &self.right }
    }

    fn zone_mut(&mut self, side: Side) -> &mut Zone {
        match side { Side::Left => &mut self.left, Side::Right => &mut self.right }
    }
}

