use crate::error::Error;
use std::io::{self, IsTerminal, Write};

mod secret;

pub(crate) fn terminal_output(message: std::fmt::Arguments<'_>) {
    let stderr = io::stderr();
    #[cfg(any(unix, windows))]
    if io::stdin().is_terminal() && !stderr.is_terminal() {
        #[cfg(unix)]
        let device = "/dev/tty";
        #[cfg(windows)]
        let device = "CONOUT$";
        if let Ok(mut console) = std::fs::OpenOptions::new().write(true).open(device) {
            let _ = console.write_fmt(message).and_then(|()| console.flush());
            return;
        }
    }
    let mut output = stderr.lock();
    let _ = output.write_fmt(message).and_then(|()| output.flush());
}

pub fn prompt_secret(message: &str) -> Result<String, Error> {
    secret::read(message)
}

pub fn prompt_line(message: &str) -> Result<String, Error> {
    terminal_output(format_args!("{message} "));
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let v = line.trim().to_string();
    if v.is_empty() {
        return Err(Error::Usage("empty input".into()));
    }
    Ok(v)
}

pub fn prompt_select(message: &str, options: &[&str]) -> Result<usize, Error> {
    terminal_output(format_args!("{message}\n"));
    for (i, o) in options.iter().enumerate() {
        terminal_output(format_args!("  {}. {o}\n", i + 1));
    }
    let n: usize = prompt_line("number:")?
        .parse()
        .map_err(|_| Error::Usage("bad number".into()))?;
    if n == 0 || n > options.len() {
        return Err(Error::Usage("bad selection".into()));
    }
    Ok(n - 1)
}
