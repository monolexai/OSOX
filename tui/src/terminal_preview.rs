use canonical_core::observation::{Preview, SegmentKind, Support, View};
use serde_json::Value;
const MAX_PAINT_ROWS: usize = 4096;

#[derive(Default)]
pub(crate) struct State {
    current: Option<Preview>,
    epoch: Option<String>,
    counters: Option<[u64; 4]>,
    binding: Option<(String, u64)>,
}

impl State {
    pub(crate) fn available(&self) -> bool { self.current.is_some() }

    pub(crate) fn epoch(&self) -> Option<&str> { self.epoch.as_deref() }

    pub(crate) fn layout_key(&self) -> Option<(u64, u64, u64, u16, u16)> {
        let reference = &self.current.as_ref()?.observation.reference;
        Some((reference.source_generation.get(), reference.geometry_generation.get(),
            reference.screen_generation.get(), reference.rows, reference.columns))
    }

    pub(crate) fn clear(&mut self) -> bool { self.current.take().is_some() }

    pub(crate) fn update(&mut self, value: Option<Value>) -> bool {
        let Some(value) = value else { return self.clear(); };
        let Ok(preview) = serde_json::from_value::<Preview>(value) else { return self.clear(); };
        let Ok(epoch) = preview.epoch() else { return self.clear(); };
        let reference = &preview.observation.reference;
        let source = &reference.source;
        let same_binding = match self.binding.as_ref() {
            Some((workspace, generation)) if workspace == &source.workspace_digest => {
                if source.observation_epoch.get() < *generation { return false; }
                source.observation_epoch.get() == *generation
            },
            _ => false,
        };
        let counters = [reference.commit_id.get(), reference.source_generation.get(),
            reference.geometry_generation.get(), reference.screen_generation.get()];
        let eligible = preview.observation.support == Support::Supported
            && preview.observation.view == View::Normal && !preview.observation.segments.is_empty();
        if same_binding {
            if self.counters.is_some_and(|was| counters[0] < was[0]
                || counters.iter().zip(was).any(|(now, was)| *now < was)) {
                return false;
            }
            if self.counters.is_some_and(|was| counters[0] == was[0]) {
                return if !eligible && self.counters == Some(counters) { self.clear() } else { false };
            }
        } else {
            self.binding = Some((source.workspace_digest.clone(), source.observation_epoch.get()));
            self.epoch = Some(epoch);
        }
        self.counters = Some(counters);
        if !eligible {
            return self.clear();
        }
        self.current = Some(preview);
        true
    }

    pub(crate) fn rows(&self, width: usize, thoughts: bool) -> Option<Vec<String>> {
        let preview = self.current.as_ref()?;
        let mut rows = crate::paint::wrap_cols("Preview · read-only · partial", width.max(1));
        for segment in &preview.observation.segments {
            if segment.kind == SegmentKind::Reasoning && !thoughts { continue; }
            let label = match segment.kind {
                SegmentKind::Assistant => "Assistant",
                SegmentKind::Reasoning => "Reasoning",
                SegmentKind::Activity => "Activity",
                SegmentKind::Status => "Status",
                SegmentKind::Unknown => "Observed text",
            };
            rows.extend(crate::paint::wrap_cols(label, width.max(1)));
            for line in segment.text.lines() {
                rows.extend(crate::paint::wrap_cols(&line.replace('\t', "    "), width.max(1)));
                if rows.len() >= MAX_PAINT_ROWS { break; }
            }
            if rows.len() >= MAX_PAINT_ROWS {
                rows.truncate(MAX_PAINT_ROWS);
                rows.push("Preview clipped · return to TTY for the screen".into());
                break;
            }
        }
        Some(rows)
    }
}

