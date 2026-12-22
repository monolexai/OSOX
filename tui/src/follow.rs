use std::sync::Mutex;
use std::time::Duration;

pub const EXIT_CODE: i32 = 75;

pub(crate) const AWAY: Duration = Duration::from_secs(15);

pub(crate) const STILL: Duration = Duration::from_secs(600);

static WANTED: Mutex<Option<String>> = Mutex::new(None);

pub fn request(label: impl Into<String>) {
    if let Ok(mut wanted) = WANTED.lock() {
        *wanted = Some(label.into());
    }
}

pub fn withdraw() {
    if let Ok(mut wanted) = WANTED.lock() {
        *wanted = None;
    }
}

pub(crate) fn wanted() -> Option<String> {
    WANTED.lock().ok().and_then(|wanted| wanted.clone())
}

pub(crate) fn due(focused: Option<bool>, quiet_for: Duration) -> bool {
    match focused {
        Some(false) => quiet_for >= AWAY,
        Some(true) | None => quiet_for >= STILL,
    }
}

pub(crate) fn notice(label: &str) -> String {
    format!("{label} is installed; this window opens it once it is left idle")
}

