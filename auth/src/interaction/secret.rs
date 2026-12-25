use crate::Error;
use std::io::{self, BufRead, IsTerminal};
#[cfg(windows)]
use std::io::Read;

pub(super) fn read(message: &str) -> Result<String, Error> {
    if !io::stdin().is_terminal() {
        let mut bytes = Vec::new();
        let mut input = io::stdin().lock();
        input.read_until(b'\n', &mut bytes)?;
        if !input.fill_buf()?.is_empty() {
            return Err(Error::Usage("Enter one non-empty API key on a single line".into()));
        }
        return validate(&bytes);
    }
    #[cfg(unix)]
    { unix::read(message) }
    #[cfg(windows)]
    { windows::read(message) }
    #[cfg(not(any(unix, windows)))]
    { let _ = message; Err(Error::Usage("Hidden terminal input is unavailable on this platform".into())) }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use windows_sys::Win32::{Foundation::{HANDLE, INVALID_HANDLE_VALUE}, System::Console::{
        GetStdHandle, GetConsoleMode, SetConsoleMode, FlushConsoleInputBuffer,
        STD_INPUT_HANDLE, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    }};
    struct Console { handle: HANDLE, mode: u32 }
    impl Drop for Console {
        fn drop(&mut self) {
            unsafe { FlushConsoleInputBuffer(self.handle); SetConsoleMode(self.handle, self.mode); }
            crate::interaction::terminal_output(format_args!("\n"));
        }
    }
    pub(super) fn read(message: &str) -> Result<String, Error> {
        let handle = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
        let mut mode = 0;
        if handle.is_null() || handle == INVALID_HANDLE_VALUE || unsafe { GetConsoleMode(handle, &mut mode) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let _console = Console { handle, mode };
        if unsafe { SetConsoleMode(handle, mode & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT)) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        crate::interaction::terminal_output(format_args!("{message} "));
        let mut value = Vec::new();
        loop {
            let mut bytes = [0; 1024];
            let count = io::stdin().read(&mut bytes)?;
            if count == 0 { return Err(Error::Usage("Login cancelled".into())); }
            for (index, byte) in bytes[..count].iter().copied().enumerate() {
                match byte {
                    3 | 4 | 26 => return Err(Error::Usage("Login cancelled".into())),
                    b'\r' | b'\n' => {
                        if index + 1 < count { return Err(Error::Usage("Paste one API key only".into())); }
                        return validate(&value);
                    }
                    8 | 127 => { value.pop(); }
                    byte if byte.is_ascii_graphic() => value.push(byte),
                    _ => return Err(Error::Usage("Invalid API key format".into())),
                }
            }
        }
    }
}

fn validate(bytes: &[u8]) -> Result<String, Error> {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_graphic) {
        return Err(Error::Usage("Enter one non-empty API key on a single line".into()));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| Error::Usage("Invalid API key format".into()))
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::sync::{atomic::{AtomicI32, Ordering}, Mutex};

    static INPUT: Mutex<()> = Mutex::new(());
    static SIGNAL: AtomicI32 = AtomicI32::new(0);
    extern "C" fn interrupted(signal: libc::c_int) { SIGNAL.store(signal, Ordering::Relaxed); }

    struct Terminal {
        original: libc::termios,
        handlers: Vec<(libc::c_int, libc::sigaction)>,
    }
    impl Drop for Terminal {
        fn drop(&mut self) {
            unsafe {
                libc::tcflush(0, libc::TCIFLUSH);
                libc::tcsetattr(0, libc::TCSANOW, &self.original);
                for (signal, action) in &self.handlers { libc::sigaction(*signal, action, std::ptr::null_mut()); }
            }
            crate::interaction::terminal_output(format_args!("\x1b[?2004l\r\n"));
        }
    }

    fn enter() -> Result<Terminal, Error> {
        let mut original = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(0, &mut original) } != 0 { return Err(io::Error::last_os_error().into()); }
        let mut guard = Terminal { original, handlers: Vec::new() };
        SIGNAL.store(0, Ordering::Relaxed);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGTSTP] {
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = interrupted as *const () as usize;
            unsafe { libc::sigemptyset(&mut action.sa_mask); }
            let mut previous = unsafe { std::mem::zeroed() };
            if unsafe { libc::sigaction(signal, &action, &mut previous) } != 0 { return Err(io::Error::last_os_error().into()); }
            guard.handlers.push((signal, previous));
        }
        let mut hidden = original;
        hidden.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG);
        hidden.c_cc[libc::VMIN] = 1;
        hidden.c_cc[libc::VTIME] = 0;
        if unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &hidden) } != 0 { return Err(io::Error::last_os_error().into()); }
        Ok(guard)
    }

    pub(super) fn read(message: &str) -> Result<String, Error> {
        let _single = INPUT.lock().map_err(|_| Error::Usage("Secret input unavailable".into()))?;
        let _terminal = enter()?;
        crate::interaction::terminal_output(format_args!("\x1b[?2004h{message} "));
        let mut value = Vec::new();
        let mut escape = Vec::new();
        let mut paste = false;
        let mut multiline = false;
        loop {
            if SIGNAL.load(Ordering::Relaxed) != 0 { return Err(Error::Usage("Login cancelled".into())); }
            let mut fd = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
            let ready = unsafe { libc::poll(&mut fd, 1, 100) };
            if ready < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted { continue; }
                return Err(io::Error::last_os_error().into());
            }
            if ready == 0 { continue; }
            let mut bytes = [0u8; 1024];
            let count = unsafe { libc::read(0, bytes.as_mut_ptr().cast(), bytes.len()) };
            if count <= 0 { return Err(Error::Usage("Login cancelled".into())); }
            for (index, byte) in bytes[..count as usize].iter().copied().enumerate() {
                if matches!(byte, 3 | 4 | 26) { return Err(Error::Usage("Login cancelled".into())); }
                if !escape.is_empty() || byte == 27 {
                    escape.push(byte);
                    if escape == b"\x1b[200~" { paste = true; escape.clear(); }
                    else if escape == b"\x1b[201~" { paste = false; escape.clear(); }
                    else if !b"\x1b[200~".starts_with(&escape) && !b"\x1b[201~".starts_with(&escape) {
                        return Err(Error::Usage("Login cancelled".into()));
                    }
                    continue;
                }
                match byte {
                    b'\r' | b'\n' if paste => multiline = true,
                    b'\r' | b'\n' => {
                        multiline |= index + 1 < count as usize;
                        let mut fd = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
                        if unsafe { libc::poll(&mut fd, 1, 60) } > 0 { multiline = true; }
                        if multiline { return Err(Error::Usage("Paste one API key only; multiple lines were discarded".into())); }
                        return validate(&value);
                    }
                    8 | 127 if !paste => { value.pop(); }
                    21 if !paste => value.clear(),
                    byte if byte.is_ascii_graphic() => value.push(byte),
                    _ => return Err(Error::Usage("Invalid API key format".into())),
                }
            }
        }
    }
}

