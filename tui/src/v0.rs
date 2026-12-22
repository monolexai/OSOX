mod workspace;

use crate::{sidebar::ResponsiveSource, SessionCommand};
use std::{env, path::PathBuf, sync::OnceLock};

pub(super) static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();

const SESSION_HELP: &str = "\
  ox session        choose an existing OX session
  ox session <id>   open that OX session
  ox session new    start a new OX session here";

pub(super) fn run(args: &[String]) -> i32 {
    if let Some(path) = env::var_os("OX_BIN_PATH") {
        let _ = LAUNCHER.set(PathBuf::from(path));
    }
    if let Some((_, rest)) = args.split_first().filter(|(verb, _)| *verb == "update") {
        return crate::update::run(rest);
    }
    let source = Box::new(ResponsiveSource::start(workspace::configured_source()));
    let session_view = env::var_os("OX_SESSION_VIEW").is_some_and(|value| value == "1");
    match args {
        [flag] if matches!(flag.as_str(), "-h" | "--help") => {
            let code = crate::run_with(args, source);
            println!("\nSession commands:\n{SESSION_HELP}");
            code
        }
        [verb] if verb == "session" => crate::run_session(SessionCommand::Pick, source),
        [verb, flag] if verb == "session" && matches!(flag.as_str(), "-h" | "--help") => {
            println!("{SESSION_HELP}");
            0
        }
        [verb, argument] if verb == "session" => {
            let command = if argument == "new" { SessionCommand::New } else { SessionCommand::Open(argument) };
            crate::run_session(command, source)
        }
        [flag] if session_view && flag == "--new" => crate::run_session(SessionCommand::New, source),
        [flag, id] if session_view && flag == "--session" => crate::run_session(SessionCommand::Open(id), source),
        _ => crate::run_with(args, source),
    }
}
