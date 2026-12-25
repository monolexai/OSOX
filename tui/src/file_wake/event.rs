#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenKind {
    Baseline,
    Unchanged,
    Appended,
    Truncated,
    Touched,
    Rotated,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhenEvent {
    pub kind: WhenKind,
}

impl WhenEvent {
    pub fn new(kind: WhenKind) -> Self {
        Self { kind }
    }

    pub fn is_quiet(&self) -> bool {
        matches!(self.kind, WhenKind::Unchanged)
    }
}
