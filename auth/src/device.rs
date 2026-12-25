use crate::error::Error;
use crate::http::{classify_poll_error, now_ms, PollSignal};
use std::thread;
use std::time::Duration;

pub enum PollOutcome<T> {
    Done(T),
    Pending,
    SlowDown(Option<u64>),
    Deny(String),
    Fail(String),
}

pub fn poll_device<T, F>(interval_secs: u64, expires_in: u64, mut poll: F) -> Result<T, Error>
where
    F: FnMut() -> Result<PollOutcome<T>, Error>,
{
    let deadline = now_ms().saturating_add(expires_in.saturating_mul(1000));
    let mut interval = Duration::from_secs(interval_secs.max(1));
    thread::sleep(interval);
    while now_ms() < deadline {
        match poll()? {
            PollOutcome::Done(v) => return Ok(v),
            PollOutcome::Pending => {}
            PollOutcome::SlowDown(extra) => {
                interval = if extra.unwrap_or(0) > 0 {
                    Duration::from_secs(extra.unwrap_or(0))
                } else {
                    interval + Duration::from_secs(5)
                };
            }
            PollOutcome::Deny(m) => return Err(Error::Deny(m)),
            PollOutcome::Fail(m) => return Err(Error::Model(m)),
        }
        thread::sleep(interval);
    }
    Err(Error::Model("device flow timed out".into()))
}

pub fn outcome_from_error_field<T>(err: &str, extra_interval: Option<u64>) -> PollOutcome<T> {
    match classify_poll_error(err) {
        PollSignal::Pending | PollSignal::Empty => PollOutcome::Pending,
        PollSignal::SlowDown => PollOutcome::SlowDown(extra_interval),
        PollSignal::Denied => PollOutcome::Deny("device authorization denied".into()),
        PollSignal::Expired => PollOutcome::Fail("device code expired".into()),
        PollSignal::Other(other) => PollOutcome::Fail(format!("OAuth poll: {other}")),
    }
}
