#[cfg(windows)]
use lib_terminal_io::event;
use lib_terminal_io::terminal;
use std::io::{self, Write};

pub(super) trait RawMode {
    fn enabled(&self) -> io::Result<bool>;
    fn enable(&mut self) -> io::Result<()>;
    fn disable(&mut self) -> io::Result<()>;
    fn physical(&self) -> bool {
        false
    }
}

pub(super) struct NativeRaw;
impl RawMode for NativeRaw {
    fn enabled(&self) -> io::Result<bool> {
        terminal::is_raw_mode_enabled()
    }
    fn enable(&mut self) -> io::Result<()> {
        terminal::enable_raw_mode()
    }
    fn disable(&mut self) -> io::Result<()> {
        terminal::disable_raw_mode()
    }
    fn physical(&self) -> bool {
        true
    }
}

const KEYBOARD_FLAGS: u8 = 0b0111;

#[derive(Clone, Copy, Debug)]
enum Step {
    Alternate,
    Mouse(u16),
    Paste,
    Focus,
    Keyboard,
    Cursor,
}
impl Step {
    fn bytes(self, undo: bool) -> String {
        let suffix = if undo { 'l' } else { 'h' };
        match self {
            Self::Alternate => format!("\x1b[?1049{suffix}"),
            Self::Mouse(mode) => format!("\x1b[?{mode}{suffix}"),
            Self::Paste => format!("\x1b[?2004{suffix}"),
            Self::Focus => format!("\x1b[?1004{suffix}"),
            Self::Keyboard if !undo => format!("\x1b[>{KEYBOARD_FLAGS}u"),
            Self::Keyboard => "\x1b[<1u".into(),
            Self::Cursor => if undo { "\x1b[?25h" } else { "\x1b[?25l" }.into(),
        }
    }
}

#[cfg(windows)]
fn windows_step(step: Step, undo: bool) -> io::Result<bool> {
    use lib_terminal_io::Command;
    fn run(command: impl Command) -> io::Result<bool> {
        if command.is_ansi_code_supported() {
            return Ok(false);
        }
        command.execute_winapi()?;
        Ok(true)
    }
    match (step, undo) {
        (Step::Alternate, false) => run(terminal::EnterAlternateScreen),
        (Step::Alternate, true) => run(terminal::LeaveAlternateScreen),
        (Step::Mouse(_), false) => run(event::EnableMouseCapture),
        (Step::Mouse(_), true) => run(event::DisableMouseCapture),
        (Step::Paste, false) => run(event::EnableBracketedPaste),
        (Step::Paste, true) => run(event::DisableBracketedPaste),
        (Step::Focus, false) => run(event::EnableFocusChange),
        (Step::Focus, true) => run(event::DisableFocusChange),
        (Step::Cursor, false) => run(lib_terminal_io::cursor::Hide),
        (Step::Cursor, true) => run(lib_terminal_io::cursor::Show),
        (Step::Keyboard, _) => Ok(true),
    }
}

struct Modes<W: Write> {
    out: W,
    active: Vec<Step>,
    partial: bool,
    #[allow(dead_code)]
    physical: bool,
}
impl<W: Write> Modes<W> {
    fn new(out: W, physical: bool) -> Self {
        Self {
            out,
            active: Vec::new(),
            partial: false,
            physical,
        }
    }

    fn acquire(&mut self, step: Step) -> io::Result<()> {
        #[cfg(windows)]
        if self.physical && windows_step(step, false)? {
            self.active.push(step);
            return self.out.flush();
        }
        let bytes = step.bytes(false);
        let mut remaining = bytes.as_bytes();
        while !remaining.is_empty() {
            match self.out.write(remaining) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.partial = true;
                    remaining = &remaining[count..];
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        self.partial = false;
        self.active.push(step);
        self.out.flush()
    }

    fn mouse(&mut self) -> io::Result<()> {
        for mode in [1000, 1002, 1003, 1015, 1006] {
            #[cfg(windows)]
            if self.physical && mode != 1000 {
                continue;
            }
            self.acquire(Step::Mouse(mode))?;
        }
        Ok(())
    }

    fn restore(&mut self) {
        if std::mem::take(&mut self.partial) {
            let _ = self.out.write_all(b"\x18");
            let _ = self.out.flush();
        }
        while let Some(step) = self.active.pop() {
            #[cfg(windows)]
            if self.physical {
                match windows_step(step, true) {
                    Ok(true) | Err(_) => {
                        let _ = self.out.flush();
                        continue;
                    }
                    Ok(false) => {}
                }
            }
            let _ = self.out.write_all(step.bytes(true).as_bytes());
            let _ = self.out.flush();
        }
    }
}
impl<W: Write> Drop for Modes<W> {
    fn drop(&mut self) {
        self.restore();
    }
}

pub(super) struct TerminalHold<W: Write = io::Stdout, R: RawMode = NativeRaw> {
    modes: Modes<W>,
    raw: R,
    raw_owned: bool,
    clipboard_output_failed: std::cell::Cell<bool>,
}
impl TerminalHold {
    pub(super) fn open(sticky: bool) -> io::Result<Self> {
        Self::acquire(io::stdout(), NativeRaw, sticky)
    }
}
impl<W: Write, R: RawMode> TerminalHold<W, R> {
    pub(super) fn poison_clipboard_output(&self) {
        self.clipboard_output_failed.set(true);
    }

    pub(super) fn output_failed(&self) -> bool {
        self.clipboard_output_failed.get()
    }

    pub(super) fn restore_raw_without_output(&mut self) {
        self.modes.partial = false;
        self.modes.active.clear();
        if std::mem::take(&mut self.raw_owned) {
            let _ = self.raw.disable();
        }
    }

    fn acquire(out: W, raw: R, sticky: bool) -> io::Result<Self> {
        let physical = raw.physical();
        let mut hold = Self {
            modes: Modes::new(out, physical),
            raw,
            raw_owned: false,
            clipboard_output_failed: std::cell::Cell::new(false),
        };
        if !hold.raw.enabled()? {
            hold.raw.enable()?;
            hold.raw_owned = true;
        }
        if sticky {
            hold.modes.acquire(Step::Alternate)?;
            hold.modes.mouse()?;
        }
        hold.modes.acquire(Step::Paste)?;
        if sticky {
            hold.modes.acquire(Step::Focus)?;
        }
        if !cfg!(windows) || !physical {
            hold.modes.acquire(Step::Keyboard)?;
        }
        if sticky {
            hold.modes.acquire(Step::Cursor)?;
        }
        Ok(hold)
    }
}
impl<W: Write, R: RawMode> Drop for TerminalHold<W, R> {
    fn drop(&mut self) {
        if self.output_failed() {
            self.restore_raw_without_output();
            return;
        }
        self.modes.restore();
        if std::mem::take(&mut self.raw_owned) {
            let _ = self.raw.disable();
        }
    }
}

pub(super) fn capture_mouse<W: Write>(out: &mut W) -> io::Result<()> {
    let mut modes = Modes::new(out, true);
    modes.mouse()?;
    modes.active.clear();
    Ok(())
}

