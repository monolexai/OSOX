use super::{auth_command, AuthTarget, LoginRow};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

#[derive(Debug)]
pub(crate) enum Question {
    SignIn(LoginRow),
    Companies { wanted: String },
    Trial { model: String },
}

#[derive(Debug)]
pub(crate) struct Asking {
    pub(crate) question: Question,
    child: Child,
    said: File,
    complained: File,
}

pub(crate) struct Refusal {
    pub(crate) wants_key: bool,
    pub(crate) reason: String,
}

impl Asking {
    pub(crate) fn sign_in(runtime_bin: &Path, row: LoginRow, key: &[u8], target: Option<&AuthTarget>) -> Result<Self, String> {
        let mut command = auth_command(runtime_bin, "login", target);
        command.args([if row.id.is_empty() { "server" } else { &row.id }, "--address", &row.address]);
        if !row.variable.is_empty() { command.args(["--name", &row.name, "--variable", &row.variable]); }
        if !key.is_empty() { command.arg("--api-key"); }
        Self::begin(command, key, Question::SignIn(row))
    }

    pub(crate) fn companies(runtime_bin: &Path, wanted: String, target: Option<&AuthTarget>) -> Result<Self, String> {
        let mut command = auth_command(runtime_bin, "providers", target);
        command.arg("--more").env("OX_AUTH_LOGIN_DETAILS", "1");
        Self::begin(command, &[], Question::Companies { wanted })
    }

    pub(crate) fn trial(runtime_bin: &Path, model: String, target: Option<&AuthTarget>) -> Result<Self, String> {
        let (company, id) = model.split_once('/').ok_or("Choose a model first")?;
        let mut command = auth_command(runtime_bin, "models-try", target);
        command.args([company, id]);
        Self::begin(command, &[], Question::Trial { model })
    }

    fn begin(mut command: Command, key: &[u8], question: Question) -> Result<Self, String> {
        let unread = |error: std::io::Error| format!("Could not ask: {error}");
        let (said, complained) = (tempfile::tempfile().map_err(unread)?, tempfile::tempfile().map_err(unread)?);
        let mut child = command.stdin(Stdio::piped()).stdout(said.try_clone().map_err(unread)?).stderr(complained.try_clone().map_err(unread)?)
            .spawn().map_err(unread)?;
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(key).and_then(|()| input.write_all(b"\n"));
        }
        Ok(Self { question, child, said, complained })
    }

    pub(crate) fn model_notice(&mut self) -> String {
        read(&mut self.complained).lines().filter_map(|line| line.strip_prefix("Models: ")).collect::<Vec<_>>().join(" ")
    }

    pub(crate) fn answer(&mut self) -> Option<Result<String, Refusal>> {
        let status = match self.child.try_wait() {
            Ok(None) => return None,
            Ok(Some(status)) => status,
            Err(error) => return Some(Err(Refusal { wants_key: false, reason: error.to_string() })),
        };
        if status.success() { return Some(Ok(read(&mut self.said))); }
        let complained = read(&mut self.complained);
        Some(Err(Refusal {
            wants_key: status.code() == Some(2),
            reason: complained.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no reason given").to_owned(),
        }))
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read(file: &mut File) -> String {
    let mut bytes = Vec::new();
    let _ = file.rewind().and_then(|()| file.read_to_end(&mut bytes));
    String::from_utf8_lossy(&bytes).into_owned()
}
