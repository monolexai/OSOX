use std::cell::RefCell;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub(crate) struct DiffContext {
    pub(crate) background: Option<(u8, u8, u8)>,
    pub(crate) color_level: super::terminal_palette::StdoutColorLevel,
    pub(crate) repo_root: Option<PathBuf>,
    pub(crate) home: Option<PathBuf>,
    pub(crate) unnumbered: bool,
}

impl Default for DiffContext {
    fn default() -> Self {
        Self {
            background: None,
            color_level: super::terminal_palette::StdoutColorLevel::Unknown,
            repo_root: None,
            home: None,
            unnumbered: false,
        }
    }
}

thread_local! {
    static CURRENT: RefCell<DiffContext> = RefCell::new(DiffContext::default());
}

pub(crate) fn current() -> DiffContext {
    CURRENT.with(|context| context.borrow().clone())
}

pub(crate) fn with_context<T>(context: DiffContext, render: impl FnOnce() -> T) -> T {
    CURRENT.with(|current| {
        let prior = current.replace(context);
        struct Reset<'a>(&'a RefCell<DiffContext>, Option<DiffContext>);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                if let Some(prior) = self.1.take() {
                    self.0.replace(prior);
                }
            }
        }
        let _reset = Reset(current, Some(prior));
        render()
    })
}
