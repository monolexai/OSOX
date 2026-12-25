use base64::Engine as _;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(3);
pub(crate) const TERMINAL_SENT: &str = "Sent to terminal clipboard; confirmation unavailable";
pub(crate) const TERMINAL_QUEUED: &str = "Terminal clipboard request queued";
pub(crate) const TERMINAL_OUTPUT_STOPPED: &str = "terminal clipboard output stopped:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyOutcome {
    Native,
    TerminalSent,
}

#[derive(Debug)]
pub(crate) enum CopyRequest {
    Native,
    Terminal(TerminalCopy),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyFailure {
    BeforeWrite,
    PartialAborted,
    PartialUnterminated,
    FrameWritten,
}

#[derive(Debug)]
pub(crate) struct TerminalCopyError {
    pub(crate) state: CopyFailure,
    error: io::Error,
}

impl TerminalCopyError {
}

impl std::fmt::Display for TerminalCopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (clipboard result uncertain)", self.error)
    }
}

impl std::error::Error for TerminalCopyError {}

pub(crate) struct TerminalCopy(Vec<u8>);

impl std::fmt::Debug for TerminalCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalCopy")
            .field("bytes", &self.0.len())
            .finish()
    }
}

impl TerminalCopy {
    pub(crate) fn encode(text: &str) -> Self {
        let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
        Self(format!("\x1b]52;c;{encoded}\x1b\\").into_bytes())
    }

    pub(crate) fn send(
        self,
        output: &mut impl std::io::Write,
        budget: Duration,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<CopyOutcome, TerminalCopyError> {
        let deadline = std::time::Instant::now() + budget;
        let mut offset = 0;
        let result = (|| {
            while offset < self.0.len() {
                if cancelled() {
                    return Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "terminal clipboard request cancelled",
                    ));
                }
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "terminal clipboard write timed out",
                    ));
                }
                match output.write(&self.0[offset..]) {
                    Ok(0) => {
                        return Err(io::Error::new(
                            io::ErrorKind::WriteZero,
                            "terminal clipboard output closed",
                        ))
                    }
                    Ok(count) => offset += count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => return Err(error),
                }
            }
            output.flush()?;
            Ok(CopyOutcome::TerminalSent)
        })();
        result.map_err(|error| {
            let state = if offset == 0 { CopyFailure::BeforeWrite }
                else if offset == self.0.len() { CopyFailure::FrameWritten }
                else if abort_control_string(output, Duration::from_millis(50)) { CopyFailure::PartialAborted }
                else { CopyFailure::PartialUnterminated };
            TerminalCopyError { state, error }
        })
    }
}

fn abort_control_string(output: &mut impl std::io::Write, budget: Duration) -> bool {
    let deadline = std::time::Instant::now() + budget;
    while std::time::Instant::now() < deadline {
        match output.write(b"\x18") {
            Ok(1) => return output.flush().is_ok(),
            Ok(_) => return false,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(1)),
            Err(_) => return false,
        }
    }
    false
}

#[derive(Clone, Copy)]
enum Platform {
    Mac,
    Linux,
    Windows,
    Other,
}

#[derive(Clone, Copy)]
struct CopyEnvironment {
    platform: Platform,
    wayland: bool,
    x11: bool,
    wsl: bool,
    ssh: bool,
}

impl CopyEnvironment {
    fn current() -> Self {
        let present = |key| std::env::var_os(key).is_some_and(|value| !value.is_empty());
        Self {
            platform: if cfg!(target_os = "macos") {
                Platform::Mac
            } else if cfg!(target_os = "linux") {
                Platform::Linux
            } else if cfg!(windows) {
                Platform::Windows
            } else {
                Platform::Other
            },
            wayland: present("WAYLAND_DISPLAY"),
            x11: present("DISPLAY"),
            wsl: present("WSL_INTEROP") || present("WSL_DISTRO_NAME"),
            ssh: present("SSH_CONNECTION") || present("SSH_TTY"),
        }
    }
}

type Backend = (&'static str, &'static [&'static str]);

#[cfg(target_os = "macos")]
const READ: &[Backend] = &[("pbpaste", &[])];

#[cfg(target_os = "linux")]
const READ: &[Backend] = &[
    ("wl-paste", &["--no-newline", "--type", "text"]),
    ("xclip", &["-selection", "clipboard", "-o"]),
];

#[cfg(windows)]
const READ_SCRIPT: &str = "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=New-Object System.Text.UTF8Encoding($false); [Console]::Write([string](Get-Clipboard -Raw))";
const WRITE_SCRIPT: &str = "$ErrorActionPreference='Stop'; $utf8=[System.Text.UTF8Encoding]::new($false,$true); $reader=[System.IO.StreamReader]::new([Console]::OpenStandardInput(),$utf8,$false); Set-Clipboard -Value ($reader.ReadToEnd())";
#[cfg(windows)]
const READ: &[Backend] = &[(
    "powershell.exe",
    &[
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        READ_SCRIPT,
    ],
)];
const WINDOWS_WRITE: Backend = (
    "powershell.exe",
    &[
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        WRITE_SCRIPT,
    ],
);

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
const READ: &[Backend] = &[];

pub(crate) fn read_text(wanted: &AtomicBool) -> Result<String, String> {
    for (program, args) in READ {
        if !backend_available(program) {
            continue;
        }
        let output = match exchange(program, args, None, &|| wanted.load(Ordering::Acquire)) {
            Ok(output) => output,
            Err(_) => continue,
        };
        return String::from_utf8(output).map_err(|error| error.to_string());
    }
    Err("clipboard unavailable".into())
}

pub(crate) fn write_text(text: &str) -> Result<CopyRequest, String> {
    prepare_copy(text, CopyEnvironment::current(), |program, args, input| {
        let deadline = std::time::Instant::now() + DEADLINE;
        exchange(program, args, Some(input), &|| std::time::Instant::now() < deadline).map(|_| ())
    })
}

fn prepare_copy(
    text: &str,
    environment: CopyEnvironment,
    mut run: impl FnMut(&str, &[&str], &[u8]) -> io::Result<()>,
) -> Result<CopyRequest, String> {
    let mut backends: Vec<Backend> = Vec::with_capacity(3);
    match environment.platform {
        Platform::Mac if !environment.ssh => backends.push(("pbcopy", &[])),
        Platform::Windows if !environment.ssh => backends.push(WINDOWS_WRITE),
        Platform::Linux => {
            if environment.wayland {
                backends.push(("wl-copy", &[]));
            }
            if environment.x11 {
                backends.push(("xclip", &["-selection", "clipboard", "-i"]));
            }
            if environment.wsl && !environment.ssh {
                backends.push(WINDOWS_WRITE);
            }
        }
        _ => {}
    }
    for (program, args) in backends {
        match run(program, args, text.as_bytes()) {
            Ok(()) => return Ok(CopyRequest::Native),
            Err(_) => continue,
        }
    }
    Ok(CopyRequest::Terminal(TerminalCopy::encode(text)))
}

fn backend_available(program: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        match program {
            "wl-paste" | "wl-copy" => std::env::var_os("WAYLAND_DISPLAY").is_some(),
            "xclip" => std::env::var_os("DISPLAY").is_some(),
            _ => true,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = program;
        true
    }
}

#[cfg(unix)]
pub(crate) fn read_helper(program: &str, args: &[&str], wanted: &AtomicBool) -> io::Result<Vec<u8>> {
    exchange(program, args, None, &|| wanted.load(Ordering::Acquire))
}

#[cfg(unix)]
fn exchange(
    program: &str,
    args: &[&str],
    input: Option<&[u8]>,
    wanted: &dyn Fn() -> bool,
) -> io::Result<Vec<u8>> {
    use std::io::{Read, Write};
    use std::net::Shutdown;
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let since = Instant::now();
    let (mut writer, child_input) = UnixStream::pair()?;
    let (mut reader, child_output) = UnixStream::pair()?;
    writer.set_nonblocking(true)?;
    reader.set_nonblocking(true)?;
    let mut command = Command::new(program);
    command.args(args).stderr(Stdio::null());
    command.stdin(Stdio::from(OwnedFd::from(child_input)));
    let writing = input.is_some();
    if writing {
        command.stdout(Stdio::null());
        drop(child_output);
    } else {
        command.stdout(Stdio::from(OwnedFd::from(child_output)));
    }
    let mut child = command.spawn()?;
    drop(command);
    let result = (|| {
        let input = input.unwrap_or_default();
        let mut offset = 0;
        let mut sent = false;
        let mut eof = writing;
        let mut status = None;
        let mut output = Vec::new();
        let mut buffer = [0; 8192];
        loop {
            let mut moved = false;
            if !wanted() {
                return Err(io::Error::other("clipboard operation given up"));
            }
            if !sent {
                if offset < input.len() {
                    match writer.write(&input[offset..]) {
                        Ok(0) => return Err(io::Error::other("clipboard stdin closed")),
                        Ok(count) => {
                            offset += count;
                            moved = true;
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                            ) => {}
                        Err(error) => return Err(error),
                    }
                }
                if offset == input.len() {
                    writer.shutdown(Shutdown::Write)?;
                    sent = true;
                }
            }
            match if writing {
                Ok(0)
            } else {
                reader.read(&mut buffer)
            } {
                Ok(0) => eof = true,
                Ok(count) => {
                    output.extend_from_slice(&buffer[..count]);
                    moved = true;
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(error),
            }
            if status.is_none() {
                status = child.try_wait()?;
            }
            if let Some(status) = status {
                if !status.success() {
                    return Err(io::Error::other("clipboard unavailable"));
                }
                if sent && eof {
                    return Ok(output);
                }
            }
            if !moved {
                if writing && sent {
                    std::thread::sleep(Duration::from_millis(1));
                } else {
                    let tick = if since.elapsed() < Duration::from_secs(1) { 1 } else { 20 };
                    let tick = rustix::event::Timespec::try_from(Duration::from_millis(tick))
                        .expect("clipboard tick");
                    let mut watched = [if writing {
                        rustix::event::PollFd::new(&writer, rustix::event::PollFlags::OUT)
                    } else {
                        rustix::event::PollFd::new(&reader, rustix::event::PollFlags::IN)
                    }];
                    let _ = rustix::event::poll(&mut watched, Some(&tick));
                }
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let reaped = child.wait();
    match result {
        Err(error) => Err(error),
        Ok(output) => reaped.map(|_| output),
    }
}

#[cfg(not(unix))]
fn exchange(
    program: &str,
    args: &[&str],
    input: Option<&[u8]>,
    _: &dyn Fn() -> bool,
) -> io::Result<Vec<u8>> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    if let Some(input) = input {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let written = match child.stdin.take() {
            Some(mut stdin) => stdin.write_all(input),
            None => Err(io::Error::other("clipboard stdin unavailable")),
        };
        let status = child.wait()?;
        written?;
        if !status.success() {
            return Err(io::Error::other("clipboard unavailable"));
        }
        Ok(Vec::new())
    } else {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other("clipboard unavailable"));
        }
        Ok(output.stdout)
    }
}

