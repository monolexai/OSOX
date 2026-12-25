pub const LEFT_GUTTER: usize = 2;
pub const RIGHT_ZONE: usize = 1;
pub const RIGHT_GUTTER: usize = 2;
pub const ZONE_MAX: usize = 24;
pub const ZONE_WIDEST: usize = 36;
const _: () = assert!(ZONE_MAX < ZONE_WIDEST);
pub const MAIN_MIN: usize = 1;
pub const MAIN_MIN_WITH_ZONES: usize = 40;
pub const HOST_BLOCK_INSET_WARP: usize = 2;

#[must_use]
pub fn host_block_inset_for(term_program: Option<&str>) -> usize {
    match term_program {
        Some("WarpTerminal") => HOST_BLOCK_INSET_WARP,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoneWidths {
    pub left: usize,
    pub right: usize,
    pub cover: Option<super::sides::Side>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZoneCols {
    pub start: u16,
    pub width: u16,
}

impl ZoneCols {
    #[must_use]
    pub fn range(&self) -> std::ops::Range<u16> {
        self.start..self.start.saturating_add(self.width)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SideZone {
    pub left: usize,
    pub right: usize,
}

impl SideZone {
    #[must_use]
    pub fn standard(cols: u16) -> Self {
        Self::declared(cols, 0, RIGHT_ZONE)
    }

    #[must_use]
    pub fn declared(cols: u16, left: usize, right: usize) -> Self {
        let cols = usize::from(cols);
        let cap = ZONE_MAX + LEFT_GUTTER + RIGHT_GUTTER;
        let left = left.min(cap);
        let right = right.min(cap);
        if left + right + MAIN_MIN <= cols {
            return Self { left, right };
        }
        if (left, right) != (0, RIGHT_ZONE) && RIGHT_ZONE + MAIN_MIN <= cols {
            return Self { left: 0, right: RIGHT_ZONE };
        }
        Self { left: 0, right: 0 }
    }

    #[must_use]
    pub fn zen(cols: u16, target: usize) -> Self {
        let width = usize::from(cols);
        if width <= target + 2 * (LEFT_GUTTER + RIGHT_ZONE) {
            return Self::standard(cols);
        }
        let pad = (width - target) / 2;
        Self::declared(cols, pad, pad)
    }

    #[must_use]
    pub fn in_block(self, inset: usize) -> Self {
        Self { left: self.left.saturating_sub(inset), right: self.right }
    }

    #[must_use]
    pub fn around_block(self, inset: usize) -> Self {
        if self.left == 0 && self.right == 0 {
            return self;
        }
        Self { left: self.left.max(inset), right: self.right + inset }
    }

    #[inline]
    #[must_use]
    pub fn main_width(&self, cols: u16) -> usize {
        usize::from(cols).saturating_sub(self.left + self.right).max(MAIN_MIN)
    }

    #[inline]
    #[must_use]
    pub fn left_col(&self) -> usize {
        self.left
    }

    #[inline]
    #[must_use]
    pub fn right_col(&self, cols: u16) -> usize {
        usize::from(cols).saturating_sub(self.right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub cols: u16,
    pub rows: u16,
    pub side: SideZone,
    left_zone: ZoneCols,
    right_zone: ZoneCols,
    cover: Option<super::sides::Side>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    LeftZone { row: u16, col: u16 },
    Main { row: u16, col: u16 },
    Rail { row: u16 },
    RightZone { row: u16, col: u16 },
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Alternate,
    Block,
}

impl Viewport {
    #[cfg(feature = "work-model")]
    pub(crate) fn embedded(cols: u16, rows: u16) -> Self {
        Self { cols, rows, side: SideZone { left: 0, right: 0 }, left_zone: ZoneCols::default(), right_zone: ZoneCols::default(), cover: None }
    }
    #[must_use]
    pub fn standard(cols: u16, rows: u16) -> Self {
        Self::frame(cols, rows, ZoneWidths::default(), 0, Screen::Alternate)
    }

    #[must_use]
    pub fn sticky(cols: u16, rows: u16, zones: ZoneWidths, inset: usize) -> Self {
        Self::frame(cols, rows, zones, inset, Screen::Alternate)
    }

    #[must_use]
    pub fn scroll(cols: u16, rows: u16, zones: ZoneWidths, inset: usize) -> Self {
        Self::frame(cols, rows, zones, inset, Screen::Block)
    }

    fn frame(cols: u16, rows: u16, zones: ZoneWidths, inset: usize, screen: Screen) -> Self {
        if let Some(side) = zones.cover {
            use super::sides::Side;
            let under = match side {
                Side::Left => ZoneWidths { left: 0, right: zones.right, cover: None },
                Side::Right => ZoneWidths { left: zones.left, right: 0, cover: None },
            };
            let mut view = Self::frame(cols, rows, under, inset, screen);
            let full = ZoneCols { start: 0, width: cols };
            (view.left_zone, view.right_zone) = match side {
                Side::Left => (full, ZoneCols::default()),
                Side::Right => (ZoneCols::default(), full),
            };
            view.cover = zones.cover;
            return view;
        }
        let width = usize::from(cols);
        let margin = match screen { Screen::Alternate => inset, Screen::Block => 0 };
        let mut left = zones.left.min(ZONE_WIDEST);
        let mut right = zones.right.min(ZONE_WIDEST);
        let total = |left: usize, right: usize| {
            let l = if left > 0 { margin + left + LEFT_GUTTER } else { 0 };
            let r = if right > 0 { RIGHT_GUTTER + right + margin } else { 0 };
            (l, r)
        };
        let fits = |left: usize, right: usize| {
            let (l, r) = total(left, right);
            let bare = SideZone::standard(cols);
            let l = if left > 0 { l } else { bare.left };
            let r = if right > 0 { r } else { bare.right };
            l + r + MAIN_MIN_WITH_ZONES <= width
        };
        if left > 0 && !fits(left, right) {
            left = 0;
        }
        if right > 0 && !fits(left, right) {
            right = 0;
        }
        let bare = match screen {
            Screen::Alternate => SideZone::standard(cols).around_block(inset),
            Screen::Block => SideZone::standard(cols).in_block(inset),
        };
        if left == 0 && right == 0 {
            return Self { cols, rows, side: bare, left_zone: ZoneCols::default(), right_zone: ZoneCols::default(), cover: None };
        }
        let (l, r) = total(left, right);
        let side = SideZone {
            left: if left > 0 { l } else { bare.left },
            right: if right > 0 { r } else { bare.right },
        };
        let cell = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
        let left_zone = if left > 0 { ZoneCols { start: cell(margin), width: cell(left) } } else { ZoneCols::default() };
        let right_zone = if right > 0 {
            ZoneCols { start: cell(side.right_col(cols) + RIGHT_GUTTER), width: cell(right) }
        } else {
            ZoneCols::default()
        };
        Self { cols, rows, side, left_zone, right_zone, cover: None }
    }

    #[must_use]
    pub fn zones(&self) -> ZoneWidths {
        ZoneWidths { left: usize::from(self.left_zone.width), right: usize::from(self.right_zone.width), cover: self.cover }
    }

    #[inline]
    #[must_use]
    pub fn cover(&self) -> Option<super::sides::Side> {
        self.cover
    }

    #[inline]
    #[must_use]
    pub fn left_zone(&self) -> ZoneCols {
        self.left_zone
    }

    #[inline]
    #[must_use]
    pub fn right_zone(&self) -> ZoneCols {
        self.right_zone
    }

    #[inline]
    #[must_use]
    pub fn main_width(&self) -> usize {
        self.side.main_width(self.cols)
    }

    #[inline]
    #[must_use]
    pub fn left_col(&self) -> u16 {
        u16::try_from(self.side.left_col()).unwrap_or(0)
    }

    #[inline]
    #[must_use]
    pub fn right_col(&self) -> u16 {
        u16::try_from(self.side.right_col(self.cols)).unwrap_or_else(|_| self.cols.saturating_sub(1))
    }

    #[inline]
    #[must_use]
    pub fn height(&self) -> usize {
        usize::from(self.rows.max(1))
    }

    #[inline]
    #[must_use]
    pub fn live_region(&self) -> usize {
        usize::from(self.rows.saturating_sub(1)).max(1)
    }

    #[inline]
    #[must_use]
    pub fn physical_col(&self, relative: usize) -> u16 {
        let col = self.side.left_col().saturating_add(relative);
        u16::try_from(col).unwrap_or(u16::MAX).min(self.cols.saturating_sub(1))
    }

    #[inline]
    #[must_use]
    pub fn relative_col(&self, physical: u16) -> u16 {
        physical.saturating_sub(self.left_col())
    }

    #[must_use]
    pub fn hit(&self, col: u16, row: u16) -> Hit {
        if row >= self.rows {
            return Hit::Outside;
        }
        if self.cover == Some(super::sides::Side::Right) {
            return Hit::RightZone { row, col };
        }
        let left = self.left_zone;
        if left.range().contains(&col) {
            return Hit::LeftZone { row, col: col.saturating_sub(left.start) };
        }
        let rail = self.right_col();
        if col < rail {
            if left.width > 0 && col < left.start {
                return Hit::Outside;
            }
            return Hit::Main { row, col: self.relative_col(col) };
        }
        if col == rail {
            return Hit::Rail { row };
        }
        if self.right_zone.range().contains(&col) {
            return Hit::RightZone { row, col: col.saturating_sub(self.right_zone.start) };
        }
        Hit::Outside
    }

    #[must_use]
    pub fn clamp_to_main(&self, col: u16, row: u16) -> (u16, u16) {
        let last = u16::try_from(self.main_width().saturating_sub(1)).unwrap_or(u16::MAX);
        (self.relative_col(col).min(last), row.min(self.rows.saturating_sub(1)))
    }

    #[must_use]
    pub fn describe(&self) -> String {
        let zones = self.zones();
        let placed = if zones.left == 0 && zones.right == 0 {
            "none".to_string()
        } else {
            format!(
                "L{}@{}/R{}@{}",
                zones.left, self.left_zone.start, zones.right, self.right_zone.start
            )
        };
        format!(
            "cols={} rows={} left={} right={} main={} left_col={} right_col={} zones={placed}",
            self.cols,
            self.rows,
            self.side.left,
            self.side.right,
            self.main_width(),
            self.left_col(),
            self.right_col(),
        )
    }
}

