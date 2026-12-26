use super::model::Row;
use super::palette::Style;
use crate::color256::{blend, folder_name, folder_title, text};
use crate::settings::{SIDEBAR_FOLDER_COLORS_FADE, SIDEBAR_FOLDER_COLORS_NAMES, SIDEBAR_FOLDER_COLORS_OFF, SIDEBAR_FOLDER_COLORS_STEPS};
use crate::theme::Colour;

const FADE_ROWS: usize = 4;
const MARK_OWN: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tone {
    colour: (u8, u8, u8),
    own: f64,
}

impl Tone {
    pub(crate) fn name(self) -> Style {
        style(self.colour, true)
    }

    pub(crate) fn mark(self, own: (u8, u8, u8)) -> Style {
        style(blend(self.colour, own, self.own.max(MARK_OWN)), false)
    }

    pub(crate) fn title(self) -> Style {
        if self.whole() { Style::Normal } else { style(blend(self.colour, text(), self.own), false) }
    }

    pub(crate) fn whole(self) -> bool {
        self.own >= 1.0
    }
}

fn style((r, g, b): (u8, u8, u8), bold: bool) -> Style {
    Style::Tone(Colour::Rgb(r, g, b), bold)
}

#[derive(Clone, Copy, Debug)]
struct Section {
    headed: bool,
    below: usize,
    open: bool,
    caption: bool,
    number: usize,
    away: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Sections {
    places: Vec<Option<(usize, usize)>>,
    list: Vec<Section>,
    farthest: usize,
}

impl Sections {
    pub(crate) fn of(rows: &[Row], holds: impl Fn(&Row) -> bool) -> Self {
        let (mut places, mut list) = (Vec::with_capacity(rows.len()), Vec::<Section>::new());
        let (mut loose, mut within) = (None, false);
        for row in rows {
            let caption = matches!(row, Row::LiveSection { .. });
            let apart = match row {
                Row::Hosts { .. } | Row::Bracket { .. } | Row::References { .. } | Row::Reference { .. } => true,
                Row::Memo { group, .. } => group.is_empty(),
                _ => false,
            };
            let headed = caption || (!apart && (row.is_heading() || matches!(row, Row::Structure { depth: 0, leaf: false, .. })));
            loose = match row {
                Row::LiveSection { .. } => Some(list.len()),
                Row::LiveRuntime { .. } | Row::Terminals { .. } => loose,
                _ => loose.filter(|_| !headed),
            };
            let alone = loose.is_some() && matches!(row, Row::Session { group: None, node: None, depth: 0, .. }) && !row.is_runtime_child();
            if headed || alone {
                let number = list.last().map_or(0, |last| last.number + usize::from(!last.caption));
                list.push(Section { headed, below: 0, open: false, caption, number, away: None });
            }
            within = headed || alone || (within && !apart);
            let (at, open) = (list.len().saturating_sub(1), holds(row));
            if let Some(over) = loose.and_then(|over| list.get_mut(over)) { over.open |= open; }
            places.push(list.last_mut().filter(|_| within && !row.is_gap()).map(|section| {
                section.open |= open;
                section.below += usize::from(!headed);
                (at, section.below)
            }));
        }
        let open: Vec<usize> = list.iter().filter(|section| section.open && !section.caption).map(|section| section.number).collect();
        for section in &mut list {
            section.away = open.iter().map(|open| if section.caption && section.open { 0 } else { open.abs_diff(section.number) }).min();
        }
        let farthest = list.iter().filter_map(|section| section.away).max().unwrap_or_default();
        Self { places, list, farthest }
    }

    pub(crate) fn tone(&self, at: usize, colors: &str) -> Option<Tone> {
        let (section, line) = (*self.places.get(at)?)?;
        let Section { headed, below, away, .. } = *self.list.get(section)?;
        let heading = headed && line == 0;
        let (names, steps) = (colors == SIDEBAR_FOLDER_COLORS_NAMES, colors == SIDEBAR_FOLDER_COLORS_STEPS);
        let fade = steps || colors == SIDEBAR_FOLDER_COLORS_FADE;
        if colors == SIDEBAR_FOLDER_COLORS_OFF || (names && !heading) { return None; }
        if away == Some(0) { return (!heading).then_some(Tone { colour: text(), own: 1.0 }); }
        let distance = away.map(|away| (away - 1) as f64 / self.farthest.saturating_sub(1).max(1) as f64).or(fade.then_some(1.0))?;
        let rows = if steps { FADE_ROWS } else { below.clamp(1, FADE_ROWS) } as f64;
        let own = if names { 1.0 } else if fade { (line as f64 / rows * (0.6 + rows / 10.0)).min(1.0) } else { 0.0 };
        Some(Tone { colour: if heading || fade { folder_name(distance) } else { folder_title(distance) }, own })
    }
}
