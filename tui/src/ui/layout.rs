#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Prefix {
    pub first: String,
    pub continuation: String,
    pub word_wrap: bool,
    pub row_limit: Option<usize>,
    pub head_tail: bool,
    pub rule: bool,
    pub rule_label: Option<String>,
    pub donor_block: bool,
    pub donor_file_change: Option<std::sync::Arc<serde_json::Value>>,
    pub prompt: bool,
    pub band_cap: Option<bool>,
    pub mapped: Option<std::sync::Arc<super::mapped_text::MappedText>>,
    pub card_design: Option<std::sync::Arc<crate::ui::card_design::Projection>>,
}

#[derive(Clone, Debug)]
pub(crate) struct TabCell {
    pub column: usize,
    pub source_offset: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub text: String,
    pub background: Option<ox_output::Color>,
    pub soft: bool,
    pub prefix_cells: usize,
    pub source_suffix: String,
    pub tabs: Vec<TabCell>,
    pub source_map: Option<super::mapped_text::RowMap>,
}

impl Row {
    pub(crate) fn display(&self, width: usize) -> String {
        let mut text = String::with_capacity(self.text.len() + 64);
        let clamped = crate::paint::truncate_cells(&self.text, width);
        text.push_str(&crate::paint::safe_prompt_row(&clamped));
        if let Some(background) = self.background {
            text.push_str(&super::markdown_output::background_fill(
                background, width.saturating_sub(crate::paint::cells(&clamped)),
            ));
        }
        text
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub content: String,
    pub prefix: Prefix,
}

#[derive(Debug, Default)]
pub(crate) struct RowCache {
    entries: std::collections::HashMap<usize, CachedRows>,
    bytes: usize,
}

#[derive(Debug)]
struct CachedRows {
    source: String,
    prefix: Option<Prefix>,
    width: usize,
    rows: std::sync::Arc<Vec<Row>>,
}

impl RowCache {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    pub fn get(
        &self,
        index: usize,
        source: &str,
        prefix: Option<&Prefix>,
        width: usize,
    ) -> Option<std::sync::Arc<Vec<Row>>> {
        self.entries
            .get(&index)
            .filter(|entry| {
                entry.source == source && entry.prefix.as_ref() == prefix && entry.width == width
            })
            .map(|entry| std::sync::Arc::clone(&entry.rows))
    }

    pub fn insert(
        &mut self,
        index: usize,
        source: &str,
        prefix: Option<&Prefix>,
        width: usize,
        rows: std::sync::Arc<Vec<Row>>,
    ) {
        let bytes = source.len()
            + rows
                .iter()
                .map(|row| {
                    row.text.len()
                        + row.source_suffix.len()
                        + row.tabs.len() * std::mem::size_of::<TabCell>()
                        + row.source_map.as_ref().map_or(0, |map| map.runs.len() * std::mem::size_of::<super::mapped_text::SourceRun>())
                        + std::mem::size_of::<Row>()
                })
                .sum::<usize>()
            + prefix.map_or(0, |prefix| prefix.first.len() + prefix.continuation.len()
                + prefix.mapped.as_ref().map_or(0, |mapped| mapped.retained_bytes()))
            + std::mem::size_of::<CachedRows>();
        if bytes > 2 * 1024 * 1024 {
            return;
        }
        if self.bytes + bytes > 2 * 1024 * 1024 || self.entries.len() >= 4096 {
            self.clear();
        }
        self.entries.insert(
            index,
            CachedRows {
                source: source.into(),
                prefix: prefix.cloned(),
                width,
                rows,
            },
        );
        self.bytes += bytes;
    }
}

impl Line {
    pub fn mapped(segments: Vec<super::mapped_text::Segment>) -> Self {
        let mapped = std::sync::Arc::new(super::mapped_text::MappedText::new(segments));
        Self {
            content: mapped.text.clone(),
            prefix: Prefix { word_wrap: true, mapped: Some(mapped), ..Prefix::default() },
        }
    }

    pub fn rule(label: Option<String>) -> Self {
        Self {
            content: String::new(),
            prefix: Prefix {
                rule: true,
                rule_label: label,
                ..Prefix::default()
            },
        }
    }

    pub fn plain(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            prefix: Prefix {
                word_wrap: true,
                ..Prefix::default()
            },
        }
    }

    pub fn prefixed(
        content: impl Into<String>,
        first: impl Into<String>,
        continuation: impl Into<String>,
    ) -> Self {
        Self {
            content: content.into(),
            prefix: Prefix {
                first: first.into(),
                continuation: continuation.into(),
                word_wrap: true,
                ..Prefix::default()
            },
        }
    }

    pub fn hanging(content: impl Into<String>, cells: usize) -> Self {
        Self::prefixed(content, "", " ".repeat(cells))
    }

    pub fn in_band(mut self, mark: Option<&str>, cells: usize) -> Self {
        self.prefix.prompt = true;
        let hang = " ".repeat(cells);
        self.prefix.first.insert_str(0, mark.unwrap_or(&hang));
        self.prefix.continuation.insert_str(0, &hang);
        self
    }

    pub fn band_padding() -> Self {
        Self { content: String::new(), prefix: Prefix { prompt: true, ..Prefix::default() } }
    }

    pub fn band_cap(top: bool) -> Self {
        Self { content: String::new(), prefix: Prefix { prompt: true, band_cap: Some(top), ..Prefix::default() } }
    }

    pub fn padded(mut self, count: usize) -> Self {
        let padding = " ".repeat(count);
        self.prefix.first.insert_str(0, &padding);
        self.prefix.continuation.insert_str(0, &padding);
        self
    }

    pub fn display(&self) -> String {
        format!("{}{}", self.prefix.first, self.content)
    }
}
