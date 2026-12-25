extern crate ox_auth as monolex_auth;

extern crate ox_ai as monolex_ai;

use monolex_ai::{builtin_providers, complete, stream, ChatMsg, Error, OAuthKind, StreamEvent};
use std::io::{self, Read, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = dispatch(&args) {
        eprintln!("{e}");
        std::process::exit(exit_of(&e));
    }
}

fn dispatch(args: &[String]) -> Result<(), Error> {
    let parts: Vec<&str> = args.iter().map(String::as_str).collect();
    match parts.as_slice() {
        [] | ["help"] | ["--help"] | ["-h"] => {
            help();
            Ok(())
        }
        ["list"] => {
            list();
            Ok(())
        }
        ["login"] => monolex_auth::login("xai").map_err(Error::from),
        ["login", provider] => monolex_auth::login(provider).map_err(Error::from),
        ["logout"] => monolex_auth::logout().map_err(Error::from),
        ["logout", provider] => monolex_auth::logout_provider(provider).map_err(Error::from),
        ["complete", provider, model, "--stdin"] => run_complete(provider, model, read_stdin()?),
        ["complete", provider, model] => run_complete(provider, model, read_stdin()?),
        ["complete", provider, model, rest @ ..] => {
            let text = rest.join(" ");
            run_complete(provider, model, text)
        }
        ["stream", provider, model, "--stdin"] => run_stream(provider, model, read_stdin()?),
        ["stream", provider, model, rest @ ..] if !rest.is_empty() => {
            run_stream(provider, model, rest.join(" "))
        }
        _ => {
            help();
            Err(Error::Usage("usage".into()))
        }
    }
}

fn help() {
    eprintln!(
        "Usage: monolex-runtime-ai <command> [args]\n\n\
Commands:\n\
  list                         all providers (id, api, oauth)\n\
  login [provider]             OAuth (default xai); store ~/.ox/auth/auth.json (OX_AUTH_DIR overrides)\n\
  logout [provider]\n\
  complete <provider> <model> <text...>\n\
  complete <provider> <model> --stdin\n\
  stream <provider> <model> <text...>   text stdout, thinking stderr\n\n\
Implemented APIs: openai-completions, anthropic-messages, openai-responses,\n\
  google-generative-ai, mistral (chat/completions), azure-openai-responses (env),\n\
  openrouter-images. Not this train: bedrock, vertex ADC, codex websocket.\n\n\
OAuth providers:"
    );
    for p in builtin_providers() {
        if p.oauth != OAuthKind::None {
            eprintln!("  {:<28} {}", p.id, p.name);
        }
    }
}

fn list() {
    for p in builtin_providers() {
        let oauth = match p.oauth {
            OAuthKind::None => "-",
            other => oauth_label(other),
        };
        println!(
            "{:<28} {:<28} {:<24} {}",
            p.id,
            p.name,
            p.api.as_str(),
            oauth
        );
    }
}

fn oauth_label(k: OAuthKind) -> &'static str {
    match k {
        OAuthKind::None => "-",
        OAuthKind::XaiDevice => "oauth:xai-device",
        OAuthKind::OpenaiCodexPkce => "oauth:codex-pkce",
        OAuthKind::OpenrouterPkce => "oauth:openrouter-pkce",
    }
}

fn run_stream(provider: &str, model: &str, text: String) -> Result<(), Error> {
    let text = text.trim().to_string();
    let msgs = [ChatMsg {
        role: "user".into(),
        text,
    }];
    stream(provider, model, &msgs, |ev| match ev {
        StreamEvent::TextDelta(d) => {
            print!("{d}");
            let _ = io::stdout().flush();
        }
        StreamEvent::ThinkingDelta(d) => {
            eprint!("{d}");
            let _ = io::stderr().flush();
        }
        StreamEvent::Error(m) => eprintln!("{m}"),
        StreamEvent::Done { .. } => println!(),
        _ => {}
    })
}

fn run_complete(provider: &str, model: &str, text: String) -> Result<(), Error> {
    let text = text.trim().to_string();
    let msgs = [ChatMsg {
        role: "user".into(),
        text,
    }];
    let out = complete(provider, model, &msgs)?;
    println!("{out}");
    Ok(())
}

fn read_stdin() -> Result<String, Error> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}

fn exit_of(e: &Error) -> i32 {
    match e {
        Error::Limited(_) => 2,
        Error::Model(_) | Error::Io(_) => 1,
        Error::Deny(_) => 2,
        Error::Custody(_) => 3,
        Error::Usage(_) => 4,
    }
}
