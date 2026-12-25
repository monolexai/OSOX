use nix::sys::signal::{SigSet, SigmaskHow, Signal as MaskSignal};
use rustix::process::{getpgrp, kill_process_group, waitid, Pid, Signal, WaitId, WaitIdOptions};
use rustix::termios::{tcgetattr, tcgetpgrp, tcsetattr, tcsetpgrp, OptionalActions, Termios};
use std::fs::{File, OpenOptions};
use std::marker::PhantomData;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

const GATE: &str = "kill -STOP \"$$\"; exec \"$@\"";
const GATE_TIMEOUT: Duration = Duration::from_secs(2);

struct Foreground {
    tty: File,
    original: Pid,
    mask: Option<SigSet>,
    released_settings: Option<Termios>,
    restore_group: bool,
    _same_thread: PhantomData<Rc<()>>,
}

impl Foreground {
    fn transfer(tty: File, original: Pid, child: Pid) -> Result<Self, String> {
        let mut blocked = SigSet::empty();
        blocked.add(MaskSignal::SIGTTOU);
        let mask = blocked.thread_swap_mask(SigmaskHow::SIG_BLOCK)
            .map_err(|error| format!("auth terminal mask: {error}"))?;
        let guard = Self { tty, original, mask: Some(mask), released_settings: None, restore_group: true, _same_thread: PhantomData };
        if let Err(error) = set_foreground(&guard.tty, child) {
            return Err(format!("auth terminal handoff: {error}"));
        }
        Ok(guard)
    }

    fn restore(&mut self) -> Result<(), String> {
        self.reclaim()?;
        self.restore_mask()
    }

    fn capture_released_settings(&mut self) -> Result<(), String> {
        self.released_settings = Some(tcgetattr(&self.tty)
            .map_err(|error| format!("auth terminal released settings: {error}"))?);
        Ok(())
    }

    fn reclaim(&mut self) -> Result<(), String> {
        if self.restore_group {
            set_foreground(&self.tty, self.original)
                .map_err(|error| format!("auth terminal reclaim: {error}"))?;
            self.restore_group = false;
        }
        if let Some(settings) = &self.released_settings {
            let until = Instant::now() + Duration::from_millis(100);
            loop {
                match tcsetattr(&self.tty, OptionalActions::Now, settings) {
                    Err(rustix::io::Errno::INTR) if Instant::now() < until => continue,
                    result => { result.map_err(|error| format!("auth terminal settings restore: {error}"))?; break; }
                }
            }
            self.released_settings = None;
        }
        Ok(())
    }

    fn restore_mask(&mut self) -> Result<(), String> {
        if let Some(mask) = &self.mask {
            mask.thread_set_mask().map_err(|error| format!("auth terminal mask restore: {error}"))?;
            self.mask = None;
        }
        Ok(())
    }
}

impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = self.reclaim();
        let _ = self.restore_mask();
        self.restore_group = false;
    }
}

fn set_foreground(tty: &File, group: Pid) -> rustix::io::Result<()> {
    let until = Instant::now() + Duration::from_millis(100);
    loop {
        match tcsetpgrp(tty, group) {
            Err(rustix::io::Errno::INTR) if Instant::now() < until => continue,
            result => return result,
        }
    }
}

struct AuthChild(Option<Child>);
impl AuthChild {
    fn wait(&mut self) -> Result<ExitStatus, String> {
        let result = self.0.as_mut().expect("owned auth child").wait()
            .map_err(|error| format!("wait auth: {error}"));
        if result.is_ok() { self.0 = None; }
        result
    }

    fn wait_interactive(&mut self, pid: Pid) -> Result<ExitStatus, String> {
        loop {
            match waitid(WaitId::Pid(pid), WaitIdOptions::STOPPED | WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT) {
                Ok(Some(status)) if status.stopped() => {
                    return Err("Authentication stopped; cancelled and returned to the editor".into());
                }
                Ok(Some(status)) if status.exited() || status.killed() || status.dumped() => return self.wait(),
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(format!("wait auth: {error}")),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for AuthChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            if let Ok(raw) = i32::try_from(child.id()) {
                if let Some(pid) = Pid::from_raw(raw) { let _ = kill_process_group(pid, Signal::KILL); }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn gate_command(command: &Command) -> Command {
    let mut gate = Command::new("/bin/sh");
    gate.args(["-c", GATE, "ox-auth-handoff"])
        .arg(command.get_program()).args(command.get_args());
    for (key, value) in command.get_envs() {
        if let Some(value) = value { gate.env(key, value); } else { gate.env_remove(key); }
    }
    if let Some(cwd) = command.get_current_dir() { gate.current_dir(cwd); }
    gate.process_group(0).stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
    gate
}

fn await_gate(child: Pid) -> Result<bool, String> {
    let until = Instant::now() + GATE_TIMEOUT;
    loop {
        if Instant::now() >= until { return Err("auth terminal gate timed out".into()); }
        match waitid(WaitId::Pid(child), WaitIdOptions::STOPPED | WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT) {
            Ok(Some(status)) if status.stopping_signal() == Some(Signal::STOP.as_raw()) => {
                waitid(WaitId::Pid(child), WaitIdOptions::STOPPED | WaitIdOptions::NOHANG)
                    .map_err(|error| format!("auth terminal gate stop: {error}"))?;
                return Ok(true);
            }
            Ok(Some(status)) if status.exited() || status.killed() || status.dumped() => return Ok(false),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(format!("auth terminal gate: {error}")),
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn run(command: &Command, release_terminal: impl FnOnce()) -> Result<ExitStatus, super::AuthTerminalError> {
    use super::AuthTerminalError;
    let tty = OpenOptions::new().read(true).write(true).open("/dev/tty")
        .map_err(|error| AuthTerminalError::before_release(format!("auth controlling terminal: {error}")))?;
    let original = tcgetpgrp(&tty).map_err(|error| AuthTerminalError::before_release(format!("auth terminal foreground: {error}")))?;
    if original != getpgrp() { return Err(AuthTerminalError::before_release("auth terminal is not owned by this painter")); }
    let child = gate_command(command).spawn().map_err(|error| AuthTerminalError::before_release(format!("spawn auth: {error}")))?;
    let raw_pid = child.id();
    let mut child = AuthChild(Some(child));
    let pid = Pid::from_raw(i32::try_from(raw_pid).map_err(|_| AuthTerminalError::before_release("auth child PID out of range"))?)
        .ok_or_else(|| AuthTerminalError::before_release("auth child has no PID"))?;
    if !await_gate(pid).map_err(AuthTerminalError::before_release)? { return child.wait().map_err(AuthTerminalError::before_release); }
    let mut foreground = Foreground::transfer(tty, original, pid).map_err(AuthTerminalError::before_release)?;
    release_terminal();
    let captured = foreground.capture_released_settings();
    let captured_ok = captured.is_ok();
    let result = captured.and_then(|()| kill_process_group(pid, Signal::CONT)
        .map_err(|error| format!("continue auth: {error}"))
        .and_then(|()| child.wait_interactive(pid)));
    drop(child);
    let restored = foreground.restore();
    match restored {
        Ok(()) => result.map_err(|message| AuthTerminalError { message, terminal_restored: captured_ok }),
        Err(message) => Err(AuthTerminalError { message, terminal_restored: false }),
    }
}

