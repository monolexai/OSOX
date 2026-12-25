use std::{ops::Range, sync::{Arc, atomic::{AtomicU64, Ordering}}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    id: u64,
    text: Arc<str>,
}

impl Source {
    pub fn new(text: impl Into<Arc<str>>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), text: text.into() }
    }

    pub fn text(&self) -> &str { &self.text }
    pub fn same_field(&self, other: &Self) -> bool { self.id == other.id }

    pub fn updated_if_prefix(&self, text: impl Into<Arc<str>>) -> Option<Self> {
        let text=text.into();
        text.starts_with(self.text()).then(||Self {id:self.id,text})
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Participation {
    Source { field: Source, bytes: Range<usize> },
    Label,
    Metadata,
    Decoration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Segment {
    text: String,
    participation: Participation,
}

impl Segment {
    pub fn source(field: Source) -> Self {
        let end = field.text.len();
        Self::source_range(field, 0..end)
    }

    pub fn source_range(field: Source, bytes: Range<usize>) -> Self {
        let text = field.text.get(bytes.clone()).expect("native source range must be UTF-8 aligned").to_owned();
        Self { text, participation: Participation::Source { field, bytes } }
    }

    pub fn styled(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if crate::paint::strip_ansi(&text) == crate::paint::strip_ansi(&self.text) {
            self.text = text;
        }
        self
    }

    pub fn label(text: impl Into<String>) -> Self { Self { text: text.into(), participation: Participation::Label } }
    pub fn metadata(text: impl Into<String>) -> Self { Self { text: text.into(), participation: Participation::Metadata } }
    pub fn decoration(text: impl Into<String>) -> Self { Self { text: text.into(), participation: Participation::Decoration } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    display: Range<usize>,
    source: Source,
    bytes: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MappedText {
    pub text: String,
    spans: Vec<Span>,
}

impl MappedText {
    pub fn new(segments: Vec<Segment>) -> Self {
        let mut result = Self::default();
        let mut offset = 0;
        for segment in segments {
            let length = crate::paint::strip_ansi(&segment.text).len();
            if let Participation::Source { field, bytes } = segment.participation {
                if length == bytes.len() {
                    result.spans.push(Span { display: offset..offset + length, source: field, bytes });
                }
            }
            result.text.push_str(&segment.text);
            offset += length;
        }
        result
    }

    pub fn source_runs(&self, display: Range<usize>, cells: Range<usize>) -> impl Iterator<Item = SourceRun> + '_ {
        self.spans.iter().filter_map(move |span| {
            let from = display.start.max(span.display.start);
            let to = display.end.min(span.display.end);
            if from >= to { return None; }
            let start = span.bytes.start + from - span.display.start;
            Some(SourceRun { cells: cells.clone(), source: span.source.clone(), bytes: start..start + to - from })
        })
    }

    pub fn retained_bytes(&self) -> usize {
        self.text.len() + self.spans.len() * std::mem::size_of::<Span>()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceRun {
    pub cells: Range<usize>,
    pub source: Source,
    pub bytes: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowMap {
    pub runs: Vec<SourceRun>,
}
