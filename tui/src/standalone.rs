mod workspace;

use crate::{sidebar::ResponsiveSource, SessionCommand};
use std::env;

const SESSION_HELP: &str = "\
  ox session        choose an existing OX session
  ox session <id>   open that OX session
  ox session new    start a new OX session here
  Both take --model <provider/id> and --thinking <level>.";

pub(super) fn run(args: &[String]) -> i32 {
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
        [verb] if verb == "session" => crate::run_session(SessionCommand::Pick, &[], source),
        [verb, flag] if verb == "session" && matches!(flag.as_str(), "-h" | "--help") => {
            println!("{SESSION_HELP}");
            0
        }
        [verb, argument, rest @ ..] if verb == "session" => match crate::sessions::take_start_flags(rest.to_vec()) {
            Ok((start, left)) if left.is_empty() => {
                let command = if argument == "new" { SessionCommand::New } else { SessionCommand::Open(argument) };
                crate::run_session(command, &start, source)
            }
            Ok((_, left)) => {
                eprintln!("ox: Unknown argument: {}. Use --help for usage.", left[0]);
                2
            }
            Err(error) => {
                eprintln!("ox: {error}");
                2
            }
        },
        [flag] if session_view && flag == "--new" => crate::run_session(SessionCommand::New, &[], source),
        [flag, id] if session_view && flag == "--session" => crate::run_session(SessionCommand::Open(id), &[], source),
        _ => crate::run_with(&with_a_session(args), source),
    }
}

fn with_a_session(args: &[String]) -> Vec<String> {
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--inline" | "--clean" => {}
            "--model" | "--thinking" | "--session-dir" => { rest.next(); }
            _ => return args.to_vec(),
        }
    }
    std::iter::once("--new".to_owned()).chain(args.iter().cloned()).collect()
}
