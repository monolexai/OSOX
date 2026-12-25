use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

pub(crate) type Ended = (String, Result<(), String>);

pub(crate) fn spawn(
    command: &str,
    cwd: Option<&Path>,
    env: &[(String, String)],
    label: String,
    ended: Sender<Ended>,
    wake: Option<crate::terminal_source::Wake>,
) -> Result<(), String> {
    #[cfg(unix)]
    let mut process = {
        use std::os::unix::process::CommandExt;
        let mut process = Command::new("/bin/sh");
        process.arg("-lc").arg(command).process_group(0);
        process
    };
    #[cfg(not(unix))]
    let mut process = {
        let mut process = Command::new("cmd");
        process.arg("/C").arg(command);
        process
    };
    process.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(cwd) = cwd.filter(|cwd| cwd.is_dir()) {
        process.current_dir(cwd);
    }
    process.envs(env.iter().map(|(key, value)| (key.as_str(), value.as_str())));
    let mut child = process.spawn().map_err(|error| error.to_string())?;
    std::thread::Builder::new()
        .name("ox-custom-command".into())
        .spawn(move || {
            let result = match child.wait() {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(status
                    .code()
                    .map_or_else(|| "ended by a signal".to_owned(), |code| format!("exited with status {code}"))),
                Err(error) => Err(error.to_string()),
            };
            let _ = ended.send((label, result));
            if let Some(wake) = wake {
                wake();
            }
        })
        .map(drop)
        .map_err(|error| error.to_string())
}

