use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const WITHIN: Duration = Duration::from_secs(1);

struct Receipt {
    asked: Option<Instant>,
    answered: Option<Instant>,
    owed: u64,
    answers: u64,
}

static RECEIPT: Mutex<Receipt> = Mutex::new(Receipt { asked: None, answered: None, owed: 0, answers: 0 });

fn observed(now: Instant) -> MutexGuard<'static, Receipt> {
    let mut receipt = RECEIPT.lock().unwrap_or_else(PoisonError::into_inner);
    let answers = lib_terminal_io::event::status_reports();
    if answers != receipt.answers {
        receipt.owed = receipt.owed.saturating_sub(answers.wrapping_sub(receipt.answers));
        receipt.answers = answers;
        receipt.answered = Some(now);
    }
    receipt
}

pub(super) fn held(now: Instant) -> Option<Duration> {
    let mut receipt = observed(now);
    let (asked, answered) = (receipt.asked?, receipt.answered?);
    if receipt.owed == 0 {
        return None;
    }
    let left = WITHIN.checked_sub(now.saturating_duration_since(asked)).filter(|left| !left.is_zero());
    if left.is_none() && answered >= asked && now.saturating_duration_since(answered) >= WITHIN / 2 {
        receipt.owed = 0;
    }
    left
}

#[cfg(unix)]
pub(super) fn ask() {
    use std::io::Write;
    let now = Instant::now();
    let mut receipt = observed(now);
    if receipt.answered.is_none() && receipt.asked.is_some_and(|at| now.saturating_duration_since(at) < WITHIN) {
        return;
    }
    let mut out = std::io::stdout();
    if out.write_all(b"\x1b[5n").and_then(|()| out.flush()).is_ok() {
        receipt.asked = Some(now);
        receipt.owed += 1;
    }
}

pub(super) fn settle() {
    while let Some(left) = held(Instant::now()) {
        match lib_terminal_io::event::poll(left) {
            Ok(true) => {
                if lib_terminal_io::event::read().is_err() {
                    return;
                }
            }
            Ok(false) => {}
            Err(_) => return,
        }
    }
}
