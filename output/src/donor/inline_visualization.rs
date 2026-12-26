use std::borrow::Cow;
use std::collections::HashMap;

use url::Url;

const DIRECTIVE_PREFIX: &str = "::codex-inline-vis";
const CONTENT_REFERENCE_PREFIX: &str = "[Content reference:";

#[derive(Debug)]
pub(crate) struct InlineVisualizationContext;

pub(crate) struct InlineVisualizationRewrite<'a> {
    pub(crate) markdown: Cow<'a, str>,
    pub(crate) trusted_file_links: HashMap<String, TrustedFileLink>,
}

pub(crate) struct TrustedFileLink {
    pub(crate) destination: Url,
}

pub(crate) fn contains_inline_visualization(markdown: &str) -> bool {
    markdown.contains(DIRECTIVE_PREFIX) || markdown.contains(CONTENT_REFERENCE_PREFIX)
}

pub(crate) fn rewrite_inline_visualizations<'a>(
    markdown: &'a str,
    _context: Option<&InlineVisualizationContext>,
) -> InlineVisualizationRewrite<'a> {
    InlineVisualizationRewrite {
        markdown: Cow::Borrowed(markdown),
        trusted_file_links: HashMap::new(),
    }
}
