use std::cell::Cell;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkdownRendering {
    pub mermaid: bool,
    pub math: bool,
}

impl Default for MarkdownRendering {
    fn default() -> Self {
        Self {
            mermaid: true,
            math: true,
        }
    }
}

thread_local! {
    static RENDERING: Cell<MarkdownRendering> = Cell::new(MarkdownRendering::default());
}

pub(crate) fn current() -> MarkdownRendering {
    RENDERING.with(Cell::get)
}

pub(crate) fn with_rendering<T>(rendering: MarkdownRendering, render: impl FnOnce() -> T) -> T {
    RENDERING.with(|active| {
        let prior = active.replace(rendering);
        struct Reset<'a>(&'a Cell<MarkdownRendering>, MarkdownRendering);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _reset = Reset(active, prior);
        render()
    })
}
